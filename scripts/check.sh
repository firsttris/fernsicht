#!/usr/bin/env bash
# Everything CI checks that runs on a machine without a GPU, in one go:
# green here before every push (CLAUDE.md). Stops at the first failure.
# The shell scripts are checked when shellcheck is installed (or given as
# SHELLCHECK); --quick leaves out the end-to-end and browser tests.
set -euo pipefail
cd "$(dirname "$0")/.."
quick=false
[[ "${1:-}" == "--quick" ]] && quick=true

step() { printf '\n── %s\n' "$*"; }

step "Rust: format and clippy"
cargo fmt --all --check
cargo fmt --manifest-path fuzz/Cargo.toml --check
cargo clippy --workspace --all-targets -- -D warnings
# The client's window (CI builds it with --all-features).
cargo clippy -p fernsicht-client --all-targets --features window -- -D warnings

step "Rust: tests"
# The client's window: its toolbar and panels.
cargo test -p fernsicht-render --lib --features window
cargo test -p fernsicht-client --bins --features window
if $quick; then
    cargo test --workspace --exclude fernsicht-e2e
else
    cargo test --workspace
fi
PROPTEST_CASES=1024 cargo test --workspace --test properties

step "Web: format and lint (Biome), types, tests, build"
bun run check
bun run typecheck
bun run test
bun run build
if ! $quick; then
    FERNSICHT_UI_BUILT=1 bun run test:e2e
fi

step "Desktop app: format, clippy, tests (and the generated TypeScript)"
(
    cd apps/desktop
    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
)

shellcheck=${SHELLCHECK:-$(command -v shellcheck || true)}
if [[ -n "$shellcheck" ]]; then
    step "Shell scripts"
    "$shellcheck" packaging/*.sh scripts/*.sh dev/*.sh dev/runner/*.sh
fi
step "Documentation website"
(
    cd website
    bun install --frozen-lockfile
    bun run build
    bun run typecheck
    bun run check:dist
)
step "All green"
