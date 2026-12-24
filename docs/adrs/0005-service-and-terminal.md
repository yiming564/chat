# ADR-0005 — Service and terminal stack

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

The [messaging application](../specs/messaging.md) needs a self-hosted single-domain service, an interactive terminal and a scriptable way to exercise the same protocol.

## Decision

Use a Rust 2024 Cargo workspace. Use Tokio, Axum, SQLx with PostgreSQL 18 or later, redis-rs with Valkey 9, and minicbor with explicitly numbered CBOR fields. Enforce UUIDv7 primary keys. Keep authoritative records and ordered account deliveries in PostgreSQL. Use Valkey for temporary challenges, pairing and rate limits. Synchronize using paginated HTTP long polling.

Run `chatd` on loopback behind an external [NGINX TLS proxy](https://nginx.org/en/docs/http/ngx_http_ssl_module.html#ssl_ecdh_curve). Provide a [Linux host network](https://docs.docker.com/engine/network/drivers/host/) Docker deployment and a systemd unit. The reqwest client uses rustls with TLS 1.3 and X25519MLKEM768 only. Support conventional CA certificates and private trust anchors. Cleartext HTTP is restricted to loopback. Disable redirects and implicit proxying of loopback traffic.

Run `chat` without a subcommand to enter a Ratatui and Crossterm terminal interface. Use Clap for commands, including initial activation, device management, recovery and scripting. Both modes share the same client state machine. Keep repository content and interface text in English.

## Alternatives

WebSockets would introduce a second transport and framing model. A second client executable would split deployment and could lead to inconsistent state management. Binding a container to every interface would expose a cleartext listener outside loopback.

## Consequences

The reverse proxy must support hybrid key exchange and allow the long poll to finish. Conventional certificates permit classical TLS authentication while application identities still require both signatures. Host networking requires operators to manage port conflicts. Valkey restarts can interrupt short-lived handshakes. Committed messages and account state remain available in PostgreSQL.
