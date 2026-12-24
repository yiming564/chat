# Client guide

[Documentation](README.md) · [简体中文](zh-CN/client.md)

`chat` is one Linux executable. Use it interactively for messages and contacts or choose a subcommand for setup, administration and scripts. The interface is in English. The service is experimental. Use non-sensitive test data.

## Set up the first device

Ask the service administrator for a reserved username and activation code. An unused code expires after 24 hours. You can request a replacement before activation. No code can reset an existing identity.

```sh
export CHAT_SERVER=https://chat.example.org
export CHAT_DIR="$HOME/.local/share/chat-maya"
chat activate maya --display-name Maya --device-name Laptop
chat whoami
chat
```

Enter a strong, unique account password twice, then the activation code. The password never goes to the server. The client stores the service origin in the encrypted profile's public header. Supply the optional private CA file with `--ca PATH` or `CHAT_CA` on every invocation. Supplying a CA file replaces system trust anchors for both HTTPS and WSS.

Use one directory per device. The default is `$XDG_DATA_HOME/chat` or `$HOME/.local/share/chat`. Each directory may be opened by only one process at a time. Exit the TUI before using CLI commands against that profile. **Never copy a live profile to enroll another device.** Copies could reuse a sending chain. Use `link` or `recover`.

Usernames are permanent, case-sensitive and 1–64 ASCII characters long. Start with a letter or digit and use only letters, digits, `.`, `_` and `-`. CLI usernames omit the `@` prefix. Public display names may repeat. They can contain Unicode and must fit in 256 UTF-8 bytes without control characters.

## Work in the TUI

Run `chat` or `chat tui`. A persistent WebSocket carries update hints. The client fetches messages over HTTP after connecting and on notifications. While reconnecting it also checks for updates periodically.

| Key | Action |
| --- | --- |
| Enter | Send the draft or run the typed command |
| Alt+Enter | Insert a line break when supported by the terminal |
| Tab / Shift+Tab or ↓ / ↑ | Cycle rooms and keep separate drafts in memory |
| PgUp / PgDn | Scroll history or the open panel |
| Left / Right, Home / End | Move within the draft |
| Ctrl+U | Clear the draft |
| F1 or `/help` | Show commands |
| Esc | Close a panel or clear the draft |
| Ctrl+C or `/quit` | Quit and discard unsent drafts |

Type `/dm ren` to open a private room. Send a first message immediately. The recipient can use `/accept` to receive the waiting messages or `/block` to close the room permanently. A blocked pair cannot open a second private room. In any room start with `//` to send a literal leading slash.

| Command | Effect |
| --- | --- |
| `/group Night train` | Create a group you own |
| `/invite ren`, `/accept`, `/decline` | Invite someone or respond to an invitation |
| `/members`, `/rename New name` | List current members and invitations or change the group title |
| `/remove ren` | Remove a member or cancel an invitation |
| `/transfer ren` | Give ownership to another member |
| `/leave`, `/dissolve` | Leave a group or close it for everyone |
| `/me`, `/profile Maya Chen` | Show your fingerprint or change your public name |
| `/lookup ren`, `/verify ren FINGERPRINT` | Inspect a contact or verify the complete fingerprint |
| `/sync` | Retry the stored outgoing envelope and refresh history |

Only the owner can invite, remove, rename, transfer or dissolve. The owner must transfer ownership before leaving. A group can have up to 2,000 accounts, including its owner. An outstanding invitation reserves a place. A new member cannot read earlier messages. A returning member keeps their old history and misses the time away.

## Verify a contact

The first directory response pins an account identity on that device. Check the exact username as well as the display name. Compare the complete fingerprint through a separate trusted channel. The other person can find it with `chat whoami` or `/me`.

```sh
chat lookup ren
chat verify ren FINGERPRINT
```

The contact is marked verified only after a match. A changed account root or conflicting signed history blocks use. Investigate with the contact before continuing. Pins and manual verification labels are local to a device. Repeat verification on a fresh device.

## Add, revoke and recover devices

Each command below prompts for the same account password. `CHAT_SERVER` must point to the original server when creating another profile.

1. On the new device, choose an unused `CHAT_DIR` and run `chat link maya --device-name Phone`. It prints a pairing code tied to the new keys.
2. On an active device, compare the code directly with the new device and run `chat approve CODE`. Only approve codes you requested. A code lasts ten minutes. Use `chat pair-code` or `chat pair-code --renew` on the pending device if needed.
3. On the new device run `chat sync`. It downloads the encrypted history and builds fresh local state. Use `chat devices` to inspect active device IDs and labels.
4. From a device you keep, run `chat revoke DEVICE_ID`. Future messages use fresh keys. A revoked device can retain earlier data.

**Lost every device?** In a new directory, run `chat recover maya --device-name Replacement`. This operation replaces every active device with the new one and restores the history available on the server. It requires the current account password and the server's encrypted vault. It also works if the original devices never downloaded the messages.

**Changing a known password** uses `chat password`. The old password opens the only unlock slot. The client wraps the same random master key under the new password with a new salt. Reopen other profiles online with the new password to update their local slots. Existing sessions may remain valid until expiry. Earlier copies of the encrypted profile still accept their original passwords. Changing the password does not revoke devices.

**Forgetting the only password** leaves no usable recovery method. There is no administrator reset, recovery code or separate device password. A compromised password can expose all backed-up history.

## Script the CLI

`chat --help` lists the commands. `chat COMMAND --help` describes arguments. CLI commands use HTTP only. All commands accept `--dir` and `--password-file`. Keep password and activation files private, with permissions such as `0600`. You can also set `CHAT_PASSWORD_FILE` to the password file path. For automation use `activate USER --code-file PATH` and `password --new-password-file PATH`. Never pass the password as a command-line argument.

```sh
room=$(chat dm ren)
printf '%s' 'Meet under the clock' | chat send "$room"
chat rooms
chat history "$room" --limit 20
chat history "$room" --offline --offset 20 --limit 20
```

`dm` and `group` print a room UUID. `send` prints a message UUID. `rooms` reports the room ID, state, unread count and title. `history` prints the account delivery position, sender and plaintext, in delivery order. Its default page is the latest 50 messages. Reading the latest page marks the room read. `--offline` only reads the local encrypted cache. Standard output may expose plaintext to shell logs.

For group commands, supply the room UUID first, as in `chat invite ROOM_ID ren`, `chat accept ROOM_ID` or `chat transfer ROOM_ID ren`. Pass large text on stdin. The maximum size is 1,048,576 UTF-8 bytes, including any trailing newline. Unknown message types are displayed as unsupported.

## Troubleshooting

- **Pending message** — Run `chat sync` before sending again. The client resubmits identical ciphertext using the stored message ID. A confirmed stale membership rejection requires a fresh send.
- **Password slot changed** — Reopen the profile online using the current account password. An offline cache may still have its previous slot.
- **Unauthorized** — Check the selected directory, device approval and clock. A revoked device cannot log in.
- **Connection failed** — Verify the origin, CA, time and the proxy's [hybrid TLS configuration](deploy.md#reverse-proxy). Only numeric loopback addresses and `http://localhost` are accepted for cleartext.
- **Invalid signature, conflicting history or missing key** — Stop and compare fingerprints. Preserve the device directory for investigation. Failed live authentication never falls back to the archive.
