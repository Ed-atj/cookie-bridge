set shell := ["bash", "-uc"]
set dotenv-load := false

# Run the full check suite.
default: check

# Format check, clippy, and tests.
check: fmt-check clippy test

# Format the source.
fmt:
    cargo fmt --all

# Check formatting without writing.
fmt-check:
    cargo fmt --all -- --check

# Lint every target; warnings are errors.
clippy:
    cargo clippy --all-targets --locked -- -D warnings

# Run the test suite.
test:
    cargo test --all --locked

# Audit dependencies for known vulnerabilities.
audit:
    @if command -v cargo-audit >/dev/null 2>&1; then cargo audit; else echo "cargo-audit is not installed; skipping (cargo install cargo-audit)"; fi

# Build the API documentation.
doc:
    cargo doc --no-deps --locked

# Build the debug binary.
build:
    cargo build --locked

# Build the release binary.
release:
    cargo build --release --locked

# Install the current checkout.
install:
    cargo install --path . --locked

# Exercise the skills CLI in a temporary home (requires Node and npm).
check-skill:
    bash scripts/check-skill.sh

# Lint GitHub Actions workflows and the skill smoke test.
check-workflows:
    actionlint
    shellcheck scripts/check-skill.sh
