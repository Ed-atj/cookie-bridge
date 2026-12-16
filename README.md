<div align="center">

# diting-cookie-sync

**Give a Diting session the logins you already have in Chromium — for one named site at a time.**

[![CI](https://github.com/hongkongkiwi-ai-lab/diting-cookie-sync/actions/workflows/ci.yml/badge.svg)](https://github.com/hongkongkiwi-ai-lab/diting-cookie-sync/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/hongkongkiwi-ai-lab/diting-cookie-sync?style=flat-square&color=0e9488)](https://github.com/hongkongkiwi-ai-lab/diting-cookie-sync/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-0e9488?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-0e9488?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-stdio-0e9488?style=flat-square)](https://modelcontextprotocol.io)

</div>

`diting-cookie-sync` copies cookies for a site you name from your local Chromium
profile into a fresh [Diting](https://github.com/yinnho/diting) session. You log
in normally in your browser; Diting gets a temporary, disposable session for
that one site. It is a CLI and an MCP stdio server in one Rust binary.

## Security first

Cookies are bearer credentials. A session cookie can let its holder act as you
without your password or 2FA.

- **1Password, `1passwordusercontent.com`, and `agilebits.com` are hard-blocked.**
  They cannot be exported even if requested.
- Only domains you explicitly name are exported. There is no "sync all" mode.
- Cookie values are never printed, logged, or written to disk by this tool. A
  temporary headless Chromium decrypts them in memory and the temporary profile
  is deleted.
- The sync is one-way and a snapshot. Logging out of Chromium does not revoke the
  Diting copy; sessions expire on their own.
- Diting should stay bound to `127.0.0.1`. Do not expose its port.
- Do not sync email, banking, admin, or password-manager sessions.

See [SECURITY.md](SECURITY.md) for the full model.

## Install

Requirements:

- [Diting](https://github.com/yinnho/diting) reachable at
  `http://127.0.0.1:8089`
- A Chromium-family browser with a cookie database (ungoogled Chromium, Chromium,
  Chrome, Brave, or Edge)
- Rust 1.89+ to build from source

Build and install:

```sh
cargo install --git https://github.com/hongkongkiwi-ai-lab/diting-cookie-sync --locked
```

Or from a clone:

```sh
cargo build --release --locked
./target/release/diting-cookie-sync --help
```

Start Diting with private-network access if you need localhost/LAN sessions:

```sh
DITING_BIND=127.0.0.1:8089 DITING_ALLOW_PRIVATE_NETWORK=1 diting
```

Without `DITING_ALLOW_PRIVATE_NETWORK=1`, Diting keeps the cookies but refuses to
navigate to a private IP.

## Use

```sh
# Sync one site
diting-cookie-sync sync github.com

# Inspect first, create no session
diting-cookie-sync sync --dry-run figma.com

# Use the local profile or binary explicitly
diting-cookie-sync sync --profile ~/Library/Application\ Support/Chromium/Default github.com

# Local test
diting-cookie-sync sync --url http://127.0.0.1:8787/ 127.0.0.1

# What is in the profile? Metadata only, no cookie values.
diting-cookie-sync list

# Does everything resolve?
diting-cookie-sync doctor

# Create a config file
diting-cookie-sync config --init
```

Example output:

```text
github.com: 6 cookies (_gh_sess, _octo, logged_in, ...)
  -> Diting session s_1 for https://github.com/ (verified)
```

Use the `session_id` with Diting's HTTP API or the `diting_session_*` MCP tools.
Each run creates a new session; sessions are temporary by design.

`--json` emits a machine-readable result for scripts.

## MCP

Add the server to your MCP client. Generic stdio configuration:

```json
{
  "mcpServers": {
    "diting-cookie-sync": {
      "command": "diting-cookie-sync",
      "args": ["mcp"]
    }
  }
}
```

OpenCode-style local MCP entry:

```json
{
  "mcp": {
    "diting-cookie-sync": {
      "type": "local",
      "command": ["diting-cookie-sync", "mcp"],
      "enabled": true
    }
  }
}
```

The MCP server exposes:

| Tool | Purpose |
| --- | --- |
| `check_status` | Diting reachability, Chromium/profile paths, blocklist |
| `sync_cookies` | Export one named domain and create a Diting session |
| `list_cookie_domains` | Cookie domain/count metadata, no values |

The server instructions tell agents to check status first and to never sync
1Password. `list_cookie_domains` reveals browsing destinations to the caller, so
it is opt-in.

## How it works

1. Opens the profile's `Cookies` database read-only and copies it with SQLite's
   online backup API.
2. Copies `Local State` into a temporary user-data directory.
3. Launches headless Chromium on that copy. Chromium itself decrypts cookies
   using the platform key (Keychain on macOS, libsecret on Linux, DPAPI on
   Windows).
4. Navigates to the requested landing URL and reads cookies over the Chrome
   DevTools Protocol.
5. Filters to the requested domain and its parent-domain cookies, drops blocked
   domains, and de-duplicates.
6. Creates a Diting session with the cookies injected before navigation.
7. Verifies the cookie names via Diting's metadata endpoint, then kills Chromium
   and deletes the temporary profile.

The tool never asks for your browser password, Keychain password, or vault
password. It never reads Chromium's encryption key directly.

## Configuration

Default path:

- macOS: `~/Library/Application Support/diting-cookie-sync/config.toml`
- Linux: `${XDG_CONFIG_HOME:-~/.config}/diting-cookie-sync/config.toml`
- Windows: `%APPDATA%\diting-cookie-sync\config.toml`

```toml
diting_url = "http://127.0.0.1:8089"
# chromium_binary = "/Applications/Chromium.app/Contents/MacOS/Chromium"
# chromium_profile = "/Users/you/Library/Application Support/Chromium/Default"
blocked_domains = ["intranet.example", "bank.example"]
navigation_wait_ms = 900
chromium_timeout_secs = 15
```

Environment overrides: `DITING_URL`, `CHROMIUM_BIN`, `CHROMIUM_PROFILE`,
`DITING_COOKIE_SYNC_CONFIG`.

The hard blocklist cannot be disabled. Extra blocked domains are additive.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all --locked
cargo build --release --locked
```

Or with `just`: `just check`.

The repository includes an installable agent skill in [SKILL.md](SKILL.md).
Releases are built for macOS (arm64/x86_64), Linux (x86_64/arm64), and Windows
(x86_64).

## License

MIT. Not affiliated with Diting, Chromium, Google, or 1Password.
