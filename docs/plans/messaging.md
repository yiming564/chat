# Plan for encrypted messaging

[简体中文](../zh-CN/plans/messaging.md)

## Objective

Agree on the [first client and server](../specs/messaging.md) and verify the complete multi-device messaging workflow. Record decisions and checks here as work progresses.

## Steps

- [x] Review the repository, release workflow, available toolchain and database services.
- [x] Confirm room encryption, multi-device scope, administrator provisioning and experimental status.
- [x] Confirm identity trust, enrollment, recovery and history transfer model.
- [x] Choose the [hybrid suite](../adrs/0003-hybrid-messaging.md), automatic archive and loopback server behind an HTTPS reverse proxy.
- [x] Agree on account password slots, offline prekey fallback, storage and transport settings.
- [x] Agree on room operations, delivery model, user interface and deployment stack.
- [x] Review the consolidated plan, including case-sensitive usernames, public display names, dual signatures, short sessions and WebSocket update hints.
- [x] Set up the Cargo workspace and verify the protocol primitives, account state, room policy and both ratchets.
- [x] Implement and verify the server and client, including API integration.
- [x] Provide English and Simplified Chinese documentation with cross-linked GitHub landing pages.
- [x] Configure GitHub Actions to build, test, publish and pull back `ghcr.io/yiming564/chatd` with latest and commit tags.
- [x] Exercise the deployment paths, document limitations and verify release readiness.

## Implementation checkpoints

1. Set up a Rust 2024 Cargo workspace with a shared protocol library, client library, server binary and terminal binary. Keep application secrets and terminal code out of the server. Use deterministic CBOR arrays with explicit field indices, binary identifiers, bounded decoding and a versioned API. Test encoding fixtures and rejection of malformed inputs.
2. Implement the signed account and device log. Anchor the first event at the account root. Bind later changes to the previous event digest and require authorization by an active device. Recovery resets the roster with the offline root. Deliver fresh archive key material to the new roster and the recovery identity, retaining access to earlier history through encrypted links. Check signed transitions and fingerprint continuity on clients.
3. Implement room state transitions, key distribution and message processing. Bind a sender period to the signed room state and the complete set of participating account revisions. Require a new period whenever this set changes. Test both directions, simultaneous starts, replay rejection, stale membership and history recovery.
4. Implement PostgreSQL persistence and Valkey ephemera behind a loopback-only Axum service. Commit a message, any new key distribution and per-account delivery positions atomically. Allocate ordered positions under row locks. UUIDv7 identifiers alone do not guarantee commit order. Check retries using a stable client message ID. Use authenticated HTTP pages with WebSocket update hints in the TUI.
5. Persist client state behind a single-writer lock and authenticated encryption. Stage outbound ciphertext and advanced key state durably before network submission. On uncertain delivery, retry the same envelope. Validate received items before committing the new cursor and state together. Test restart and interruption.
6. Share a client library between a scriptable CLI and an interactive terminal interface. Exercise the CLI using multiple accounts and distinct state directories. Cover the TUI with deterministic terminal rendering and an interactive pseudo-terminal smoke test.
7. Verify real PostgreSQL and Valkey services, the external HTTPS proxy, a non-root Docker image, a hardened systemd unit and restart behavior. Document administrator setup, recovery, failure modes and security limitations.

## Test matrix

| Scenario | Expected evidence |
| --- | --- |
| Activation and key slots | Expired or reused activation codes fail. Unlocking with the wrong password fails. An authenticated password change preserves the master key. A forgotten password cannot be reset. |
| Trust and account changes | First contact pins a stable fingerprint. A conflicting identity or history blocks further use. A new authorized device sees its own account's sent and received messages. |
| Direct and group messages | One typed ciphertext serves all recipients. Tests include non-ASCII text, tampering, simultaneous starts, reordered requests and both ratchet directions. |
| Group membership | A later member receives no earlier history. A former member cannot read new traffic. A stale send races with a membership change without leaking to the wrong roster. |
| Capacity | Exercise 2,000-member distribution, 2,001st member rejection, more than eight linked devices, exactly 1 MiB of UTF-8 text and a one-byte overflow. Measure actual batch sizes. |
| Recovery and rotation | A fresh client restores unread history with no old device online. Revocation replaces archive and sender material. Old device authorization fails. |
| Delivery and restart | Retry after a lost acknowledgement creates one server record. Restarting clients and services preserves order, counters and pending work. |
| Transport and storage | Reject insecure remote URLs, redirects, downgraded TLS and malformed CBOR. Inspect PostgreSQL primary keys, backup contents and client files. |
| Terminal | Scripted CLI flows and a pseudo-terminal exercise sending, receiving and clean shutdown. Test narrow layouts, Unicode, controls and scrolling. |
| Operations | Run locked builds, unit and integration tests, formatting and Clippy. Exercise a real Docker service, verify the systemd unit and record deployment checks separately. |

## Verification

| Check | Result |
| --- | --- |
| Repository inventory and Git status | Documentation scaffold only. Local baseline recorded as `1287818`. |
| Tool inventory | Rust 1.100.1, PostgreSQL 18.7, Valkey 9.2.2, Docker 29.10.2 and OpenSSL 4.1.1 are available. |
| Library research | Checked libcrux-kem 0.0.12 for X-Wing, AWS-LC for both signatures, rustls for hybrid TLS, SQLx, redis-rs, minicbor and Ratatui. No new system utilities installed. |
| Reverse proxy feasibility | Temporary NGINX 1.31.11 on loopback passed `nginx -t`. OpenSSL 4.1.1 verified a local ML-DSA-65 certificate, negotiated TLS 1.3, AES-256-GCM and X25519MLKEM768 and received HTTP 204. The Rust client was subsequently tested with a conventional CA and hybrid key exchange. |
| Documentation links | Local link and anchor scan passed across 14 Markdown files. |
| Signature cost review | Retain 64-byte Ed25519 and 3,309-byte ML-DSA-65 signatures for immediate sender authentication. Measure total wire sizes during implementation. |
| `cargo test -p chat-protocol --locked --offline -- --nocapture` | 10 tests passed, including 3,999 distribution proofs and 100 live and restored messages. A 5-byte text uses a 3,528-byte signed packet before HTTP framing or initial distribution. |
| `cargo clippy -p chat-protocol --all-targets --offline -- -D warnings` | Passed. |
| `cargo build -p chatd --offline` and strict Clippy | Passed. The binary rejected a non-loopback listener before connecting to storage. |
| `python3 tests/integration.py --server-only` | Passed with disposable PostgreSQL 18 and Valkey 9. Checked registration, reissue, case-sensitive usernames, schema key types, readiness and HTTP error framing. |
| Password policy clarification | Require the current password for an authenticated change. No alternate slot exists for a forgotten password. The protocol rewrap test passed against the new flow. |
| `python3 tests/integration.py` | Passed with Docker-hosted PostgreSQL 18 and Valkey 9, a local relay and separate CLI processes. Tested private backlog release, group history boundaries, simultaneous sends, approval, revocation, password changes, recovery and exactly 1 MiB of UTF-8 text. |
| Headless terminal verification | Passed in a Linux pseudo-terminal. Confirmed default TUI entry, real WebSocket updates, sending, modal navigation, device lock and terminal restoration. Ratatui rendering tests cover Unicode, narrow sizes, draft separation and history scrolling. |
| `cargo test -p chat-protocol --test capacity -- --nocapture` | Passed with 2,000 account wraps and 1,999 live X-Wing controls across 32 requests. All recipients decrypted a common message. Initial staging used 10,683,098 CBOR bytes, the largest stage 342,102 bytes. A later 1 MiB text POST used 1,052,109 bytes. |
| `python3 tests/integration.py --capacity` | Passed on disposable PostgreSQL and Valkey with 2,001 real account activations. After 2,000 accounts joined, the server refused another invitation. Two sends took 6.84 s including the first distribution. A cold reader verified the history in 2.66 s. One period, two ciphertexts and 4,000 delivery entries were committed. Total time was 562.16 s in a local debug build. This was sequential enrollment, with no claim about concurrent users. |
| Workspace verification | Formatting, strict Clippy, locked build and 20 regular Rust tests passed. The opt-in full room test passed separately. |
| `python3 tests/integration.py --image chatd:local --tls` | Passed with a locally built image and NGINX. Included nine devices, recovery of unread history, signed fallback rotation, authenticated password changes across devices, lost-response retries, malformed delivery, stale roster rejection, restart and live reconnect. |
| TLS fixture | Both native NGINX and `nginx:stable-trixie` passed HTTP and WebSocket tests using the deployment configuration. Confirmed TLS 1.3, X25519MLKEM768 and AES-256-GCM in server logs, rejection of a missing CA and a classical-only proxy, and 1 MiB transmission. |
| `python3 tests/integration.py --deployment` | Passed with Compose and `systemd-analyze verify` against a staged installation. Confirmed UID 65532, activation and history recovery after recreating the stack. The local PID 1 is not systemd. No host unit was installed or started. |
| Database restore | The Compose test restored a custom-format dump to a second database, launched an isolated relay and recovered a message with a fresh device. |
| Bilingual documentation | `python3 tests/docs.py` passed for 19 English and Simplified Chinese pairs, local links, headings, commands and the terminal preview. |
| GitHub workflow | Actionlint 1.7.12 passed in a disposable container. The workflow pins third-party steps to verified commits and isolates package write permission. |
| Profile update and offline behavior | Cross-device profile changes, private room titles and group member display names passed CLI integration checks. Explicit offline reads have no network unlock path. |
| Release checks | Both binaries and the non-root image reported 0.1.0. The locked release build passed 20 regular tests. The optimized clients passed the native, Docker, hybrid TLS and Compose scenarios. |
| `python3 tests/integration.py --bin-dir target/release --capacity` | Repeated the full 2,001-account scenario with optimized binaries. Both sends together took 1.64 s with the initial distribution. The cold reader synchronized in 1.28 s. The run took 554.40 s including 550 s of paced enrollment. The same room limit and database counts held. |

## Handoff

The [spec](../specs/messaging.md) and [protocol](../specs/protocol.md) reflect the design review. The user approved 0.1.0 and a push to `https://github.com/yiming564/chat.git` after local checks. The release commit triggers [Build and publish](https://github.com/yiming564/chat/actions/workflows/ci.yml). Consult that run for the publication result and the pull-back checks on `latest` and `sha-<full commit>`. The protocol still needs independent review.
