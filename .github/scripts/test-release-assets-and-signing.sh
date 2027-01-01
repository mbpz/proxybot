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
# 3. Release manifest: checksums, contents, forbidden sing-box, unsigned reports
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
        "distribution": "open-source-community",
        "signing": "unsigned-community",
        "developerIdSigned": False,
        "adHocSigningStep": False,
        "notarized": False,
        "stapled": False,
        "gatekeeperVerified": False,
        "status": "unsigned-community-not-notarized",
        "note": "fake unsigned community release report (tests only)",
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
assert all(item["status"] == "unsigned-community-not-notarized" for item in manifest["signing"]["macos"])
assert all(item["developerIdSigned"] is False and item["notarized"] is False for item in manifest["signing"]["macos"])
assert manifest["distribution"]["channel"] == "open-source-community"
assert manifest["distribution"]["appleSigningRequired"] is False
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
pass "release manifest maps source tag/commit, checksums, licenses and unsigned community macOS reports deterministically"

# A report claiming Apple signing/notarization must be rejected under unsigned policy.
ASSETS_SIGNED="$TMP/assets-signed"
cp -R "$ASSETS" "$ASSETS_SIGNED"
python3 - "$ASSETS_SIGNED" <<'PY'
import json, sys
from pathlib import Path
assets = Path(sys.argv[1])
path = assets / "signing-report-aarch64-apple-darwin.json"
report = json.loads(path.read_text())
report.update({
    "signing": "Developer ID Application",
    "hardenedRuntime": True,
    "notarization": "Accepted",
    "gatekeeper": "accepted",
    "status": "signed-notarized-verified",
})
path.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
PY
set +e
python3 "$ROOT/.github/scripts/generate-release-manifest.py" \
  --tag minimal-v9.9.9 --version 9.9.9 --commit "$COMMIT" \
  --assets-dir "$ASSETS_SIGNED" --output "$TMP/signed-claim-manifest.json" > "$TMP/signed-claim.out" 2>&1
signed_rc=$?
set -e
[ "$signed_rc" -ne 0 ] || fail "manifest accepted forged signed/notarized report under unsigned policy"
grep -q 'expected signing' "$TMP/signed-claim.out" || fail "signed-claim rejection diagnostic missing"
pass "release manifest rejects forged signed/notarized claims in unsigned community reports"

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
# 4. Unsigned community workflow assertions (no Apple credentials/secrets)
# ---------------------------------------------------------------------------
python3 - "$ROOT" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
try:
    import yaml
except ImportError:  # pragma: no cover - CI installs the pinned wheel
    raise SystemExit(
        "PyYAML is required for workflow YAML assertions "
        "(python3 -m pip install pyyaml==6.0.3)"
    )

release_path = root / ".github/workflows/minimal-release.yml"
trial_path = root / ".github/workflows/minimal-trial-build.yml"
release_text = release_path.read_text()
trial_text = trial_path.read_text()
try:
    release = yaml.safe_load(release_text)
    trial = yaml.safe_load(trial_text)
except yaml.YAMLError as error:
    raise SystemExit(f"workflow YAML parse failed: {error}")
if not isinstance(release, dict) or "jobs" not in release:
    raise SystemExit("release workflow YAML has no jobs mapping")
if not isinstance(trial, dict) or "jobs" not in trial:
    raise SystemExit("trial workflow YAML has no jobs mapping")

if "workflow_dispatch" in release_text:
    raise SystemExit("release workflow must stay tag-push only")
if "secrets." in release_text or "vars." in release_text:
    raise SystemExit("unsigned community release workflow must not reference secrets or vars")
for forbidden in (
    "MACOS_DEVELOPER_ID",
    "APPLE_NOTARY",
    "MACOS_KEYCHAIN_PASSWORD",
    "MACOS_SIGNING_IDENTITY",
    "macos-signing-preflight.sh",
    "macos-sign-and-notarize.sh",
    "Developer ID Application",
):
    if forbidden in release_text:
        raise SystemExit(f"unsigned community release workflow retains Apple signing gate/reference: {forbidden}")
for needle in (
    "Record unsigned community release status",
    "unsigned-community-not-notarized",
    "developerIdSigned",
    "generate-release-manifest.py",
    "release-manifest.json",
):
    if needle not in release_text:
        raise SystemExit(f"release workflow missing unsigned community requirement: {needle}")

build = release["jobs"].get("build")
if not isinstance(build, dict):
    raise SystemExit("release build job missing after YAML parse")
if build.get("env"):
    raise SystemExit("build job must not define job-level env")
steps = build.get("steps") or []
names = [step.get("name", "") for step in steps]


def find_step(name_fragment: str) -> int:
    for index, name in enumerate(names):
        if name_fragment in name:
            return index
    raise SystemExit(f"release build step not found: {name_fragment}")


build_index = find_step("Build")
unsigned_index = find_step("Record unsigned community release status")
package_index = find_step("Package")
upload_index = find_step("Upload release assets")
if not build_index < unsigned_index < package_index < upload_index:
    raise SystemExit("step order must be build < unsigned status report < package < upload")
for index, step in enumerate(steps):
    if "secrets." in yaml.safe_dump(step, sort_keys=True) or "vars." in yaml.safe_dump(step, sort_keys=True):
        raise SystemExit(f"release build step contains secrets/vars reference: {names[index]}")

publish = release["jobs"].get("publish", {})
pnames = [step.get("name", "") for step in publish.get("steps", [])]
if not any("Generate release provenance manifest" in name for name in pnames):
    raise SystemExit("publish job missing release manifest generation")
if not any("Re-verify tag immediately before publishing" in name for name in pnames):
    raise SystemExit("publish job missing tag re-verification")
if publish.get("needs") != ["validate", "supply-chain", "build", "build-windows"]:
    raise SystemExit("publish job dependencies changed unexpectedly")
release_steps = [
    step for step in publish.get("steps", [])
    if "softprops/action-gh-release" in str(step.get("uses", ""))
]
if len(release_steps) != 1:
    raise SystemExit("publish job must have exactly one GitHub Release step")
published = [
    line.strip()
    for line in str(release_steps[0].get("with", {}).get("files", "")).splitlines()
    if line.strip()
]
expected_published = [
    "release-assets/proxybot-min-aarch64-apple-darwin.tar.gz",
    "release-assets/proxybot-min-x86_64-apple-darwin.tar.gz",
    "release-assets/proxybot-min-x86_64-pc-windows-msvc.zip",
]
if published != expected_published:
    raise SystemExit(
        "public CLI Release must contain only the three installation archives: "
        f"{published!r}"
    )
if any(".sha256" in item or "manifest" in item or item.endswith(".sh") for item in published):
    raise SystemExit("verification sidecars/scripts must not be public installation assets")

if "macos-sign-and-notarize" in trial_text or "MACOS_DEVELOPER_ID" in trial_text or "secrets." in trial_text:
    raise SystemExit("trial workflow must stay unsigned/read-only and never reference signing secrets")
for path in (release_path, trial_path):
    text = path.read_text()
    if "PRIVATE KEY-----" in text or "BEGIN CERTIFICATE" in text:
        raise SystemExit(f"literal credential material in {path}")
PY
pass "unsigned community release workflow: no Apple secrets/signing gates; build < unsigned report < package/upload; manifest/tag-only/trial guards"

echo "RELEASE-ASSETS-AND-SIGNING RESULT: PASS=$PASS"
