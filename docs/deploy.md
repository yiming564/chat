# Deploy chatd

[Documentation](README.md) · [简体中文](zh-CN/deploy.md)

Use one Linux host, one public origin and a single `chatd` process. The relay keeps WebSocket subscribers in process. PostgreSQL 18+ stores accounts, encrypted history and ordering. Valkey 9 holds short-lived state. Clients use the same origin for HTTPS and WSS. The protocol is experimental and unaudited. Keep sensitive data off this service.

## Docker Compose

The [Compose file](../compose.yaml) uses Linux host networking. PostgreSQL, Valkey and the relay bind only to `127.0.0.1`. There are no published container ports. Use Docker Engine 25+ with current Compose for [health check start intervals](https://docs.docker.com/reference/dockerfile/#healthcheck).

Run from a checkout with OpenSSL available. The setup script generates three independent random passwords in `.env` with mode `0600`. It refuses to replace an existing file. Back this file up privately.

```sh
sh deploy/init-env.sh
docker compose up -d --wait
docker compose exec chatd chatd health
docker compose ps
```

By default Compose pulls `ghcr.io/yiming564/chatd:latest`. Specify `CHATD_IMAGE=ghcr.io/yiming564/chatd:sha-FULL_COMMIT_ID` in `.env` to pin an image. Access to a private package requires [GHCR authentication](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-to-the-container-registry). To build from the checkout, run the following before starting the stack.

```sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
```

The local image selection applies to the current shell. Put `CHATD_IMAGE=chatd:local` in `.env` to persist it. The image runs as UID 65532. The Compose service uses a read-only filesystem and drops all Linux capabilities. The [PostgreSQL initialization script](../deploy/init-postgres.sh) creates a separate database owner called `chat`. Changing a password in `.env` does not rotate an existing database credential.

| Compose setting | Default | Purpose |
| --- | --- | --- |
| `CHAT_PORT` | `7878` | HTTP and WebSocket listener |
| `CHAT_PG_PORT` | `55432` | PostgreSQL host port |
| `CHAT_KV_PORT` | `56379` | Valkey host port |
| `CHAT_PG_ADMIN_PASSWORD` | Generated | PostgreSQL bootstrap administrator |
| `CHAT_DB_PASSWORD` | Generated | Dedicated relay database role |
| `CHAT_KV_PASSWORD` | Generated | Valkey authentication |

Use distinct, free ports on the host. If you change `CHAT_PORT`, update the reverse proxy. Check logs with `docker compose logs --tail 100 chatd`. Stop with `docker compose down`. **Do not add `--volumes`** if you want to retain accounts and history.

## systemd

Build on Linux with a current Rust toolchain, a C compiler and build tools. Provide a dedicated PostgreSQL 18+ database owned by a non-superuser role, plus a local Valkey 9 service with authentication. The relay creates its own schema on startup. Do not point it at a shared application schema.

```sh
cargo build --locked --release -p chatd
sudo install -m 0755 target/release/chatd /usr/local/bin/chatd
sudo install -d -m 0700 /etc/chat
sudo install -m 0600 deploy/chatd.env.example /etc/chat/chatd.env
sudoedit /etc/chat/chatd.env
sudo install -m 0644 deploy/chatd.service /etc/systemd/system/chatd.service
sudo systemctl daemon-reload
sudo systemctl enable --now chatd
sudo systemctl status chatd
chatd health
```

Install the example environment file only on first setup. Replace its placeholders with actual, URL-encoded credentials. The [unit](../deploy/chatd.service) uses a dynamic user, read-only system paths and loopback-only IP access. `chatd health` checks the local HTTP endpoint on the default port. For a different listener, pass `--listen 127.0.0.1:PORT` after `health`.

| Relay environment | Meaning |
| --- | --- |
| `CHAT_DATABASE_URL` | Required PostgreSQL URI for migration, administration and serving. The supplied unit only allows local connections. The binary requires `sslmode=verify-full` for a remote database. |
| `CHAT_VALKEY_URL` | An authenticated Valkey URI, for example `redis://:PASSWORD@127.0.0.1:6379/0`. Use a numeric loopback address or Unix socket. |
| `CHAT_LISTEN` | Numeric loopback socket. Default `127.0.0.1:7878`. |

Use `sudo journalctl -u chatd` for logs. To administer from the same environment without putting credentials in the process arguments, run a transient command such as the following.

```sh
sudo systemd-run --quiet --wait --pipe --collect \
  --property=EnvironmentFile=/etc/chat/chatd.env \
  /usr/local/bin/chatd register maya
```

## Administration

```sh
docker compose exec chatd chatd register maya
docker compose exec chatd chatd reissue maya
docker compose exec chatd chatd users
```

`register` reserves an exact username and prints a one-time activation code. `reissue` invalidates the previous code for an **unclaimed** username. Both codes have a 24-hour lifetime. Only use `reissue` when a replacement is needed. Keep the output private. `users` shows reservation and activation state. There is no password reset operation. The first client generates the account identity and keys.

For a standalone relay use `chatd migrate` to apply the idempotent schema before the first administrative command. `chatd serve` applies it automatically. All devices need reasonably synchronized clocks for authentication, pairing and key rotation.

## Reverse proxy

For access outside loopback, install [deploy/nginx.conf](../deploy/nginx.conf) inside the NGINX `http` context on the relay host. Use an NGINX build with HTTP/2, WebSocket proxying and OpenSSL supporting `X25519MLKEM768`. Set `server_name` and the certificate paths. A conventional CA certificate works. A private CA must be provided to clients. The example limits the TLS group and cipher suite and disables early data. The certificate may use classical authentication. The application still checks both identity signatures.

```sh
sudo nginx -t
sudo systemctl reload nginx
openssl s_client -connect chat.example.org:443 -servername chat.example.org \
  -verify_hostname chat.example.org -verify_return_error -tls1_3 \
  -groups X25519MLKEM768 -ciphersuites TLS_AES_256_GCM_SHA384 </dev/null
```

Check `GET /healthz` for HTTP 200 with a CBOR string `chat-v1`. Forward `POST /v1/rpc` unchanged with a 4 MiB body limit and support [WebSocket upgrades](https://nginx.org/en/docs/http/websocket.html) at `GET /v1/notify`. Do not log authorization headers or request bodies. Do not rely on an HTTP redirect to enable TLS. The client rejects redirects and insecure remote origins.

## Backups and upgrades

Back up the **whole database** using normal PostgreSQL tools. Keep the backups private even though they hold encrypted envelopes. They also contain usernames, routing data, public records and password verification material. Protect the keys to your server and the reverse proxy separately. Valkey can restart without losing committed messages. Clients must reauthenticate and some pending pairings may need renewing.

```sh
umask 077
docker compose exec -T postgres pg_dump -U chat_admin -Fc chat > "$HOME/chat.dump"
docker compose exec -T postgres pg_restore --list < "$HOME/chat.dump"
```

Keep dumps outside the working tree. Test restoration into an isolated, empty database with the same role names. An old database snapshot can conflict with later local signed histories. Never roll back a live client profile to reuse old ratchets. Before upgrading, read the [changelog](../CHANGELOG.md). Interfaces and stored formats can change without compatibility before 1.0. Preserve originals and test with new directories before migrating any real data.
