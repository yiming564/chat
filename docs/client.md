# Client guide

[Documentation](README.md) · [简体中文](zh-CN/client.md)

[Download `chat` for Windows, macOS or Linux](install.md). The TUI and CLI share the same encrypted state. Use non-sensitive test data with this experimental protocol.

## Register and sign in

```sh
export CHAT_SERVER=https://chat.example.org
chat
```

1. On first launch, select **Register** or press **F2**. Check the server address. Enter an email and, on invite-only services, the short invitation supplied by the administrator. Open services accept an empty invitation.
2. Enter the six-digit email code within ten minutes. It expires after five wrong attempts. Start over to request a new code.
3. Choose a username and public display name, optionally label the device and confirm a strong, unique password. A verified email ticket lasts 15 minutes. If the name is taken, try another in the same form.
4. On subsequent visits, choose an account. A single matching account opens automatically while its online session is valid. On another machine, choose **Sign in** with the original server and exact username. This adds a fresh device and restores encrypted history. The original devices stay signed in.

Use **Tab**, **Shift+Tab**, **↑**, **↓** or the mouse to move between fields. **Enter** advances or submits the last field. **Esc** goes back. **F3** opens the saved account list when available. The service retains your email for registration. Only the username works for login. No email or administrator reset can unlock the master key.

The CLI equivalent is `chat register` or `chat login maya --device-name Laptop`. If you use a private CA, pass `--ca PATH` or `CHAT_CA` on every invocation. The PEM file replaces system trust anchors for HTTPS and WSS. The default server is `http://127.0.0.1:7878` for local testing.

## Accounts and language

Use one storage root per local user. Set `--dir` or `CHAT_DIR` to override the storage root. Windows defaults to `%LOCALAPPDATA%\chat`. On macOS and Linux the client respects `$XDG_DATA_HOME/chat` when set. Otherwise macOS uses `~/Library/Application Support/chat` and Linux uses `~/.local/share/chat`. Each service origin and exact username has a separate directory under `accounts/` with its own lock. Open different accounts in parallel in separate terminals. Exit or lock the TUI before running a CLI command against that same profile. **Never copy an active profile to add a device.** Use login to create fresh device keys.

```sh
chat accounts
chat --account maya whoami
chat --account ren rooms
```

Use `--account USER` or `CHAT_ACCOUNT` when multiple accounts match. Include `--server ORIGIN` if necessary. Old single-profile directories remain untouched. Sign in again after upgrading from 0.1.0, recheck fingerprints and review the active device list.

The client takes the first non-empty value from `CHAT_LANG`, `LC_ALL`, `LC_MESSAGES` and `LANG`. Chinese locales such as `zh_CN.UTF-8` use Simplified Chinese. Other locales fall back to English. Override with `CHAT_LANG=en chat` or `CHAT_LANG=zh-CN chat`. Command names, switches, tab-separated records and user messages do not change.

Usernames are permanent, case-sensitive and 1–64 ASCII characters long. Start with a letter or digit and use only letters, digits, `.`, `_` and `-`. CLI usernames omit the `@` prefix. Public display names may repeat. They can contain Unicode and must fit in 256 UTF-8 bytes without control characters.

Set a public avatar with `/avatar PATH` or `chat avatar PATH`. The TUI asks before publishing. The client checks the image contents, applies its orientation and center-crops a 32×32 square. Only the signed RGBA pixels travel with your public display name. Anyone who can look up your account can see them. Use `/avatar --clear` or `chat avatar --clear` to go back to initials. Each tile occupies two columns and one row. A missing picture or disabled graphics uses the uppercase display initial, falling back to the username.

### Remembered sign-in

**Switch** with F2, `/accounts` or the account name. Switching and quitting keep the local resume key. Restarting requires an online check. By default there is no fixed deadline. If your administrator sets one, switching accounts and activity do not extend it. After expiry or sign-out, enter the password again.

**Lock** with `/lock`, `chat --account maya lock` or **L** on the selected account. Locking removes the local resume key, even offline. It keeps encrypted history and queued ciphertext. Unsent drafts that only exist in memory are lost. Lock before leaving a shared terminal unattended. A copy of your local profile with its resume key can be used while the server grant is active.

**Sign out another device** with `/devices` then `/kick DEVICE_ID`, or `chat devices` then `chat kick DEVICE_ID`. A kick ends the online grant and requires another password sign-in. For a lost device, use `chat revoke DEVICE_ID` to remove it from future key distributions. Neither operation can erase material already copied to another machine.

**Read offline** with `chat history ROOM_ID --offline` and the password for the local profile. The saved key alone cannot unlock offline history. Supplying a password file explicitly also works. An offline read does not create or renew an online session.

**Log out** with `/logout` or `chat --account maya logout`, or choose **Log out** next to an account in the selector. Delete and right-click also open the confirmation. This removes that local profile, including unsent envelopes, history, device keys and local trust records. Quit an open session before removing it elsewhere. Shared settings, separately saved files and server history remain. Use `chat revoke` from a device you keep to remove a device from the account.

**Upgrading from 0.2–0.5** requires a matching server upgrade and the password on each device. The first successful password unlock replaces the old local master-key ciphertext with an encrypted device storage key. The profile still contains its original identity, history and trust records. The old client cannot reopen it. Allow time for indexing on older profiles. Backups made before migration retain the old slot.

## Work in the TUI

Run `chat` or `chat tui`. A persistent WebSocket carries update hints. The client fetches messages over HTTP after connecting and on notifications. While reconnecting it also checks for updates periodically.

| Control | Action |
| --- | --- |
| Enter or **Send** | Send the draft or run a command |
| Alt+Enter | Insert a line break when supported by the terminal |
| `/` followed by ↑ / ↓ and Tab | Filter, choose and complete commands. Clicking a suggestion completes it too. |
| `@`, ↑ / ↓, Tab or Shift+Tab | Find a known user, choose, insert, or move to the previous suggestion. Tab never changes rooms. |
| Alt+↓ / Alt+↑ or ↓ / ↑ with no suggestions | Change rooms and preserve drafts and reply targets |
| Sidebar or mouse wheel | Click to open a room. Scroll over the sidebar to switch rooms. Scroll elsewhere to read history or a panel. |
| Drag the ↔ divider or press Alt+← / Alt+→ | Resize the sidebar for this session. Alt+0 restores automatic sizing. Below 72 columns, the sidebar hides until there is enough room again. |
| PgUp / PgDn | Page through history or a panel |
| Left / Right, Home / End or click | Position the cursor in the draft |
| Ctrl+U | Clear the draft |
| F1 or `/help` | Show commands |
| F2, `/accounts` or the account name | Switch accounts and keep the online session |
| `/lock` | Delete this local resume key and return to the selector |
| Click or Ctrl+↑ / Ctrl+↓ | Select a message. The status line shows its delivery position, seconds and time zone. |
| Hold and drag or Shift+↑ / Shift+↓ | Select text across rows or extend by whole messages on the current page |
| Ctrl+C, `/copy [N]` or **Copy** | Copy selected text or a numbered message. Ctrl+Y pastes the session copy. |
| Right-click or F6 | Open actions for a message, including reply, copy, attachment actions and recall for your own messages |
| Ctrl+R or `/reply N` | Quote the selected or numbered message in the next text or attachment |
| Click a selected attachment again, F3 or `/info [N]` | Open the [reader](#message-reader). With no selection, F3 finds the most recent attachment on this page. |
| F4 or `/images` | Switch to the next available image mode |
| Esc | Close a popup, clear a selection, cancel a reply or clear the draft, in that order |
| Ctrl+D, Ctrl+C with no selection or `/quit` | Quit and discard unsent drafts |

The room list pairs each title with its last visible message. A pending incoming request hides the excerpt. Consecutive messages from one account share one heading with the display name and a muted `@username`. A blank row separates senders. Each message has a muted 24-hour time on its first line. Local midnight starts a new date section. If the local offset cannot be determined, the client uses UTC.

TUI commands that refer to accounts require `@username`. Login, registration and CLI arguments take the bare username. Type `@` followed by a username or part of a display name, including Chinese characters. Choose a local match with ↑ or ↓ and press Tab to insert the exact username. Chat only suggests members of the current room in messages. A known exact mention renders as **Ren** `@ren`. The encrypted text keeps its original spelling. Unknown names, email addresses and inline code stay literal.

Copy takes up to 1 MiB of displayed text at a time. It keeps a private session copy and sends [OSC 52](https://github.com/tmux/tmux/wiki/Clipboard) to the terminal. If the selection is too large, chat leaves it selected and keeps the previous clipboard. Your terminal or multiplexer can decline the write. Copied text may remain in the system clipboard after logout.

Use `/recall N` or **Recall** and confirm to hide your own message without a time limit. Replies use encrypted references. A recipient who cannot read the original sees a placeholder. Updated clients apply recalls during sync and history restoration. Saved copies, old clients, screenshots and encrypted archives can retain the original.

Type `/dm @ren` to open a private room. Send a first message immediately. The recipient can use `/accept` to receive the waiting messages or `/block` to close the room permanently. A blocked pair cannot open a second private room. In any room start with `//` to send a literal leading slash.

| Command | Effect |
| --- | --- |
| `/group Night train` | Create a group you own |
| `/invite @ren`, `/accept`, `/decline` | Invite someone or respond to an invitation |
| `/members`, `/rename New name` | List current members and invitations or change the group title |
| `/remove @ren` | Remove a member or cancel an invitation |
| `/transfer @ren` | Give ownership to another member |
| `/leave`, `/dissolve` | Leave a group or close it for everyone |
| `/me`, `/profile Maya Chen` | Show your fingerprint or change your public name |
| `/lookup @ren`, `/verify @ren FINGERPRINT` | Inspect a contact or verify the complete fingerprint |
| `/sync` | Retry the stored outgoing envelope and refresh history |
| `/unsent` | Restore a failed draft in this room for editing |
| `/update` | Check for a stable client or review a [downloaded update](install.md#update-chat) |

Only the owner can invite, remove, rename, transfer or dissolve. The owner must transfer ownership before leaving. A group can have up to 2,000 accounts, including its owner. An outstanding invitation reserves a place. A new member cannot read earlier messages. A returning member keeps their old history and misses the time away.

### Delivery and reading

Text appears immediately in the room where you pressed Enter. Keep typing or switch rooms during sync, file transfers and delivery. The local queue holds up to 64 entries or 4 MiB. Queued drafts live in memory until encryption. A second quit can discard unsent drafts. If the room changes while text or an attachment is queued, check the new membership before sending it again. A signed envelope is saved before publication. If the result is uncertain, use `/sync` to retry it without creating a second message.

**✓** means the relay accepted a message. **✓✓** means at least one other account in the room reported reading it. Copies on your other devices do not count. The checks indicate client activity, not proof of human attention.

Read receipts are on by default. The TUI combines visible incoming messages over half a second at the bottom of the focused timeline. Focus detection depends on terminal support. Online `chat history` at offset zero also sends a receipt for the displayed page, up to 128 recent messages. Background refresh, offline history and older pages send none. Receipts are encrypted room messages. They consume inbox positions but do not appear in history or unread counts. Use the displayed numbers when referencing messages.

### Terminal colors

The default palette is Dusk. Set `CHAT_THEME` to a file path or create `theme.conf` in the storage root. Restart `chat` to load changes. Each line sets one role, for example `primary = #95bfff`. Missing roles keep their defaults. Use `background`, `surface`, `foreground`, `muted`, `border`, `primary`, `primary_text`, `secondary`, `active`, `hover`, `selection`, `success`, `warning` or `danger`. Remove the file to restore Dusk.

## Files and pictures

Drag a local file into the terminal. Check the room and file names, then click **Confirm** or press **Y**. Press **Esc** to cancel. Terminals typically paste a path or `file://` URI. If the terminal pastes ordinary keystrokes, press **Enter** to open confirmation. The path must exist on the machine running `chat`, including over SSH. You can also use **+ File**, `/file PATH`, `/image PATH` or `/binary PATH`. Quote paths containing spaces. A path pasted into an SSH session does not transfer the file. Run the native client where the file lives, or copy it to the remote host first. The client warns when it recognizes an unavailable path.

The default file limit is 1 GiB. The client encrypts the file to a local temporary copy and uploads 2 MiB chunks. Leave space for that copy. A failed connection can resume from the last acknowledged chunk with `/sync`. Originals are downloaded only on request. Right-click an attachment and choose **Save as**, or run `/save N PATH`. Existing files are never overwritten. Use the delivery position shown after `#` or in the first column of `chat history`.

The CLI uses a room UUID in `$room` and the selected position in `$position`.

```sh
chat send-file "$room" ./notes.pdf
chat send-file "$room" ./picture --as-file
chat send-image "$room" ./picture
chat history "$room" --limit 3
chat download "$room" "$position" ./saved-picture
```

`/file` checks the bytes and decodes PNG, JPEG, GIF, WebP and BMP. Preview limits are 64 MiB of input, 32 million pixels, 16,384 pixels on either axis and a bounded decoder allocation. Unrecognized or oversized images become ordinary files. `/image` rejects them. `/binary` and `send-file --as-file` skip preview creation. The encrypted preview is at most 320×192 pixels. Opening an original is a separate trust decision.

### Message reader

Select a thumbnail or filename and click the same attachment again. Plain chat text stays in the timeline. Use **↑/↓**, **PgUp/PgDn**, **Home/End** or the wheel to read. Use **←/→** to switch between attachments, **S** to start a save command and **Esc** to return to the room. Your draft stays in the editor when you close the reader.

**Encrypted attachment cache.** Previews and saves share ciphertext across restarts within one profile. Successful uploads also populate the cache. The default limit is 2 GiB and 2,048 files, favoring recently accessed entries. Set `CHAT_CACHE_MIB` to change the budget. Zero clears and disables the cache on profile open. Larger files can still be downloaded. Allow extra space for transfers in progress.

Check usage with `/cache` or `chat cache`. Use `/cache clear` or `chat cache --clear` to clear copies while keeping queued uploads and exported files. A valid recall removes the corresponding entry.

The relay can observe requests for missing originals. The client verifies each chunk and the ordered digest even on cache hits. It discards corrupt entries and retries from the relay. The reader authenticates all chunks and the signed digest in memory before decoding. It skips downloads above 64 MiB and still offers **Save as**. Saving independently verifies the full stream. Opening a file can expose untrusted content to local decoders. No attachment launches an external viewer or fetches embedded links.

- **Images** use the original pixels and file orientation. Resizing the terminal fits the whole image to the available area while preserving its aspect ratio. The reader shows the first frame of animated images. Press **F4** to change renderers.
- **Source files and Markdown** support syntax highlighting, headings, nested bullets, numbered lists, tasks, quotations, links and full-grid tables. Quotes and GitHub-style alerts have a heavy left rule. Tables use `border` for all lines. The frame and header rule are heavy. Inner lines stay thin. Narrow windows split wide tables into groups of columns. Hovering highlights a link without opening it. Press **R** to switch between formatted and source views.
- **Text files** support UTF-8 and UTF-16 with a byte-order mark. The reader limits text files to the first 256 KiB and 4,096 lines. It flags partial previews. Text messages remain fully scrollable.
- **Binary files** show a short hex dump of up to 512 bytes and the file size. PDFs and archives are not unpacked.

### Terminal graphics

With `CHAT_IMAGES=auto` the TUI negotiates capabilities in this order.

1. [Kitty graphics with Unicode placeholders](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders) (Kitty 0.28 or later)
2. [iTerm2 inline PNG](https://iterm2.com/documentation-images.html)
3. Sixel
4. Unicode half-blocks
5. Text with the filename, size and save action

An unavailable encoder falls through to the next choice. A terminal may silently discard graphics, particularly over SSH or tmux. Press **F4** to cycle detected modes, text only and back to the first choice. You can start with `CHAT_IMAGES=kitty`, `iterm2`, `sixel` or `blocks` to select a specific renderer, or `off` to skip probing and previews. The client leaves tmux passthrough settings unchanged.

A basic Kitty response is insufficient for virtual placements. [VS Code documents the limitation](https://code.visualstudio.com/updates/v1_110/). If its image extension is active, `chat` prefers iTerm2 and skips Kitty even if explicitly selected in a recognized VS Code session. Across SSH, terminal identifiers may be absent. The client uses protocol replies when available. Try `CHAT_IMAGES=iterm2 chat` in VS Code, or `CHAT_IMAGES=sixel chat` in [Windows Terminal with Sixel](https://devblogs.microsoft.com/commandline/windows-terminal-preview-1-22-release/). Seeing only Sixel and Unicode blocks there is expected.

## Verify a contact

The first directory response pins an account identity on that device. Check the exact username as well as the display name. Compare the complete fingerprint through a separate trusted channel. The other person can find it with `chat whoami` or `/me`.

```sh
chat lookup ren
chat verify ren FINGERPRINT
```

The contact is marked verified only after a match. A changed account root or conflicting signed history blocks use. Investigate with the contact before continuing. Pins and manual verification labels are local to a device. Repeat verification on a fresh device.

## Add, revoke and recover devices

Sign in on the new device with `chat login maya --device-name Phone` or use the TUI. Set `CHAT_SERVER` to the original service. A login opens the existing local profile when one is present. An empty profile gets fresh device keys. The account password unlocks the root key locally to authorize the addition. No pairing step is required.

Use `chat devices` to inspect active IDs and labels. From a device you keep, run `chat revoke DEVICE_ID`. Future messages use fresh keys. A revoked device can retain earlier data.

**Lost every device?** In a new directory, run `chat recover maya --device-name Replacement`. This operation replaces every active device with the new one and restores the history available on the server. It requires the current account password and the server's encrypted vault. It also works if the original devices never downloaded the messages.

**Changing a known password** uses `chat password`. The old password opens the only unlock slot. The client wraps the same random master key under the new password with a new salt. The relay ends existing sessions. Sign in online with the new password on each other device to update its local slot. Earlier copies of the encrypted profile still accept their original passwords. Changing the password does not revoke devices.

**Forgetting the only password** leaves no usable recovery method. There is no administrator reset, recovery code or separate device password. A compromised password can expose all backed-up history.

## Script the CLI

`chat --help` lists the commands. `chat COMMAND --help` describes arguments. CLI commands use HTTP only. Protect password and invitation files with permissions such as `0600`. Use `--password-file PATH` or `CHAT_PASSWORD_FILE` to avoid interactive prompts. Never pass the password as a command-line argument. For a password change, supply the current password first and use `password --new-password-file PATH` for the new one.

A script can call `chat register --email ADDRESS --username USER --otp-stdin` with `--invite-file PATH` if required. Write the six-digit verification code on one line of stdin once the email arrives. Set `--display-name` to override the default username.

```sh
room=$(chat dm ren)
printf '%s' 'Meet under the clock' | chat send "$room"
chat rooms
chat history "$room" --limit 20
chat history "$room" --offline --offset 20 --limit 20
```

Use `chat send "$room" --reply-to "$position" "Thanks"` to reply. The same option works with `send-file` and `send-image`. Run `chat recall "$room" "$position"` to recall one of your messages. Use the position from your own history, since each account has its own numbering.

`dm` and `group` print a room UUID. `send` prints a message UUID. `rooms` reports the room ID, state, unread count and title. `history` prints the account delivery position, sender and plaintext, in delivery order. Its default page is the latest 50 messages. Reading the latest page marks the room read. `--offline` only reads the local encrypted cache. Standard output may expose plaintext to shell logs.

For group commands, supply the room UUID first, as in `chat invite ROOM_ID ren`, `chat accept ROOM_ID` or `chat transfer ROOM_ID ren`. Pass large text on stdin. The maximum size is 1,048,576 UTF-8 bytes, including any trailing newline. Unknown message types are displayed as unsupported.

## Troubleshooting

- **Pending message** — Run `chat sync` before sending again. The client resubmits identical ciphertext using the stored message ID. A confirmed stale membership rejection requires a fresh send.
- **Password slot changed** — Reopen the profile online using the current account password. An offline cache may still have its previous slot.
- **Unauthorized** — Check the selected account, device status and clock. A revoked device cannot log in.
- **Connection failed** — Verify the origin, CA, time and the proxy's [hybrid TLS configuration](deploy.md#reverse-proxy). Only numeric loopback addresses and `http://localhost` are accepted for cleartext.
- **Invalid signature, conflicting history or missing key** — Stop and compare fingerprints. Preserve the device directory for investigation. Failed live authentication never falls back to the archive.
