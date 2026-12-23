#!/usr/bin/env bash
# Runs every test via Rust: unit tests (incl. live_parse) + headless Chrome CDP integration suites.
#   tests/run.sh            everything
#   tests/run.sh web_bases  only the integration test binary matching "web_bases"
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ONLY="${1:-}"
command -v cargo >/dev/null || { command -v rustup >/dev/null && export PATH="$(dirname "$(rustup which cargo)"):$PATH"; }
cd "$ROOT"

echo "Building release binary…"
cargo build --release --quiet

echo "Rust unit tests"
cargo test --lib --quiet

if [ -n "$ONLY" ]; then
  echo "Integration suite: $ONLY"
  cargo test --test "$ONLY" -- --test-threads=1
else
  echo "Browser integration suites (headless Chrome via Rust CDP)"
  for t in web_core web_bases web_workspace web_features web_plugins; do
    echo "→ $t"
    cargo test --test "$t" -- --test-threads=1
  done
fi
echo "All tests passed."
