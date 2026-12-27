#!/bin/sh
# MIN-41 / GW-R10b reproducible detached WireGuard daemon soak gate (macOS).
#
# Usage:
#   minimal/r10b-daemon-soak.sh
#   R10B_SOAK_ROUNDS=32 R10B_TLS_SOAK_ROUNDS=24 minimal/r10b-daemon-soak.sh
#
# The script builds the real release CLI binary so the process-level tests can
# spawn `proxybot start` and `gateway start --transport wireguard` as detached
# OS processes. Tests use isolated temp data dirs and ephemeral ports; no
# physical device, public network, or root is required.
set -eu

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
manifest="$script_dir/Cargo.toml"
engine_manifest="$script_dir/../crates/Cargo.toml"
binary="$script_dir/target/release/proxybot"

echo "==> building release proxybot binary"
cargo build --release --locked --manifest-path "$manifest"

echo "==> running R10b ignored release gates (engine-owned runtime)"
echo "    R10B_SOAK_ROUNDS=${R10B_SOAK_ROUNDS:-16} R10B_TLS_SOAK_ROUNDS=${R10B_TLS_SOAK_ROUNDS:-12}"
PROXYBOT_BIN="$binary" \
R10B_SOAK_ROUNDS="${R10B_SOAK_ROUNDS:-16}" \
R10B_TLS_SOAK_ROUNDS="${R10B_TLS_SOAK_ROUNDS:-12}" \
R10B_SOAK_SLEEP_MS="${R10B_SOAK_SLEEP_MS:-60}" \
    cargo test --release --locked --manifest-path "$engine_manifest" r10b_ -- --ignored --nocapture

echo "==> R10b release gates passed"
