# Changelog

All notable changes to this project are documented here. The format follows
Keep a Changelog, and the project uses semantic versioning.

## [0.1.1] - 2026-12-16

### Fixed

- Kept the config blocklist test independent of the local browser profile so
  CI runs on machines without Chromium.
- Checked out the release tag before `gh release create`, fixing the publish job.

## [0.1.0] - 2026-12-16

### Added

- Rust CLI and MCP stdio server for copying selected Chromium cookies into
  fresh Diting sessions.
- Headless Chromium cookie export over CDP, with SQLite online backup of the
  profile database.
- Hard blocklist for 1Password and related domains.
- Per-domain filtering, host-only/domain-cookie preservation, and Diting
  cookie-name verification.
- `sync`, `mcp`, `doctor`, `list`, and `config` subcommands.
- Cross-platform profile and binary detection.
- CI, release workflow, agent skill, and security documentation.
