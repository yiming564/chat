# Changelog

## Unreleased

### Added

- Agent instructions, a release workflow, and reusable templates for specifications, work plans, and architecture decisions.
- Scope and implementation plan for the experimental encrypted messaging service and terminal client.
- Decisions on room encryption, device trust, password slots, history recovery, membership and deployment.
- Rust protocol library for deterministic CBOR, hybrid identities, device authorization, room policy, pairwise key distribution, Sender Keys and encrypted history.
- Loopback-only `chatd` with administrator account provisioning, PostgreSQL delivery and archive storage, Valkey-backed sessions, HTTP synchronization and WebSocket notifications.

### Changed

- Clarified the pre-1.0 compatibility policy for protocols, storage formats and user interfaces.
