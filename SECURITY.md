# Security policy

## Supported versions

Only the latest release receives security fixes.

## Reporting

Use GitHub's private vulnerability reporting on this repository. Do not open a
public issue containing cookie values, session tokens, profile paths, or other
personal data.

## Threat model

`cookie-bridge` handles browser session cookies. It is designed around
these boundaries:

- **Only named domains.** There is no bulk export. The CLI requires at least one
  domain; the MCP tool takes exactly one.
- **Hard blocklist.** `1password.com`, `1passwordusercontent.com`, and
  `agilebits.com` are always excluded, including subdomains. Extra blocked
  domains can be added to config, but the hard list cannot be removed.
- **No plaintext persistence.** Chromium decrypts cookies in a temporary
  headless profile. Cookie values are passed in memory to Diting's session
  creation call and are never printed or written by this tool.
- **No encryption-key access.** The tool never reads macOS Keychain entries,
  Linux keyrings, or Windows DPAPI blobs directly.
- **One-way, temporary sync.** Sessions are disposable snapshots. Logging out of
  Chromium does not revoke the Diting copy.
- **Local Diting.** Diting is expected to listen on `127.0.0.1`. Exposing port
  8089 to an untrusted network is outside the supported configuration.
- **Profile backups.** Chromium and Firefox profile writes require the browser
  to be closed and create a timestamped backup of the cookie database. Firefox
  stores cookie values in plaintext in `cookies.sqlite`.
- **Safari is read-only.** The source reads `Cookies.binarycookies`; macOS may
  require Full Disk Access. Safari writes are not supported.
- **Live CDP targets.** Built-in app browsers are written through a DevTools
  port the user enables with `--remote-debugging-port`. Keep that port bound to
  `127.0.0.1`; anyone who can reach it can read or change the app's session.
  Live writes have no profile backup and depend on the app's session lifetime.

## User responsibilities

- Do not sync email, banking, admin, password-manager, or other high-value
  accounts into an agent-controlled browser.
- Treat every synced domain as a credential grant to the agent using that
  session.
- Keep Diting and this tool updated.
- Use a separate test account where possible.

## Out of scope

- Websites' own cookie policies, CSRF protections, or session lifetimes.
- Malicious Diting or Chromium builds. Install both from trusted sources.
- Network interception of a Diting instance that the user has exposed.
