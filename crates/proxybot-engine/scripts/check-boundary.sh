#!/bin/sh
# PB2-D1b dependency/source boundary gate for proxybot-engine (MIN-45/MIN-48).
#
# Proves the shared runtime/UI-free engine normal dependency tree has no Rune,
# axum/Web UI, embedded frontend or desktop shell stack, while allowing the
# pure network/TLS/capture libraries (Hudsucker, hyper-rustls, webpki-roots)
# owned by the MIN-48 capture runtime; src/ has no Rune/axum/tauri use or Lite
# Web asset embedding; and the Lite release line wires the engine while
# staying free of Rune.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
REPO=$(CDPATH= cd -- "$ROOT/../.." && pwd)
STATUS=0

TREE=$(cd "$REPO" && cargo tree --locked --manifest-path "$ROOT/Cargo.toml" \
    --edges normal --prefix none | awk '{print $1}' | sed 's/@.*//' | sort -u)

echo "== proxybot-engine normal dependency tree =="
printf '%s\n' "$TREE"

FORBIDDEN='rune axum tauri winit wgpu wgpu-core gtk gtk-sys webkit webkit2gtk iced egui eframe slint'
for dep in $FORBIDDEN; do
  if printf '%s\n' "$TREE" | grep -qx "$dep" || printf '%s\n' "$TREE" | grep -q "^$dep-"; then
    echo "FORBIDDEN dependency in proxybot-engine normal tree: $dep"
    STATUS=1
  fi
done

echo "== source boundary (crates/proxybot-engine/src) =="
if grep -RInE '(^|[^A-Za-z])(rune::|axum::|tauri::|include_str!\([^)]*(minimal/web|web/index|web/ca|web/curl|web/tls-hints|web/gateway-ui))' "$ROOT/src"; then
  echo "FORBIDDEN Rune/axum/tauri/embedded Web asset use in engine src/"
  STATUS=1
else
  echo "no rune, axum, tauri or embedded Lite Web asset references in engine src/"
fi

echo "== direct dependency allow-list (proxybot-engine/Cargo.toml) =="
if ! python3 - "$ROOT/Cargo.toml" <<'EOF_PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as handle:
    manifest = tomllib.load(handle)
allowed = {
    "anyhow",
    "aws-lc-rs",
    "base64",
    "brotli",
    "flate2",
    "http-body-util",
    "hudsucker",
    "hyper-rustls",
    "proxybot-core",
    "rusqlite",
    "serde",
    "serde_json",
    "serde_yaml",
    "tokio",
    "tracing",
    "webpki-roots",
}
normal = dict(manifest.get("dependencies", {}))
extra = sorted(set(normal) - allowed)
if extra:
    print(f"UNEXPECTED direct dependency in proxybot-engine: {extra}")
    sys.exit(1)
print("engine direct dependencies stay on the UI-free runtime allow-list")
EOF_PY
then
  STATUS=1
fi

echo "== Lite no-Rune gate =="
if grep -nE '^name = "rune"|^rune =|^rune-' "$REPO/minimal/Cargo.toml" "$REPO/minimal/Cargo.lock" 2>/dev/null; then
  echo "FORBIDDEN: minimal manifest mentions a Rune dependency"
  STATUS=1
else
  echo "minimal/Cargo.toml has no Rune dependency"
fi
LITE_TREE=$(cd "$REPO" && cargo tree --locked --manifest-path "$REPO/minimal/Cargo.toml" \
    --edges normal --prefix none | awk '{print $1}' | sed 's/@.*//' | sort -u)
if printf '%s\n' "$LITE_TREE" | grep -qx 'rune' || printf '%s\n' "$LITE_TREE" | grep -q '^rune-'; then
  echo "FORBIDDEN: minimal release-edge (normal) tree contains rune"
  STATUS=1
else
  echo "minimal release-edge (normal) tree excludes Rune"
fi

if [ "$STATUS" -ne 0 ]; then
  echo "ENGINE BOUNDARY CHECK FAILED"
  exit 1
fi
echo "ENGINE BOUNDARY CHECK OK"
