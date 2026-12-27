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

echo "== Lite boundary: wired core/engine, no Rune =="
if ! python3 - "$ROOT/../../minimal/Cargo.toml" <<'EOF_PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as handle:
    manifest = tomllib.load(handle)
normal = dict(manifest.get("dependencies", {}))
normal.update(manifest.get("build-dependencies", {}))
dev = manifest.get("dev-dependencies", {})
problems = []
for required in ("proxybot-core", "proxybot-engine"):
    if required not in normal:
        problems.append(f"minimal/ must depend on {required} on the normal/release edge")
all_deps = [*normal, *dev]
rune = [k for k in all_deps if "rune" in k.lower()]
if rune:
    problems.append(f"Rune dependency in minimal/: {rune}")
if problems:
    for problem in problems:
        print(problem)
    sys.exit(1)
print("minimal/Cargo.toml: proxybot-core + proxybot-engine wired; no Rune dependency (normal or dev)")
EOF_PY
then
  STATUS=1
fi

LITE_TREE=$(cd "$ROOT/../.." && cargo tree --locked --manifest-path "$ROOT/../../minimal/Cargo.toml" \
    --edges normal --prefix none | awk '{print $1}' | sed 's/@.*//' | sort -u)
if printf '%s\n' "$LITE_TREE" | grep -qx 'rune' || printf '%s\n' "$LITE_TREE" | grep -q '^rune-'; then
  echo "FORBIDDEN: Lite release-edge (normal) dependency tree contains rune"
  STATUS=1
else
  for required in proxybot-core proxybot-engine; do
    if ! printf '%s\n' "$LITE_TREE" | grep -qx "$required"; then
      echo "MISSING: Lite release-edge (normal) tree does not contain $required"
      STATUS=1
    fi
  done
  echo "minimal release-edge (normal) dependency tree wires proxybot-core + proxybot-engine and excludes Rune"
fi

if [ "$STATUS" -ne 0 ]; then
  echo "BOUNDARY CHECK FAILED"
  exit 1
fi
echo "BOUNDARY CHECK OK"
