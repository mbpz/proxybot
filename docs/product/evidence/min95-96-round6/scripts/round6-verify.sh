#!/usr/bin/env bash
set -uo pipefail
R6="${1:?usage: verify.sh <R6-dir>}"
WS=/Users/doug/ai/system/proxybot/.agents/worktrees/dsh-7d91a70f-b86a
cd "$R6/app" || exit 1
echo "=== DRY-RUN-METADATA.json ==="
cat DRY-RUN-METADATA.json
echo; echo "=== RELEASE-STATUS.txt ==="; cat RELEASE-STATUS.txt
echo; echo "=== checksum count & self-check ==="
wc -l < DRY-RUN-CHECKSUMS.sha256
shasum -a 256 -c DRY-RUN-CHECKSUMS.sha256 > "$R6/checksums.log" 2>&1; echo "checksums_rc=$?"
echo "ok=$(grep -c ': OK$' "$R6/checksums.log") failed=$(grep -c 'FAILED' "$R6/checksums.log" || true)"
echo "=== archive sha256 / sidecar / manifest ==="
shasum -a 256 proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz
cat proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz.sha256
python3 - "$R6/app/release-manifest.json" <<'PY'
import json,sys
m=json.load(open(sys.argv[1]))
print("manifest.release =", json.dumps(m['release'],ensure_ascii=False))
print("manifest.archive =", json.dumps(m.get('archive'),ensure_ascii=False))
print("manifest.signing =", json.dumps(m.get('signing'),ensure_ascii=False))
print("manifest.source =", json.dumps(m.get('source'),ensure_ascii=False))
print("bundleId =", m['bundle'].get('bundleId'), "version =", m['bundle'].get('version'))
br=m['bundle']['bundledRuntime']
print("bundledRuntime.manifestSha256 =", br.get('manifestSha256'), "arch =", br.get('arch'))
for c in br['components']:
    print("component:", {k:c.get(k) for k in ('name','kind','version','revision','buildTags','arch','bytes','sha256','path','executable')})
print("helperProgram =", json.dumps(m['bundle'].get('helperProgram'),ensure_ascii=False))
print("files_count =", len(m.get('files',[])))
PY
echo "=== extract ==="
rm -rf "$R6/extracted"; mkdir -p "$R6/extracted"
tar -xzf proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz -C "$R6/extracted"
APP="$R6/extracted/ProxyBot.app"
echo "=== archive members & permissions (tarfile) ==="
python3 - "$R6" <<'PY'
import tarfile,sys,stat,json
r6=sys.argv[1]
tf=tarfile.open(r6+"/app/proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz","r:gz")
members=tf.getmembers()
print("entries_total =", len(members))
bad=[m.name for m in members if m.name.startswith("/") or ".." in m.name.split("/")]
print("bad_paths =", bad)
want=["ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper",
      "ProxyBot.app/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist",
      "ProxyBot.app/Contents/MacOS/ProxyBot",
      "ProxyBot.app/Contents/Resources/bin/proxybot",
      "ProxyBot.app/Contents/Resources/bin/sing-box",
      "ProxyBot.app/Contents/Info.plist",
      "ProxyBot.app/Contents/_CodeSignature/CodeResources"]
d={m.name:m for m in members}
for name in want:
    m=d.get(name)
    if not m:
        print("MISSING", name); continue
    print(f"{name}\tmode={stat.filemode(m.mode)} ({oct(m.mode & 0o7777)})\tsize={m.size}\tuid={m.uid} gid={m.gid} type={m.type!r} uname={m.uname!r} gname={m.gname!r}")
# any writable-by-group/world files?
weird=[(m.name,oct(m.mode & 0o7777)) for m in members if m.isfile() and (m.mode & 0o022)]
print("group_or_world_writable_files =", weird[:20], "count =", len(weird))
# all files count
print("files =", sum(1 for m in members if m.isfile()), "dirs =", sum(1 for m in members if m.isdir()), "symlinks =", sum(1 for m in members if m.issym()))
PY
echo "=== extracted permissions & file types ==="
ls -la "$APP/Contents/Library/HelperTools/" "$APP/Contents/Library/LaunchDaemons/" "$APP/Contents/MacOS/" "$APP/Contents/Resources/bin/"
file "$APP/Contents/MacOS/ProxyBot" "$APP/Contents/Library/HelperTools/ProxyBotHelper" "$APP/Contents/Resources/bin/proxybot" "$APP/Contents/Resources/bin/sing-box"
echo "=== hashes of key files ==="
shasum -a 256 "$APP/Contents/Library/HelperTools/ProxyBotHelper" \
  "$APP/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist" \
  "$APP/Contents/Resources/bin/proxybot" "$APP/Contents/Resources/bin/sing-box" \
  "$APP/Contents/Resources/runtime/bundled-runtime.manifest.json"
echo "=== plist content ==="
plutil -p "$APP/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist"
echo "=== runtime verify ==="
python3 "$WS/desktop/scripts/check_bundled_runtime.py" verify --resources-dir "$APP/Contents/Resources" --desktop-version 0.0.2 2>&1 | tee "$R6/runtime-verify.log"
echo "=== binary versions (clean env) ==="
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/proxybot" --version 2>&1 | head -2
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/sing-box" version 2>&1 | head -4
echo "=== codesign deep strict ==="
codesign --verify --deep --strict --verbose=2 "$APP" 2>&1 | tee "$R6/codesign-verify.log"; echo "codesign_rc=${PIPESTATUS[0]}"
echo "=== codesign app ==="; codesign -dv --verbose=4 "$APP" 2>&1 | tee "$R6/codesign-dv-app.log" || true
echo "=== codesign helper ==="; codesign -dv --verbose=4 "$APP/Contents/Library/HelperTools/ProxyBotHelper" 2>&1 | tee "$R6/codesign-dv-helper.log" || true
echo "=== helper verify standalone ==="; codesign --verify --strict --verbose=2 "$APP/Contents/Library/HelperTools/ProxyBotHelper" 2>&1; echo "helper_rc=$?"
echo "=== spctl / stapler ==="; spctl --assess --type execute --verbose=4 "$APP" 2>&1; echo "spctl_rc=$?"
xcrun stapler validate "$APP" 2>&1 | tail -2
echo "=== helper behavior (clean env, non-root, no launchd registration) ==="
HELPER="$APP/Contents/Library/HelperTools/ProxyBotHelper"
env -i HOME=/tmp PATH=/usr/bin:/bin "$HELPER" --version > "$R6/helper-version.out" 2> "$R6/helper-version.err"; echo "helper_version_rc=$? stdout=[$(cat "$R6/helper-version.out")] stderr=[$(cat "$R6/helper-version.err")]"
env -i HOME=/tmp PATH=/usr/bin:/bin "$HELPER" --help > "$R6/helper-help.out" 2> "$R6/helper-help.err"; echo "helper_help_rc=$? stderr=[$(cat "$R6/helper-help.err")]"
env -i HOME=/tmp PATH=/usr/bin:/bin "$HELPER" > "$R6/helper-noargs.out" 2> "$R6/helper-noargs.err"; echo "helper_noargs_rc=$? stdout=[$(cat "$R6/helper-noargs.out")] stderr=[$(cat "$R6/helper-noargs.err")]"
echo "=== launchd registration / socket absence ==="
ls -la /Library/LaunchDaemons/com.proxybot.desktop.helper.plist 2>&1 || true
ls -la "/Library/Application Support/ProxyBot/helper.sock" 2>&1 || true
