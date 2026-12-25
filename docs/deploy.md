# Deploy chatd

[Documentation](README.md) · [简体中文](zh-CN/deploy.md)

The [native archives](install.md) include `chatd` for Windows, macOS and Linux. The following Compose and systemd instructions use Linux. The relay requires a single process for its in-memory WebSocket subscribers.

Use one Linux host, one public origin and a single `chatd` process. PostgreSQL 18+ stores accounts, encrypted history and ordering. Valkey 9 holds short-lived state. Clients use the same origin for HTTPS and WSS. The protocol is experimental and unaudited. Keep sensitive data off this service.

## Docker Compose

The [Compose file](../compose.yaml) uses Linux host networking. The bundled services bind to `127.0.0.1` without publishing ports. Use Docker Engine 25+ with current Compose for [multi-file includes](https://docs.docker.com/reference/compose-file/include/) and [health check start intervals](https://docs.docker.com/reference/dockerfile/#healthcheck). Keep the [Compose fragments](../deploy/compose/) with the checkout.

On first setup, run the following command from the repository root. It uses OpenSSL to generate three independent passwords in a new `.env` with mode `0600`. It refuses to replace an existing file. Keep a private backup.

```sh
sh deploy/init-env.sh
```

### Use host services

For PostgreSQL on the host and Valkey in Compose, set just the first line in `.env` and keep the generated `CHAT_KV_PASSWORD`. For host Valkey alone, set just the second line. With both URLs, Compose runs only `chatd` and you can skip password generation entirely.

```dotenv
CHAT_DATABASE_URL='postgres://chat:REPLACE_PASSWORD@127.0.0.1:5432/chat?sslmode=disable'
CHAT_VALKEY_URL='redis://:REPLACE_PASSWORD@127.0.0.1:6379/0'
```

Replace the example credentials, ports and database names. Percent-encode special characters in credentials. Start the host services first. Use a dedicated PostgreSQL 18+ database owned by a non-superuser role. The relay creates its tables on startup. Use an authenticated Valkey 9 instance on numeric loopback. For PostgreSQL outside loopback, `chatd` requires `sslmode=verify-full`.

Each nonempty URL takes precedence over that service's container settings, including generated passwords. An empty or unset URL selects the bundled service with its health check. Check the service list with `docker compose config --services` to avoid printing credentials.

**Switching an existing deployment** does not move data. Follow these steps in order.

1. If moving PostgreSQL, stop writes with `docker compose stop chatd` and [back up PostgreSQL](#backups-and-upgrades) while the database is still running.
2. Run `docker compose down` with the old settings so the old containers stop. Keep the original volume. Switching Valkey resets temporary sessions and outstanding verification codes.
3. If moving PostgreSQL, restore the backup into an empty target database. Update `.env` and start the relay. Verify that an existing account can read its history.

### Start the relay

Configure [registration and email](#registration-and-email) before creating accounts.

```sh
docker compose config --services
docker compose up -d --wait
docker compose exec chatd chatd health
docker compose ps
```

By default Compose pulls `ghcr.io/yiming564/chatd:latest`. Specify `CHATD_IMAGE=ghcr.io/yiming564/chatd:sha-FULL_COMMIT_ID` in `.env` to pin an image. Access to a private package requires [GHCR authentication](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-to-the-container-registry). To build from the checkout, run the following before starting the stack.

```sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
```

The local image selection applies to the current shell. Put `CHATD_IMAGE=chatd:local` in `.env` to persist it. The image runs as UID 65532. The Compose service uses a read-only filesystem and drops all Linux capabilities. For bundled PostgreSQL, the [initialization script](../deploy/init-postgres.sh) creates a separate database owner called `chat`. Changing a password in `.env` does not rotate an existing database credential.

| Compose setting | Default | Purpose |
| --- | --- | --- |
| `CHAT_PORT` | `7878` | HTTP and WebSocket listener |
| `CHAT_DATABASE_URL` | Unset | PostgreSQL DSN supplied to `chatd` |
| `CHAT_VALKEY_URL` | Unset | Valkey DSN supplied to `chatd` |
| `CHAT_PG_PORT` | `55432` | Bundled PostgreSQL port |
| `CHAT_KV_PORT` | `56379` | Bundled Valkey port |
| `CHAT_PG_ADMIN_PASSWORD` | Generated | Bundled PostgreSQL bootstrap administrator |
| `CHAT_DB_PASSWORD` | Generated | Bundled PostgreSQL relay role |
| `CHAT_KV_PASSWORD` | Generated | Bundled Valkey authentication |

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
  /usr/local/bin/chatd invite
```

## Registration and email

Set these values in Compose's private `.env` or in `/etc/chat/chatd.env` for systemd. This example uses a local mail relay. Replace the sender address. Run `docker compose up -d --wait` or `sudo systemctl restart chatd` after changing settings.

```dotenv
CHAT_REGISTRATION=invite
CHAT_MAX_ATTACHMENT_MIB=1024
CHAT_SESSION_DAYS=0
CHAT_SMTP_HOST=127.0.0.1
CHAT_SMTP_PORT=25
CHAT_SMTP_SECURITY=plain
CHAT_SMTP_FROM=chat@example.org
```

| Setting | Behavior |
| --- | --- |
| `CHAT_REGISTRATION` | `invite` (default) requires a one-time administrator invitation. `open` allows registration without one. Both require email verification. |
| `CHAT_SESSION_DAYS` | Absolute days since password sign-in. Accepts 0 through 36,500. Default 0 means no deadline. |
| `CHAT_MAX_ATTACHMENT_MIB` | Maximum original file size in MiB, from 1 through 65,536. Default 1,024. Each request contains at most one 2 MiB data chunk plus CBOR and authentication overhead. |
| `CHAT_SMTP_HOST`, `CHAT_SMTP_FROM` | SMTP host and sender address. With no host, registration is disabled. Existing users can still log in. |
| `CHAT_SMTP_SECURITY`, `CHAT_SMTP_PORT` | `tls` uses implicit TLS on 465 by default. `starttls` requires a TLS upgrade on 587. `plain` defaults to 25 and requires a numeric loopback address. A port override is optional. |
| `CHAT_SMTP_USERNAME`, `CHAT_SMTP_PASSWORD` | Supply both when the relay requires authentication. Omit both otherwise. |

For direct TLS mail delivery, the SMTP peer must support TLS 1.3, `X25519MLKEM768` and `TLS_AES_256_GCM_SHA384` with a trusted certificate. The shipped systemd unit limits network access to loopback. A local SMTP relay can handle onward mail. The mail service sees each registration address and code. The client is the only component that handles the account password.

### Invitations

```sh
docker compose exec chatd chatd invite
docker compose exec chatd chatd users
```

Only the operator with administrative CLI access can issue a ten-character invitation. Share it privately. It expires in 24 hours. Successful registration consumes it atomically. A username collision leaves it usable. `users` lists registered usernames and retained email addresses. Protect its output. A user signs in by username. Email never grants a password reset.

An email code has six digits and expires after ten minutes or five wrong attempts. Requesting another code supersedes the previous one. A successful verification grants 15 minutes to create the account. The relay permits one mail request per address per 30 seconds, six per hour per address and 240 per minute globally. The test inbox in the [local demo](../README.md#try-it-locally) prints codes and accepts only test addresses. Keep it out of real deployments.

For a standalone relay run `chatd migrate` before the first administrative command. `chatd serve` applies the idempotent schema automatically. Synchronize device clocks for authentication and key rotation.

## Session policy and sign-out

Set `CHAT_SESSION_DAYS` in the Compose `.env` or systemd environment file. Alternatively run `chatd serve --session-days 7` for a seven-day limit. Days are 24 hours each. A stricter policy on restart counts from the original password sign-in. A more permissive policy applies to new sessions only. Switching accounts, reading messages and renewing 15-minute HTTP tokens never extend the deadline.

Administrators can end one device session or all sessions for an exact username. With systemd, run `chatd kick` directly in an environment with `CHAT_DATABASE_URL`. Users can find device IDs with `chat devices`.

```sh
docker compose exec chatd chatd kick maya --device DEVICE_ID
docker compose exec chatd chatd kick maya
```

The service checks PostgreSQL on every device authorization. A PostgreSQL notification wakes connected clients after a kick. Disconnected devices are checked when they reconnect. The next login requires a password. The device stays on the roster and previously saved data remains accessible. Use `chat revoke` for a lost device.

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

Back up the **whole database** using normal PostgreSQL tools. Keep the backups private even though they hold encrypted envelopes. They also contain registration email addresses, usernames, routing data, public records and password verification material. Protect the keys to your server and the reverse proxy separately. Valkey can restart without losing committed messages. Clients reauthenticate automatically. Pending email verifications and registration tickets must be restarted. Include attachment tables in every backup and reserve space for PostgreSQL WAL.

For the bundled PostgreSQL service, run the following from the checkout.

```sh
umask 077
docker compose exec -T postgres pg_dump -U chat_admin -Fc chat > "$HOME/chat.dump"
docker compose exec -T postgres pg_restore --list < "$HOME/chat.dump"
```

For host PostgreSQL, use the host's tools with the connection settings from your DSN. Enter the password at the prompt or use a PostgreSQL password file.

```sh
umask 077
pg_dump -h 127.0.0.1 -p 5432 -U chat -Fc chat > "$HOME/chat.dump"
pg_restore --list < "$HOME/chat.dump"
```

Keep dumps outside the working tree. Test restoration into an isolated, empty database with the same role names. An old database snapshot can conflict with later local signed histories. Never roll back a live client profile to reuse old ratchets. Before upgrading, read the [changelog](../CHANGELOG.md). Interfaces and stored formats can change without compatibility before 1.0. Preserve originals and test with new directories before migrating any real data.

### Upgrading from 0.2 through 0.5

Back up the database and upgrade the relay and clients together. The relay adds a device session table and an account authorization epoch on startup. Device-only login is retired. On each existing device, sign in with the password once. The client retains its identity and history and replaces its local password slot with an envelope for the device storage key. Older versions cannot reopen the migrated profile.

Database backups include the encrypted master envelopes for remembered sessions. Restoring an older backup can also restore sessions that were valid then and were later terminated. Run `chatd kick USER` for affected accounts before restoring public access. See the [client guide](client.md#remembered-sign-in).

### Upgrading a 0.1.0 installation

Stop the old relay after completing pending sends. Back up PostgreSQL and configure SMTP. Upgrade the service and all clients together. The database migration retains registered accounts and disables unused reservations. These accounts can sign in without retroactive email verification. Old activation and device pairing commands are gone.

Each client signs in again to create a new local profile and restore delivered messages. Old single-account state remains untouched. Preserve it for unsent messages and trust records. Check `chat devices` and revoke old devices that are no longer in use. Recheck fingerprints on the new profile.
