# Original previews and native releases

[简体中文](../zh-CN/plans/reader.md)

## Goal

Let a user inspect an encrypted attachment without leaving the terminal, and download the client and relay for Windows, macOS and Linux. The user approved the 0.3.1 release for four platforms, with macOS packages for Apple silicon only.

## Steps

- [x] Check terminal reports and the 0.2.0 client. A basic Kitty reply did not prove support for Unicode placeholders. VS Code can return that reply while drawing placeholder characters as text.
- [x] Prefer a working renderer in VS Code, including SSH sessions, and test negotiation with Windows Terminal.
- [x] Adapt native paths, profile persistence, terminal queries and shutdown to all three systems.
- [x] Add a draggable room divider with keyboard controls and tighten spacing across account selection, attachment metadata and transfer status.
- [x] Open full-size original pictures, highlighted code and styled Markdown from the selected message. Keep the reader responsive, bounded and read-only. Preserve the save action and exact timestamp.
- [x] Configure four native jobs to test and archive both binaries. Stage and verify checksums and bilingual release notes for the matching tag.
- [x] Check the workspace, terminal interaction, service and packaging against the [development guide](../development.md).

## Checkpoints

- The [0.3.0 run](https://github.com/yiming564/chat/actions/runs/51554783443) passed Linux integration and four native builds. The canceled Intel Mac job blocked publication. Keep the tag and publish eight archives plus checksums under 0.3.1. The client, server and data formats are unchanged.
- For 0.3.1, the four-target matrix passed actionlint 1.7.12, all three offline release checks and all 26 documentation pairs. The checks reject an extra Intel Mac archive and an Intel executable in an Apple silicon archive. Both 0.3.1 build profiles passed the 40 regular tests. Strict Clippy and formatting passed. The extracted Linux x64 client and server passed the full integration suite with NGINX, WSS and hybrid TLS.
- 0.3.0 Linux preflight passed formatting, strict Clippy, 40 regular tests in both debug and release builds, 26 documentation pairs and both offline packaging tests. Native binaries extracted from the local archives passed the full integration suite including NGINX, WSS and hybrid TLS.
- Reopened a profile made by the tagged 0.2.0 client without logging in again. Verified its device list, identity, offline history, original image and bidirectional delivery with a 0.2.0 peer. No schema, stored state or wire migration is needed.
- The full 2,000-account run finished in 554.47 seconds, including registration. The service refused member 2,001. Two room ciphertexts shared one key distribution and produced 4,000 deliveries. The deferred reader recovered both messages.
- Verified the full 1 GiB boundary in 512 chunks, a maximum POST of 2,097,239 bytes and matching SHA-256. Clicking that file made zero original requests. A file one byte larger was rejected.
- Tested the local image, loopback email demo, Compose recreation, database backup and restore, and the staged systemd unit. The hosted Linux job starts and restarts the unit. Check the [workflow results](https://github.com/yiming564/chat/actions/workflows/ci.yml) and [published assets](https://github.com/yiming564/chat/releases/tag/v0.3.1) for the remote publication record.
- Linux x64 release-mode packaging passed native smoke checks for both executables. Offline release tests rejected missing archives, the wrong CPU, changed checksums, tag mismatches and altered downloads. The workflow passed actionlint 1.7.12. Windows, macOS and Linux ARM64 are checked by the native jobs at publication.
- The [reader](../adrs/0009-original-reader.md) passed Linux PTY checks for click-to-open, resizing a 960×600 original, keyboard and mouse scrolling, syntax highlighting, Markdown source toggling and rapid navigation. The attachment suite rejected altered chunks without displaying their contents.
- Tested both edges of the room divider, keyboard controls and window clamping. The Linux PTY suite passed after dragging and resetting the sidebar. Regenerated the README SVG from the same renderer.
- Passed client unit checks for paths and capability negotiation, plus `python3 tests/integration.py --terminal-only` on Linux. The PTY exercises real encoders with simulated terminal responses. Native runners will check each package separately.
- Baseline is `v0.2.0`. No database or protocol change is planned. Leave unrelated local files outside the release.
- A drag across SSH can deliver a path known only to the host. A local client must be able to use the native path directly. Never send a failed drop as a message without user intent.
