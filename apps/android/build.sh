#!/usr/bin/env bash
# Builds Rust Vault for Android (arm64) into dist/Rust-Vault-<ver>-android-arm64.apk.
# Needs the Android SDK (platform 36, build-tools, NDK) and Rust's aarch64-linux-android
# target. No Gradle: the app is one Java file, built with the SDK's own tools.
#
# Signing: uses $RV_KEYSTORE / $RV_KEYSTORE_PASS_FILE, or makes a local key in
# ~/.android/rustvault.keystore the first time. Keep that key: updates must be signed with it.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
APP="$ROOT/apps/android"
SDK="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
PLATFORM="$SDK/platforms/android-36/android.jar"
BT="$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)"
NDK="$(ls -d "$SDK"/ndk/* | sort -V | tail -1)"
TC="$(ls -d "$NDK"/toolchains/llvm/prebuilt/*)"
API=26
VER="$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
OUT="$ROOT/dist/android"; APK="$ROOT/dist/Rust-Vault-$VER-android-arm64.apk"
rm -rf "$OUT" && mkdir -p "$OUT"/{res,gen,classes,dex,apk/lib/arm64-v8a}

echo "· engine (aarch64-linux-android)"
CARGO="$(command -v cargo || rustup which cargo)"
( cd "$ROOT" && npm --prefix editor run -s build >/dev/null &&
  PATH="$(dirname "$CARGO"):$PATH" \
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TC/bin/aarch64-linux-android$API-clang" \
  CC_aarch64_linux_android="$TC/bin/aarch64-linux-android$API-clang" \
  AR_aarch64_linux_android="$TC/bin/llvm-ar" \
  "$CARGO" build -q --release --target aarch64-linux-android --bin rust-vault )
"$TC/bin/llvm-strip" -o "$OUT/apk/lib/arm64-v8a/librustvault.so" "$ROOT/target/aarch64-linux-android/release/rust-vault"

echo "· icon"
mkdir -p "$OUT/resin/mipmap-xxxhdpi"
cp -R "$APP/res/." "$OUT/resin/"
TMPI="$(mktemp -d)"
qlmanage -t -s 512 -o "$TMPI" "$ROOT/assets/logo.svg" >/dev/null 2>&1
sips -z 192 192 "$TMPI/logo.svg.png" --out "$OUT/resin/mipmap-xxxhdpi/ic_launcher.png" >/dev/null
rm -rf "$TMPI"

echo "· resources"
"$BT/aapt2" compile --dir "$OUT/resin" -o "$OUT/res/res.zip"
"$BT/aapt2" link -o "$OUT/base.apk" -I "$PLATFORM" --manifest "$APP/AndroidManifest.xml" \
  --java "$OUT/gen" --min-sdk-version $API --target-sdk-version 36 \
  --version-name "$VER" "$OUT/res/res.zip"

echo "· java"
javac -nowarn -Xlint:-options --release 11 -classpath "$PLATFORM" -d "$OUT/classes" \
  $(find "$APP/src" "$OUT/gen" -name '*.java') 2>&1 | grep -v '^Note:' || true
"$BT/d8" --release --min-api $API --lib "$PLATFORM" --output "$OUT/dex" $(find "$OUT/classes" -name '*.class')

echo "· package"
cp "$OUT/base.apk" "$OUT/unsigned.apk"
( cd "$OUT/dex" && zip -q -j "$OUT/unsigned.apk" classes.dex )
( cd "$OUT/apk" && zip -q -r "$OUT/unsigned.apk" lib )
"$BT/zipalign" -f -P 16 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"

KS="${RV_KEYSTORE:-$HOME/.android/rustvault.keystore}"
PASSF="${RV_KEYSTORE_PASS_FILE:-$KS.pass}"
if [ ! -f "$KS" ]; then
  echo "· new signing key → $KS"
  mkdir -p "$(dirname "$KS")"
  ( umask 077; openssl rand -hex 16 > "$PASSF" )
  keytool -genkeypair -keystore "$KS" -storepass:file "$PASSF" -keypass:file "$PASSF" \
    -alias rustvault -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Rust Vault" >/dev/null 2>&1
fi
"$BT/apksigner" sign --ks "$KS" --ks-pass "file:$PASSF" --ks-key-alias rustvault --out "$APK" "$OUT/aligned.apk"
"$BT/apksigner" verify "$APK" 2>&1 | grep -v "^WARNING" || true
echo "apk → $APK ($(du -h "$APK" | cut -f1))"
