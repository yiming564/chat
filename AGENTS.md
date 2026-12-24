# Agent instructions

- Use English for repository content and commits. Maintain Simplified Chinese translations of documentation and client UI text. Default to English and follow the terminal locale in the client.
- Start with the [documentation map](docs/README.md). Save decisions, progress, and check results as you work so others can resume without the chat.
- Run only the checks needed for the change. Reuse valid local and CI results across releases. A version bump alone does not justify rerunning the full suite.
- Update this file when project-wide rules change. Keep it brief. Put details and less frequent instructions in `docs/`.
- Edit an architecture decision record (ADR) freely until its first SemVer release commit. After that, [supersede it with a new ADR](docs/adrs/README.md) and leave the original untouched.
- Use Git with [Conventional Commits](docs/releases.md#between-releases). Keep the [Unreleased changelog](CHANGELOG.md#unreleased) current.
- Compatibility is not guaranteed before 1.0.0. Document any breaking changes and data impact.
- When changes warrant a release, [propose a version](docs/releases.md#proposing-a-version) and ask the user. Wait for explicit approval before changing the version.
- Keep ordinary commits local. Push only for an [approved SemVer change](docs/releases.md#releasing-an-approved-version).
