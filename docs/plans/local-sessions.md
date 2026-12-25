# Local sessions, attachments and profiles

[简体中文](../zh-CN/plans/local-sessions.md)

## Objective

Keep account switching and restarts fast, allow server-enforced sign-in limits, avoid repeat downloads and give each participant a recognizable two-column avatar.

## Steps

- [x] Gate each online unlock on a device-specific server envelope. Default to no expiry and allow absolute limits and administrative or user-initiated sign-out. Keep explicit password-only offline history.
- [x] Separate switching, locking and deleting local profiles. Adapt the sign-in page to terminal size with ASCII art.
- [x] Cache authenticated attachment ciphertext across preview, save and restart. Reuse successful uploads and bound storage per profile.
- [x] Sync signed square avatars and render them with an uppercase initial fallback.
- [x] Check the affected flows, document migration, and record outcomes.

## Verification

| Check | Result |
| --- | --- |
| Local release build of the previous tag | Saved the unmodified 0.5.0 binaries under the ignored target directory for migration checks. |
| Real terminal onboarding | Passed Chinese and English registration, remembered restart, switching, explicit lock and local logout. |
| Upgrade from 0.5.0 | Passed with the original device ID, fingerprint, offline history and image. The old device login was rejected. |
| Session policy | Passed online resume, explicit offline password, live administrator and user kicks, shorter expiry policy and service restart. |
| Attachment request counts | Passed. Two image previews and a later CLI save used one chunk request in total. Saving the sender copy required none. Corrupt cache repair and rejection of corrupt network data passed. |
| Profile storage | Passed first offline unlock of a legacy profile. No master, legacy wrap or plaintext storage key remained in the new vault. Compared the live PostgreSQL envelope with the files of a remembered profile and confirmed the envelope stayed on the server. |
| Public avatars | Passed group updates without a new message, name changes, removal, rejection of fake images and metadata exclusion. The pseudo-terminal recorded two half-block cells or a 20×20 Kitty image at 10×20 pixels per cell. |
| Terminal layout | Passed the TUI suite and live resizing from 108×30 to 32×12 and back. Regenerated the README SVG from the terminal renderer. |
| Native integration | Passed with local PostgreSQL 18, Valkey 9, SMTP and release binaries. Covered registration, nine devices, password changes, archive recovery and attachment verification. |
| Network stalls | Passed queued sends, receipts and navigation while sync, profile, chunk and prekey requests were held on a 120 ms RTT, 5 Mbps up, 20 Mbps down link. |
| Repository checks | Passed formatting, workspace Clippy with warnings denied, and the bilingual documentation and SVG checks. |

## Handoff

[ADR-0013](../adrs/0013-online-unlock.md) records the login policy and local migration. Version 0.6.0 was approved. Follow the [release procedure](../releases.md) to verify hosted checks, packages and GHCR tags.
