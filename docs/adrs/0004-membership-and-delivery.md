# ADR-0004 — Membership and delivery

[简体中文](../zh-CN/adrs/0004-membership-and-delivery.md)

- **Decided on** 2026-12-24
- **Supersedes** None

## Context

[Private requests](../specs/messaging.md#private-rooms) can contain a first message. [Group invitations](../specs/messaging.md#group-rooms) allow an account to join without exposing earlier history. Both use the [same room encryption](0001-room-encryption.md).

## Decision

Keep a signed history of room changes. Validate each actor's device authorization and the transition from the preceding room revision on both server and clients. Expose routing metadata including group titles and membership to the service. Keep message content and its type encrypted.

Use one private conversation for an unordered account pair. Until acceptance, hold the initiator's encrypted messages for the recipient. Acceptance releases the backlog. Blocking prevents further private contact through another room for that pair.

Authorize group invitations, removals, transfer and dissolution with the current owner. Require the prospective member to accept an invitation. Ordinary members can leave. Grant history access by account at the time of each send. Devices linked later inherit that account's history. A new member does not.

## Alternatives

Granting all current members access to every stored message would disclose older history and could include messages sent while a returning member was absent. Relying on a local preview filter alone would deliver unwanted private content before acceptance.

## Consequences

Membership and delivery must agree under concurrent changes. The sender must bind a new period to the authorized roster, and the server must reject a stale send atomically. Routing metadata, traffic analysis and retained ciphertext remain visible to the operator.
