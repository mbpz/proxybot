#!/usr/bin/env bash
# Check whether macOS Developer ID signing / notarization credentials and
# tools are present. Only variable NAMES and status are printed; secret values
# are never echoed or written to files. No signing or Apple service call happens
# here.
#
# Usage:
#   macos-signing-preflight.sh [--dry-run]   # report BLOCKED/READY, exit 0
#   macos-signing-preflight.sh --require     # exit 1 unless READY
set -euo pipefail

mode="dry-run"
case "${1:-}" in
  --dry-run|"") mode="dry-run" ;;
  --require) mode="require" ;;
  -h|--help)
    echo "usage: $0 [--dry-run|--require]"
    exit 0
    ;;
  *)
    echo "usage: $0 [--dry-run|--require]" >&2
    exit 2
    ;;
esac

required_secrets=(
  MACOS_DEVELOPER_ID_P12_BASE64
  MACOS_DEVELOPER_ID_P12_PASSWORD
  MACOS_KEYCHAIN_PASSWORD
  APPLE_NOTARY_KEY_ID
  APPLE_NOTARY_ISSUER_ID
  APPLE_NOTARY_KEY_P8_BASE64
)
required_tools=(codesign security xcrun spctl ditto python3)

missing_secrets=()
for name in "${required_secrets[@]}"; do
  # Indirect expansion only; the value is never printed.
  if [ -z "${!name:-}" ]; then
    missing_secrets+=("$name")
  fi
done

missing_tools=()
for tool in "${required_tools[@]}"; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    missing_tools+=("$tool")
  fi
done

if [ "${#missing_secrets[@]}" -eq 0 ] && [ "${#missing_tools[@]}" -eq 0 ]; then
  echo "MACOS_SIGNING_STATUS: READY"
  echo "macOS Developer ID/hardened-runtime/notarization credentials and tools are present (values not read or printed)"
  echo "NOTE: readiness is not a signature, notarization or Gatekeeper receipt."
  exit 0
fi

echo "MACOS_SIGNING_STATUS: BLOCKED"
if [ "${#missing_secrets[@]}" -gt 0 ]; then
  echo "missing CI secret names: ${missing_secrets[*]}"
fi
if [ "${#missing_tools[@]}" -gt 0 ]; then
  echo "missing macOS tools: ${missing_tools[*]}"
fi
echo "The release signing gate cannot run; no unsigned Preview may be described as a signed/notarized Gateway Release."
if [ "$mode" = "require" ]; then
  exit 1
fi
exit 0
