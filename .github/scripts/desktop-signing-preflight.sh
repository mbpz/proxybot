#!/usr/bin/env bash
# Desktop Preview/stable signing readiness check (MIN-38 D6-C).
#
# This check ONLY tests presence of CI secret NAMES and macOS tools; it never
# prints secret values, reads unrelated secrets, contacts Apple, or produces a
# signature/notarization/stapler/Gatekeeper receipt.
#
# Usage:
#   desktop-signing-preflight.sh --preview         # explicit unsigned preview status
#   desktop-signing-preflight.sh --require-stable  # fail closed unless names+tools present
set -euo pipefail

mode="${1:-}"
case "$mode" in
  --preview)
    echo "DESKTOP_SIGNING_STATUS: PREVIEW_UNSIGNED_NOT_NOTARIZED"
    echo "Preview artifacts must be labelled unsigned/not-notarized; no Apple signing/notarization is performed."
    exit 0
    ;;
  --require-stable) ;;
  -h|--help)
    echo "usage: $0 --preview|--require-stable"
    exit 0
    ;;
  *)
    echo "usage: $0 --preview|--require-stable" >&2
    exit 2
    ;;
esac

required_secrets=(
  DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64
  DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD
  DESKTOP_MACOS_KEYCHAIN_PASSWORD
  DESKTOP_APPLE_NOTARY_KEY_ID
  DESKTOP_APPLE_NOTARY_ISSUER_ID
  DESKTOP_APPLE_NOTARY_KEY_P8_BASE64
)
required_tools=(codesign security xcrun spctl ditto python3)

missing_secrets=()
for name in "${required_secrets[@]}"; do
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
  echo "DESKTOP_SIGNING_STATUS: READY"
  echo "Developer ID/notarization credential names and macOS tools are present (values not read or printed)."
  echo "NOTE: readiness is not a signature, notarization, stapling or Gatekeeper receipt; stable release still requires verified evidence."
  exit 0
fi

echo "DESKTOP_SIGNING_STATUS: BLOCKED"
if [ "${#missing_secrets[@]}" -gt 0 ]; then
  echo "missing CI secret names: ${missing_secrets[*]}"
fi
if [ "${#missing_tools[@]}" -gt 0 ]; then
  echo "missing macOS tools: ${missing_tools[*]}"
fi
echo "Stable macOS Desktop publication is blocked; unsigned Preview cannot be labelled stable."
exit 1
