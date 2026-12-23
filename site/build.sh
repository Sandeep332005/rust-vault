#!/usr/bin/env bash
# Assembles the website into dist/site (what GitHub Pages serves): the page plus the logo,
# fonts and screenshots it uses, copied from the repo so there is one source for each.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/dist/site}"
rm -rf "$OUT" && mkdir -p "$OUT/img" "$OUT/fonts"
if [ -x "$ROOT/target/release/rust-vault" ]; then
  "$ROOT/target/release/rust-vault" build-site --output "$OUT/index.html"
else
  cp "$ROOT/site/index.html" "$OUT/"
fi
cp "$ROOT/assets/logo.svg" "$OUT/logo.svg"
cp "$ROOT"/assets/fonts/{space-grotesk,newsreader,newsreader-italic,space-mono}.woff2 "$OUT/fonts/"
cp "$ROOT"/docs/screenshots/{workspace-dark.jpg,workspace-light.jpg,live-preview.png,graph.jpg,bases.jpg} "$OUT/img/"
cp "$ROOT/docs/social/card.png" "$OUT/img/social-card.png"
touch "$OUT/.nojekyll"
echo "site → $OUT ($(du -sh "$OUT" | cut -f1))"
