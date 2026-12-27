#!/bin/sh
# PB2-D1-gate / MIN-47: reproducible Windows x64 target precheck.
#
# Usage: desktop/scripts/windows-target-gate.sh [WORK_DIR] [PROXY_URL]
# Run desktop/scripts/git-source-gate.sh first to create WORK/build (git-source
# Cargo.toml + Cargo.lock) and WORK/cargo-home.
#
# Installs an isolated rustup (not the system Rust) with minimal profile
# 1.100.1 + x86_64-pc-windows-msvc into WORK/rustup-home. The rustup-init and
# component downloads use a resumable curl loop for rustup-init and retry on
# error; the install directory is reused on later runs. Then:
#   * cargo check --locked --target x86_64-pc-windows-msvc (desktop git-source build)
#   * cargo check --locked --target x86_64-pc-windows-msvc (crates/proxybot-core)
#   * cargo tree --locked --target ... for both
# This is a compile check only: no Windows runtime/window evidence is claimed.
set -eu

DESKTOP=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
REPO=$(CDPATH= cd -- "$DESKTOP/.." && pwd)
WORK=${1:-/tmp/pb2-d1-rune-gate}
PROXY_URL=${2:-${HTTPS_PROXY:-http://127.0.0.1:7897}}
TARGET=x86_64-pc-windows-msvc
TOOLCHAIN=1.100.1-aarch64-apple-darwin
RUSTUP_HOME="$WORK/rustup-home"
RUSTUP_CARGO_HOME="$WORK/rustup-cargo-home"
CARGO_HOME="$WORK/cargo-home"
GIT_CONFIG="$WORK/gitconfig"
TARGET_DIR="$WORK/target"

if [ ! -f "$WORK/build/Cargo.toml" ] || [ ! -f "$WORK/build/Cargo.lock" ]; then
  echo "missing $WORK/build git-source Cargo.toml/Cargo.lock; run git-source-gate.sh first" >&2
  exit 2
fi

if [ ! -x "$RUSTUP_CARGO_HOME/bin/rustup" ]; then
  echo "== downloading rustup-init (resumable) =="
  idx=1
  while [ "$idx" -le 40 ]; do
    if curl -L -C - --connect-timeout 20 --max-time 240 -x "$PROXY_URL" \
      -o "$WORK/rustup-init" \
      "https://static.rust-lang.org/rustup/dist/aarch64-apple-darwin/rustup-init" \
      >> "$WORK/rustup-init-download.log" 2>&1; then
      echo "rustup-init downloaded"
      break
    fi
    echo "rustup-init attempt $idx failed; retrying (partial file kept)"
    idx=$((idx + 1))
    sleep 3
  done
  if [ "$idx" -gt 40 ]; then
    echo "rustup-init download FAILED; Windows compile gate stays OPEN" >&2
    exit 1
  fi
  chmod +x "$WORK/rustup-init"
  env RUSTUP_HOME="$RUSTUP_HOME" CARGO_HOME="$RUSTUP_CARGO_HOME" \
    HTTPS_PROXY="$PROXY_URL" HTTP_PROXY="$PROXY_URL" \
    https_proxy="$PROXY_URL" http_proxy="$PROXY_URL" \
    "$WORK/rustup-init" -y --no-modify-path --profile minimal \
    --default-toolchain 1.100.1 --target "$TARGET" \
    > "$WORK/rustup-install.log" 2>&1
else
  echo "== reusing isolated rustup in $RUSTUP_HOME =="
  env RUSTUP_HOME="$RUSTUP_HOME" CARGO_HOME="$RUSTUP_CARGO_HOME" \
    HTTPS_PROXY="$PROXY_URL" HTTP_PROXY="$PROXY_URL" \
    "$RUSTUP_CARGO_HOME/bin/rustup" target add --toolchain "$TOOLCHAIN" "$TARGET" \
    >> "$WORK/rustup-install.log" 2>&1
fi

export RUSTUP_HOME CARGO_HOME RUSTUP_TOOLCHAIN="$TOOLCHAIN"
export PATH="$RUSTUP_CARGO_HOME/bin:$PATH"
export GIT_CONFIG_GLOBAL="$GIT_CONFIG"
export CARGO_NET_GIT_FETCH_WITH_CLI=true
export HTTPS_PROXY="$PROXY_URL" HTTP_PROXY="$PROXY_URL"
export https_proxy="$PROXY_URL" http_proxy="$PROXY_URL"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
unset RUNE_BUILD_REV RUNE_DYLIB_ABI_FINGERPRINT || true

echo "== toolchain/target =="
rustc --version
rustc --print target-libdir --target "$TARGET"

echo "== desktop git-source cargo check --target $TARGET =="
( cd "$WORK/build" && CARGO_TARGET_DIR="$TARGET_DIR" cargo check --locked --target "$TARGET" ) \
  > "$WORK/windows-check-desktop.log" 2>&1
echo "desktop Windows check: PASS"

echo "== proxybot-core cargo check --target $TARGET =="
( cd "$REPO/crates" && CARGO_TARGET_DIR="$WORK/target-win-core" cargo check --locked \
    --manifest-path "$REPO/crates/Cargo.toml" --target "$TARGET" ) \
  > "$WORK/windows-check-core.log" 2>&1
echo "core Windows check: PASS"

( cd "$WORK/build" && CARGO_TARGET_DIR="$TARGET_DIR" cargo tree --locked --target "$TARGET" ) \
  > "$WORK/windows-tree-desktop.txt" 2>&1
( cd "$REPO/crates" && CARGO_TARGET_DIR="$WORK/target-win-core" cargo tree --locked --target "$TARGET" \
    --manifest-path "$REPO/crates/Cargo.toml" ) > "$WORK/windows-tree-core.txt" 2>&1

echo "WINDOWS TARGET COMPILE GATE PASS (compile check only; no runtime/window smoke)"
