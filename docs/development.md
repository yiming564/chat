# Development

[Documentation](README.md) · [简体中文](zh-CN/development.md)

## Workspace

| Package | Responsibility |
| --- | --- |
| [chat-protocol](../crates/protocol/src/lib.rs) | Deterministic CBOR, crypto adapters, signed state transitions, ratchets, inclusion proofs and encrypted content |
| [chat-client](../crates/client/src/lib.rs) | Transport policy, device state, durable outbox, trust, sending and synchronization |
| [chat](../crates/chat/src/main.rs) | Clap commands and the asynchronous Ratatui interface |
| [chatd](../crates/chatd/src/main.rs) | Administration, HTTP and WS endpoints, PostgreSQL transactions and Valkey sessions |

Use Linux, Rust 2024, a native C build toolchain and Python 3. CI pins the tested Rust version in the [workflow](../.github/workflows/ci.yml). Keep `Cargo.lock` checked in. Use Docker with Compose for disposable test services. A systemd installation with `systemd-analyze` is sufficient for the staged unit check. No GUI or system service installation is needed.

## Local checks

Run from the root of a clean checkout. The tests bind temporary loopback ports, use random account passwords and clean up their own containers and volumes. They do not use the operator's Compose project.

```sh
python3 tests/docs.py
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

The [protocol capacity test](../crates/protocol/tests/capacity.rs) builds a distribution at the membership limit and checks decryption by every recipient. For the full service test, run `python3 tests/integration.py --capacity`. It provisions 2,001 independent accounts at the normal activation rate, joins 2,000 to a signed room and checks that an extra member is refused. Two real messages must share one period and generate 4,000 ordered deliveries. A reader that deferred synchronization verifies the entire history. This test takes about ten minutes and runs separately from CI. It measures sequential enrollment and fan-out. Concurrent logins are outside that measurement. The [integration suite](../tests/integration.py) exercises real clients, the database, outage recovery and a pseudo-terminal. Read the [verification record](plans/messaging.md#verification) for results and limits.

## Update the interface

The [terminal preview](assets/terminal.svg) is a deterministic rendering with fictional data. After an intentional UI change, regenerate the SVG and inspect the diff.

```sh
UPDATE_TERMINAL_PREVIEW=1 cargo test --locked -p chat terminal_preview
```

Keep the English documentation and `docs/zh-CN` editions aligned. Root translations use `.zh-CN.md`. The link check validates relative links, anchors, language switches and executable examples. See the [release process](releases.md) before changing versions or publishing.

## Image publishing

The hosted Ubuntu runner also uses a temporary directory in `/opt` and a temporary test unit under `/run/systemd/system` to start, restart and stop the service. Only the binary and environment paths differ from the distributed unit. The test removes its files afterward.

The [GitHub workflow](../.github/workflows/ci.yml) builds and tests pull requests targeting `main` and commits pushed to `main`. It builds one Linux amd64 server image, then exercises that image with the terminal, proxy and Compose. Only a push to the original repository's `main` may pass the tested image to the publishing job. That job uses the repository's [GitHub token for GHCR](https://docs.github.com/en/actions/tutorials/publish-packages/publish-docker-images) with package write permission. No personal token belongs in the repository.

The registry receives `ghcr.io/yiming564/chatd:sha-<full commit>` and `ghcr.io/yiming564/chatd:latest`. The workflow pulls both back, checks the image IDs and runs `chatd --version`. [Package visibility](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#pushing-container-images) is independent of repository visibility.
