# Changelog

[简体中文](CHANGELOG.zh-CN.md)

## Unreleased

## 0.6.0 - 2026-12-25

### Added

- Set a public profile picture with `/avatar PATH` or `chat avatar PATH`. Signed 32×32 avatars occupy two terminal columns. Clear with `--clear` to restore the uppercase initial.
- Reuse encrypted attachments across previews, saves, successful uploads and restarts. Each profile gets a 2 GiB cache by default. Configure `CHAT_CACHE_MIB` or manage it with `/cache` and `chat cache`.
- Sign in once, switch accounts with F2 and resume online after a restart. Use `/lock` or `chat lock` to require the password locally. The sign-in page now has a responsive ASCII wordmark.
- Operators can set `CHAT_SESSION_DAYS` (default 0, no deadline) and use `chatd kick USER [--device ID]`. Users can sign out other devices with `/kick ID` or `chat kick ID`.

### Changed

- Online sign-in now requires a server-authorized device session. Upgrade both ends together and enter the account password once on each existing device. Existing identities and encrypted histories stay in place.
- The first password unlock migrates the local vault to a storage-key-only offline slot. Older clients cannot reopen the upgraded profile. Offline history always requires an explicit password.

## 0.5.0 - 2026-12-25

### Added

- The TUI immediately displays queued text. A single check means the relay accepted the message. A double check means another account read it, including any one other member in a group.
- Focused, up-to-date TUI timelines and explicit online CLI history reads send encrypted read receipts by default. Receipts share the room's Sender Keys and stay out of history, previews and unread counts. Older clients may show an unsupported message. Hidden controls use inbox positions, so message numbers can have gaps.
- Official standalone clients download stable GitHub updates in the background and ask before installation. Review the SHA-256 checked download with `/update` or run `chat update`. Set `CHAT_AUTO_UPDATE=false` to opt out. Self-built clients default to manual checks. Install 0.5.0 manually once to get this feature. Update `chatd` separately.

### Changed

- Inbox reads, sends and transfers can overlap. Small first-message distributions travel with the signed packet. Larger distributions and downloads use bounded parallel requests. Existing relay calls are available for older installations.
- Existing profiles upgrade in place. Older versions cannot reopen profiles containing new read state or pending transfers. Finish pending sends before switching versions.

## 0.4.1 - 2026-12-24

### Added

- Docker Compose accepts `CHAT_DATABASE_URL` and `CHAT_VALKEY_URL` independently. Each supplied DSN replaces its bundled service. Existing deployments keep the same defaults and PostgreSQL volume. Changing a DSN does not transfer data.

## 0.4.0 - 2026-12-24

### Added

- Encrypted replies and sender-only recalls in private and group rooms. Recall hides delivered content in updated clients. Encrypted backups and downloaded copies remain.
- Select messages with the mouse or keyboard, copy a range and open a context menu. Click a selected file or image to open its reader.
- Dusk is the default terminal palette. Customize semantic colors in `theme.conf`. The sidebar shows the last visible message and highlights both rows.
- Local logout removes one selected profile, including pending sends. Remote device revocation is a separate operation.

### Changed

- TUI account arguments require `@username`. Tab completes commands and people. Mentions in messages show the display name and muted handle. CLI usernames are unchanged.
- Markdown previews now use bullets, hanging indents, task markers, nested code highlighting, heavy bars for quotes and alerts, framed tables with heavy header rules, and link hover. Plain chat messages stay in the timeline.
- Room sync stages new events and updates only affected device sessions. The relay reuses the protocol's page limits and fetches device login data in fewer queries.
- Existing profiles build a message index on first unlock. Older binaries cannot reopen upgraded local data. There is no server database migration.

## 0.3.1 - 2026-12-24

### Fixed

- Publish eight native archives and `SHA256SUMS` without waiting for an Intel Mac runner. The first downloadable build includes the 0.3.0 message reader, resizable sidebar and terminal image fixes. Existing 0.2.0 and 0.3.0 profiles and databases need no migration.

## 0.3.0 - 2026-12-24

### Added

- Native packaging for the client and server on Windows, macOS and Linux. This tag did not produce a GitHub Release.
- A draggable room sidebar with keyboard resizing and tighter spacing in account, attachment and transfer views.
- A message reader with verified original images, highlighted code, formatted Markdown, plain text and short binary previews. Press R for source and F4 for another image renderer.

### Changed

- Opening an attachment now requests the original up to 64 MiB. The relay can observe that request. Larger attachments still support explicit saving. Existing 0.2.0 profiles and database contents need no migration.

### Fixed

- Handle quoted Windows paths. Warn when the host running `chat` cannot read a file dropped over SSH.
- Skip Kitty Unicode placeholders when a terminal only supports basic Kitty graphics. Prefer iTerm2 in the VS Code terminal with image support enabled.

## 0.2.0 - 2026-12-24

### Added

- The GNU Affero General Public License version 3 only, with license metadata for the workspace and container image.
- Configurable open or invite-only email registration. Administrators issue short invitations with `chatd invite`. Verification emails include both English and Simplified Chinese.
- Independent per-server, per-username profiles with `chat accounts`, `chat login` and `--account`.
- End-to-end encrypted file and image messages, resumable 2 MiB uploads and verified downloads. The default attachment limit is 1 GiB.
- In-terminal email registration, login and account selection. The CLI and TUI follow the terminal locale with English and Simplified Chinese translations.
- Slash command completion, mouse navigation, confirmed file drops and inline previews with automatic Kitty, iTerm2, Sixel and Unicode fallback. Press F4 to switch renderers.

### Changed

- **Breaking** — Update both server and client. Email verification replaces username reservations and activation codes. A password login adds a root-signed device without approval. Pairing commands are removed.
- **Local storage** — Old single-profile directories are left untouched and are no longer read. Sign in to restore server history. Queued messages and contact verification labels remain on the original device.
- Group consecutive messages from the same sender. Each message has its own local time. Select one for the full timestamp and offset.

### Fixed

- Regenerated the README cover from the terminal grid with uniformly scaled glyph outlines. Browser fonts cannot stretch the screenshot.

## 0.1.0 - 2026-12-24

### Added

- Agent instructions, a release workflow, and reusable templates for specifications, work plans, and architecture decisions.
- Scope and implementation plan for the experimental encrypted messaging service and terminal client.
- Decisions on room encryption, device trust, password slots, history recovery, membership and deployment.
- Rust protocol library for deterministic CBOR, hybrid identities, device authorization, room policy, pairwise key distribution, Sender Keys and encrypted history.
- Loopback-only `chatd` with administrator account provisioning, PostgreSQL delivery and archive storage, Valkey-backed sessions, HTTP synchronization and WebSocket notifications.
- A shared Rust client and scriptable `chat` commands for activation, account password changes, device linking and recovery, fingerprint verification, private requests, group management and encrypted messaging.
- A Ratatui interface with room drafts, scrollable history, unread counts, group commands, identity checks and WebSocket hints for live updates.
- A 2,000-account distribution test with separate hybrid prekeys and archive keys for each recipient.
- A non-root Docker image, a Linux Compose stack, a hardened systemd service and an NGINX example for hybrid HTTPS and WSS.
- Deployment, reconnect and failure tests, including lost acknowledgements, stale membership and recovery after all devices go offline.
- English and Simplified Chinese guides, a terminal preview generated by the real renderer and checks for translated commands and links.
- GitHub Actions verification for pull requests and publication of the tested server image to GHCR from main.

### Changed

- Senders compare device directory digests before fetching changed records. The relay checks the complete recipient set again when it commits a message.
- Device login checks the current password slot. A linked profile that still has the previous slot needs the new password for its next login.
- Refresh signed display names across active devices, private room lists and group member views. Offline history reads never initiate network authentication.
- Compose waits for a successful `chatd health` response. Restore checks use an isolated copy of PostgreSQL.
- Clarified the pre-1.0 compatibility policy for protocols, storage formats and user interfaces.
