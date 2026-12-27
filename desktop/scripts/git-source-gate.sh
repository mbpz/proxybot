#!/bin/sh
# PB2-D1-gate / MIN-47: reproducible clean Rune git URL+rev source gate.
#
# Usage: desktop/scripts/git-source-gate.sh [WORK_DIR] [PROXY_URL]
#   WORK_DIR   default /tmp/pb2-d1-rune-gate
#   PROXY_URL  default $HTTPS_PROXY, else http://127.0.0.1:7897
#
# What it does (all inside WORK_DIR; nothing in the repo is modified):
#   1. Creates an isolated CARGO_HOME. Only the crates.io registry cache is seeded
#      from ~/.cargo/registry (speed); ~/.cargo/git is NOT copied so Rune is
#      fetched from https://github.com/anomalyco/rune at rev fe9b5cfd... .
#   2. Copies desktop/Cargo.git.toml to WORK/build/Cargo.toml (Rune git-only,
#      allowed local proxybot-core/engine path deps), copies src/ and the
#      crates/proxybot-{core,engine} path sources to WORK/crates, and generates
#      a real git+https Cargo.lock with
#      `cargo generate-lockfile -vv` (never reuses desktop/Cargo.lock).
#   3. Runs `cargo check --locked` with RUNE_BUILD_REV and
#      RUNE_DYLIB_ABI_FINGERPRINT unset.
#   4. Verifies the lock has exactly the pinned git source for the 50 Rune git
#      packages (49 rune* + procwatch), no /tmp path, and that the real
#      rune-preview build script emitted RUNE_BUILD_REV=<rev> +
#      RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled (not local-spike-fixture).
#   5. Verifies the Cargo git checkout is at the rev with no tracked edits.
#
# Failure is printed and non-zero; never turn a failed fetch into PASS.
# Resumable strategy: the Rust git/HTTP fetch is retried in a loop with
# CARGO_NET_RETRY/CARGO_HTTP_TIMEOUT; the cargo git db and registry cache stay
# in WORK/cargo-home so a later re-run reuses completed work. rustup/toolchain
# installation is a separate gate (`windows-target-gate.sh`).
set -eu

DESKTOP=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
REPO=$(CDPATH= cd -- "$DESKTOP/.." && pwd)
WORK=${1:-/tmp/pb2-d1-rune-gate}
PROXY_URL=${2:-${HTTPS_PROXY:-http://127.0.0.1:7897}}
REV=fe9b5cfd5409a32d66958d3ecad4645197ae2c75
RUNE_URL=https://github.com/anomalyco/rune
CARGO_HOME="$WORK/cargo-home"
TARGET_DIR="$WORK/target"
GIT_CONFIG="$WORK/gitconfig"
SEED_REGISTRY="${CARGO_SEED_HOME:-$HOME/.cargo}/registry"

mkdir -p "$CARGO_HOME" "$TARGET_DIR"
if [ -d "$SEED_REGISTRY" ] && [ ! -d "$CARGO_HOME/registry" ]; then
  echo "seeding crates.io registry cache: $SEED_REGISTRY -> $CARGO_HOME/registry"
  cp -a "$SEED_REGISTRY" "$CARGO_HOME/registry"
fi
if [ -d "$CARGO_HOME/git" ]; then
  echo "NOTE: $CARGO_HOME/git already exists; reusing its cargo git db for this attempt"
fi

cat > "$GIT_CONFIG" <<EOF
[http]
	proxy = $PROXY_URL
	version = HTTP/1.1
	postBuffer = 524288000
[core]
	compression = 0
EOF
cat > "$CARGO_HOME/config.toml" <<'EOF'
[net]
git-fetch-with-cli = true
retry = 3

[http]
timeout = 600
EOF

rm -rf "$WORK/build"
mkdir -p "$WORK/build"
cp "$DESKTOP/Cargo.git.toml" "$WORK/build/Cargo.toml"
cp -a "$DESKTOP/src" "$WORK/build/src"
rm -rf "$WORK/crates"
mkdir -p "$WORK/crates"
cp -a "$REPO/crates/proxybot-core" "$WORK/crates/proxybot-core"
cp -a "$REPO/crates/proxybot-engine" "$WORK/crates/proxybot-engine"
[ ! -e "$WORK/build/Cargo.lock" ] || { echo "refusing to reuse an existing lock"; exit 2; }

run_cargo() {
  # explicit unset: never let a fake revision/fingerprint mask a missing build.rs
  env -u RUNE_BUILD_REV -u RUNE_DYLIB_ABI_FINGERPRINT \
    CARGO_HOME="$CARGO_HOME" CARGO_TARGET_DIR="$TARGET_DIR" \
    GIT_CONFIG_GLOBAL="$GIT_CONFIG" CARGO_NET_GIT_FETCH_WITH_CLI=true \
    HTTPS_PROXY="$PROXY_URL" HTTP_PROXY="$PROXY_URL" \
    https_proxy="$PROXY_URL" http_proxy="$PROXY_URL" \
    CARGO_HTTP_TIMEOUT=600 CARGO_NET_RETRY=3 \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 "$@"
}

echo "== cargo generate-lockfile (clean git source) =="
cd "$WORK/build"
attempt=1
while :; do
  if run_cargo cargo generate-lockfile -vv > "$WORK/git-source-generate.log" 2>&1; then
    echo "generate-lockfile ok (attempt $attempt)"
    break
  fi
  echo "generate-lockfile attempt $attempt failed; see $WORK/git-source-generate.log"
  if [ "$attempt" -ge 5 ]; then
    echo "git-source lock generation FAILED after $attempt attempts; gate stays OPEN"
    tail -20 "$WORK/git-source-generate.log" >&2 || true
    exit 1
  fi
  attempt=$((attempt + 1))
  sleep 5
done

echo "== verify lock source / no local path =="
python3 - "$WORK/build/Cargo.lock" "$REV" "$RUNE_URL" <<'PY'
import sys, tomllib
lock = tomllib.load(open(sys.argv[1], "rb"))
rev, url = sys.argv[2], sys.argv[3]
pkgs = lock["package"]
gits = [p for p in pkgs if p.get("source", "").startswith("git+")]
expected = f"git+{url}?rev={rev}#{rev}"
bad = [f"{p['name']}: {p.get('source')}" for p in gits if p.get("source") != expected]
assert not bad, f"unexpected git source: {bad[:5]}"
rune_or_companion = [p for p in pkgs if p["name"] == "rune" or p["name"].startswith("rune-") or p["name"] == "procwatch"]
assert len(gits) == 50, f"expected 50 Rune git packages, got {len(gits)}"
assert all(p.get("source") == expected for p in rune_or_companion), "a Rune package is not git-sourced"
assert all(p["name"] in {q["name"] for q in gits} for p in rune_or_companion)
local = {p["name"] for p in pkgs if "source" not in p}
assert local == {"proxybot-desktop-spike", "proxybot-core", "proxybot-engine"}, f"unexpected local packages: {local}"
raw = open(sys.argv[1], "rb").read()
assert b"/tmp/rune" not in raw and b'path = "' not in raw, "local /tmp path leaked into lock"
if any("psychoscript" == p["name"] for p in pkgs):
    raise SystemExit("unexpected optional psychoscript package")
print(f"lock ok: {len(pkgs)} packages, {len(gits)} Rune git packages from pinned rev, allowed local proxybot-core/engine entries")
PY

echo "== cargo check --locked (clean git source, real build.rs) =="
if ! run_cargo cargo check --locked > "$WORK/git-source-check.log" 2>&1; then
  echo "git-source cargo check FAILED; gate stays OPEN"
  tail -20 "$WORK/git-source-check.log" >&2 || true
  exit 1
fi

CHECKOUT=$(find "$CARGO_HOME/git/checkouts" -mindepth 2 -maxdepth 2 -type d | head -n 1)
if [ -z "$CHECKOUT" ] || [ ! -d "$CHECKOUT/.git" ]; then
  echo "no Cargo git checkout with .git found under $CARGO_HOME/git/checkouts" >&2
  exit 1
fi
if [ "$(git -C "$CHECKOUT" rev-parse HEAD)" != "$REV" ]; then
  echo "cargo git checkout HEAD is not the pinned rev" >&2
  exit 1
fi
if [ -n "$(git -C "$CHECKOUT" status --porcelain --untracked-files=no)" ]; then
  echo "cargo git checkout has tracked modifications" >&2
  git -C "$CHECKOUT" status --short >&2
  exit 1
fi
BUILD_OUTPUT=$(grep -R -l "cargo::rustc-env=RUNE_BUILD_REV=$REV" "$TARGET_DIR/debug/build/rune-preview" 2>/dev/null | head -n 1 || true)
if [ -z "$BUILD_OUTPUT" ]; then
  echo "rune-preview build script did not emit RUNE_BUILD_REV=$REV (gate OPEN)" >&2
  exit 1
fi
if ! grep -q "cargo::rustc-env=RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled" "$BUILD_OUTPUT"; then
  echo "rune-preview real build.rs fingerprint output missing (gate OPEN)" >&2
  exit 1
fi
if grep -q "local-spike-fixture" "$BUILD_OUTPUT"; then
  echo "local-spike-fixture fingerprint leaked into build output" >&2
  exit 1
fi
printf "%s\n" "checkout=$CHECKOUT" "build_script_output=$BUILD_OUTPUT" > "$WORK/git-source-build-proof.txt"
echo "GIT-SOURCE GATE PASS: $CHECKOUT"
echo "  lock: $WORK/build/Cargo.lock"
echo "  build script output: $BUILD_OUTPUT"
