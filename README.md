<div align="center">

# chat

**A self-hosted, end-to-end encrypted messenger for the terminal.**

[![Build and publish](https://github.com/yiming564/chat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/yiming564/chat/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/yiming564/chat?label=download&color=199c85)](https://github.com/yiming564/chat/releases/latest)
[![AGPL v3](https://img.shields.io/badge/license-AGPL--3.0--only-675cbb)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-efb191?style=flat)](Cargo.toml)
[![PostgreSQL 18+](https://img.shields.io/badge/PostgreSQL-18%2B-46769e)](crates/chatd/schema.sql)
[![Valkey 9](https://img.shields.io/badge/Valkey-9-177e80)](compose.yaml)

**English** · [简体中文](README.zh-CN.md)

[Download](docs/install.md) · [Try it locally](#try-it-locally) · [Client guide](docs/client.md) · [Deploy](docs/deploy.md) · [Protocol](docs/specs/protocol.md)

</div>

![The chat TUI with a group, two unread private messages and a pending request](docs/assets/terminal.svg)

> [!WARNING]
> **Experimental and unaudited.** Use test accounts and non-sensitive data. The hybrid messaging protocol needs independent review. Someone with your account password can recover your stored history. If you forget that password, the administrator cannot reset it.

**[Download the latest release](https://github.com/yiming564/chat/releases/latest)** for Windows x64, macOS on Apple silicon, and Linux on x64 or ARM64. Choose `chat` for the terminal or `chatd` for the server. [Check the archive and connect](docs/install.md).

**Upgrading from 0.5 or earlier?** Update `chatd` and `chat` together. Each local profile migrates on its first password unlock. Read the [upgrade guide](docs/deploy.md#backups-and-upgrades) first.

## What you can do

- **Start in the terminal.** Run `chat` to register, sign in or choose an account. The interface follows your locale. English and Simplified Chinese are available. Set a public avatar with `/avatar PATH`.
- **Talk in rooms.** Accept or block private requests before reading them. Invite up to 2,000 accounts including the group owner. Every message shows its local time.
- **Keep typing during sync.** See queued messages immediately. ✓ means accepted by the relay and ✓✓ means read by at least one other account. [Read receipts and retries](docs/client.md#delivery-and-reading).
- **Share files and pictures.** Drop a file, check the destination and confirm. Uploads use encrypted 2 MiB chunks. The default file limit is 1 GiB. The client detects Kitty, iTerm2 and Sixel for inline previews.
- **Read attachments in place.** Select an image and click it again to fit the verified original to the window. Open source files with syntax highlighting, or switch between rendered Markdown and its source. Reopening and saving reuse an encrypted local cache.
- **Use multiple accounts and devices.** Open separate accounts in parallel. Switching and restarting preserve [online sign-in](docs/client.md#remembered-sign-in). Sign in with your exact username and password to restore encrypted history on a new device. No other device needs to be online.
- **Work from scripts.** The same binary provides CLI commands for sending, saving files, managing devices and verifying fingerprints.
- **Review updates before installing.** Official clients download stable releases in the background. Check the version and SHA-256 with [`/update`](docs/install.md#update-chat).

## Try it locally

Use a private Linux development machine with Docker Engine 25+, current Compose, OpenSSL, Python 3, Rust and a C toolchain. Start from a fresh checkout. This demo keeps all services on loopback and displays test verification codes locally. It never sends mail to the internet.

The demo starts PostgreSQL and Valkey in containers. To use [services on the host](docs/deploy.md#use-host-services), set `CHAT_DATABASE_URL`, `CHAT_VALKEY_URL` or both in `.env` before starting Compose.

### 1. Start the relay and test inbox

```sh
sh deploy/init-env.sh
export CHATD_IMAGE=chatd:local
export CHAT_REGISTRATION=open
export CHAT_SMTP_HOST=127.0.0.1 CHAT_SMTP_PORT=1025
export CHAT_SMTP_SECURITY=plain CHAT_SMTP_FROM=chat@example.test
docker build -t "$CHATD_IMAGE" .
docker compose up -d --wait
cargo build --locked -p chat
python3 tests/smtp_fixture.py --demo 1025
```

Leave the inbox running. It accepts only test addresses at `example.test`. For a real mail relay, configure [SMTP and invitations](docs/deploy.md#registration-and-email) instead. Registration defaults to invite-only. Only the administrator runs `chatd invite`.

### 2. Open two more terminals

Run `./target/debug/chat` from the same checkout in each terminal. Choose **Register** or press **F2** on the sign-in screen. Use different test addresses. Leave the invitation field empty. Read each six-digit code from the inbox before choosing a username, display name and password.

| Terminal A | Terminal B |
| --- | --- |
| Register `maya@example.test` as `maya` | Register `ren@example.test` as `ren` |
| Type `/dm @ren` and send a message | Select the request and click `/accept` |
| Drop a picture and confirm | Right-click the attachment and choose **Save as** |

Type `/` for commands or `@` for people. **Tab** completes a suggestion. Drag to select text and **Ctrl+C** to copy. Right-click for replies and recalls. Press **F1** for help, **F2** to switch accounts, `/lock` to lock this profile, **F3** for the reader or **F4** to switch graphics modes. Drag the room divider to resize the sidebar. Set `CHAT_LANG=zh-CN` or `CHAT_LANG=en` to override the terminal locale.

### 3. Stop the demo

Press **Ctrl+D** in each client and **Ctrl+C** in the test inbox. Run `docker compose down` to stop the services. Keep `.env` and the PostgreSQL volume if you want to keep the accounts. The exported demo settings apply to the current shell only.

## How messages travel

| Layer | Design |
| --- | --- |
| Accounts | Client-generated roots, signed device records, Argon2id password slot and a wrapped 256-bit master key |
| Device controls | Per-room KEM Double Ratchet using X-Wing, with signed one-time and fallback prekeys |
| Messages | Sender Keys, AES-256-GCM and both Ed25519 and ML-DSA-65 signatures on each envelope |
| History | One encrypted body, one wrapped message key and per-account archive access for each sending period |
| Transport | TLS 1.3 with X25519MLKEM768 through a reverse proxy. Cleartext HTTP and WS only on loopback |
| Relay | `chatd`, PostgreSQL 18+ with UUIDv7 primary keys, Valkey 9 for temporary state |

The server sees registration addresses, membership, public names, routing information, timing and ciphertext sizes. It knows when a file is attached and its size. File names, previews and contents stay encrypted. Long-lived backups trade away forward secrecy for archived messages. Read the [threat model](docs/specs/protocol.md#threat-model) before trying recovery.

## Run or contribute

| I want to… | Start here |
| --- | --- |
| Send from a script, manage devices or verify a contact | [Client guide](docs/client.md) |
| Run the [GHCR image](https://github.com/yiming564/chat/pkgs/container/chatd), configure HTTPS or use systemd | [Deployment guide](docs/deploy.md) |
| Understand the key schedule, message costs and trust decisions | [Protocol](docs/specs/protocol.md) · [Decision records](docs/adrs/README.md) |
| Build, test and review the implementation | [Development](docs/development.md) · [Documentation map](docs/README.md) · [Changelog](CHANGELOG.md) |

Browser registration, web and desktop clients, and rich text messages are outside this release. Interfaces and stored data can change before 1.0.

## License

[GNU Affero General Public License version 3 only](LICENSE) · `AGPL-3.0-only`
