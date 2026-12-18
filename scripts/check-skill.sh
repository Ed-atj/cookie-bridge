#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
# Resolve the Node installation before switching away from a user-managed HOME.
node_bin=$(node -p 'require("node:path").dirname(process.execPath)')
export PATH="$node_bin:$PATH"
test_home=$(mktemp -d)
trap 'rm -rf "$test_home"' EXIT
export HOME="$test_home" CODEX_HOME="$test_home/.codex" XDG_CONFIG_HOME="$test_home/.config"
npx --yes skills@1.11.0 add . --skill cookie-bridge -g -a codex -y --no-config --no-telemetry
installed="$HOME/.agents/skills/cookie-bridge"
cmp skills/cookie-bridge/SKILL.md "$installed/SKILL.md"
test ! -e "$installed/Cargo.toml"
