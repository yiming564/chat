# Install chat

[简体中文](zh-CN/install.md)

Download the archive for your machine from [GitHub Releases](https://github.com/yiming564/chat/releases/latest). Choose `chat` for the terminal client and CLI, or `chatd` for the relay. They are separate downloads.

| Operating system | Processor | Filename ending |
| --- | --- | --- |
| Windows | Intel or AMD x64 | `windows-x86_64.zip` |
| macOS | Apple silicon | `macos-aarch64.tar.gz` |
| macOS | Intel | `macos-x86_64.tar.gz` |
| Linux | Intel or AMD x64 | `linux-x86_64.tar.gz` |
| Linux | ARM64 | `linux-aarch64.tar.gz` |

## Verify and extract

Download `SHA256SUMS` from the same release. Compare the SHA-256 hash for your exact filename before opening it. For example, replace `ARCHIVE` with the downloaded file name.

| Platform | Command |
| --- | --- |
| Windows PowerShell | `Get-FileHash -Algorithm SHA256 .\ARCHIVE` |
| macOS | `shasum -a 256 ARCHIVE` |
| Linux | `sha256sum ARCHIVE` |

Checksums detect changes relative to this release. The Windows packages have no Authenticode signature. The macOS packages have no Apple Developer ID signature or notarization. Respect the security policy on your machine. If you require a local build, see [Development](development.md).

Extract the archive with the operating system's archive tool or `tar -xzf ARCHIVE`. Keep the included license and notices. Run the client from a terminal in the extracted directory. Linux packages target glibc systems built with Ubuntu 24.04. Both binaries use system CA certificates.

## Connect

Ask the administrator for the HTTPS origin. Set it explicitly on first use. Replace `chat.example.org` with your server name.

```sh
./chat --server https://chat.example.org
```

On Windows, use `.\chat.exe --server https://chat.example.org` in PowerShell. Keep the client on the machine with your files if you want to drag them into the terminal. Over SSH, a path on your computer might not exist on the remote host.

Choose **Register** to verify your email and create an account, or sign in with the exact username and account password. Press **F1** for help. The [client guide](client.md) explains storage, attachments and account recovery.

## Run a relay

Read the [deployment guide](deploy.md) before starting `chatd`. The service needs PostgreSQL 18+, Valkey, SMTP and an HTTPS reverse proxy. Use `./chatd serve --help` or `.\chatd.exe serve --help` to review the settings. Docker and systemd deployment examples target Linux.

> **Experimental and unaudited.** Use non-sensitive test data. Anyone with your password can recover your encrypted history. An administrator cannot reset a forgotten password.
