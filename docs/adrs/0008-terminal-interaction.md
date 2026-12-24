# ADR-0008 — Localized terminal and image negotiation

[简体中文](../zh-CN/adrs/0008-terminal-interaction.md)

- **Decided on** 2026-12-24
- **Supersedes** [ADR-0005](0005-service-and-terminal.md)

## Context

The original terminal assumed an activated account, English and a keyboard. Users need registration, independent account sessions, readable timestamps and working attachments across terminals with different graphics capabilities.

## Decision

Keep the Rust workspace, transport, storage and deployment choices in ADR-0005. Use Valkey for email challenges, verification tickets, rate limits and sessions. Use [password login](0006-registration-and-login.md) and independent local profiles. Both interfaces call the same client library. The default TUI includes sign-in, sign-up and an account chooser. A lock closes the active profile. Separate processes can open different profiles concurrently.

Choose English or Simplified Chinese using the first non-empty entry in `CHAT_LANG`, `LC_ALL`, `LC_MESSAGES` and `LANG`. Localize human-facing text. Keep command names, machine-readable identifiers, records and user content stable. Group consecutive messages by sender and local day. Show a local timestamp on the first row of each message.

Use one command list for help and completion. Translate mouse targets into the same actions as keyboard input. Confirm files dropped as paths or local file URIs. Only render bounded [authenticated thumbnails](0007-encrypted-attachments.md). Query capabilities before starting the input stream. Prefer [Kitty](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders), then [iTerm2](https://iterm2.com/documentation-images.html), Sixel and Unicode half-blocks. Keep a text description and an explicit save action even when all graphics fail. Allow manual selection if the terminal misreports its capabilities.

## Alternatives

Separate translated command names would break scripts and shared instructions. Opening arbitrary downloaded files in an external program adds a dependency and exposes a larger input surface. Sending every graphics escape sequence to every terminal can leave unreadable text behind.

## Consequences

One application supports both keyboard and mouse operation with English and Chinese help. Terminals decide whether they forward a path on drag and drop. Detection is best effort across SSH and terminal multiplexers. Some terminals silently discard valid graphics, so the client provides a manual fallback. The README screenshot uses the same renderer, deterministic test data and fixed glyph outlines.
