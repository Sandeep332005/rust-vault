#!/bin/sh
# Starts Rust Vault and opens it in your browser. Press Ctrl+C to stop it.
# Your notes live in ~/Documents/Rust Vault (or the folder in RUST_VAULT_DIR).
here="$(cd "$(dirname "$0")" && pwd)"
docs="$(xdg-user-dir DOCUMENTS 2>/dev/null || echo "$HOME/Documents")"
vault="${RUST_VAULT_DIR:-$docs/Rust Vault}"
if [ ! -d "$vault" ]; then
  mkdir -p "$vault" && "$here/rust-vault" --vault "$vault" init
fi
exec "$here/rust-vault" --vault "$vault" web --open "$@"
