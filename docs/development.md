# Development

[Documentation](README.md) · [简体中文](zh-CN/development.md)

## Workspace

| Package | Responsibility |
| --- | --- |
| [chat-protocol](../crates/protocol/src/lib.rs) | Deterministic CBOR, crypto adapters, signed state transitions, ratchets, inclusion proofs and encrypted content |
| [chat-client](../crates/client/src/lib.rs) | Transport policy, device state, durable outbox, trust, sending and synchronization |
| [chat-terminal](../crates/terminal/src/lib.rs) | Locale, palette, safe text, measured wrapping and document rendering without a running client |
| [chat](../crates/chat/src/main.rs) | Clap commands and the asynchronous Ratatui interface |
| [chatd](../crates/chatd/src/main.rs) | Administration, HTTP and WS endpoints, PostgreSQL transactions and Valkey sessions |

Use Linux, Rust 2024, a native C build toolchain and Python 3. CI pins the tested Rust version in the [workflow](../.github/workflows/ci.yml). Keep `Cargo.lock` checked in. Use Docker with Compose for disposable test services. A systemd installation with `systemd-analyze` is sufficient for the staged unit check. No GUI or system service installation is needed.

## Local checks

Choose the checks that cover the change. Reuse valid local and CI results. Run from the root of a clean checkout. The tests bind temporary loopback ports, use random account passwords and clean up their own containers and volumes. They do not use the operator's Compose project.

```sh
python3 tests/docs.py
python3 tests/packages.py
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
python3 tests/integration.py
docker build --provenance=false -t chatd:local .
python3 tests/integration.py --image chatd:local --nginx-image nginx:stable-trixie
python3 tests/integration.py --image chatd:local --deployment
```

Use `--native` to run PostgreSQL and Valkey from existing local installations. Use `--tls` for a local NGINX with hybrid TLS support. The deployment test expects the PostgreSQL 18 Alpine and Valkey 9 Alpine images in the local image store. The preceding integration run downloads them if needed. `--bin-dir target/release` selects an optimized client and server after `cargo build --workspace --release --locked`.

The [Compose check](../tests/deploy.py) starts the bundled services, checks the rendered service lists and dependencies for each [host DSN](deploy.md#use-host-services), then restores a backup through a second Compose project running only `chatd`. The two projects use separate PostgreSQL databases and Valkey database numbers on the same temporary servers.

Use `--actions` for reply visibility, recall and local logout, or `--interactions` for gestures and previews. Use `--sessions` for sign-in limits and live kicks, and `--avatars` for signed profile changes and two-column rendering. Use `--onboarding`, `--terminal-only`, `--server-only` or `--files` to narrow the [integration suite](../tests/integration.py). Terminal tests use real binaries and pseudo-terminals. They negotiate graphics, check Kitty pixel data and positions, inspect iTerm2 and Sixel sequences and verify Unicode fallback. SMTP delivers to a disposable loopback inbox. Check the [verification record](plans/terminal.md#verification) for results and limitations.

Use `--wan-checks` to test shaped links, stalled requests, queued sends and receipts. CI uses one warm sample and no performance threshold. See [link settings and measurements](plans/latency.md).

These larger checks run separately from CI. Run the upgrade check only if you have both original binaries in a separate directory. It starts a disposable 0.1.0 database, sends messages, migrates and checks identity continuity without reading the old client vault into the new client. With 0.2 through 0.5 binaries the check migrates and reopens the existing profile, reads an old image, verifies that device-only login fails and exchanges messages after upgrading both peers.

```sh
cargo build --workspace --release --locked
python3 tests/integration.py --bin-dir target/release --capacity
python3 tests/integration.py --bin-dir target/release --large
python3 tests/integration.py --bin-dir target/release --upgrade-from /path/to/v0.1.0/bin
python3 tests/integration.py --bin-dir target/release --upgrade-from /path/to/v0.5.0/bin
```

The [protocol capacity test](../crates/protocol/tests/capacity.rs) in the regular suite checks decryption by every recipient. The full `--capacity` test registers 2,001 accounts through email verification, joins 2,000 to one room and checks that an extra member is refused. Two real messages share one period and generate 4,000 ordered deliveries. A reader that deferred synchronization verifies the entire history. This takes about ten minutes and measures sequential registration and fan-out. Concurrent logins are outside that measurement.

The `--large` case needs Python 3.11+ and several GiB of free disk and memory for the encrypted upload, download and temporary PostgreSQL storage. It rejects one byte above the default limit, transfers 1 GiB in 512 chunks, measures the largest request and compares the original and downloaded SHA-256 digests.

## Update the interface

Keep UI text in English and Simplified Chinese. Use the [locale helpers](../crates/chat/src/i18n.rs) in the CLI and TUI. Keep command tokens and scriptable output stable.

The [terminal preview](assets/terminal.svg) comes from a [Ratatui test frame](../crates/chat/src/tui/preview.rs) with fictional data. The renderer places DejaVu Sans Mono outlines at fixed cell positions and embeds the [font license](assets/DejaVu-LICENSE.txt). Keep the scale uniform. After an intentional UI change, regenerate the SVG and inspect the diff.

```sh
UPDATE_TERMINAL_PREVIEW=1 cargo test --locked -p chat terminal_preview
```

Keep the English documentation and `docs/zh-CN` editions aligned. Root translations use `.zh-CN.md`. The link check validates relative links, anchors, language switches and executable examples. See the [release process](releases.md) before changing versions or publishing.

## Image publishing

The hosted Ubuntu runner also uses a temporary directory in `/opt` and a temporary test unit under `/run/systemd/system` to start, restart and stop the service. Only the binary and environment paths differ from the distributed unit. The test removes its files afterward.

The [GitHub workflow](../.github/workflows/ci.yml) builds and tests pull requests targeting `main` and commits pushed to `main`. It builds one Linux amd64 server image, then exercises that image with the terminal, proxy and Compose. Only a push to the original repository's `main` may pass the tested image to the publishing job. That job uses the repository's [GitHub token for GHCR](https://docs.github.com/en/actions/tutorials/publish-packages/publish-docker-images) with package write permission. No personal token belongs in the repository.

The registry receives `ghcr.io/yiming564/chatd:sha-<full commit>` and `ghcr.io/yiming564/chatd:latest`. The workflow pulls both back, checks the image IDs and runs `chatd --version`. [Package visibility](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#pushing-container-images) is independent of repository visibility.

## Native archives and GitHub Releases

CI sets the `chat/official-release` Cargo feature for the standalone archives. Leave it off in distribution builds to keep automatic checks opt-in. [ADR-0012](adrs/0012-client-updates.md) documents the trust boundary. An optional network test downloads and verifies the current official client into a disposable directory without running it.

```sh
cargo test -p chat --locked update::tests::public_archive -- --ignored
```

The [runner matrix](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) tests and builds the workspace on Ubuntu 24.04 x64 and ARM64, macOS 15 on Apple silicon, and Windows Server 2025 x64 with MSVC. The Linux integration job runs the 2,000-recipient protocol fixture once. Each native runner runs release-mode unit tests and checks both release binaries inside their archives, including the executable header, architecture, version, localized client help and a clean account directory. Windows uses ZIP. Linux and macOS use gzip-compressed tar archives with executable permissions.

To exercise packaging on a Linux x64 host with the native Rust toolchain, run the following commands from the project root.

```sh
cargo build --locked --release --workspace --bins --examples
python3 scripts/package.py build target/packages --platform linux-x86_64
python3 scripts/release.py
```

The [packager](../scripts/package.py) expects the matching native host. Other target names are `linux-aarch64`, `macos-aarch64` and `windows-x86_64`. The last command previews the notes for the version recorded in both changelogs. It does not publish anything.

On approved releases, the image job waits for the Linux integration checks and all native builds. The [release job](../scripts/release.py) can write repository contents only on a push to the original `main`. It checks the tag, generates `SHA256SUMS`, uploads to a [draft release](https://cli.github.com/manual/gh_release_create) and compares every downloaded byte with the tested artifacts before publication. See [Install chat](install.md) for archive contents and verification.
