#!/usr/bin/env bash
# Local/CI regression tests for the Gateway Release license inventory, SBOM,
# checksums/manifest, workflow wiring and macOS signing dry-run. Uses only
# temporary files and fake signing tools; never contacts Apple, never reads
# real secrets, never creates a tag/release and never signs a real binary.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PASS=0
pass() { PASS=$((PASS + 1)); echo "PASS: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# ---------------------------------------------------------------------------
# 1. Deterministic license inventory / SBOM / notice bundle
# ---------------------------------------------------------------------------
if ! python3 "$ROOT/minimal/tools/generate_license_inventory.py" --check > "$TMP/inventory.out" 2>&1; then
  cat "$TMP/inventory.out" >&2
  fail "generated license inventory/SBOM/notice bundle is stale"
fi
grep -qx 'LICENSE_INVENTORY_CHECK: OK' "$TMP/inventory.out" || fail "missing inventory check marker"
pass "license inventory, SBOM and notice bundle are current and deterministic"

python3 - "$ROOT" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1])
with (root / "minimal/Cargo.toml").open("rb") as handle:
    manifest = tomllib.load(handle)
lock = json.loads((root / "minimal/THIRD_PARTY_INVENTORY.json").read_text())
sbom = json.loads((root / "minimal/THIRD_PARTY_SBOM.cdx.json").read_text())
licenses = (root / "minimal/THIRD_PARTY_LICENSES.md").read_text(encoding="utf-8")
assert manifest["package"]["name"] == "proxybot-min"
assert lock["schemaVersion"] == 1
assert lock["scope"]["version"] == manifest["package"]["version"]
assert lock["summary"]["external_locked_packages"] == 297
assert lock["summary"]["release_graph_union"] == 258
assert lock["summary"]["runtime_external_release_graph"] == 255
assert lock["summary"]["release_graph_missing_license_text"] == 6
assert len(lock["unknowns"]) == 6
assert all(item["status"] == "UNKNOWN" for item in lock["unknowns"])
assert "sing-box" not in {p["name"] for p in lock["packages"] if p["inReleaseGraph"]}
for package in lock["packages"]:
    if not package["inReleaseGraph"]:
        continue
    assert package["license_status"] == "declared", package
    expression = package["license"]
    assert "GPL" not in expression.upper(), package
    assert "AGPL" not in expression.upper(), package
assert sbom["bomFormat"] == "CycloneDX"
assert sbom["specVersion"] == "1.5"
assert len(sbom["components"]) == 255
component_names = {item["name"] for item in sbom["components"]}
assert "sing-box" not in component_names
for expected in ["boringtun", "smoltcp", "zeroize", "hudsucker", "rustls", "aws-lc-rs"]:
    assert expected in component_names, expected
for expected in ["boringtun", "smoltcp", "aws-lc-sys", "webpki-roots", "WTFPL", "UNKNOWN"]:
    assert expected in licenses, expected
print("inventory/SBOM/license-text assertions passed")
PY
pass "inventory lists actual lock/release graph, no GPL/sing-box, key licenses and UNKNOWN text gaps"

# ---------------------------------------------------------------------------
# 2. Signing preflight without secrets is BLOCKED, never fake-success
# ---------------------------------------------------------------------------
PREFLIGHT="$ROOT/.github/scripts/macos-signing-preflight.sh"
unset MACOS_DEVELOPER_ID_P12_BASE64 MACOS_DEVELOPER_ID_P12_PASSWORD MACOS_KEYCHAIN_PASSWORD
unset MACOS_SIGNING_IDENTITY APPLE_NOTARY_KEY_ID APPLE_NOTARY_ISSUER_ID APPLE_NOTARY_KEY_P8_BASE64
set +e
bash "$PREFLIGHT" --dry-run > "$TMP/preflight-dry.out" 2>&1
dry_rc=$?
bash "$PREFLIGHT" --require > "$TMP/preflight-require.out" 2>&1
require_rc=$?
set -e
[ "$dry_rc" -eq 0 ] || fail "preflight --dry-run should exit 0 when blocked"
[ "$require_rc" -ne 0 ] || fail "preflight --require must fail when credentials are missing"
grep -qx 'MACOS_SIGNING_STATUS: BLOCKED' "$TMP/preflight-dry.out" || fail "preflight did not report BLOCKED"
grep -q 'MACOS_KEYCHAIN_PASSWORD' "$TMP/preflight-dry.out" || fail "preflight did not list missing secret names"
pass "missing Apple credentials are reported BLOCKED and --require fails (no fabricated signing)"

# Fake macOS tools for command/dry-run testing only.
FAKEBIN="$TMP/fakebin"
mkdir -p "$FAKEBIN"
FAKE_LOG="$TMP/fake-tools.log"
export FAKE_TOOL_LOG="$FAKE_LOG"
cat > "$FAKEBIN/security" <<'EOF'
#!/usr/bin/env bash
printf 'security %s\n' "$*" >> "${FAKE_TOOL_LOG}"
if [ "${1:-}" = "find-identity" ]; then
  printf '  1) ABCDEF "Developer ID Application: ProxyBot Test (TEAMID)"\n'
fi
exit 0
EOF
cat > "$FAKEBIN/codesign" <<'EOF'
#!/usr/bin/env bash
printf 'codesign %s\n' "$*" >> "${FAKE_TOOL_LOG}"
if [ "${1:-}" = "-d" ]; then
  printf 'flags=0x10000(runtime)\n'
fi
exit 0
EOF
cat > "$FAKEBIN/xcrun" <<'EOF'
#!/usr/bin/env bash
printf 'xcrun %s\n' "$*" >> "${FAKE_TOOL_LOG}"
if [ "${1:-}" = "notarytool" ] && [ "${2:-}" = "submit" ]; then
  printf '{"status":"Accepted","id":"fake-notary-id"}\n'
fi
exit 0
EOF
cat > "$FAKEBIN/spctl" <<'EOF'
#!/usr/bin/env bash
printf 'spctl %s\n' "$*" >> "${FAKE_TOOL_LOG}"
printf 'accepted\n'
exit 0
EOF
cat > "$FAKEBIN/ditto" <<'EOF'
#!/usr/bin/env bash
printf 'ditto %s\n' "$*" >> "${FAKE_TOOL_LOG}"
printf 'fake-zip\n' > "${!#}"
exit 0
EOF
chmod 755 "$FAKEBIN/security" "$FAKEBIN/codesign" "$FAKEBIN/xcrun" "$FAKEBIN/spctl" "$FAKEBIN/ditto"

export PATH="$FAKEBIN:$PATH"
export MACOS_DEVELOPER_ID_P12_BASE64="ZmFrZS1wMTItc2VjcmV0"
export MACOS_DEVELOPER_ID_P12_PASSWORD="SUPER_SECRET_P12_PASSWORD"
export MACOS_KEYCHAIN_PASSWORD="SUPER_SECRET_KEYCHAIN_PASSWORD"
export APPLE_NOTARY_KEY_ID="FAKEKEYID"
export APPLE_NOTARY_ISSUER_ID="00000000-0000-0000-0000-000000000000"
export APPLE_NOTARY_KEY_P8_BASE64="ZmFrZS1wOC1zZWNyZXQ="
unset MACOS_SIGNING_IDENTITY

bash "$PREFLIGHT" --dry-run > "$TMP/preflight-ready.out" 2>&1 || fail "preflight --dry-run should be READY with fake tools"
grep -qx 'MACOS_SIGNING_STATUS: READY' "$TMP/preflight-ready.out" || fail "preflight did not report READY"
pass "preflight reports READY only when credential names and macOS tools are present"

BINARY="$TMP/proxybot"
printf '#!/bin/sh\necho fake\n' > "$BINARY"
chmod 755 "$BINARY"
REPORT="$TMP/signing-report-aarch64-apple-darwin.json"
bash "$ROOT/.github/scripts/macos-sign-and-notarize.sh" \
  --target aarch64-apple-darwin --binary "$BINARY" --report "$REPORT" \
  > "$TMP/sign.out" 2> "$TMP/sign.err" || { cat "$TMP/sign.err" >&2; fail "signing dry-run with fake tools failed"; }
grep -q 'MACOS_SIGNING_STATUS: SIGNED_NOTARIZED_VERIFIED' "$TMP/sign.out" || fail "missing signing success marker"
grep -q 'codesign --force --options runtime --timestamp' "$FAKE_LOG" || fail "hardened runtime signing command missing"
grep -q 'xcrun notarytool submit' "$FAKE_LOG" || fail "notarytool submit command missing"
grep -q -- '--wait' "$FAKE_LOG" || fail "notarytool wait flag missing"
grep -q 'spctl --assess --type execute' "$FAKE_LOG" || fail "spctl verification missing"
python3 - "$REPORT" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
assert report["signing"] == "Developer ID Application"
assert report["hardenedRuntime"] is True
assert report["codesignVerify"] is True
assert report["notarization"] == "Accepted"
assert report["gatekeeper"] == "accepted"
assert report["stapling"] == "not_applicable_raw_binary"
assert report["status"] == "signed-notarized-verified"
PY
for secret in "$MACOS_DEVELOPER_ID_P12_PASSWORD" "$MACOS_KEYCHAIN_PASSWORD" "$MACOS_DEVELOPER_ID_P12_BASE64" "$APPLE_NOTARY_KEY_P8_BASE64"; do
  if grep -Fq "$secret" "$TMP/sign.out" "$TMP/sign.err" "$REPORT"; then
    fail "secret value leaked into signing output/report"
  fi
done
pass "fake-tool sign/notarize/verify dry-run uses hardened runtime, notarytool wait and spctl; no secrets in output/report"

# ---------------------------------------------------------------------------
# 3. Release manifest: checksums, contents, forbidden sing-box, signing reports
# ---------------------------------------------------------------------------
ASSETS="$TMP/assets"
mkdir -p "$ASSETS"
python3 - "$ASSETS" <<'PY'
import hashlib, json, sys, tarfile, zipfile
from pathlib import Path

assets = Path(sys.argv[1])
tar_entries = {
    "proxybot": "fake macos binary\n",
    "LICENSE": "MIT\n",
    "THIRD_PARTY.md": "# notices\n",
    "THIRD_PARTY_INVENTORY.json": "{}\n",
    "THIRD_PARTY_SBOM.cdx.json": "{}\n",
    "THIRD_PARTY_LICENSES.md": "# texts\n",
    "uninstall.sh": "#!/bin/sh\n",
}
for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"]:
    archive = assets / f"proxybot-min-{target}.tar.gz"
    with tarfile.open(archive, "w:gz") as handle:
        for name, content in tar_entries.items():
            info = tarfile.TarInfo(name)
            data = content.encode()
            info.size = len(data)
            import io
            handle.addfile(info, io.BytesIO(data))
zip_entries = {
    "proxybot.exe": b"fake windows binary\n",
    "LICENSE": b"MIT\n",
    "THIRD_PARTY.md": b"# notices\n",
    "THIRD_PARTY_INVENTORY.json": b"{}\n",
    "THIRD_PARTY_SBOM.cdx.json": b"{}\n",
    "THIRD_PARTY_LICENSES.md": b"# texts\n",
}
with zipfile.ZipFile(assets / "proxybot-min-x86_64-pc-windows-msvc.zip", "w") as handle:
    for name, data in zip_entries.items():
        handle.writestr(name, data)
for name in ["install.sh", "uninstall.sh"]:
    (assets / name).write_text("#!/bin/sh\n")
for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"]:
    report = {
        "schemaVersion": 1,
        "target": target,
        "signing": "Developer ID Application",
        "hardenedRuntime": True,
        "codesignVerify": True,
        "notarization": "Accepted",
        "gatekeeper": "accepted",
        "stapling": "not_applicable_raw_binary",
        "status": "signed-notarized-verified",
    }
    (assets / f"signing-report-{target}.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
for name in [
    "proxybot-min-aarch64-apple-darwin.tar.gz",
    "proxybot-min-x86_64-apple-darwin.tar.gz",
    "proxybot-min-x86_64-pc-windows-msvc.zip",
    "install.sh",
    "uninstall.sh",
]:
    digest = hashlib.sha256((assets / name).read_bytes()).hexdigest()
    (assets / f"{name}.sha256").write_text(f"{digest}  {name}\n")
PY
COMMIT=0123456789abcdef0123456789abcdef01234567
python3 "$ROOT/.github/scripts/generate-release-manifest.py" \
  --tag minimal-v9.9.9 --version 9.9.9 --commit "$COMMIT" \
  --assets-dir "$ASSETS" --output "$ASSETS/release-manifest.json" > "$TMP/manifest.out" 2>&1 \
  || { cat "$TMP/manifest.out" >&2; fail "release manifest generation failed"; }
grep -q 'RELEASE_MANIFEST_OK' "$TMP/manifest.out" || fail "manifest success marker missing"
python3 - "$ASSETS/release-manifest.json" "$COMMIT" <<'PY'
import json, sys
manifest = json.load(open(sys.argv[1]))
assert manifest["source"]["commit"] == sys.argv[2]
assert manifest["release"]["tag"] == "minimal-v9.9.9"
assert len(manifest["signing"]["macos"]) == 2
assert manifest["signing"]["windows"]["status"] == "unsigned"
assert any(item["name"] == "release-manifest.json" for item in manifest["artifacts"]) is False
assert any(item["name"] == "proxybot-min-aarch64-apple-darwin.tar.gz" for item in manifest["artifacts"])
assert "minimal/THIRD_PARTY_LICENSES.md" in manifest["licenses"]
PY
cp "$ASSETS/release-manifest.json" "$TMP/manifest-first.json"
python3 "$ROOT/.github/scripts/generate-release-manifest.py" \
  --tag minimal-v9.9.9 --version 9.9.9 --commit "$COMMIT" \
  --assets-dir "$ASSETS" --output "$ASSETS/release-manifest.json" >/dev/null
diff -u "$TMP/manifest-first.json" "$ASSETS/release-manifest.json" || fail "manifest is not deterministic"
pass "release manifest maps source tag/commit, checksums, licenses and signed macOS reports deterministically"

# Tampered archive checksum must block.
printf 'tampered' >> "$ASSETS/proxybot-min-aarch64-apple-darwin.tar.gz"
set +e
python3 "$ROOT/.github/scripts/generate-release-manifest.py" \
  --tag minimal-v9.9.9 --version 9.9.9 --commit "$COMMIT" \
  --assets-dir "$ASSETS" --output "$TMP/tampered-manifest.json" > "$TMP/tampered.out" 2>&1
tampered_rc=$?
set -e
[ "$tampered_rc" -ne 0 ] || fail "tampered archive was accepted"
grep -q 'checksum mismatch' "$TMP/tampered.out" || fail "tampered archive did not report checksum mismatch"
pass "release manifest rejects a checksum mismatch"

# Rebuild a clean fixture and inject a forbidden sing-box entry.
python3 - "$ASSETS" <<'PY'
import hashlib, io, sys, tarfile
from pathlib import Path
assets = Path(sys.argv[1])
archive = assets / "proxybot-min-aarch64-apple-darwin.tar.gz"
with tarfile.open(archive, "w:gz") as handle:
    for name, content in {
        "proxybot": "fake\n", "LICENSE": "MIT\n", "THIRD_PARTY.md": "#\n",
        "THIRD_PARTY_INVENTORY.json": "{}\n", "THIRD_PARTY_SBOM.cdx.json": "{}\n",
        "THIRD_PARTY_LICENSES.md": "#\n", "uninstall.sh": "#!/bin/sh\n",
        "sing-box": "GPL binary\n",
    }.items():
        info = tarfile.TarInfo(name); data = content.encode(); info.size = len(data)
        handle.addfile(info, io.BytesIO(data))
assets.joinpath(f"{archive.name}.sha256").write_text(
    hashlib.sha256(archive.read_bytes()).hexdigest() + f"  {archive.name}\n"
)
PY
set +e
python3 "$ROOT/.github/scripts/generate-release-manifest.py" \
  --tag minimal-v9.9.9 --version 9.9.9 --commit "$COMMIT" \
  --assets-dir "$ASSETS" --output "$TMP/singbox-manifest.json" > "$TMP/singbox.out" 2>&1
singbox_rc=$?
set -e
[ "$singbox_rc" -ne 0 ] || fail "archive with sing-box entry was accepted"
grep -q 'forbidden bundled GPL/sing-box entries' "$TMP/singbox.out" || fail "sing-box archive rejection reason missing"
pass "release manifest rejects an archive containing a sing-box entry"

# ---------------------------------------------------------------------------
# 4. Workflow/signing configuration assertions (no credentials or real calls)
# ---------------------------------------------------------------------------
python3 - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
release = (root / ".github/workflows/minimal-release.yml").read_text()
trial = (root / ".github/workflows/minimal-trial-build.yml").read_text()
for needle in [
    "secrets.MACOS_DEVELOPER_ID_P12_BASE64",
    "secrets.MACOS_DEVELOPER_ID_P12_PASSWORD",
    "secrets.MACOS_KEYCHAIN_PASSWORD",
    "secrets.APPLE_NOTARY_KEY_ID",
    "secrets.APPLE_NOTARY_ISSUER_ID",
    "secrets.APPLE_NOTARY_KEY_P8_BASE64",
    "macos-signing-preflight.sh --require",
    "macos-sign-and-notarize.sh",
    "generate-release-manifest.py",
    "release-manifest.json",
]:
    if needle not in release:
        raise SystemExit(f"release workflow missing {needle}")
if "workflow_dispatch" in release:
    raise SystemExit("release workflow must stay tag-push only")
if "macos-sign-and-notarize" in trial or "MACOS_DEVELOPER_ID" in trial:
    raise SystemExit("trial workflow must not pretend to sign release artifacts")
for path in [root / ".github/workflows/minimal-release.yml", root / ".github/scripts/macos-signing-preflight.sh", root / ".github/scripts/macos-sign-and-notarize.sh"]:
    text = path.read_text()
    if "PRIVATE KEY-----" in text or "BEGIN CERTIFICATE" in text:
        raise SystemExit(f"literal credential material in {path}")
if "secrets." in (root / ".github/scripts/macos-sign-and-notarize.sh").read_text():
    raise SystemExit("signing script must receive credentials via environment, not read gh secrets")
PY
pass "release workflow requires the signing gate and manifest; trial stays unsigned/read-only; no literal credentials"

echo "RELEASE-ASSETS-AND-SIGNING RESULT: PASS=$PASS"
