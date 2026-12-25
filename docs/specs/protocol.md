# Messaging protocol design

[简体中文](../zh-CN/specs/protocol.md)

This document describes the implemented wire behavior for the [first client and server](messaging.md). The [hybrid suite](../adrs/0003-hybrid-messaging.md) and [account trust model](../adrs/0006-registration-and-login.md) define the cryptographic boundaries. The composition is experimental and has not been independently audited.

## Threat model

The service routes opaque messages and sees delivery metadata. Clients verify identity, signed membership transitions and authenticated content. An operator can censor, delay or omit traffic. Without a shared transparency log, a service can present different views to isolated clients. Local pins and signed histories constrain what a client accepts after it has seen an identity or a particular history. Verify fingerprints over an independent channel before relying on a first contact.

An authorized member can retain and disclose messages. Endpoint compromise exposes the messages and keys accessible there. Device removal affects subsequent traffic once senders learn the new authorized set. The service must enforce the latest set on every send. Client verification alone cannot prove that the server has disclosed the newest event to all devices.

## Encoding and authentication

The request discriminants are defined in [api.rs](../../crates/protocol/src/api.rs). Use one CBOR object per HTTP body with the version in the endpoint path. Send RPCs to `POST /v1/rpc` with `Content-Type: application/cbor`. Responses use the same media type, including structured RPC errors. Use `GET /v1/notify` for a WebSocket carrying CBOR sync and sign-out hints. `GET /healthz` returns the CBOR string `chat-v1` on success. A frame may contain at most 4 MiB. Pages have at most 128 entries. Login challenges expire after 60 seconds. HTTP bearer tokens last at most 15 minutes. The device session has a separate deadline, disabled by default.

Assign stable numeric positions in definite-length arrays and use byte strings for binary data. Require exact, bounded encodings, including UUIDv7 identifiers, and reject trailing bytes. The [CBOR deterministic encoding rules](https://www.rfc-editor.org/rfc/rfc8949.html#section-4.2.1) guide signed and authenticated inputs. Include the protocol version and a separate purpose label for every signature, key derivation and authenticated-encryption context.

1. Fetch registration policy. For an invitation-only service, verify a single-use ten-character invitation before sending mail. Send a six-digit SMTP code and return a 256-bit request token. Valkey stores the pending email address, optional invitation digest and a digest of the code bound to the request token. Expire after ten minutes or five incorrect codes. Atomically exchange a valid code for a 15-minute ticket bound to a new account ID, email and any invitation.
2. The first device creates an account root, a recovery encryption key and independent device keys. It protects account secrets with a random master key and an Argon2id password slot. It derives separate local storage keys for each device from the same master. The client submits a signed initial device record and encrypted recovery data. Creating the unique username, retaining the verified email and consuming any invitation share a transaction. A rejected username leaves the registration ticket usable.
3. Prove knowledge of the password to create a device session and online envelope as specified in [ADR-0013](../adrs/0013-online-unlock.md). To resume, sign a one-use challenge bound to the device, session ID and purpose. Consume its digest in Valkey. Keep random bearer tokens in memory and store only their digests on the service. Check device and session authorization on each operation. Refreshing a bearer after at most 15 minutes never extends the login deadline.
4. To enroll another device, authenticate the username and password proof and decrypt the master key and root locally. Generate independent keys and sign the device addition with the account root. Each change commits to the preceding record. Earlier device-signed additions remain verifiable in old histories. Revoke a device using another active device, or explicitly reset the active set with a root-signed recovery.
5. Each device change creates a fresh account archive encryption key. Seal its private material for every active device and for the recovery public key. Encrypt access to its predecessor with the new secret. A new device can traverse historical keys backward. Prior keys cannot derive future keys.

The public profile carries an actor, display name, increasing serial and optional 32×32 RGBA avatar in field 3. Verify the device signatures against the referenced directory revision. Reject avatars of any size other than 4,096 bytes. Crop and resample on the sender before signing. The original file and its metadata stay local.

## Password envelope

Use independent salts and nonces. The first unlock slot uses the memory-constrained [RFC 9106 Argon2id settings](https://www.rfc-editor.org/rfc/rfc9106.html#section-7.4) of 64 MiB, three passes and four lanes. Bind the slot version, KDF parameters, salt and account identity to the authenticated wrap. Check supported KDF parameters before allocating memory. A wrong password must fail authentication before any profile or recovery state is replaced.

The user supplies a single password. Separate the material used to prove access to the encrypted account vault from the key used to unwrap the master key. A recovered client must sign its device reset using the account root. To change the password, prove knowledge of the existing password and unwrap the master key, then sign a fresh slot around that same key. The service checks the prior vault revision and the account root signature. Device enrollment, device removal and profile updates do not replace the slot. The service cannot reset a forgotten password. Password proof keys and wraps can be checked offline by a holder of the complete vault. Choose a strong unique password. The device login challenge includes the current slot parameters so a stale profile asks its owner to reopen with the new password. Replacing the slot does not erase previously downloaded copies. Old snapshots of a slot can still unlock the same master with the old password.

The profile on disk holds neither the master key nor its ciphertext. A device-specific wrapping key in `resume.key` needs the online envelope on each resume. An independent password slot in `device.vault` opens only the storage key for offline history. The first password unlock migrates older profiles. Earlier snapshots can still contain an encrypted master key.

## Distribution at scale

Prepare per-device controls and per-account archive wraps in bounded pages. Commit to all of them with one signed distribution root. Provide a proof of inclusion for each delivered part so a recipient can verify its own control and archive wrap without downloading the other participants' ciphertexts. Bind every part to the sending period and target. Stage partial batches out of sight of recipients. Check completeness, current membership and the sender's authorization before the first message makes the distribution visible.

## Rotation and overhead

Bootstrap a room's device pair with a signed one-time X-Wing prekey. A pool of 32 is replenished below half capacity. When exhausted, use a separate signed fallback. Replace the fallback on sync after use or after seven days. An asymmetric step mixes an X-Wing shared secret into the control root on a change of direction. Same-direction controls advance an HMAC-SHA-512 chain. Concurrent starts can establish two sessions. Each side chooses the smaller session ID for later sends. The ordered inbox supplies previous controls before later ones. There is no skipped-key store for unordered transport.

Each device starts a fresh room sending period after 100 messages, seven days or any change to the room revision or device roster. An unchanged aggregate roster digest lets the sender reuse the verified directory cache. The service still recomputes the digest inside the write transaction. A sender signs every message with Ed25519 and ML-DSA-65. A five-byte text produced a 3,528-byte signed CBOR packet, including 3,373 signature bytes. At 2,000 accounts with one device each, [the capacity test](../../crates/protocol/tests/capacity.rs) stages 3,999 parts in 32 requests, about 10.2 MiB before prekey fetches and transport overhead. Other messages in that period reuse the distribution.

## Sending

Group invitations do not confer membership. Validate the authorized actor of each signed room change against the prior room revision, including a recipient's own signature on acceptance. Historical access follows the recipients of a committed message. Joining or rejoining must never retroactively grant access to old periods.

1. Synchronize and verify the current signed room record, the exact member identities and their signed device records. Pin identity fingerprints and reject replacements or incompatible account histories.
2. Start a sending period with a random chain secret, a separate hybrid sender signing key pair and a random archive key. Bind the period to the room revision, the member accounts' device revisions, the sender and the period identifier.
3. Distribute the sender chain to every other active device, including the sender's own linked devices. Use a pairwise KEM Double Ratchet control per device. Seal the archive key independently to each member account. Authenticate the distribution with the sender device's signatures.
4. Derive a message key and advance the sender chain. Encrypt the typed content with its header as associated data. Wrap only this message key under the archive key. Sign the header, ciphertext and archive wrap using both sender signatures.
5. Persist the outgoing envelope and tentative key updates locally. Atomically accept the entire first message and distribution on the server, checking the current authorized set, counters and stable message ID. For a lost response retry the identical envelope. A definitive stale-state rejection requires synchronization and a fresh period.

## Files and images

Content type `1` is UTF-8 text, `2` is a file and `3` is an image. The [attachment manifest](../../crates/protocol/src/attachment.rs) is part of the authenticated encrypted body. It carries a validated basename, a fresh 256-bit key, original byte length, ordered digest and optional RGBA thumbnail. Preview data is bounded to 320×192 pixels. The sender decodes the input by content. Timeline rendering validates thumbnail dimensions and byte count without decoding a remote file. The [reader](../adrs/0009-original-reader.md) and file export first try the per-profile ciphertext cache. The reader also enforces a local size limit. Check each chunk and the ordered digest on every read. Discard a corrupt entry and retry from the relay. Cache only complete transfers, including confirmed uploads.

Use one AES-256-GCM ciphertext per 2 MiB chunk. Bind the file coordinates and ordinal as associated data, including for the single empty chunk in an empty file. Compute SHA-512 over each encoded ciphertext, then hash the ordered list with the upload coordinates and the `attachment-digests` domain. The service stores the chunks and verifies the upload commitment when posting the message. The recipient checks the signature, manifest, each AEAD tag and the aggregate digest. Only then publish a new destination file. See [ADR-0007](../adrs/0007-encrypted-attachments.md) for retry and access rules.

## Replies and recalls

Payload type `4` wraps a canonical CBOR pair of a target message UUID and one ordinary content value (type `1`, `2` or `3`). Resolve the target only from an earlier delivery to this account in the same room. Never send the original author's text as a quote. Readers with no access to that delivery see an unavailable reference.

Type `5` contains the target UUID. Use the same Sender Key chain and authenticated sender as any other message. Only a prior message by the same account in the same room can be recalled. Ignore other targets. Consume the delivery and advance the chain without adding a visible message or unread item. Active senders can recall without a time limit. Apply the placeholder to history, replies, previews and downloads, including after restoring the encrypted archive.

The relay retains the original ciphertext, the recall event and any uploaded data. Already delivered copies may remain readable, including in the encrypted local cache. Older clients cannot enforce recalls. Upgrading a local profile indexes the authenticated history once and changes its encrypted state format. Do not reopen it with an older client.

## Read receipts

Encrypted type `6` holds a canonical CBOR array of 1 to 128 message UUIDs. Coalesce recently displayed incoming rows in a focused latest view. Never acknowledge a receipt or count it as a new message. Ignore unavailable references, other rooms, controls and the reader's own messages. Only a verified receipt by another account can mark an outgoing row read. A receipt by the local account advances its own read position. Store peer confirmations in the encrypted timeline and retain them across replay. The [delivery decision](../adrs/0011-async-delivery.md) explains group semantics and metadata.

## Receiving

Device RPC `Sync` (33) returns inventory, a first room page, profile serials, an explicit delivery continuation flag, at most one initial period's materials, and one delivery page. The independent reads can race with changes. Check their signatures, pinned prefixes, room heads, material bindings and contiguous positions as for individual requests. Commit results in cursor order. Roster (23) accepts an optional expected room head. Post (20) and PostAttachment (32) accept an optional final field with a single distribution page. Validate and commit inline parts inside the same transaction. Retry the identical packet and distribution after a missing reply.

The TUI receives CBOR update hints over a WebSocket authenticated at upgrade. Keep tokens out of URLs. Close expired or revoked connections. Pull with HTTP after connection, reconnection and notifications. CLI commands only need HTTP. A missed hint must not lose a message or advance a cursor.

Hold private messages for a pending recipient until they accept. Keep device ratchets scoped to a room so withholding private controls cannot stall a shared group session. A blocked private request does not give its recipient a plaintext preview.

Read an ordered, paginated account delivery stream. Verify the corresponding historical device and room authorizations, the device signature over the period and both sender signatures. An originally addressed device obtains the sender chain from its ratchet control. A new device restoring past messages opens the account archive wrap and only the requested individual message keys. An authentication error on live traffic must not trigger an archive fallback.

Verify all authenticated data before saving new message history, trust records, chain state and the cursor. A message with an unknown content type must never be interpreted as plain text. A duplicate delivery must not advance a chain twice. A revoked or removed device cannot authorize new sends.

The local cache uses an exclusive writer lock per canonical origin and case-sensitive username. Its routing header contains the origin, username, device ID and an offline password envelope for the device storage key. An authenticated encrypted state file stores device secrets, ratchets, trust pins, a replay index, cursor and at most one pending envelope. History uses a separately authenticated file per delivery position. Temporary files are flushed and renamed before the directory is synchronized. If a write is interrupted, an unindexed history file can be rewritten on the next successful delivery. Losing this directory loses local verification badges. A new device must check contact fingerprints again.

## Verification goals

- Pin signed encodings and check domain separation and both halves of every hybrid signature.
- Exercise offline bootstrap, concurrent initiation, multiple turns, continuous sending, duplicate delivery and rotation.
- Verify old invitations, altered membership, consumed challenges and superseded device rosters cannot be used to commit new events.
- Test loss of every original receiving device before delivery and verify recovery through the archive.
- Verify that server storage and logs exclude plaintext messages, device private keys, unlock passwords and unwrapped history keys.
