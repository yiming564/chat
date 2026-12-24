# ADR-0006 — Email registration and password login

[简体中文](../zh-CN/adrs/0006-registration-and-login.md)

- **Decided on** 2026-12-24
- **Supersedes** [ADR-0002](0002-device-trust.md)

## Context

A new member should be able to choose their username after verifying an email address. A returning user may have no other device online. Several accounts need to work concurrently on the same machine.

## Decision

Support open and invitation-only registration. Default to invitations. Only the administrator can issue a ten-character random, single-use invitation with `chatd invite`. It expires in 24 hours. Verify it before sending mail and consume it atomically with creation of the account. A failed attempt to claim a taken username leaves the invitation usable.

Accept a single email address and an optional invitation. Deliver a six-digit code via SMTP. Valkey holds a digest bound to a random request secret for ten minutes, with at most five attempts. Exchange the code once for a fifteen-minute registration ticket bound to a new account ID and the verified address. The client then chooses an exact username, public display name and password. PostgreSQL retains the email, unique without regard to ASCII case. The administrator can see it. Contacts cannot. Email provides no login or password reset path.

Keep the account root, password slot, server-side encrypted history and fingerprint policy from ADR-0002. On a new device authenticate with the username and password proof, open the Argon2id slot locally, and decrypt the root with the account master key. Sign an addition to the device roster with the root. Preserve earlier devices, rotate the account archive and issue fresh grants in pages. Only an explicit recovery resets the roster. Device signatures still authorize day-to-day use and revocation. Contact verification labels stay local.

Derive each local profile path from the canonical service origin and the case-sensitive username. Each has a separate writer lock, encrypted device state and encrypted history. Keep unlocked state in memory only.

## Alternatives

Reserving usernames in advance requires administrators to know users' chosen identities. Requiring another signed-in device to approve each login prevents independent enrollment. Resetting the roster at every login would repeatedly disconnect other devices.

## Consequences

Password compromise can authorize a new device with archive access. A forgotten password cannot be recovered. Use a strong, unique password. The mail service sees registration addresses and verification codes. Existing service accounts can log in without retroactive verification. Retired reservations are inactive. Earlier signed device additions remain verifiable in historical records.

Upgrade the server and clients together. The old activation and pairing commands are removed. Clients do not read or migrate old single-profile directories. Sign in again to recover server history. Preserve old directories separately for unsent drafts, queued messages and local trust records. This change never deletes them.
