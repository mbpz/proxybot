#!/bin/sh
# PB2-D1a dependency/source boundary gate for proxybot-core.
#
# Proves the normal dependency tree has no UI, Web, Rune, SQLite or runtime
# stack, and src/ has no direct socket/filesystem/process/env use. Tests are
# allowed to read fixture files and use serde_json (dev-dependencies do not
# enter the normal tree below).
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
STATUS=0

TREE=$(cd "$ROOT/../.." && cargo tree --locked --manifest-path "$ROOT/Cargo.toml" \
    --edges normal --prefix none | awk '{print $1}' | sed 's/@.*//' | sort -u)

echo "== normal dependency tree =="
printf '%s\n' "$TREE"

FORBIDDEN='rune axum tokio rusqlite sqlx sqlite tauri hyper winit wgpu wgpu-core gtk gtk-sys webkit webkit2gtk iced egui eframe slint'
for dep in $FORBIDDEN; do
  if printf '%s\n' "$TREE" | grep -qx "$dep" || printf '%s\n' "$TREE" | grep -q "^$dep-"; then
    echo "FORBIDDEN dependency in normal tree: $dep"
    STATUS=1
  fi
done

ALLOWED_NORMAL='proxybot-core serde serde_core serde_derive proc-macro2 unicode-ident quote syn'
for dep in $TREE; do
  case " $ALLOWED_NORMAL " in
    *" $dep "*) ;;
    *) echo "UNEXPECTED dependency in normal tree: $dep"; STATUS=1 ;;
  esac
done

echo "== source boundary (crates/proxybot-core/src) =="
if grep -RInE '(^|[^A-Za-z])(std::fs::|std::process|std::env|std::net::(TcpListener|TcpStream|UdpSocket|SocketAddr)|std::os::unix::net|tokio::|rusqlite::|axum::|rune::)' "$ROOT/src"; then
  echo "FORBIDDEN direct I/O/UI/runtime use in src/"
  STATUS=1
else
  echo "no std::fs/process/env/socket, tokio, rusqlite, axum or rune:: use in src/"
fi

echo "== Lite boundary: test-only core dev-dependency, no Rune =="
if ! python3 - "$ROOT/../../minimal/Cargo.toml" <<'PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as handle:
    manifest = tomllib.load(handle)
normal = dict(manifest.get("dependencies", {}))
normal.update(manifest.get("build-dependencies", {}))
dev = manifest.get("dev-dependencies", {})
problems = []
if "proxybot-core" in normal:
    problems.append("proxybot-core must not be a normal/build dependency of minimal/")
if "proxybot-core" not in dev:
    problems.append("minimal/ must have the test-only proxybot-core dev-dependency")
rune = [k for k in [*normal, *dev] if "rune" in k.lower()]
if rune:
    problems.append(f"Rune dependency in minimal/: {rune}")
if problems:
    for problem in problems:
        print(problem)
    sys.exit(1)
print("minimal/Cargo.toml: proxybot-core is dev-dependency only; no Rune dependency (normal or dev)")
PY
then
  STATUS=1
fi

LITE_TREE=$(cd "$ROOT/../.." && cargo tree --locked --manifest-path "$ROOT/../../minimal/Cargo.toml" \
    --edges normal --prefix none | awk '{print $1}' | sed 's/@.*//' | sort -u)
if printf '%s\n' "$LITE_TREE" | grep -Eq '^(proxybot-core|rune)$'; then
  echo "FORBIDDEN: Lite release-edge (normal) dependency tree contains proxybot-core or rune"
  STATUS=1
else
  echo "minimal release-edge (normal) dependency tree excludes proxybot-core and rune"
fi

if [ "$STATUS" -ne 0 ]; then
  echo "BOUNDARY CHECK FAILED"
  exit 1
fi
echo "BOUNDARY CHECK OK"
