# Implementation and test review

[简体中文](../zh-CN/plans/review.md) · [Interaction plan](interaction.md)

## Scope

Review the code from `v0.3.1` through the [message actions](../adrs/0010-message-actions.md) change. The review covered five workspace packages, their unit and integration tests, the PostgreSQL schema, the Python test and packaging scripts, CI and the deployment files. It focused on correctness, repeated work and gaps in behavioral coverage. The experimental protocol still requires independent security review.

## Findings and changes

| Area | Finding | Change |
| --- | --- | --- |
| [Protocol](../../crates/protocol/src/message.rs) | Formatting a validated reply allocated another copy of up to 1 MiB. Device rotation also rechecked the whole verified history. | Return the validated inner content and reference together. Verify the new revision against the verified prefix. |
| [Room synchronization](../../crates/client/src/sync.rs) | Each transition copied the growing roster. Extending a room copied its event log. A new period could trigger two historical replays. | Move the working roster between events. Append only the verified suffix after the final head matches. Reuse the historical room for the period check. |
| [Device sessions](../../crates/protocol/src/ratchet.rs) | Processing one incoming control cloned unrelated sessions and private prekeys. Outgoing distributions staged an entire account's sessions. | Stage one incoming session and defer prekey removal until recording succeeds. Stage outgoing sessions only for targeted devices, preserving concurrent first contacts. Merge after acknowledgement. |
| [Relay](../../crates/chatd/src/auth.rs) | Device challenge and proof each queried the device and account separately. Page limits were repeated as SQL literals. | Use one joined read at each step, keep the active-device and password-slot checks, bind shared limits, and reuse the member list for ordinary fan-out. Pending private recipients still wait for acceptance. |
| [Profiles and notifications](../../crates/client/src/account.rs) | Profile-only changes copied the signed log. Group members’ display names could be stale until a manual members query. A sleeping reconnect task outlived the account view. | Verify updated display names against the pinned log. Refresh speakers along with private contacts. Stop reconnect backoff on lock or logout. |
| [Terminal](../../crates/chat/src/tui/render.rs) | Duplicated layout code, repeated work on mouse move and stale selection or thumbnail state after an update. | Use [one document library](../../crates/terminal/src/document.rs) for the reader and local preview. Cache dialog wrapping by width. Recheck selection anchors and clear an open image when recalled. |
| [Editing](../../crates/chat/src/tui/editor.rs) | Mid-draft edits scanned the entire prefix. Removing a separator could leave the cursor inside a combined glyph. | Replace a range once and resolve the local grapheme boundary. Complete Chinese display names to exact handles. Keep oversized selections intact when copy is declined. |
| [Deployment](../../deploy/chatd.service) | Compose, systemd and NGINX exercise different operational constraints. | Retain the isolated service, database restore and TLS checks. The existing 4 MiB transport cap accommodates the new references and chunk sizes. No schema or deployment changes are needed. |

## Tests kept and removed

- Removed checks that merely observed an error from retired admin commands and a second invitation length check. The [registration flow](../../tests/registration.py) validates the alphabet and length of real codes, consumption, expiry, rollback and a taken-name retry. Its SMTP fixture checks the same six digits in both languages.
- Check corruption and replay once on a real chain and keep live and restored decryption throughout the full rotation period. Keep the maximum-size reply test and remove the duplicate successful text construction.
- The [terminal harness](../../tests/terminal.py) locates messages inside the timeline so a sidebar match cannot satisfy a click test. Check exact copied bytes, a release without intermediate motion, multi-codepoint selections and recall while viewing an image.
- The [message scenarios](../../tests/scenarios.py) distinguish per-account positions, missing pre-join originals, cross-device recall, attachment visibility and selective offline logout. The [upgrade check](../../tests/upgrade.py) covers earlier encrypted profiles separately.
- Removed unused fixture parameters and imports. The [Linux job](../../.github/workflows/ci.yml) runs the full protocol distribution once. All four native targets retain release-mode unit tests and smoke checks of the unpacked programs. Archive architecture, uploaded bytes and checksums are separate checks.

## Local verification

| Check | Result |
| --- | --- |
| Focused Rust tests | Passed room transitions, account rotation, staged sends and receives, message limits, Markdown, selection, editor and terminal layout checks. |
| `cargo test -p chat-protocol --test capacity -- --nocapture` | All 2,000 recipients decrypted the message. The run produced 3,999 parts across 32 requests. The largest staged request was 342,102 bytes. |
| `python3 tests/integration.py` | Passed on disposable PostgreSQL and Valkey services, loopback SMTP and real client PTYs. Covered membership changes, restores, delivery retries, terminal controls, image modes and attachments. |
| `python3 tests/integration.py --actions` | Passed after narrowing outbox staging. A late group member saw an unavailable quote. A second device recalled its account's message. |
| `python3 tests/integration.py --upgrade-from target/package-test-bin-031` | Passed with original 0.3.1 binaries. Reopened a migrated local profile, viewed an old image and exchanged ordinary messages in both directions. |
| Local theme preview | Passed with English and Chinese Markdown files, a custom path, table color selection, undo and narrow layouts. The editor stays local. |

The protocol fixture measures encrypted distribution without registering 2,000 live users. The [large live group and 1 GiB checks](../development.md#local-checks) remain opt-in. See the [earlier verification record](terminal.md#verification) for their previous scope. No new throughput or security guarantees follow from these tests.
