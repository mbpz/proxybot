#!/usr/bin/env bash
# Sign a macOS CLI binary with a Developer ID Application identity (hardened
# runtime + secure timestamp), submit a zip of the signed binary to Apple's
# notary service, and verify the result. Credentials come only from CI
# secret environment variables; values are never printed or stored in the
# report. The temporary keychain and API key file are removed on exit.
#
# For a raw Mach-O CLI inside a tar.gz, stapler is not applicable (Apple's
# stapler works on app bundles/dmg/pkg). This script records that explicitly
# and verifies codesign + notarytool + spctl instead; do not claim stapling.
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: macos-sign-and-notarize.sh --binary <path> --report <json> [--target <triple>]
EOF
}

binary=""
report=""
target=""
while [ $# -gt 0 ]; do
  case "$1" in
    --binary) binary="${2:-}"; shift 2 ;;
    --report) report="${2:-}"; shift 2 ;;
    --target) target="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) usage; exit 2 ;;
  esac
done
[ -n "$binary" ] && [ -f "$binary" ] || { echo "binary not found: $binary" >&2; exit 2; }
[ -n "$report" ] || { usage; exit 2; }

for name in \
  MACOS_DEVELOPER_ID_P12_BASE64 \
  MACOS_DEVELOPER_ID_P12_PASSWORD \
  MACOS_KEYCHAIN_PASSWORD \
  APPLE_NOTARY_KEY_ID \
  APPLE_NOTARY_ISSUER_ID \
  APPLE_NOTARY_KEY_P8_BASE64; do
  if [ -z "${!name:-}" ]; then
    echo "macOS signing blocked: missing CI secret $name" >&2
    exit 1
  fi
done

for tool in codesign security xcrun spctl ditto python3; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "macOS signing blocked: missing tool $tool" >&2
    exit 1
  }
done

TMP="$(mktemp -d "${TMPDIR:-/tmp}/proxybot-signing.XXXXXX")"
KEYCHAIN="$TMP/proxybot-signing.keychain-db"
P12="$TMP/developer-id.p12"
NOTARY_KEY="$TMP/notary-key.p8"
NOTARY_ZIP="$TMP/notarize.zip"
NOTARY_JSON="$TMP/notary.json"
CODESIGN_DV="$TMP/codesign-dv.txt"
SPCTL_OUT="$TMP/spctl.txt"

cleanup() {
  set +e
  security delete-keychain "$KEYCHAIN" >/dev/null 2>&1 || true
  rm -rf "$TMP"
}
trap cleanup EXIT

# Decode secrets through stdin so values never appear in argv.
printf '%s' "$MACOS_DEVELOPER_ID_P12_BASE64" | base64 -D > "$P12"
chmod 600 "$P12"

security create-keychain -p "$MACOS_KEYCHAIN_PASSWORD" "$KEYCHAIN" >/dev/null
security set-keychain-settings -lut 21600 "$KEYCHAIN" >/dev/null
security unlock-keychain -p "$MACOS_KEYCHAIN_PASSWORD" "$KEYCHAIN" >/dev/null
security import "$P12" -k "$KEYCHAIN" -P "$MACOS_DEVELOPER_ID_P12_PASSWORD" \
  -T /usr/bin/codesign -T /usr/bin/security >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s \
  -k "$MACOS_KEYCHAIN_PASSWORD" "$KEYCHAIN" >/dev/null

identity="${MACOS_SIGNING_IDENTITY:-}"
if [ -z "$identity" ]; then
  identity="$(security find-identity -v -p codesigning "$KEYCHAIN" \
    | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -n 1)"
fi
if [ -z "$identity" ]; then
  echo "macOS signing blocked: no Developer ID Application identity in the temporary keychain" >&2
  exit 1
fi

codesign --force --options runtime --timestamp --keychain "$KEYCHAIN" \
  --sign "$identity" "$binary"
codesign --verify --strict --verbose=2 "$binary"
codesign -d --verbose=4 "$binary" > "$CODESIGN_DV" 2>&1
grep -q 'flags=.*runtime' "$CODESIGN_DV" || {
  echo "hardened runtime flag was not present after codesign" >&2
  exit 1
}

# Submit a zip containing the signed CLI binary. Raw Mach-O binaries are not a
# staplable bundle format; Gatekeeper verification uses spctl after the ticket
# is issued. (A future .app/dmg/pkg artifact should add stapler validate.)
printf '%s' "$APPLE_NOTARY_KEY_P8_BASE64" | base64 -D > "$NOTARY_KEY"
chmod 600 "$NOTARY_KEY"
ditto -c -k --keepParent "$binary" "$NOTARY_ZIP"
xcrun notarytool submit "$NOTARY_ZIP" \
  --key "$NOTARY_KEY" --key-id "$APPLE_NOTARY_KEY_ID" \
  --issuer "$APPLE_NOTARY_ISSUER_ID" --wait --output-format json > "$NOTARY_JSON"
notary_status="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("status",""))' "$NOTARY_JSON")"
if [ "$notary_status" != "Accepted" ]; then
  echo "notarization was not Accepted: status=$notary_status" >&2
  exit 1
fi

spctl --assess --type execute --verbose=4 "$binary" > "$SPCTL_OUT" 2>&1
spctl_status="$(cat "$SPCTL_OUT")"

mkdir -p "$(dirname "$report")"
python3 - "$report" "$target" "$notary_status" "$CODESIGN_DV" "$SPCTL_OUT" <<'PY'
import json
import sys

report, target, notary_status, codesign_dv, spctl_out = sys.argv[1:6]
codesign_text = open(codesign_dv, encoding="utf-8", errors="replace").read()
spctl_text = open(spctl_out, encoding="utf-8", errors="replace").read()
data = {
    "schemaVersion": 1,
    "target": target or "unspecified",
    "signing": "Developer ID Application",
    "hardenedRuntime": "runtime" in codesign_text and "flags=0x10000(runtime)" in codesign_text.replace(" ", ""),
    "codesignVerify": True,
    "notarization": notary_status,
    "gatekeeper": "accepted" if "accepted" in spctl_text.lower() and "rejected" not in spctl_text.lower() else "unknown",
    "stapling": "not_applicable_raw_binary",
    "staplingNote": "raw Mach-O CLI in a tar.gz is not a staplable app/dmg/pkg; Gatekeeper ticket is verified online via spctl",
    "status": "signed-notarized-verified",
}
with open(report, "w", encoding="utf-8") as handle:
    json.dump(data, handle, indent=2, sort_keys=True)
    handle.write("\n")
PY

echo "MACOS_SIGNING_STATUS: SIGNED_NOTARIZED_VERIFIED"
echo "report: $report (no secret values stored)"
