# Encrypted messaging

[简体中文](../zh-CN/specs/messaging.md)

## Goal

Run a single-domain messaging service and use it from a Rust terminal client on multiple devices, including during a change of device. The initial implementation is experimental. The combination of cryptographic protocols requires independent review before production use.

## Scope

- Support open or invitation-only [email registration](../adrs/0006-registration-and-login.md). Only an administrator can issue a short invitation. Verify an emailed OTP before collecting the username, display name and password. Retain the email. Login uses an exact username. Clients generate account and device secrets locally. Subsequent authentication uses device signatures. The service holds no account password.
- Keep the unique username used for account lookup separate from the display name shown in conversations. Use case-sensitive exact matching for lookup and uniqueness. Allow ASCII letters and digits, with only `.`, `_` and `-` as punctuation. Display names are public, mutable, non-unique and support Unicode. Show the username alongside the display name in trust decisions. Sign the optional public avatar with the display name. Render a two-column square tile with an uppercase initial when no image is available.
- Use [one room model](../adrs/0001-room-encryption.md) for private and group messages. The application interprets the room type. Sender Keys protect message bodies for both kinds of room. Pairwise device Double Ratchet sessions carry key distribution and rotation controls.
- Each encrypted message has a type. Support plain text of up to 1 MiB (1,048,576 UTF-8 bytes), [files and decoded images](../adrs/0007-encrypted-attachments.md). Default to 1 GiB per attachment, transferred in encrypted 2 MiB chunks. Rich text, browser registration, web and desktop clients are future work.
- Support [multiple devices per account](../adrs/0006-registration-and-login.md), device replacement and encrypted history migration. Password login on a fresh profile signs a device addition with the account root. It requires no action from an existing device. Use long-lived end-to-end encrypted backups on the service as the sole history transfer mechanism.
- Require only a username and account password for full recovery. An Argon2id password slot wraps a random account master key. This single password unlocks local state and encrypted account data. There is no device password or separate recovery code. A user who knows the existing password can change it without changing the master key. Losing the only password leaves no server-assisted reset procedure.
- Follow [ADR-0013](../adrs/0013-online-unlock.md) to resume online after switching accounts or restarting. Only a fresh password sign-in resets a configured deadline. Require the local password for offline history.
- Pin the account fingerprint on first use. Offer out-of-band verification and block a changed root key.
- Do not impose a fixed per-account cap on active devices. Page or batch large device operations.
- Each sending device replaces its room Sender Keys after 100 messages or seven days, whichever comes first. Room membership and device changes force replacement before the next message.
- The service sees retained registration addresses, attachment access and size, usernames, display names, avatars, device public records, room types and titles, membership, senders, timing and ciphertext sizes. It cannot see the protected message type or text. Anonymous routing is outside this version.
- Use the [hybrid messaging suite](../adrs/0003-hybrid-messaging.md) and established libraries. Use HTTP(S) with CBOR bodies. Allow cleartext HTTP only over loopback.
- Use PostgreSQL as the only server database, UUIDv7 primary keys and Valkey for key-value storage.
- Provide Docker and systemd [deployment options](../adrs/0008-terminal-interaction.md) for `chatd` and one Rust executable `chat` with CLI and TUI modes. The service listens on loopback only. An external reverse proxy terminates HTTPS.
- Publish [native packages](../install.md) for both programs on Windows x64, macOS on Apple silicon, and Linux x64 and ARM64. Include checksums and bilingual notes.
- Open the TUI by default. Support registration, login, simultaneous accounts in separate processes, keyboard and mouse control, slash-command completion, file drops with confirmation, image previews, unread counts, group operations and identity verification. The CLI supports setup, revocation, recovery and scripted messaging. Both modes follow the terminal locale with English and Simplified Chinese.
- Show the sender once per consecutive group of messages per day. Use a blank line between senders and a local time on each message. Show the full date, seconds and zone offset on demand.
- Follow [ADR-0010](../adrs/0010-message-actions.md) for selection, attachment-only previews and encrypted replies and recalls. Accept recalls from the original account with no time limit. Preserve request privacy in two-row summaries. Show local mention matches as a display name and muted `@username`. Reserve Tab for completion in chat.
- Support confirmed logout for one local profile, including from the account picker. Keep lock and remote device revocation separate. Read a configurable terminal palette with Dusk defaults.

## Private rooms

An exact username opens a conversation request. The initiator can send encrypted messages immediately. The recipient sees the identity and a choice to accept or block. Do not display the text or its preview before acceptance. After acceptance deliver the waiting messages in order. Blocking prevents the initiator from opening a replacement private room to contact the recipient.

## Group rooms

The creator owns the group. A group supports up to 2,000 accounts including the owner. The owner can invite accounts, remove members, transfer ownership to another member and dissolve the group. Invited accounts must accept before becoming members. An invitation alone grants no message or key access. Members can leave. The owner must transfer ownership or dissolve the group before leaving.

Sign room changes. Switch sending material after changes. New members see messages starting with their membership, including through history recovery. A member who leaves and returns has no access to messages sent during the absence.

## History and recovery

Back up each message as part of sending it. Store a single encrypted body, an authenticated wrap of its individual message key under a separate archive key, and a wrap of the archive key for each participating account per sending period. Device replacement must recover this history even when the original devices never downloaded it. Do not back up live ratchets.

Rotate the account archive keys and affected room sender material when revoking a device. A removed device can retain history it could already access. Compromise of recovery material can expose the backed-up history even after live message keys are erased.

## Acceptance criteria

- Two users can verify email addresses, request a private conversation, accept it and exchange encrypted text. A blocked request reveals no text. The administrator cannot read message contents from the service.
- Three users can invite, accept and exchange group text through the same room encryption and delivery path. Only the current owner can remove someone else, transfer ownership or dissolve the group.
- Enforce the 2,000-member and 1 MiB limits at their boundaries. Exercise a user with more than eight active devices.
- Other authorized devices of the sender and recipients receive messages. A replacement device can import history without reusing an existing device's active ratchet state.
- A recipient can recover a message from the service after losing all devices before receiving that message. New traffic following a revocation uses fresh archive and sender material.
- A non-loopback cleartext endpoint is rejected. Invalid messages fail without advancing trusted cryptographic state.
- Exercise the 1 GiB boundary, interrupted transfer, failed authentication, delayed delivery and attachment recovery. Check decoded content independent of the filename.
- Test both languages in a pseudo-terminal and verify Kitty, iTerm2, Sixel, Unicode and text-only rendering in priority order.
- Verify mouse and keyboard sidebar resizing. Open [authenticated originals](../adrs/0009-original-reader.md) on demand, fit images after resizing, highlight code, render Markdown and allow users to inspect its source. A failed check must expose no original bytes.
- Both deployment modes include reproducible instructions and documented checks.
