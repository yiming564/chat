# Git and releases

[简体中文](zh-CN/releases.md)

## Between releases

Keep work in local Git commits. Group related changes together and use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/). Start the subject with a type, an optional scope in parentheses, and a short description.

```text
feat(export): support CSV downloads
fix(parser): preserve empty fields
docs: clarify the export format
feat(api)!: remove the legacy export endpoint
```

Mark a breaking change with `!` before the colon or a `BREAKING CHANGE:` footer. Explain how affected users can migrate.

Before 1.0.0, the protocol, stored data formats, APIs and command-line interfaces may change without compatibility shims. Document any reset or migration needed. Changing an implementation does not authorize deletion of a user's data.

Update [Unreleased](../CHANGELOG.md#unreleased) as notable changes land. Describe the impact on users and group related entries under `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, or `Security`. Omit empty groups.

## Proposing a version

When the accumulated changes are worth shipping, review the diff and changelog since the last release. A single important fix may be enough. Choose the version by the effect on the project's documented public interface.

For a stable interface, use the largest applicable change under [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

| Change | Increment | From `1.4.2` |
| --- | --- | --- |
| Incompatible public change | Major | `2.0.0` |
| Compatible feature or deprecation | Minor | `1.5.0` |
| Compatible bug fix | Patch | `1.4.3` |

For a first release, propose an initial version appropriate to the project's maturity. Use `0.y.z` for initial development and `1.0.0` when the public interface is stable.

Summarize the changes, show the current and proposed versions, and explain why the increment fits. **Ask the user to approve the proposed version and wait for explicit approval.** This applies to the first release too. Until then, leave the version unchanged, keep entries under `Unreleased`, and continue working locally without tagging or pushing.

## Releasing an approved version

1. Update the project's version wherever it is declared. Move the approved changelog entries into a dated section such as `## 1.5.0 - YYYY-MM-DD`. Keep `## Unreleased` at the top for future or deferred changes.
2. Review new [ADRs](adrs/README.md) and record their first release in the index. Run the relevant checks and verify the release diff.
3. Commit the version change, changelog, and index updates together, for example `chore(release): 1.5.0`. This is the **release commit**. It freezes every ADR it includes for the first time.
4. Push only when the branch tip is the approved release commit that introduces or advances the project's SemVer. If the project uses release tags, point the matching tag at that commit. Keep subsequent work local until the next approved version change.
5. Push `main` and its annotated `v<version>` tag together with `git push --atomic origin main refs/tags/v<version>`. Follow the [build and publication jobs](development.md#native-archives-and-github-releases). Verify the public release, its eight archives and checksums, and both GHCR tags. Resume a failed upload from its draft. Never move a published tag or overwrite a public archive.
