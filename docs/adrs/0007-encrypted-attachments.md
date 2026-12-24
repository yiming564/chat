# ADR-0007 — Encrypted attachments

[简体中文](../zh-CN/adrs/0007-encrypted-attachments.md)

- **Decided on** 2026-12-24

## Context

A file may be a gigabyte. The client should load message history without downloading every original. A POST must fit through the service's 4 MiB request limit. A room with 2,000 members needs one stored copy.

## Decision

Keep the original in ordered 2 MiB chunks in PostgreSQL. Encrypt each chunk with a fresh random nonce and an independent per-file AES-256-GCM key. Associated data binds the room, message ID, total byte length and zero-based index. An empty file has one authenticated chunk. Hash the ordered ciphertext digests and file coordinates with domain separation. Include the result, key, byte length and basename in the encrypted, dual-signed Sender Keys message. Use separate content types for files and images.

A successful image decode permits an optional bounded RGBA thumbnail inside the encrypted message. The receiver can display it without fetching the original or running an image file decoder. The preview describes the sender's claim. Treat the downloaded file as untrusted.

Queue encrypted chunks locally beside the outbox, resume at the acknowledged index and reuse the exact message on retry. Commit the upload, message and delivery rows in one transaction after checking all chunk digests. Downloads require a delivery to the requesting account, including deferred private requests and historical group access. Verify every chunk and the final digest before publishing the destination without overwriting an existing file.

## Alternatives

Embedding each original in a message exceeds the frame limit. A separate object store adds a deployment dependency. A URL shared by all recipients would need its own access and retention policy.

## Consequences

The service sees that a message has an attachment, its exact size and access times. It cannot read the name, preview, content type or bytes. The archive provides the same access as message history. Uncommitted uploads expire after 24 hours of inactivity. Operators must provision database, WAL and backup space. Senders need free space for one encrypted copy and downloads need temporary space alongside the destination.
