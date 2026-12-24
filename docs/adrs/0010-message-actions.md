# ADR-0010 — Local selection and encrypted message references

[简体中文](../zh-CN/adrs/0010-message-actions.md)

- **Decided on** 2026-12-24
- **Supersedes** [ADR-0009](0009-original-reader.md)

## Context

An initial click used to fetch an attachment. People need to inspect time, select text or reply without contacting the relay. Account inbox positions differ, so a reply or recall must name the same signed message for everyone.

## Decision

Keep ADR-0009's file verification, local rendering, graphics fallbacks, sidebar resizing and platform choices. A first click selects a message. A second short click on the selected attachment opens the reader. Dragging selects grapheme ranges. A local clipboard also works if the terminal ignores OSC 52. Keep text in the timeline. Complete `@username` locally using known identities and display exact mentions with their handles.

Send the [reference](../specs/protocol.md) inside the encrypted payload. Map message UUIDs to local positions in the encrypted profile. Resolve only earlier messages in that room. Accept a recall from the original account, including a different authorized device. Keep a placeholder and remove access through the client. Lock retains the profile. Confirmed logout deletes it locally.

## Alternatives

Embedding a plaintext quote would send old content to new room members. Deleting a relay row would break history replay and still leave downloaded copies. Publishing a notification for every username fragment would reveal drafts.

## Consequences

First unlock indexes earlier encrypted history once. Old clients cannot reopen an upgraded profile and may keep showing recalled content. A recall cannot erase a screenshot, backup or saved file. Previews still reveal access timing to the relay. Clipboard writes can outlive a session. See the [client guide](../client.md) and [verification plan](../plans/interaction.md).
