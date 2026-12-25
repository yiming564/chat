# ADR-0011 — Asynchronous delivery and read receipts

[简体中文](../zh-CN/adrs/0011-async-delivery.md)

- **Decided on** 2026-12-25
- **Supersedes** [ADR-0010](0010-message-actions.md)

## Context

An interactive send used to wait for several full refreshes. Even a healthy WAN connection made sender feedback take more than a second. Both navigation and the next send waited behind inbox reads. A local echo must make the difference between queueing, relay acceptance and reading clear.

## Decision

Keep the selection and reference rules of ADR-0010. Run network reads, checked sends and transfers independently. One device writer owns the persisted outbox, committed ratchets and ordered inbox. Delay committing incoming ratchet changes while publishing a new distribution. A roster check binds the verified room head. Post still locks and checks the live roster. A new period can carry a single page of distribution parts inline. Keep the same representation on retry.

Pin queued text and attachment batches to the room head the user saw. Directory and prekey lookups release the writer. Revalidate the roster when each response arrives and derive the outgoing state from the latest committed ratchets.

Use encrypted [type 6](../specs/protocol.md) to acknowledge a bounded batch of visible incoming messages. One other account suffices. Explicit IDs preserve gaps across membership changes. The relay cannot read the references. Participants can see who issued them, and traffic timing and lengths remain observable.

## Alternatives and consequences

A single server-visible read cursor would reveal reading activity directly. An account position cannot be compared with another account's position. Optimistically advancing ratchets on queueing would complicate failure recovery. Local drafts remain volatile until sealed. A send of uncertain outcome blocks publication of the next envelope until the first is resolved. See the [measurements](../plans/latency.md) and [client guide](../client.md).
