# ADR-0012 — Client updates from GitHub

[简体中文](../zh-CN/adrs/0012-client-updates.md)

- **Decided on** 2026-12-25

## Context

Standalone clients need updates across four targets without blocking interactive sessions or requiring GitHub credentials. A check against the anonymous REST API returned HTTP 403 on a shared network that had exhausted its quota.

## Decision

Enable background checks in official release archives. Keep manual checks available in other builds. Use the [latest release asset link](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases) to fetch `SHA256SUMS`. Select one strictly newer stable version for the current OS and architecture, pin the archive URL to that version and verify SHA-256. Keep the download in memory and wait for confirmation. Extract only the expected executable into a temporary file beside the installed client. Verify the binary format and architecture before replacement. See the [installation guide](../install.md#update-chat).

## Alternatives and consequences

An API token would require extra credentials. Independent signatures require a separate signing and key distribution policy. For this release, trust GitHub and the upstream repository's publishing permissions. A malicious publisher could change both the archive and its checksum. Background checks disclose the client IP address to GitHub. Users can disable them. No chat credentials or custom relay trust roots are used. The relay lifecycle remains separate.

## Verification

Local tests checked the published Linux x64 archive in a temporary directory, wrong hashes and architectures, missing or duplicate entries, concurrent changes and protection of the previous executable. Native jobs run the offline checks on each supported platform.
