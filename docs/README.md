# Documentation map

[简体中文](zh-CN/README.md)

- [Install chat](install.md) to choose and verify native packages for the client and server.
- [Client guide](client.md) for registration, accounts, attachments, verification and recovery.
- [Deployment guide](deploy.md) for Docker Compose, systemd, NGINX and backups.
- [Development guide](development.md) for builds, verification and GitHub Actions.

Use the [agent instructions](../AGENTS.md) for project-wide rules. Keep this map current when directories or workflows change.

| Location | Purpose |
| --- | --- |
| [`specs/`](specs/) | Define behavior, scope, and acceptance criteria with the [spec template](specs/TEMPLATE.md). |
| [`plans/`](plans/) | Track steps, checks, and remaining work with the [plan template](plans/TEMPLATE.md). |
| [`adrs/`](adrs/README.md) | Look up architectural decisions or record a choice with the [ADR template](adrs/TEMPLATE.md). |
| [`releases.md`](releases.md) | Follow the Git, version approval, and push rules. |
| [`../CHANGELOG.md`](../CHANGELOG.md) | Record notable changes under [Unreleased](../CHANGELOG.md#unreleased). |

## Encrypted messaging

- [First client and server](specs/messaging.md) covers user-visible behavior and acceptance criteria.
- [Messaging protocol design](specs/protocol.md) describes trust boundaries, key distribution and history recovery.
- [First release plan](plans/messaging.md) records the original checkpoints and verification.
- [Terminal onboarding and attachments](plans/terminal.md) tracks registration, file sharing, interaction and the terminal screenshot.
- [Original previews and native releases](plans/reader.md) tracks the attachment reader and platform packages.
- [Message actions and terminal design](plans/interaction.md) tracks selection, encrypted references, local logout, Markdown and themes.
- [Implementation and test review](plans/review.md) lists findings, changes and the checks retained for coverage.
- [Messaging latency and read receipts](plans/latency.md) tracks WAN measurements and asynchronous delivery.
- [Local sessions, attachments and profiles](plans/local-sessions.md) tracks sign-in policy, attachment caching and avatars.

## Working on a change

1. **Before starting**, read the relevant documents and check the implementation. Reuse existing documents where possible. A small correction may need only an edit to the affected file.
2. **During the work**, save agreed behavior in the spec and significant architectural decisions in ADRs. For multi-step tasks, update the plan as steps finish or blockers appear. Keep the changelog current.
3. **At each checkpoint**, run the relevant checks and record the results. Compare the outcome with the acceptance criteria. If work remains, leave the next action and any verification gaps in the plan.

## Creating a document

Copy the relevant `TEMPLATE.md`, replace the prompts, and remove unused sections. Use a short, descriptive filename such as `specs/csv-export.md` or `plans/csv-export.md`. Follow the [ADR numbering rules](adrs/README.md) for decisions.

Link related documents with relative paths. Keep each fact in one place so a plan can point to a spec without repeating its requirements.
