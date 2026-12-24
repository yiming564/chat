# ADR-0002 — Account and device trust

[简体中文](../zh-CN/adrs/0002-device-trust.md)

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

The [messaging service](../specs/messaging.md) runs on one domain. Administrators need to create accounts before browser registration is available. Users need more than one device and a way to regain access after losing all of them.

## Decision

The administrator allocates an account and issues a single-use activation code through the server CLI. The first client generates an account root and a distinct device identity. Only a client can authorize devices. Authenticate day-to-day operations with a device signature.

Use the account root as the persistent contact identity. Pin its fingerprint on first use, allow explicit verification over a separate channel, and block a changed identity. Authorize further devices with an existing active device. Recover using only the username and account password if no active device is accessible. Start a new device with fresh private keys and sessions.

Store end-to-end encrypted history backups on the service. Do not use client-to-client history copying or manual history export files. Keep the ability to decrypt history separate from a live ratchet's ability to send.

Use a random 256-bit master key for private account data. Store the encrypted master key in a versioned unlock slot. Only password slots with [Argon2id](https://www.rfc-editor.org/rfc/rfc9106.html) are in scope initially. Changing a password requires authenticating through the current slot, unwrapping the existing master and wrapping it again with a new salt and password. With no other slot, forgetting the password leaves no recovery path through the service. A future hardware or SSH unlock method can have its own slot format. Never send the password to the service. Derive device-specific storage keys from the master key. Do not issue a separate recovery code or ask for a device password.

## Alternatives

Requiring the root for every device change increases routine exposure to the recovery secret. Requiring a working device for every change would make recovery after total device loss impossible. A server account password would add a second authentication system.

## Consequences

Before a fingerprint is verified independently, the first directory response is trusted. A compromised active device can authorize another device. Anyone with the account password can attempt full recovery. Revoking a device cannot undo compromise of the password, master key or root secrets. No administrator password reset can reconstruct the user's original secrets.
