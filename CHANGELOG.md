# Changelog

## Unreleased

### Added

- Agent instructions, a release workflow, and reusable templates for specifications, work plans, and architecture decisions.
- Scope and implementation plan for the experimental encrypted messaging service and terminal client.
- Decisions on room encryption, device trust, password slots, history recovery, membership and deployment.
- Rust protocol library for deterministic CBOR, hybrid identities, device authorization, room policy, pairwise key distribution, Sender Keys and encrypted history.
- Loopback-only `chatd` with administrator account provisioning, PostgreSQL delivery and archive storage, Valkey-backed sessions, HTTP synchronization and WebSocket notifications.
- A shared Rust client and scriptable `chat` commands for activation, account password changes, device linking and recovery, fingerprint verification, private requests, group management and encrypted messaging.
- A Ratatui interface with room drafts, scrollable history, unread counts, group commands, identity checks and WebSocket hints for live updates.
- A 2,000-account distribution test with separate hybrid prekeys and archive keys for each recipient.
- A non-root Docker image, a Linux Compose stack, a hardened systemd service and an NGINX example for hybrid HTTPS and WSS.
- Deployment, reconnect and failure tests, including lost acknowledgements, stale membership and recovery after all devices go offline.

### Changed

- Senders compare device directory digests before fetching changed records. The relay checks the complete recipient set again when it commits a message.
- Device login checks the current password slot. A linked profile that still has the previous slot needs the new password for its next login.
- Clarified the pre-1.0 compatibility policy for protocols, storage formats and user interfaces.
