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

echo "== Lite is untouched by proxybot-core =="
if grep -nE '(proxybot-core|proxybot_core|^name = "rune"|rune =)' "$ROOT/../../minimal/Cargo.toml" "$ROOT/../../minimal/Cargo.lock" 2>/dev/null; then
  echo "FORBIDDEN: Lite manifest mentions proxybot-core/rune"
  STATUS=1
else
  echo "minimal/Cargo.toml + minimal/Cargo.lock do not mention proxybot-core or rune"
fi

if [ "$STATUS" -ne 0 ]; then
  echo "BOUNDARY CHECK FAILED"
  exit 1
fi
echo "BOUNDARY CHECK OK"
