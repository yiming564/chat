# Message actions and terminal design

[简体中文](../zh-CN/plans/interaction.md)

## Objective

Give the [messenger](../specs/messaging.md) a selectable, keyboard-accessible timeline. Keep references encrypted, protect private requests and make local account removal explicit.

## Steps

- [x] Add encrypted replies and sender-only recalls. Resolve targets within a room after verification, also on history restore. Show a placeholder for recalled messages. Keep the original ciphertext and attachments on the relay.
- [x] Add confirmed local logout in the session and account chooser. Keep lock, logout and remote device revocation distinct.
- [x] Reserve Tab for completion. Require `@username` for TUI user arguments and complete known users locally. Keep CLI usernames unchanged.
- [x] Add two-row room summaries, styled mentions, hover, selection, copy and a contextual menu. A second click opens attachments only.
- [x] Use semantic palette roles and a local-only TUI palette editor. Improve Markdown lists, wrapping, tasks, quotes, tables, links and fences.
- [x] [Review all crates, deployment and tests](review.md). Consolidate duplicate work and cover changed interactions in focused checks.

## Verification

The baseline is `v0.3.1`. Reuse unchanged capacity, deployment and release checks. Record affected checks as they finish.

- The focused message tests cover canonical references, nesting rejection and the 1 MiB reply boundary. `python3 tests/integration.py --actions` passed with different inbox positions, account ownership checks, archive restore, attachment access after recall and selective local logout.
- `--terminal-only` passed with live PTYs covering login, locking, both logout paths, commands, mentions, cross-row selection, clipboard bytes, reply, recall, the reader and image protocols. `--upgrade-from` with the published 0.3.1 binaries passed on the same profile and database, including bidirectional delivery.
- Switched the default palette to Dusk and regenerated the 96 × 22 terminal SVG. Targeted document tests checked list structure, Unicode link hover, hanging indents, escaping, code, tables and source mode. The standalone editor stays outside Git. Its Markdown tab passes a real file through the same `chat-terminal` library as the client. Verified all four templates in both languages, plus custom files, table color edits and the five alert styles. In narrow terminals the client groups table columns into panels. Live PTYs checked heavy outer and header rules, task and list glyphs, and clearing a recalled image from the open reader and timeline.

## Design references

[Codex](https://github.com/openai/codex/blob/main/codex-rs/tui/src/markdown_render.rs) separates structural indentation, markers and inline styles. [Glow](https://github.com/charmbracelet/glow/blob/main/ui/pager.go) passes the available width to [Glamour](https://github.com/charmbracelet/glamour/blob/main/styles/styles.go). Use those principles with the Rust parser and local syntax highlighter. Follow [shadcn/ui](https://ui.shadcn.com/docs/theming) for editable semantic color roles.
