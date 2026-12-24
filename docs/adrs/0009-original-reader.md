# ADR-0009 — Original attachments in a native terminal reader

[简体中文](../zh-CN/adrs/0009-original-reader.md)

- **Decided on** 2026-12-24
- **Supersedes** [ADR-0008](0008-terminal-interaction.md)

## Context

A small, authenticated thumbnail helps users browse a room. Reading code, Markdown or the original image needs more space. A terminal may understand basic Kitty graphics while printing the virtual placement characters as text. Over SSH a dropped path can refer to a different machine.

## Decision

Keep the account, locale, input, timeline and help choices in ADR-0008. Make the room divider adjustable by dragging or keyboard. Ship the same client and relay on Windows, macOS and Linux. Each client reads only files visible to the host running it. Warn about unavailable drops before submitting messages.

Use Kitty when the terminal confirms Unicode placeholders or identifies as native Kitty with no negative version report. Prefer iTerm2 on a graphics-enabled VS Code terminal. Fall back through available iTerm2, Sixel and Unicode blocks. Preserve the text description and an explicit renderer override. See the [client guide](../client.md).

Keep [ADR-0007](0007-encrypted-attachments.md) for encryption, storage and thumbnails. Fetch originals up to 64 MiB only when the user opens a message. Verify all chunks and the signed manifest before giving plaintext to a decoder. Resample the decoded original to the current terminal area. Use `tui-markdown`, `syntect` and `two-face` for local document rendering. Strip terminal controls even after entity expansion. Bound input, layout and image dimensions. Do not execute downloaded code, fetch embedded URLs or start external viewers.

## Alternatives

Downloading every original during sync has unpredictable data and storage costs. Rendering unverified prefixes omits the final digest check. An external viewer requires separate applications and persists plaintext outside the chat profile.

## Consequences

Reading an attachment contacts the relay and reveals access timing. Closing the reader cancels pending requests. CPU work may finish off-screen. Save remains a separate verified download, including for large files. Decoders and syntax definitions handle untrusted input in the client process. The relay, encrypted messages and profile format stay compatible with 0.2.0. The [plan](../plans/reader.md) tracks release checks.
