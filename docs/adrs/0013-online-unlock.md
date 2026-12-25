# ADR-0013 — Online unlock and local history

[简体中文](../zh-CN/adrs/0013-online-unlock.md)

- **Decided on** 2026-12-25
- **Supersedes** [ADR-0006](0006-registration-and-login.md) for local sign-in and device authorization. Email verification and device enrollment are unchanged.

## Context

Switching profiles and restarting should avoid password prompts. A service must be able to require another password sign-in, even if a device still has its signing key. Offline history must continue to work with an explicit password.

## Decision

After password proof, derive a fresh device wrapping key with HKDF, the device ID and 256 bits of fresh randomness. Use separate derivations for a lookup token and the AES-256-GCM wrap of the master. Bind the origin, exact username, device ID and account KDF parameters as associated data. The device signs the session request, which includes the current vault revision. PostgreSQL stores the lookup digest, wrap, device, fresh session ID, start time and optional deadline. Persist only the derived device key in the local resume file. Keep bearer tokens in memory.

On every resume, fetch the envelope with the lookup token. Open the master locally, derive the storage key and authenticate the profile. Sign the one-use challenge with the device key before opening the UI. Bind HTTP authorization to the session ID. Check the live grant even on an unexpired bearer and when locking a write transaction. Retire the old device-only challenge. A password change invalidates every grant. A kick invalidates the target grants and outstanding password authorizations. A new password login can reuse an active device. Device revocation still rotates archive access.

The offline password envelope holds only the device storage key, under a separate derivation. The profile stores neither the plaintext nor a ciphertext of the account master. Local lock removes the resume key and works offline. Logout removes the profile. See the [protocol](../specs/protocol.md) and [verification plan](../plans/local-sessions.md).

## Alternatives

Saving the storage key directly would unlock local history without contacting the service. Saving the account slot next to its wrapping key would also disclose the master offline. Short-lived HTTP tokens alone cannot enforce a password deadline when a device can issue replacements by itself.

## Consequences

Someone with a copy of an unlocked profile and its resume key can request the envelope while the grant remains active. An adversarial client can save decrypted keys or content. Sign-out cannot erase those copies or revoke offline access to previously cached history with the local password. Locking one copy cannot erase another copy of the key. Use device revocation for a lost device. The protocol remains experimental and unaudited.

Upgrade both ends together. On the first successful password unlock, authenticate a version 1 local profile and atomically replace its master wrap with a version 2 storage-key wrap. Preserve local history and the device ID. Older clients cannot open the new format. Existing snapshots and backups are unaffected.
