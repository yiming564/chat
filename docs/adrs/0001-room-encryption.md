# ADR-0001 — Room encryption

[简体中文](../zh-CN/adrs/0001-room-encryption.md)

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

The [terminal client](../specs/messaging.md) must support both private conversations and groups with multiple devices per account.

## Decision

Use one encryption path. A room is private or a group at the application layer. Each sending device distributes its own Sender Key material over pairwise device Double Ratchet sessions to the other devices in the room, including those belonging to the sender. Protect the content type and payload inside a single room ciphertext. The service handles delivery without access to those keys.

## Alternatives

Encrypting private text directly with device sessions would require a second content transport and separate behavior for the sender's other devices. Wrapping every room ciphertext separately for each recipient would repeat work per device on every message.

## Consequences

The room sender chain advances on each message. The pairwise asymmetric ratchet advances only when control traffic warrants it. Its compromise recovery properties do not extend automatically to messages protected by an already distributed Sender Key. Membership and device changes require fresh sender material before subsequent messages. Previously delivered messages cannot be withdrawn from former recipients.
