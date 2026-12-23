#!/usr/bin/env bash
# Builds "Rust Vault.app" and a .dmg into dist/.
#   apps/macos/build.sh
# Needs Xcode command-line tools (swiftc) and Rust. The app is ad-hoc signed: on another Mac,
# open it the first time with right-click > Open (it is not notarized).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
HERE="$ROOT/apps/macos"
DIST="$ROOT/dist"
APP="$DIST/Rust Vault.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
ARCH="$(uname -m)"
command -v cargo >/dev/null || PATH="$(dirname "$(rustup which cargo)"):$PATH"

echo "• engine (rust-vault $VERSION, $ARCH)"
( cd "$ROOT" && npm --prefix editor run build --silent >/dev/null 2>&1 && cargo build --release --quiet 2>/dev/null )

echo "• app bundle"
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
swiftc -O -target "$ARCH-apple-macos12.0" -o "$APP/Contents/MacOS/Rust Vault" "$HERE/RustVault.swift" 2>&1 | grep -v "^$" || true
[ -x "$APP/Contents/MacOS/Rust Vault" ] || { echo "swiftc failed"; exit 1; }
cp "$ROOT/target/release/rust-vault" "$APP/Contents/MacOS/rust-vault"
strip -x "$APP/Contents/MacOS/rust-vault" 2>/dev/null || true
cp "$ROOT/assets/logo.svg" "$APP/Contents/Resources/logo.svg"

echo "• icon"
ICONSET="$(mktemp -d)/AppIcon.iconset"; mkdir -p "$ICONSET"
TMPPNG="$(mktemp -d)"
qlmanage -t -s 1024 -o "$TMPPNG" "$ROOT/assets/logo.svg" >/dev/null 2>&1
BASE="$TMPPNG/logo.svg.png"
for s in 16 32 64 128 256 512 1024; do sips -z $s $s "$BASE" --out "$TMPPNG/$s.png" >/dev/null; done
for s in 16 32 128 256 512; do
  cp "$TMPPNG/$s.png" "$ICONSET/icon_${s}x${s}.png"
  cp "$TMPPNG/$((s*2)).png" "$ICONSET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Rust Vault</string>
  <key>CFBundleDisplayName</key><string>Rust Vault</string>
  <key>CFBundleIdentifier</key><string>io.github.sandeep332005.rustvault</string>
  <key>CFBundleExecutable</key><string>Rust Vault</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT License · github.com/Sandeep332005/rust-vault</string>
  <key>NSMicrophoneUsageDescription</key><string>The Audio recorder records voice notes into your vault.</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
PLIST

echo "• sign (ad-hoc)"
codesign --force --deep --sign - "$APP" >/dev/null 2>&1

echo "• disk image"
DMG="$DIST/Rust-Vault-$VERSION-macOS-$ARCH.dmg"
STAGE="$(mktemp -d)"; cp -R "$APP" "$STAGE/"; ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"; hdiutil create -quiet -volname "Rust Vault" -srcfolder "$STAGE" -ov -format UDZO "$DMG"

echo
printf '%s  %s\n' "$(du -sh "$APP" | cut -f1)" "$APP"
printf '%s  %s\n' "$(du -sh "$DMG" | cut -f1)" "$DMG"
