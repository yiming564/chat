# Original previews and native releases

[简体中文](../zh-CN/plans/reader.md)

## Goal

Let a user inspect an encrypted attachment without leaving the terminal, and download the client and relay for Windows, macOS and Linux. The user approved 0.3.0 with a GitHub Release and GHCR publication.

## Steps

- [x] Check terminal reports and the 0.2.0 client. A basic Kitty reply did not prove support for Unicode placeholders. VS Code can return that reply while drawing placeholder characters as text.
- [x] Prefer a working renderer in VS Code, including SSH sessions, and test negotiation with Windows Terminal.
- [x] Adapt native paths, profile persistence, terminal queries and shutdown to all three systems.
- [x] Add a draggable room divider with keyboard controls and tighten spacing across account selection, attachment metadata and transfer status.
- [x] Open full-size original pictures, highlighted code and styled Markdown from the selected message. Keep the reader responsive, bounded and read-only. Preserve the save action and exact timestamp.
- [ ] Build, test and archive both binaries on five native runner targets. Publish checksums and bilingual release notes with the assets for the matching tag.
- [ ] Check the workspace, terminal interaction, service and packaging against the [development guide](../development.md).

## Checkpoints

- Linux x64 release-mode packaging passed native smoke checks for both executables. Offline release tests rejected missing archives, the wrong CPU, changed checksums, tag mismatches and altered downloads. The workflow passed actionlint 1.7.12. Windows, macOS and Linux ARM64 are checked by the native jobs at publication.
- The [reader](../adrs/0009-original-reader.md) passed Linux PTY checks for click-to-open, resizing a 960×600 original, keyboard and mouse scrolling, syntax highlighting, Markdown source toggling and rapid navigation. The attachment suite rejected altered chunks without displaying their contents.
- Tested both edges of the room divider, keyboard controls and window clamping. The Linux PTY suite passed after dragging and resetting the sidebar. Regenerated the README SVG from the same renderer.
- Passed client unit checks for paths and capability negotiation, plus `python3 tests/integration.py --terminal-only` on Linux. The PTY exercises real encoders with simulated terminal responses. Native runners will check each package separately.
- Baseline is `v0.2.0`. No database or protocol change is planned. Leave unrelated local files outside the release.
- A drag across SSH can deliver a path known only to the host. A local client must be able to use the native path directly. Never send a failed drop as a message without user intent.
