# Plan for terminal onboarding and attachments

[简体中文](../zh-CN/plans/terminal.md)

## Objective

Let people register, sign in, navigate and share files without leaving the terminal. Preserve the [message trust model](../specs/protocol.md) and replace the stretched README graphic with a screenshot from the terminal renderer.

## Steps

- [x] Review the released protocol, renderer, deployment defaults and test harness.
- [x] Configure [email registration and password login](../adrs/0006-registration-and-login.md) and check multiple accounts.
- [x] Complete the interactive registration, login and account selection screens.
- [x] Follow the terminal locale in the TUI and CLI, with English and Simplified Chinese.
- [x] Add typed, [encrypted attachments](../adrs/0007-encrypted-attachments.md) with authenticated chunk storage and recovery.
- [x] Implement mouse controls, completion, file drops, image previews and compact sender groups.
- [x] Capture and inspect a high-resolution terminal screenshot for both READMEs.
- [ ] Check the Rust workspace, real services, pseudo-terminal behavior, deployment and translations.

## Verification

| Check | Result |
| --- | --- |
| Baseline | Clean v0.1.0 checkout. The SVG preview applies `textLength` to runs that include padding. A browser can stretch the visible text. |
| Local tooling | The existing Docker installation has PostgreSQL, Valkey, NGINX and a Playwright image with headless Chromium. |
| License | Verified the project license against the installed SPDX AGPL-3.0-only text and checked Cargo metadata for four packages. |
| `python3 tests/integration.py` | Passed through the new loopback SMTP fixture with open and invite-only registration, invalid codes, invitation reuse, multi-account CLI, nine devices, rotation, recovery, WebSockets and terminal interaction. |
| Rust checks | Strict Clippy and 22 regular Rust tests passed, including canonical local profile paths and SMTP transport policy. |
| Release binaries with `--capacity` | Verified 2,000 registered accounts, one distribution, two stored messages and 4,000 inbox entries in 555 seconds. |
| `--files` | Passed encrypted retry after lost chunk and post acknowledgments, consent, history access, image decoding, corrupt download rejection and no-overwrite checks. |
| `--native --large` | Compared SHA-256 after transferring 1 GiB in 512 requests. Largest request body was 2,097,239 bytes. Rejected one additional byte before upload. |
| Terminal sessions with Docker | Passed English and Chinese sign-in, registration, masked input, two simultaneous profiles, account locking, clickable controls and completion. A pseudo-terminal negotiated Sixel, received image data and saved the original. |
| Compact history | Checked timestamps, a half-hour time zone, a local midnight boundary, consecutive senders, a blank row between authors, scrolling and narrow layouts. |
| Cover | Captured the 96×22 Ratatui grid using uniform-scale DejaVu Sans Mono outlines. Inspected Chromium at 375, 830, 1,000 and 1,600 pixels and Firefox at 830 pixels. |
| Workspace | Strict Clippy and 32 regular Rust tests passed. The live capacity test is separate. |
| [Graphics negotiation](../adrs/0008-terminal-interaction.md) | With all protocols advertised, verified the Kitty RGBA data and virtual placement, iTerm2 PNG, Sixel, Unicode half-blocks, text-only and F4. The pseudo-terminal cannot certify the appearance on a physical display. |
| Deployment | Passed isolated Docker, NGINX HTTPS/WSS, PostgreSQL dump and restore, Compose recreation and staged systemd checks. |

## Handoff

Use isolated test databases and temporary device profiles. Preserve the operator's existing local environment and volumes. Record progress here and keep ordinary commits local.
