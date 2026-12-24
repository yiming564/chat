<div align="center">

# chat

**A self-hosted, end-to-end encrypted messenger for the terminal.**

[![Build and publish](https://github.com/yiming564/chat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/yiming564/chat/actions/workflows/ci.yml)
[![AGPL v3](https://img.shields.io/badge/license-AGPL--3.0--only-675cbb)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-efb191?style=flat)](Cargo.toml)
[![PostgreSQL 18+](https://img.shields.io/badge/PostgreSQL-18%2B-46769e)](crates/chatd/schema.sql)
[![Valkey 9](https://img.shields.io/badge/Valkey-9-177e80)](compose.yaml)

**English** · [简体中文](README.zh-CN.md)

[Try it locally](#try-it-locally) · [Client guide](docs/client.md) · [Deploy](docs/deploy.md) · [Protocol](docs/specs/protocol.md)

</div>

![The chat TUI with a group, two unread private messages and a pending request](docs/assets/terminal.svg)

> [!WARNING]
> **Experimental and unaudited.** Use test accounts and non-sensitive data. The hybrid messaging protocol needs independent review. Someone with your account password can recover your stored history. If you forget that password, the administrator cannot reset it.

## What you can do

- **Stay in the terminal.** Open `chat` for the TUI or use the same binary from a script. A WebSocket signals updates. HTTP carries the CBOR messages.
- **Choose who can reach you.** Find a case-sensitive `@username`, see the public display name and verify a fingerprint. Private requests hide the text until you accept.
- **Talk in rooms.** Private conversations and groups share one encryption path. Groups hold up to 2,000 accounts. A text message can contain up to 1 MiB of UTF-8.
- **Change devices.** Approve a new device from an existing one, revoke a lost one or recover with your password. Encrypted history remains on your server, including messages sent while you were offline.

## Try it locally

Use Linux, Docker Engine 25+ with current Compose, OpenSSL, a current stable Rust toolchain and a C build toolchain. Run from the repository root. This example builds the relay locally and binds all services to loopback.

```sh
sh deploy/init-env.sh
export CHATD_IMAGE=chatd:local
docker build -t "$CHATD_IMAGE" .
docker compose up -d --wait
cargo build --locked -p chat
export PATH="$PWD/target/debug:$PATH"
```

Reserve two names. Each command prints a single-use code that expires in 24 hours. Hand each code to its intended user privately.

```sh
docker compose exec chatd chatd register maya
docker compose exec chatd chatd register ren
```

For a local demo, run the following in two terminals at the repository root. Enter the new account password and activation code at the prompts.

| Terminal A | Terminal B |
| --- | --- |
| `export CHAT_DIR="$HOME/.local/share/chat-maya"` | `export CHAT_DIR="$HOME/.local/share/chat-ren"` |
| `./target/debug/chat activate maya --display-name Maya` | `./target/debug/chat activate ren --display-name Ren` |
| `./target/debug/chat` | `./target/debug/chat` |
| Type `/dm ren` and press Enter. Send a first message. | Select the request with Tab. Type `/accept` to read it or `/block` to close it. |

Press **F1** for commands, **PgUp** for history and **Ctrl+C** to exit. Use `docker compose down` to stop the stack while keeping the database. Preserve `.env` and the PostgreSQL volume.

## How messages travel

| Layer | Design |
| --- | --- |
| Accounts | Client-generated roots, signed device records, Argon2id password slot and a wrapped 256-bit master key |
| Device controls | Per-room KEM Double Ratchet using X-Wing, with signed one-time and fallback prekeys |
| Messages | Sender Keys, AES-256-GCM and both Ed25519 and ML-DSA-65 signatures on each envelope |
| History | One encrypted body, one wrapped message key and per-account archive access for each sending period |
| Transport | TLS 1.3 with X25519MLKEM768 through a reverse proxy. Cleartext HTTP and WS only on loopback |
| Relay | `chatd`, PostgreSQL 18+ with UUIDv7 primary keys, Valkey 9 for temporary state |

The server can see membership, public names, routing information, timing and ciphertext sizes. Long-lived backups trade away forward secrecy for archived messages. Read the [threat model](docs/specs/protocol.md#threat-model) before trying recovery.

## Run or contribute

| I want to… | Start here |
| --- | --- |
| Send from a script, manage devices or verify a contact | [Client guide](docs/client.md) |
| Run the [GHCR image](https://github.com/yiming564/chat/pkgs/container/chatd), configure HTTPS or use systemd | [Deployment guide](docs/deploy.md) |
| Understand the key schedule, message costs and trust decisions | [Protocol](docs/specs/protocol.md) · [Decision records](docs/adrs/README.md) |
| Build, test and review the implementation | [Development](docs/development.md) · [Documentation map](docs/README.md) · [Changelog](CHANGELOG.md) |

The current client is for Linux terminals. Browser registration, web and desktop clients, and rich text are outside this release. Interfaces and stored data can change before 1.0.

## License

[GNU Affero General Public License version 3 only](LICENSE) · `AGPL-3.0-only`
