# ADR-0003 — Hybrid messaging suite and archive

[简体中文](../zh-CN/adrs/0003-hybrid-messaging.md)

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

[Room encryption](0001-room-encryption.md) requires asynchronous pairwise key distribution. [Device recovery](0002-device-trust.md) must work even when a recipient loses all devices without having received a pending message. The system is experimental. Neither library selection nor functional testing establishes the security of the composed protocol.

## Decision

- Use [libcrux-kem](https://docs.rs/libcrux-kem/0.0.12/libcrux_kem/) for its X-Wing draft-06 hybrid KEM combining ML-KEM-768 and X25519. Use [AWS-LC](https://docs.rs/aws-lc-rs/latest/aws_lc_rs/) for Ed25519, ML-DSA-65, AES-256-GCM, HKDF and HMAC with SHA-512. Require both signatures over the same domain-separated data for account, device and sender authentication.
- Adapt the two ratchets described in the [Double Ratchet specification](https://signal.org/docs/specifications/doubleratchet/). Bootstrap asynchronously against a signed, single-use recipient X-Wing prekey. When the pool is empty use a separately signed, explicitly identified last-resort X-Wing prekey, following the [PQXDH prekey model](https://signal.org/docs/specifications/pqxdh/#publishing-keys). Refill the pool and rotate the fallback on reconnect. On a change of sending direction, encapsulate to the other device's next ratchet public key. Mix the new hybrid secret into the root and derive a new chain. During a sending turn, advance a symmetric chain for each control. This is a project-specific KEM Double Ratchet without Signal wire compatibility.
- Use independent sender chains and signing keys per sending device and sending period. Distribute the initial chain secret over the pairwise channels. Encrypt a typed message once and sign its authenticated envelope.
- At the start of a sending period, create a separate random archive key. Encapsulate it for each participating account using X-Wing. Store an authenticated wrap of each message key with its message. Protect the account's archive private keys for authorized devices and offline recovery. Refresh future archive access on revocation.

## Alternatives

An initial hybrid handshake with a classical-only ratchet would omit post-quantum contributions from later asymmetric steps. Signal's parallel sparse ratchet could reduce control bandwidth at the cost of more state and integration work. The [TLS group X25519MLKEM768](https://www.rfc-editor.org/rfc/rfc10024.html) relies on the TLS transcript and must stay inside TLS.

A recipient-uploaded backup would lose pending history when all devices are lost. Backing up live state could allow two clients to send using a single device's chain.

The [Sender Keys message design](https://github.com/signalapp/libsignal/blob/main/rust/protocol/src/protocol.rs) separates the sender signature from symmetric encryption. Recipients that can derive a shared message key cannot establish the sender's identity to other recipients using the AEAD tag alone. Ed25519 alone would save 3,309 bytes per message but would only provide classical sender authentication. Periodic ML-DSA signatures over accumulated messages would delay post-quantum authentication and could leave a final batch unconfirmed. Keep the immediate dual signatures.

## Consequences

A message carries 3,373 bytes of raw signatures. A new sending period also requires per-device controls and per-account archive wraps. A last-resort prekey can protect multiple initial sessions, increasing the impact of its compromise. Long-lived backups make old content accessible with the corresponding archive secrets even when ratchet keys are erased. Rotation protects future content under the new keys. Keep membership, sender, recipients, key identifiers, counters and protocol version authenticated. Validate before committing state. Test key changes, forged data, duplicate delivery, concurrency and recovery as part of the [implementation plan](../plans/messaging.md).
