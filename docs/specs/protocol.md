# Messaging protocol design

This document describes the proposed wire behavior for the [first client and server](messaging.md). The [hybrid suite](../adrs/0003-hybrid-messaging.md) and [account trust model](../adrs/0002-device-trust.md) define the cryptographic boundaries. The composition is experimental and has not been independently audited.

## Threat model

The service routes opaque messages and sees delivery metadata. Clients verify identity, signed membership transitions and authenticated content. An operator can censor, delay or omit traffic. Without a shared transparency log, a service can present different views to isolated clients. Local pins and signed histories constrain what a client accepts after it has seen an identity or a particular history. Verify fingerprints over an independent channel before relying on a first contact.

An authorized member can retain and disclose messages. Endpoint compromise exposes the messages and keys accessible there. Device removal affects subsequent traffic once senders learn the new authorized set. The service must enforce the latest set on every send. Client verification alone cannot prove that the server has disclosed the newest event to all devices.

## Encoding and authentication

Use a single versioned CBOR object per HTTP body. Assign stable numeric positions in definite-length arrays and use byte strings for binary data. Require exact, bounded encodings, including UUIDv7 identifiers, and reject trailing bytes. The [CBOR deterministic encoding rules](https://www.rfc-editor.org/rfc/rfc8949.html#section-4.2.1) guide signed and authenticated inputs. Include the protocol version and a separate purpose label for every signature, key derivation and authenticated-encryption context.

1. Provision a username and issue a short-lived high-entropy single-use activation secret. Persist only its digest.
2. The first device creates an account root, a recovery encryption key and independent device keys. It protects account secrets with a random master key and an Argon2id password slot. It derives separate local storage keys for each device from the same master. The client submits a signed initial device record and encrypted recovery data. Activation consumes the reservation atomically.
3. To start a session, sign a server-issued one-time challenge together with the device and purpose. Consume the challenge in Valkey and recheck that the device is active. Issue a random 15-minute bearer token. Store only a token digest on the service and keep the token in client memory. Check device authorization on each operation. Refresh an expired session by signing a new challenge.
4. A new device prepares its own keys and requests pairing. The existing device verifies a code bound to the new public keys out of band and signs the next device record. Each change commits to the preceding record. Revoke a device using another active device, or recover with the account root and reset the active set to one new device.
5. Each device change creates a fresh account archive encryption key. Seal its private material for every active device and for the recovery public key. Encrypt access to its predecessor with the new secret. A new device can traverse historical keys backward. Prior keys cannot derive future keys.

## Password envelope

Use independent salts and nonces. The first unlock slot uses the memory-constrained [RFC 9106 Argon2id settings](https://www.rfc-editor.org/rfc/rfc9106.html#section-7.4) of 64 MiB, three passes and four lanes. Bind the slot version, KDF parameters, salt and account identity to the authenticated wrap. Check supported KDF parameters before allocating memory. A wrong password must fail authentication before any profile or recovery state is replaced.

The user supplies a single password. Separate the material used to prove access to the encrypted account vault from the key used to unwrap the master key. A recovered client must sign its device reset using the account root. To change the password, prove knowledge of the existing password and unwrap the master key, then sign a fresh slot around that same key. The service checks the prior vault revision and the account root signature. Pairing, device removal and profile updates do not replace the slot. The service cannot reset a forgotten password. Old snapshots of a slot can still unlock the same master with the old password.

## Distribution at scale

Prepare per-device controls and per-account archive wraps in bounded pages. Commit to all of them with one signed distribution root. Provide a proof of inclusion for each delivered part so a recipient can verify its own control and archive wrap without downloading the other participants' ciphertexts. Bind every part to the sending period and target. Stage partial batches out of sight of recipients. Check completeness, current membership and the sender's authorization before the first message makes the distribution visible.

## Sending

Group invitations do not confer membership. Validate the authorized actor of each signed room change against the prior room revision, including a recipient's own signature on acceptance. Historical access follows the recipients of a committed message. Joining or rejoining must never retroactively grant access to old periods.

1. Synchronize and verify the current signed room record, the exact member identities and their signed device records. Pin identity fingerprints and reject replacements or incompatible account histories.
2. Start a sending period with a random chain secret, a separate hybrid sender signing key pair and a random archive key. Bind the period to the room revision, the member accounts' device revisions, the sender and the period identifier.
3. Distribute the sender chain to every other active device, including the sender's own linked devices. Use a pairwise KEM Double Ratchet control per device. Seal the archive key independently to each member account. Authenticate the distribution with the sender device's signatures.
4. Derive a message key and advance the sender chain. Encrypt the typed content with its header as associated data. Wrap only this message key under the archive key. Sign the header, ciphertext and archive wrap using both sender signatures.
5. Persist the outgoing envelope and tentative key updates locally. Atomically accept the entire first message and distribution on the server, checking the current authorized set, counters and stable message ID. For a lost response retry the identical envelope. A definitive stale-state rejection requires synchronization and a fresh period.

## Receiving

The TUI receives CBOR update hints over a WebSocket authenticated at upgrade. Keep tokens out of URLs. Close expired or revoked connections. Pull with HTTP after connection, reconnection and notifications. CLI commands only need HTTP. A missed hint must not lose a message or advance a cursor.

Hold private messages for a pending recipient until they accept. Keep device ratchets scoped to a room so withholding private controls cannot stall a shared group session. A blocked private request does not give its recipient a plaintext preview.

Read an ordered, paginated account delivery stream. Verify the corresponding historical device and room authorizations, the device signature over the period and both sender signatures. An originally addressed device obtains the sender chain from its ratchet control. A new device restoring past messages opens the account archive wrap and only the requested individual message keys. An authentication error on live traffic must not trigger an archive fallback.

Verify all authenticated data before saving new message history, trust records, chain state and the cursor. A message with an unknown content type must never be interpreted as plain text. A duplicate delivery must not advance a chain twice. A revoked or removed device cannot authorize new sends.

## Verification goals

- Pin signed encodings and check domain separation and both halves of every hybrid signature.
- Exercise offline bootstrap, concurrent initiation, multiple turns, continuous sending, duplicate delivery and rotation.
- Verify old invitations, altered membership, consumed challenges and superseded device rosters cannot be used to commit new events.
- Test loss of every original receiving device before delivery and verify recovery through the archive.
- Verify that server storage and logs exclude plaintext messages, device private keys, unlock passwords and unwrapped history keys.
