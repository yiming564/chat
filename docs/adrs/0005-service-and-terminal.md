# ADR-0005 — Service and terminal stack

[简体中文](../zh-CN/adrs/0005-service-and-terminal.md)

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

The [messaging application](../specs/messaging.md) needs a self-hosted single-domain service, an interactive terminal and a scriptable way to exercise the same protocol.

## Decision

Use a Rust 2024 Cargo workspace. Use Tokio, Axum, SQLx with PostgreSQL 18 or later, redis-rs with Valkey 9, and minicbor with explicitly numbered CBOR fields. Enforce UUIDv7 primary keys. Keep authoritative records and ordered account deliveries in PostgreSQL. Use Valkey for temporary challenges, short sessions, pairing and rate limits. Synchronize using paginated HTTP requests. The TUI also listens for [WebSocket](https://www.rfc-editor.org/rfc/rfc6455.html) notifications and pulls after reconnecting.

Run `chatd` on loopback behind an external [NGINX TLS proxy](https://nginx.org/en/docs/http/ngx_http_ssl_module.html#ssl_ecdh_curve). Provide a [Linux host network](https://docs.docker.com/engine/network/drivers/host/) Docker deployment and a systemd unit. Use rustls with TLS 1.3 and X25519MLKEM768 only for HTTPS and WSS. Support conventional CA certificates and private trust anchors. Cleartext HTTP and WS are restricted to loopback. Disable redirects and implicit proxying of loopback traffic.

Run `chat` without a subcommand to enter a Ratatui and Crossterm terminal interface. Use Clap for commands, including initial activation, device management, recovery and scripting. Both modes share the same client state machine. Keep the interface in English. Maintain English and Simplified Chinese editions of human-facing documentation.

## Alternatives

HTTP long polling alone was considered. A persistent notification socket allows the TUI to wait for updates without repeated idle polls. Carrying messages over the socket as well would require two delivery paths. A second client executable would split deployment and could lead to inconsistent state management. Binding a container to every interface would expose a cleartext listener outside loopback.

## Consequences

The reverse proxy must support hybrid key exchange and WebSocket upgrades. Conventional certificates permit classical TLS authentication while application identities still require both signatures. Host networking requires operators to manage port conflicts. Valkey restarts invalidate short-lived sessions. Committed messages and account state remain available in PostgreSQL.
