#!/usr/bin/env bash
# Runs every test: Rust unit tests, editor unit tests and the browser suites (jsdom).
# Each browser suite gets a fresh copy of tests/fixtures/vault served on port $RV_TEST_PORT.
#   tests/run.sh            everything
#   tests/run.sh tab-drag   only the browser suites whose names contain "tab-drag"
# Needs: Rust (cargo), Node 20+, and jsdom (npm i -D jsdom in editor/, or JSDOM_PATH=/path/to/jsdom).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${RV_TEST_PORT:-3077}"
ONLY="${1:-}"
TMP="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/rv-tests.XXXXXX")" && pwd -P)"   # resolved: the server reports real paths
export RV_TEST_TMP="$TMP" RV_TEST_VAULT="$TMP/vtest/"   # suites expect the vault to be named "vtest"
PASS=0; FAIL=0; FAILED=()
SERVER=""
green() { printf '\033[32m%s\033[0m' "$1"; }; red() { printf '\033[31m%s\033[0m' "$1"; }
cleanup() { [ -n "$SERVER" ] && { kill "$SERVER" 2>/dev/null; wait "$SERVER" 2>/dev/null; }; rm -rf "$TMP" "${TMPDIR:-/tmp}/rust-vault-sandbox-$PORT"; }
trap cleanup EXIT
# GNU timeout when present (coreutils), otherwise run without a limit.
tmo() { if command -v timeout >/dev/null; then timeout "$@"; else shift; "$@"; fi; }
result() { # name, ok(0/1)
  if [ "$2" = 0 ]; then PASS=$((PASS+1)); printf '  %-24s %s\n' "$1" "$(green pass)"; else FAIL=$((FAIL+1)); FAILED+=("$1"); printf '  %-24s %s\n' "$1" "$(red FAIL)"; fi
}

# jsdom: from editor/node_modules, or JSDOM_PATH
if [ -z "${JSDOM_PATH:-}" ] && [ -d "$ROOT/editor/node_modules/jsdom" ]; then JSDOM_PATH="$ROOT/editor/node_modules/jsdom"; fi
if [ -z "${JSDOM_PATH:-}" ]; then echo "jsdom not found: run 'npm i -D jsdom' in editor/ or set JSDOM_PATH" >&2; exit 2; fi
export JSDOM_PATH
[ -e "$ROOT/editor/node_modules/jsdom" ] || ln -s "$JSDOM_PATH" "$ROOT/editor/node_modules/jsdom"

# cargo from PATH, or from rustup when only rustup is on PATH
command -v cargo >/dev/null || { command -v rustup >/dev/null && PATH="$(dirname "$(rustup which cargo)"):$PATH"; }
echo "Building…"
( cd "$ROOT" && npm --prefix editor run build --silent && cargo build --release --quiet ) >"$TMP/build.log" 2>&1 || { cat "$TMP/build.log"; red "build failed"; echo; exit 1; }
BIN="$ROOT/target/release/rust-vault"
if lsof -nP -iTCP:"$PORT" -sTCP:LISTEN >/dev/null 2>&1; then echo "Port $PORT is in use: set RV_TEST_PORT" >&2; exit 2; fi

if [ -z "$ONLY" ]; then
  echo "Rust unit tests"
  ( cd "$ROOT" && cargo test --release --lib --quiet >"$TMP/cargo.log" 2>&1 ); r=$?
  result "cargo test" $r; [ $r = 0 ] || tail -20 "$TMP/cargo.log"
  echo "Editor unit tests"
  for t in "$ROOT"/editor/test/*.test.mjs; do
    n="$(basename "$t" .test.mjs)"
    ( cd "$ROOT/editor" && ./node_modules/.bin/esbuild "$t" --bundle --platform=node --format=esm --external:jsdom --outfile="$ROOT/editor/test/.out.mjs" --log-level=error && node test/.out.mjs ) >"$TMP/$n.log" 2>&1
    grep -q "all passed" "$TMP/$n.log"; r=$?; result "$n" $r; [ $r = 0 ] || tail -8 "$TMP/$n.log"
  done
  rm -f "$ROOT/editor/test/.out.mjs"
fi

start_server() { # extra fixture dir (optional)
  [ -n "$SERVER" ] && { kill "$SERVER" 2>/dev/null; wait "$SERVER" 2>/dev/null; }
  rm -rf "$TMP/vtest" "$TMP/otherv" "$TMP/New Vault" "$(dirname "$TMP")/evil"
  cp -R "$ROOT/tests/fixtures/vault" "$TMP/vtest"
  [ -n "${1:-}" ] && cp -R "$ROOT/tests/fixtures/$1/." "$TMP/vtest/"
  mkdir -p "$TMP/vtest/projects/empty-sub" "$TMP/otherv"; echo "# Other" > "$TMP/otherv/Other.md"
  "$BIN" --vault "$TMP/vtest" web --port "$PORT" >"$TMP/server.log" 2>&1 & SERVER=$!
  for _ in $(seq 50); do curl -sf "localhost:$PORT/" -o "$TMP/page.html" && return 0; sleep 0.1; done
  echo "server did not start"; cat "$TMP/server.log"; return 1
}
run_suite() { # name, page variant, extra fixture, extra args…
  local name="$1" variant="$2" extra="$3"; shift 3
  start_server "$extra" || { result "$name" 1; return; }
  node "$ROOT/tests/web/build-page.js" "$TMP/page.html" "$ROOT/assets" "$TMP/test.html" "$variant"
  local log="$TMP/$name.log"
  ( cd "$TMP" && tmo 240 node "$ROOT/tests/web/$name.test.js" "$TMP/test.html" "$@" ) >"$log" 2>&1
  check "$name" "$log"
}
check() { # A suite passes when it says "all passed" or "errors: none", and reports no FAIL line.
  if grep -qE "^FAIL|FAILED|^Error|TypeError" "$2" || ! grep -qE "all passed|^errors: none" "$2"; then
    result "$1" 1; grep -E "^FAIL|Error|errors:" "$2" | head -8
  else result "$1" 0; fi
}

echo "Browser suites (jsdom, port $PORT)"
for f in "$ROOT"/tests/web/*.test.js; do
  name="$(basename "$f" .test.js)"
  [ -n "$ONLY" ] && [[ "$name" != *"$ONLY"* ]] && continue
  case "$name" in
    map) run_suite map map map ;;
    graph-inspector) run_suite graph-inspector hook "" ;;
    stitch-and-sandbox)
      run_suite stitch-and-sandbox plain ""
      # Second phase: the first left the server in the sandbox vault.
      ( cd "$TMP" && tmo 240 node "$f" "$TMP/test.html" sandbox ) >"$TMP/sandbox.log" 2>&1
      check "stitch-and-sandbox (sandbox)" "$TMP/sandbox.log" ;;
    interaction)
      run_suite interaction plain ""
      start_server && node "$ROOT/tests/web/build-page.js" "$TMP/page.html" "$ROOT/assets" "$TMP/test.html" plain
      ( cd "$TMP" && tmo 240 node "$f" "$TMP/test.html" "$ROOT/tests/web/lived-in.json" ) >"$TMP/lived.log" 2>&1
      check "interaction (lived-in)" "$TMP/lived.log" ;;
    *) run_suite "$name" plain "" ;;
  esac
done

echo
if [ $FAIL = 0 ]; then green "All $PASS passed"; echo; else red "$FAIL failed: ${FAILED[*]}"; echo " ($PASS passed)"; exit 1; fi
