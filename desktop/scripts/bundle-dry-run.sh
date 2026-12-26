#!/usr/bin/env bash
# Local, throwaway .app bundle dry-run for the MIN-32 Rune spike.
# Never installs into ~/Applications and never touches keychains or notarization.
set -uo pipefail
BIN="${1:?usage: bundle-dry-run.sh <binary> <out-dir>}"
OUT_IN="${2:?usage: bundle-dry-run.sh <binary> <out-dir>}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
APP_NAME="ProxyBot Rune Spike"
EXE_NAME="proxybot-desktop-spike"
WORK="${TMPDIR:-/tmp}/pb2-rune-bundle-dry-run-$$"
APP="$WORK/$APP_NAME.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$OUT"
cp "$BIN" "$APP/Contents/MacOS/$EXE_NAME"
python3 -I - "$APP/Contents/Info.plist" "$APP_NAME" "$EXE_NAME" <<'PY'
import plistlib, sys
path, name, exe = sys.argv[1:4]
plist = {
    "CFBundleName": name,
    "CFBundleDisplayName": name,
    "CFBundleIdentifier": "com.proxybot.rune-spike",
    "CFBundleExecutable": exe,
    "CFBundlePackageType": "APPL",
    "CFBundleShortVersionString": "0.0.1",
    "CFBundleVersion": "1",
    "LSMinimumSystemVersion": "13.0",
    "NSHighResolutionCapable": True,
}
with open(path, "wb") as f:
    plistlib.dump(plist, f, sort_keys=True)
PY
{
  echo '$ codesign --force --sign - <app>'
  codesign --force --sign - "$APP" 2>&1 || true
  echo '$ codesign --verify --deep --strict --verbose=2 <app>'
  codesign --verify --deep --strict --verbose=2 "$APP" 2>&1
  codesign_verify_rc=$?
  echo "codesign_verify_rc=$codesign_verify_rc"
  echo '$ codesign -dv --verbose=4 <app>'
  codesign -dv --verbose=4 "$APP" 2>&1 || true
  echo '$ spctl --assess --type execute --verbose=4 <app>'
  spctl --assess --type execute --verbose=4 "$APP" 2>&1
  spctl_rc=$?
  echo "spctl_assess_rc=$spctl_rc"
} > "$OUT/signing.txt" 2>&1
{
  echo "app_work_path=$APP"
  find "$APP" -type f | sed "s#$WORK/##" | sort
  echo "--- Info.plist ---"
  cat "$APP/Contents/Info.plist"
  echo "--- binary ---"
  file "$BIN"
  shasum -a 256 "$BIN"
} > "$OUT/inventory.txt" 2>&1
STATUS="$OUT/status.json"
rm -f "$STATUS" "$OUT/launch.log"
env PB2_SPIKE_EXIT_AFTER_MS=2000 PB2_SPIKE_STATUS_FILE="$STATUS" "$APP/Contents/MacOS/$EXE_NAME" > "$OUT/launch.log" 2>&1
echo "bundle_launch_rc=$?" >> "$OUT/launch.log"
rm -rf "$WORK"
cat "$OUT/signing.txt"
tail -5 "$OUT/launch.log"
cat "$STATUS"
