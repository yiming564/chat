# Plan for encrypted messaging

## Objective

Agree on the [first client and server](../specs/messaging.md) and verify the complete multi-device messaging workflow. Record decisions and checks here as work progresses.

## Steps

- [x] Review the repository, release workflow, available toolchain and database services.
- [x] Confirm room encryption, multi-device scope, administrator provisioning and experimental status.
- [x] Confirm identity trust, enrollment, recovery and history transfer model.
- [x] Choose the [hybrid suite](../adrs/0003-hybrid-messaging.md), automatic archive and loopback server behind an HTTPS reverse proxy.
- [ ] Agree on key lifecycle, local and server storage and transport settings.
- [ ] Agree on room operations, delivery guarantees, user interface and deployment.
- [ ] Review the consolidated plan with the user before implementation.
- [ ] Implement and verify the shared protocol, server and client.
- [ ] Exercise the deployment paths, document limitations and verify release readiness.

## Verification

| Check | Result |
| --- | --- |
| Repository inventory and Git status | Documentation scaffold only. Local baseline recorded as `1287818`. |
| Tool inventory | Rust 1.100.1, PostgreSQL 18.7, Valkey 9.2.2, Docker 29.10.2 and OpenSSL 4.1.1 are available. |
| Library research | Checked libcrux-kem 0.0.12 for X-Wing, AWS-LC for both signatures, rustls for hybrid TLS, SQLx, redis-rs, minicbor and Ratatui. No new system utilities installed. |
| Reverse proxy prerequisites | NGINX 1.31.11 is installed. OpenSSL advertises X25519MLKEM768. Live handshake verification is pending. |

## Handoff

Design discussion is open. Implementation has not started. The [spec](../specs/messaging.md) tracks agreed scope.
