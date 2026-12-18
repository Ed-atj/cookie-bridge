# Contributing

Small, focused pull requests are welcome.

## Before opening a PR

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all --locked
```

Or run `just check`. For changes to the skill or release packaging, run
`just check-skill` (Node and npm) and `just check-workflows` (actionlint and
ShellCheck). The installation test uses a temporary home directory.

## Rules

- Never commit real cookies, profiles, session IDs, tokens, or personal paths.
- Tests must not launch a real browser or require Diting.
- Add a unit test for domain matching, blocklist, or cookie-shaping changes.
- Keep the hard blocklist in place unless the change is a security fix reviewed
  in private.
- Commits should be signed. The organization requires verified signatures on
  `main`.
- Describe the user-visible change in `CHANGELOG.md`.

## Security issues

Do not open a public issue. Use GitHub private vulnerability reporting; see
[SECURITY.md](SECURITY.md).
