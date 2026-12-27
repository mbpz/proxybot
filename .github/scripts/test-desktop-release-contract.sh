#!/usr/bin/env bash
# MIN-38 / PB2-D6 Desktop release contract regression.
# Uses temporary git repos/bundles and fake tools only; never contacts Apple,
# never signs/notarizes/publishes and never reads real secrets.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASS=0
pass() { PASS=$((PASS + 1)); echo "PASS: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
export PYTHONDONTWRITEBYTECODE=1

VALIDATOR="$ROOT/.github/scripts/validate-desktop-release-tag.sh"
INVENTORY="$ROOT/.github/scripts/desktop_release_inventory.py"
PACKAGE="$ROOT/.github/scripts/desktop_release_package.py"
PREFLIGHT="$ROOT/.github/scripts/desktop-signing-preflight.sh"

# 1. shell/Python syntax checks (no bytecode written).
for script in "$VALIDATOR" "$PREFLIGHT" "$ROOT/.github/scripts/test-desktop-release-contract.sh"; do
  bash -n "$script" || fail "bash syntax failed: $script"
done
python3 - "$ROOT" <<'PY'
import pathlib, sys
root = pathlib.Path(sys.argv[1])
for path in sorted((root / ".github/scripts").glob("desktop*.py")):
    compile(path.read_text(), str(path), "exec")
print("python syntax ok")
PY
pass "shell and Python syntax checks"

# 2. Tag/version/commit contract in an isolated temporary git repository.
REPO_T="$TMP/tag-repo"
mkdir -p "$REPO_T/desktop"
cat > "$REPO_T/desktop/Cargo.toml" <<'EOF'
[package]
name = "proxybot-desktop-spike"
version = "2.0.0"
EOF
cat > "$REPO_T/desktop/Cargo.lock" <<'EOF'
version = 4
[[package]]
name = "proxybot-desktop-spike"
version = "2.0.0"
EOF
(
  cd "$REPO_T"
  git init -q
  git config user.email "test@example.invalid"
  git config user.name "ProxyBot Desktop Test"
  git add desktop/Cargo.toml desktop/Cargo.lock
  git commit -qm "desktop candidate"
)
COMMIT_A="$(git -C "$REPO_T" rev-parse HEAD)"
(
  cd "$REPO_T"
  git tag -a desktop-v2.0.0-preview.1 -m "preview"
  git tag -a desktop-v2.0.0 -m "stable"
)
OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.0-preview.1 desktop/Cargo.toml "$COMMIT_A" 2>&1)" || fail "valid preview tag rejected"
grep -qx 'channel=preview' <<<"$OUT" || fail "preview channel output missing"
grep -qx 'version=2.0.0' <<<"$OUT" || fail "preview version output missing"
grep -qx "commit=$COMMIT_A" <<<"$OUT" || fail "preview commit output missing"
OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.0 desktop/Cargo.toml "$COMMIT_A" 2>&1)" || fail "valid stable tag rejected"
grep -qx 'channel=stable' <<<"$OUT" || fail "stable channel output missing"
pass "annotated desktop preview/stable tags resolve version+commit"

(
  cd "$REPO_T"
  printf '\n# branch-only change\n' >> desktop/Cargo.toml
  git add desktop/Cargo.toml
  git commit -qm "branch only"
)
COMMIT_B="$(git -C "$REPO_T" rev-parse HEAD)"
if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.0-preview.1 desktop/Cargo.toml "$COMMIT_B" 2>&1)"; then
  fail "tag/branch commit mismatch was accepted"
fi
grep -q 'differs from tag' <<<"$OUT" || fail "unclear commit mismatch diagnostic: $OUT"
pass "tag commit differing from checked-out commit rejected"

if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.1-preview.1 desktop/Cargo.toml "$COMMIT_A" 2>&1)"; then
  fail "missing/wrong version tag was accepted"
fi
pass "missing-tag / version mismatch rejected"

for bad in desktop-v2.0.0-preview.0 desktop-v2.0.0-preview desktop-v2.0.0-rc1 desktop-v2.0.0-preview.01 v2.0.0; do
  if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" "$bad" desktop/Cargo.toml 2>&1)"; then
    fail "malformed desktop tag accepted: $bad"
  fi
done
pass "malformed preview/stable tag formats rejected"

if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" minimal-v2.1.1 desktop/Cargo.toml 2>&1)"; then
  fail "Lite minimal-v tag accepted as desktop tag"
fi
grep -q 'minimal-v\* is the Lite channel' <<<"$OUT" || fail "Lite/desktop channel conflict diagnostic missing: $OUT"
pass "Lite minimal-v* history is explicitly rejected as a Desktop tag"

(
  cd "$REPO_T"
  git tag desktop-v2.0.0-preview.9 "$COMMIT_A"
)
if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.0-preview.9 desktop/Cargo.toml 2>&1)"; then
  fail "lightweight desktop preview tag was accepted"
fi
grep -q 'not an annotated tag' <<<"$OUT" || fail "annotated-tag diagnostic missing"
pass "lightweight tag rejected (annotated required)"

(
  cd "$REPO_T"
  cat > desktop/Cargo.toml <<'EOF'
[package]
name = "proxybot-desktop-spike"
version = "2.0.2"
EOF
  git add desktop/Cargo.toml
  git commit -qm "manifest version ahead of lock"
  git tag -a desktop-v2.0.2 -m "lock mismatch"
)
if OUT="$(cd "$REPO_T" && bash "$VALIDATOR" desktop-v2.0.2 desktop/Cargo.toml 2>&1)"; then
  fail "desktop lock version mismatch was accepted"
fi
grep -q 'differs from Cargo.lock' <<<"$OUT" || fail "lock mismatch diagnostic missing: $OUT"
pass "desktop Cargo.toml/Cargo.lock version mismatch rejected"

# 3. Inventory/SBOM and MIN-47 pin inputs (actual repo, read-only).
python3 -I "$ROOT/desktop/scripts/check_rune_pin.py" --no-source > "$TMP/pin.out" 2>&1 || { cat "$TMP/pin.out" >&2; fail "MIN-47 pin/lock input check failed"; }
grep -q 'rune pin check ok' "$TMP/pin.out" || fail "pin check marker missing"
python3 "$INVENTORY" --output-dir "$TMP/inventory" > "$TMP/inventory.out" 2>&1 || { cat "$TMP/inventory.out" >&2; fail "desktop inventory generation failed"; }
python3 "$INVENTORY" --output-dir "$TMP/inventory2" >/dev/null 2>&1 || fail "desktop inventory second run failed"
cmp "$TMP/inventory/THIRD_PARTY_INVENTORY.json" "$TMP/inventory2/THIRD_PARTY_INVENTORY.json" || fail "desktop inventory is not deterministic"
cmp "$TMP/inventory/THIRD_PARTY_SBOM.cdx.json" "$TMP/inventory2/THIRD_PARTY_SBOM.cdx.json" || fail "desktop SBOM is not deterministic"
python3 - "$TMP/inventory" <<'PY'
import json, sys
from pathlib import Path
out = Path(sys.argv[1])
inv = json.loads((out / "THIRD_PARTY_INVENTORY.json").read_text())
sbom = json.loads((out / "THIRD_PARTY_SBOM.cdx.json").read_text())
assert inv["summary"]["lock_packages"] == 74
assert inv["summary"]["rune_git_packages"] == 50
assert inv["summary"]["registry_packages"] == 23
assert inv["summary"]["recorded_license_files"] == 6
assert inv["summary"]["license_files_verified"] is True
assert inv["summary"]["unknown_transitive_licenses"] == 22
assert inv["unknowns"] and all(x["status"] == "UNKNOWN" for x in inv["unknowns"])
assert sbom["bomFormat"] == "CycloneDX" and sbom["specVersion"] == "1.5"
assert len(sbom["components"]) == 73
names = {c["name"] for c in sbom["components"]}
assert "rune" in names and "tokio" in names and "sing-box" not in names
print("inventory/SBOM assertions passed")
PY
pass "deterministic desktop inventory/SBOM (74 packages, 50 Rune git, 23 registry, 6 licenses, 22 UNKNOWN)"

# 4. Preview bundle/archive/manifest + fail-closed negative cases.
VERSION="$(python3 - "$ROOT/desktop/Cargo.toml" <<'PY'
import sys, tomllib
print(tomllib.load(open(sys.argv[1], "rb"))["package"]["version"])
PY
)"
COMMIT=0123456789abcdef0123456789abcdef01234567
TAG="desktop-v${VERSION}-preview.1"
printf '#!/bin/sh\necho fake desktop binary\n' > "$TMP/fake-desktop-binary"
chmod 755 "$TMP/fake-desktop-binary"
PACKAGE_OUT="$TMP/package-out"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_OUT" --inventory-dir "$TMP/inventory" \
  > "$TMP/package.out" 2>&1 || { cat "$TMP/package.out" >&2; fail "preview package failed"; }
grep -q 'DESKTOP_PACKAGE_OK' "$TMP/package.out" || fail "package success marker missing"
python3 "$PACKAGE" verify --artifact-dir "$PACKAGE_OUT" --channel preview \
  --expected-tag "$TAG" --expected-commit "$COMMIT" > "$TMP/verify.out" 2>&1 || { cat "$TMP/verify.out" >&2; fail "preview verify failed"; }
grep -qx 'DESKTOP_PREVIEW_VERIFY: PASS' "$TMP/verify.out" || fail "preview verify marker missing"
python3 - "$PACKAGE_OUT" "$TAG" "$VERSION" "$COMMIT" <<'PY'
import json, tarfile, sys
from pathlib import Path
out = Path(sys.argv[1]); tag, version, commit = sys.argv[2:5]
manifest = json.loads((out / "release-manifest.json").read_text())
assert manifest["release"] == {
    "channel": "preview", "preview": True, "tag": tag, "version": version,
    "previewNumber": "1", "commit": commit,
}
assert manifest["signing"]["status"] == "unsigned-preview-not-notarized"
assert manifest["signing"]["unsigned"] is True
assert manifest["signing"]["notarized"] is False and manifest["signing"]["stapled"] is False and manifest["signing"]["gatekeeper"] is False
assert manifest["platforms"]["windows"]["status"] == "compile-boundary-only-not-a-preview-artifact"
assert manifest["platforms"]["windows"]["signing"] == "unsigned-not-configured"
assert manifest["archive"]["name"].endswith("-preview-macos-arm64.tar.gz")
assert len(manifest["licenses"]["licenseFiles"]) == 6
assert manifest["licenses"]["unknownTransitiveLicenses"] == 22
with tarfile.open(out / manifest["archive"]["name"], "r:gz") as archive:
    names = set(archive.getnames())
for required in [
    "ProxyBot.app/Contents/Info.plist", "ProxyBot.app/Contents/MacOS/ProxyBot",
    "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json",
    "RELEASE-STATUS.txt", "LICENSE", "licenses/RUNE-LICENSE.txt", "licenses/Inter-LICENSE.txt",
    "licenses/IBMPlexMono-LICENSE.txt",
]:
    assert required in names, required
assert not any("proxybot-min" in name or name.startswith("minimal/") for name in names)
print("preview manifest/archive assertions passed")
PY
pass "unsigned Preview bundle/archive/checksums/source manifest and license/SBOM inclusion"

# Rebuilding the same fake binary/tag/version/commit/inventory must produce
# byte-identical archive, sidecar and manifest (deterministic outputs).
PACKAGE_OUT2="$TMP/package-out-2"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_OUT2" --inventory-dir "$TMP/inventory" \
  > "$TMP/package2.out" 2>&1 || { cat "$TMP/package2.out" >&2; fail "second preview package failed"; }
python3 - "$PACKAGE_OUT" "$PACKAGE_OUT2" <<'PY'
import json, sys
from pathlib import Path
first, second = Path(sys.argv[1]), Path(sys.argv[2])
m1 = json.loads((first / "release-manifest.json").read_text())
m2 = json.loads((second / "release-manifest.json").read_text())
assert m1["archive"]["name"] == m2["archive"]["name"]
for rel in (m1["archive"]["name"], f'{m1["archive"]["name"]}.sha256', "release-manifest.json"):
    assert (first / rel).read_bytes() == (second / rel).read_bytes(), rel
print("deterministic package outputs passed")
PY
pass "identical inputs produce byte-identical Preview archive, sidecar and manifest"

# Overwrite guard: must refuse to write into the Lite tree.
if python3 "$PACKAGE" package --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$ROOT/minimal/desktop-release-must-not-exist" --inventory-dir "$TMP/inventory" \
  > "$TMP/overwrite.out" 2>&1; then
  fail "package accepted output directory under minimal/"
fi
[ ! -e "$ROOT/minimal/desktop-release-must-not-exist" ] || fail "Lite directory was modified"
pass "packaging refuses to overwrite Lite (minimal/) assets"

# Missing signing evidence / stable claims fail closed.
if python3 "$PACKAGE" package --binary "$TMP/fake-desktop-binary" --tag "desktop-v${VERSION}" --version "$VERSION" --commit "$COMMIT" \
  --channel stable --output-dir "$TMP/stable-out" --inventory-dir "$TMP/inventory" > "$TMP/stable-pkg.out" 2>&1; then
  fail "stable package without signing evidence was accepted"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-pkg.out" || fail "stable missing-evidence diagnostic missing"
if python3 "$PACKAGE" stable-gate --tag "desktop-v${VERSION}" --version "$VERSION" --commit "$COMMIT" --evidence "" > "$TMP/stable-gate.out" 2>&1; then
  fail "stable gate accepted empty evidence"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-gate.out" || fail "stable gate diagnostic missing"
if python3 "$PACKAGE" verify --artifact-dir "$PACKAGE_OUT" --channel stable > "$TMP/stable-verify.out" 2>&1; then
  fail "unsigned preview artifact was accepted as stable"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-verify.out" || fail "unsigned-as-stable diagnostic missing"
pass "unsigned Preview cannot pass stable gate; missing signing evidence fails closed"

# The manifest's source mapping must agree with the release tag/version/commit.
python3 - "$PACKAGE" "$PACKAGE_OUT" "$TMP" <<'PY'
import json, shutil, subprocess, sys
from pathlib import Path
package_script, out, tmp = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
bad = tmp / "bad-source"
shutil.copytree(out, bad)
manifest_path = bad / "release-manifest.json"
manifest = json.loads(manifest_path.read_text())
manifest["source"]["commit"] = "f" * 40
manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
proc = subprocess.run(
    [sys.executable, str(package_script), "verify", "--artifact-dir", str(bad), "--channel", "preview"],
    capture_output=True,
    text=True,
)
output = proc.stdout + proc.stderr
assert proc.returncode != 0 and "source mapping differs" in output, output
print("negative source rejected: " + output.strip().splitlines()[-1])
PY
pass "negative tests: tampered manifest source commit rejected"

# Negative archive mutations: tamper checksum, missing license/SBOM, forbidden Lite asset,
# wrong bundle id, wrong bundle version. Each mutation recomputes its own archive hash
# so the failure is the intended semantic check (not an accidental stale sidecar).
python3 - "$ROOT" "$PACKAGE_OUT" "$TMP" "$PACKAGE" <<'PY'
import hashlib, io, json, plistlib, shutil, subprocess, sys, tarfile
from pathlib import Path

root, package_out, tmp, package_script = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
package_out = Path(package_out)
tmp = Path(tmp)


def rehash_archive(out: Path) -> None:
    manifest_path = out / "release-manifest.json"
    manifest = json.loads(manifest_path.read_text())
    archive = out / manifest["archive"]["name"]
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    manifest["archive"]["sha256"] = digest
    manifest["archive"]["bytes"] = archive.stat().st_size
    (out / f"{archive.name}.sha256").write_text(f"{digest}  {archive.name}\n")
    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")


def mutate_archive(mode: str) -> Path:
    out = tmp / f"bad-{mode}"
    shutil.copytree(package_out, out)
    manifest = json.loads((out / "release-manifest.json").read_text())
    archive_path = out / manifest["archive"]["name"]
    with tarfile.open(archive_path, "r:gz") as archive:
        entries = {m.name: archive.extractfile(m).read() for m in archive.getmembers() if m.isfile()}
    if mode == "tamper":
        with archive_path.open("ab") as handle:
            handle.write(b"tampered")
        return out
    if mode == "missing":
        entries.pop("THIRD_PARTY_INVENTORY.json", None)
        entries.pop("THIRD_PARTY_SBOM.cdx.json", None)
    elif mode == "lite":
        entries["proxybot-min-aarch64-apple-darwin.tar.gz"] = b"lite asset"
    elif mode == "bundle-id":
        info = plistlib.loads(entries["ProxyBot.app/Contents/Info.plist"])
        info["CFBundleIdentifier"] = "com.proxybot.wrong"
        entries["ProxyBot.app/Contents/Info.plist"] = plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
    elif mode == "bundle-version":
        info = plistlib.loads(entries["ProxyBot.app/Contents/Info.plist"])
        info["CFBundleShortVersionString"] = "9.9.9"
        info["CFBundleVersion"] = "9.9.9"
        entries["ProxyBot.app/Contents/Info.plist"] = plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
    else:
        raise AssertionError(mode)
    with archive_path.open("wb") as raw:
        import gzip
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as archive:
                for name in sorted(entries):
                    data = entries[name]
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    info.mtime = 0
                    info.uid = info.gid = 0
                    info.uname = info.gname = ""
                    info.mode = 0o755 if name.endswith("Contents/MacOS/ProxyBot") else 0o644
                    archive.addfile(info, io.BytesIO(data))
    # Keep manifest file records consistent with the mutated payload so only the
    # intended semantic check (bundle id/version/missing/forbidden) can fail.
    for record in manifest["files"]:
        if record["path"] in entries:
            record["sha256"] = hashlib.sha256(entries[record["path"]]).hexdigest()
            record["bytes"] = len(entries[record["path"]])
    manifest["files"] = [r for r in manifest["files"] if r["path"] in entries]
    (out / "release-manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    rehash_archive(out)
    return out


def expect_failure(mode: str, needles: list[str]) -> None:
    out = mutate_archive(mode)
    result = subprocess.run(
        [sys.executable, package_script, "verify", "--artifact-dir", str(out), "--channel", "preview"],
        capture_output=True, text=True,
    )
    assert result.returncode != 0, f"{mode} was accepted"
    output = result.stdout + result.stderr
    assert any(needle in output for needle in needles), f"{mode} diagnostic: {output}"
    print(f"negative {mode} rejected: {output.splitlines()[0] if output.splitlines() else ''}")

expect_failure("tamper", ["checksum mismatch"])
expect_failure("missing", ["missing required license/SBOM/bundle files"])
expect_failure("lite", ["forbidden Lite/profile assets"])
expect_failure("bundle-id", ["wrong bundle id"])
expect_failure("bundle-version", ["bundle version"])
PY
pass "negative tests: tampered checksum, missing license/SBOM, forbidden Lite asset, wrong bundle id/version"

# 5. Signing preflight: preview unsigned status; stable missing secrets BLOCKED;
# fake-tool READY check without reading/printing values.
PREVIEW_STATUS="$(bash "$PREFLIGHT" --preview)"
grep -qx 'DESKTOP_SIGNING_STATUS: PREVIEW_UNSIGNED_NOT_NOTARIZED' <<<"$PREVIEW_STATUS" || fail "preview status marker missing"
(
  unset DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64 DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD DESKTOP_MACOS_KEYCHAIN_PASSWORD
  unset DESKTOP_MACOS_SIGNING_IDENTITY DESKTOP_APPLE_NOTARY_KEY_ID DESKTOP_APPLE_NOTARY_ISSUER_ID DESKTOP_APPLE_NOTARY_KEY_P8_BASE64
  if bash "$PREFLIGHT" --require-stable > "$TMP/preflight-blocked.out" 2>&1; then
    echo "preflight --require-stable accepted missing credentials" >&2
    exit 1
  fi
)
grep -qx 'DESKTOP_SIGNING_STATUS: BLOCKED' "$TMP/preflight-blocked.out" || fail "preflight blocked status missing"
FAKEBIN="$TMP/fakebin"
mkdir -p "$FAKEBIN"
for tool in codesign security xcrun spctl ditto; do
  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/$tool"
  chmod 755 "$FAKEBIN/$tool"
done
(
  export PATH="$FAKEBIN:$PATH"
  export DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64="FAKE_SECRET_P12_VALUE"
  export DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD="FAKE_SECRET_P12_PASSWORD"
  export DESKTOP_MACOS_KEYCHAIN_PASSWORD="FAKE_SECRET_KEYCHAIN_PASSWORD"
  export DESKTOP_APPLE_NOTARY_KEY_ID="FAKE_KEY_ID"
  export DESKTOP_APPLE_NOTARY_ISSUER_ID="00000000-0000-0000-0000-000000000000"
  export DESKTOP_APPLE_NOTARY_KEY_P8_BASE64="FAKE_SECRET_P8_VALUE"
  bash "$PREFLIGHT" --require-stable > "$TMP/preflight-ready.out" 2>&1
)
grep -q 'DESKTOP_SIGNING_STATUS: READY' "$TMP/preflight-ready.out" || fail "preflight READY missing with fake tools"
for secret in FAKE_SECRET_P12_VALUE FAKE_SECRET_P12_PASSWORD FAKE_SECRET_KEYCHAIN_PASSWORD FAKE_SECRET_P8_VALUE; do
  grep -q "$secret" "$TMP/preflight-ready.out" && fail "secret value leaked into preflight output"
done
pass "signing preflight: preview unsigned, stable BLOCKED without secrets, READY only with names+tools, no secret output"

# 6. Workflow YAML parse + security/semantic assertions (PyYAML).
python3 - "$ROOT" <<'PY'
from pathlib import Path
import sys
try:
    import yaml
except ImportError:
    raise SystemExit("PyYAML is required (pip install pyyaml==6.0.3)")
root = Path(sys.argv[1])
paths = {
    "preview": root / ".github/workflows/desktop-preview-release.yml",
    "stable": root / ".github/workflows/desktop-stable-release.yml",
    "contract": root / ".github/workflows/desktop-release-contract.yml",
}
parsed = {}
for name, path in paths.items():
    text = path.read_text()
    try:
        parsed[name] = yaml.safe_load(text)
    except yaml.YAMLError as error:
        raise SystemExit(f"YAML parse failed {path.name}: {error}")
    if not isinstance(parsed[name], dict) or "jobs" not in parsed[name]:
        raise SystemExit(f"{path.name} has no jobs mapping")
preview_text = paths["preview"].read_text()
stable_text = paths["stable"].read_text()
if "desktop-v*-preview.*" not in preview_text:
    raise SystemExit("preview workflow missing desktop-v*-preview.* tag trigger")
if "secrets." in preview_text:
    raise SystemExit("preview workflow must not reference signing secrets")
if "UNSIGNED" not in preview_text or "NOT NOTARIZED" not in preview_text:
    raise SystemExit("preview workflow must label unsigned/not-notarized")
preview_jobs = parsed["preview"]["jobs"]
publish = preview_jobs.get("publish-preview", {})
release_steps = [s for s in publish.get("steps", []) if "action-gh-release" in str(s.get("uses", ""))]
if not release_steps:
    raise SystemExit("preview workflow missing prerelease publish step")
with_block = release_steps[0].get("with", {})
if with_block.get("prerelease") is not True:
    raise SystemExit("preview release must set prerelease: true")
if "Preview" not in str(with_block.get("name", "")) or "UNSIGNED" not in str(with_block.get("name", "")):
    raise SystemExit("preview release title must say Preview and UNSIGNED")
if "desktop-v*" not in stable_text:
    raise SystemExit("stable workflow missing desktop-v* tag trigger")
stable = parsed["stable"]
for job_name, job in stable["jobs"].items():
    job_env = job.get("env") or {}
    for key, value in job_env.items():
        if "secrets." in str(value):
            raise SystemExit(f"stable job-level env exposes secret {job_name}/{key}")
    for step in job.get("steps", []):
        step_env = step.get("env") or {}
        refs = [k for k, v in step_env.items() if "secrets." in str(v)]
        if refs:
            name = step.get("name", "")
            if "Verify stable signing credential names" not in name:
                raise SystemExit(f"stable secret env on disallowed step {job_name}/{name}")
            allowed = {
                "DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64", "DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD",
                "DESKTOP_MACOS_KEYCHAIN_PASSWORD", "DESKTOP_MACOS_SIGNING_IDENTITY",
                "DESKTOP_APPLE_NOTARY_KEY_ID", "DESKTOP_APPLE_NOTARY_ISSUER_ID",
                "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64",
            }
            if not set(refs) <= allowed:
                raise SystemExit(f"unexpected stable secret mapping: {refs}")
        if "secrets." in yaml.safe_dump(step, sort_keys=True) and not refs:
            raise SystemExit(f"secret reference outside approved stable signing step: {job_name}/{step.get('name')}")
if "action-gh-release" in stable_text or "contents: write" in stable_text:
    raise SystemExit("stable workflow must not publish unsigned artifacts")
if "desktop-signing-preflight.sh --require-stable" not in stable_text:
    raise SystemExit("stable workflow missing required signing preflight")
if "stable-gate" not in stable_text:
    raise SystemExit("stable workflow missing stable-gate fail-closed step")
if "secrets." in paths["contract"].read_text():
    raise SystemExit("contract test workflow must not reference secrets")
for path in paths.values():
    text = path.read_text()
    if "BEGIN PRIVATE KEY" in text or "BEGIN CERTIFICATE" in text:
        raise SystemExit(f"literal credential material in {path}")
print("workflow YAML/security assertions passed")
PY
pass "workflow YAML parse + preview unsigned/no-secrets + stable step-scoped secrets/fail-closed/no-publish semantics"

echo "DESKTOP-RELEASE-CONTRACT RESULT: PASS=$PASS"
