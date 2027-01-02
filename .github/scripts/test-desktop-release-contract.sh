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
# Package fixtures use a 32-byte synthetic Mach-O header, which Apple codesign
# correctly refuses. Real arm64 binaries are signed/verified by release runs.
export D6H_ALLOW_FAKE_ADHOC=1

# The contract's production validators use Python's stdlib tomllib (3.11+)
# and the workflow assertions require PyYAML. Select a compatible interpreter
# and put a `python3` shim first on PATH so validators, helpers and
# subprocesses agree even when the caller's PATH resolves `python3` to macOS
# system Python 3.9 (no tomllib). Explicitly requesting PYTHON=/path/to/python3.12
# still takes precedence; otherwise prefer an interpreter that also has yaml.
CONTRACT_PYTHON=""
FALLBACK_PYTHON=""
python_candidates=(
  python3.12 python3.11 python3
  /opt/homebrew/bin/python3.12 /opt/homebrew/bin/python3.11
  /usr/local/bin/python3.12 /usr/local/bin/python3.11 /usr/local/bin/python3
  "$HOME/.pyenv/shims/python3.12" "$HOME/.pyenv/shims/python3.11" "$HOME/.pyenv/shims/python3"
  "$HOME"/.pyenv/versions/*/bin/python3.12 "$HOME"/.pyenv/versions/*/bin/python3.11
)
if [[ -n "${PYTHON:-}" ]]; then
  if command -v "$PYTHON" >/dev/null 2>&1 \
    && "$PYTHON" -c 'import tomllib' >/dev/null 2>&1; then
    CONTRACT_PYTHON="$(command -v "$PYTHON")"
  fi
fi
if [[ -z "$CONTRACT_PYTHON" ]]; then
  for candidate in "${python_candidates[@]}"; do
    [[ -n "$candidate" ]] || continue
    if command -v "$candidate" >/dev/null 2>&1 \
      && "$candidate" -c 'import tomllib' >/dev/null 2>&1; then
      resolved="$(command -v "$candidate")"
      if [[ -z "$FALLBACK_PYTHON" ]]; then
        FALLBACK_PYTHON="$resolved"
      fi
      if "$candidate" -c 'import yaml' >/dev/null 2>&1; then
        CONTRACT_PYTHON="$resolved"
        break
      fi
    fi
  done
fi
if [[ -z "$CONTRACT_PYTHON" ]]; then
  CONTRACT_PYTHON="$FALLBACK_PYTHON"
fi
if [[ -z "$CONTRACT_PYTHON" ]]; then
  echo "FAIL: Desktop release contract requires Python 3.11+ (tomllib/yaml); set PYTHON=/path/to/python3.12" >&2
  exit 1
fi
PYTHON_SHIM="$TMP/python-bin"
mkdir -p "$PYTHON_SHIM"
printf '#!/bin/sh\nexec "%s" "$@"\n' "$CONTRACT_PYTHON" > "$PYTHON_SHIM/python3"
chmod +x "$PYTHON_SHIM/python3"
export PATH="$PYTHON_SHIM:$PATH"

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
cmp "$TMP/inventory/THIRD_PARTY_LICENSES.md" "$TMP/inventory2/THIRD_PARTY_LICENSES.md" || fail "desktop license bundle is not deterministic"
cmp "$TMP/inventory/THIRD_PARTY_NOTICES.md" "$TMP/inventory2/THIRD_PARTY_NOTICES.md" || fail "desktop notice bundle is not deterministic"
cmp "$TMP/inventory/LICENSE" "$TMP/inventory2/LICENSE" || fail "desktop root LICENSE copy is not deterministic"
diff -r "$TMP/inventory/licenses" "$TMP/inventory2/licenses" >/dev/null || fail "desktop licenses/ bundle is not deterministic"
python3 - "$TMP/inventory" "$ROOT" <<'PY'
import hashlib, json, sys, tomllib
from pathlib import Path
out = Path(sys.argv[1])
root = Path(sys.argv[2])
inv = json.loads((out / "THIRD_PARTY_INVENTORY.json").read_text())
sbom = json.loads((out / "THIRD_PARTY_SBOM.cdx.json").read_text())
lock = tomllib.load(open(root / "desktop/Cargo.lock", "rb"))
manifest = tomllib.load(open(root / "desktop/Cargo.toml", "rb"))
pin = json.loads((root / "desktop/rune-pin.json").read_text())
packages = lock["package"]
package_name = manifest["package"]["name"]
rune_names = {
    p["name"] for p in packages
    if p["name"] == "rune" or p["name"].startswith("rune-") or p["name"] == "procwatch"
}
git_packages = [p for p in packages if str(p.get("source", "")).startswith("git+")]
registry_packages = [p for p in packages if str(p.get("source", "")).startswith("registry+")]
workspace_packages = [p for p in packages if not p.get("source")]
root_count = sum(1 for p in packages if p.get("name") == package_name)
summary = inv["summary"]
assert inv["schemaVersion"] == 2
assert summary["lock_packages"] == len(packages) == 321
assert summary["rune_git_packages"] == len(git_packages) == len(rune_names) == 50
assert summary["registry_packages"] == len(registry_packages) == 268
assert summary["workspace_packages"] == len(workspace_packages) == 3
assert summary["recorded_license_files"] == len(pin["licenses"]) == 6
assert summary["license_files_verified"] is True
assert summary["unknown_license_packages"] == len(inv["unknowns"])
assert summary["unknown_registry_packages"] == sum(1 for x in inv["unknowns"] if x["kind"] == "registry")
assert summary["unknown_rune_packages"] == sum(1 for x in inv["unknowns"] if x["kind"] == "rune")
assert summary["notice_required_packages"] == sum(1 for e in inv["packages"] if e["noticeRequired"])
assert len(inv["unknowns"]) == summary["unknown_license_packages"] == 8
assert all(x["status"] == "UNKNOWN" for x in inv["unknowns"])
assert summary["traceable_packages"] == len(packages) - 8 == 313
assert summary["clear_for_release"] is False
assert summary["direct_packages"] == 5
assert summary["release_graph_packages"] == len(packages)
assert summary["unique_license_texts"] > 150
assert summary["license_text_files_collected"] > 500
unknown_ids = {x["id"] for x in inv["unknowns"]}
assert {x["id"] for x in inv["unknowns"] if x["kind"] == "registry"} == {
    "license:winapi-i686-pc-windows-gnu@0.4.0",
    "license:winapi-x86_64-pc-windows-gnu@0.4.0",
    "license:windows_aarch64_msvc@0.36.1",
    "license:windows_i686_gnu@0.36.1",
    "license:windows_i686_msvc@0.36.1",
    "license:windows_x86_64_gnu@0.36.1",
    "license:windows_x86_64_msvc@0.36.1",
}
assert {x["id"] for x in inv["unknowns"] if x["kind"] == "rune"} == {"license:rune-a11y@0.0.1"}
assert sbom["bomFormat"] == "CycloneDX" and sbom["specVersion"] == "1.5"
assert len(sbom["components"]) == len(packages) - root_count == summary["sbom_components"]
names = {c["name"] for c in sbom["components"]}
assert "rune" in names and "tokio" in names and "sing-box" not in names
by_name = {e["name"]: e for e in inv["packages"]}
assert by_name["rune-svg"]["license"] == "MIT AND BSD-3-Clause"
assert by_name["rune-svg"]["licenseStatus"] == "traceable"
assert "desktop/licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt" in by_name["rune-svg"]["noticeFiles"]
assert by_name["rune-text-fonts"]["license"] == "MIT AND OFL-1.1"
assert by_name["rune-text-fonts"]["licenseStatus"] == "traceable"
assert "desktop/licenses/Inter-LICENSE.txt" in by_name["rune-text-fonts"]["noticeFiles"]
assert by_name["rune-a11y"]["license"] == "UNKNOWN"
assert by_name["rune-a11y"]["licenseStatus"] == "unknown"
assert "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md" in by_name["rune-a11y"]["noticeFiles"]
assert summary["provenance_manifest_entries"] == 7
assert summary["provenance_verified_packages"] == 7
assert summary["provenance_manifest_errors"] == 0
assert summary["stale_provenance_entries"] == 0
assert inv["licenseProvenance"]["manifestPath"] == ".github/scripts/desktop_license_provenance.json"
assert inv["licenseProvenance"]["entries"] == 7
assert inv["licenseProvenance"]["issues"] == []
assert inv["licenseProvenance"]["staleEntries"] == []
assert sorted(inv["licenseProvenance"]["verifiedPackages"]) == [
    "alloc-stdlib@0.2.4", "alloc-stdlib@0.3.0", "asn1-rs-impl@0.2.0",
    "boringtun@0.7.1", "r-efi@7.2.0", "rsqlite-vfs@0.2.0", "valuable@0.1.1",
]
manifest_path = root / ".github/scripts/desktop_license_provenance.json"
provenance_dir = root / ".github/scripts/desktop_license_provenance"
manifest_bytes = manifest_path.read_bytes()
assert inv["licenseProvenance"]["manifestSha256"] == hashlib.sha256(manifest_bytes).hexdigest()
assert inv["scope"]["license_provenance_manifest_sha256"] == hashlib.sha256(manifest_bytes).hexdigest()
manifest_doc = json.loads(manifest_bytes)
expected_provenance = {
    ("alloc-stdlib", "0.2.4"): ("BSD-3-Clause", ["BSD-3-Clause"], "ae42d22078b98549e987d2f03d12df7b984fde47"),
    ("alloc-stdlib", "0.3.0"): ("BSD-3-Clause", ["BSD-3-Clause"], "0a81fd6928ea3b33c8cd484aa4575d50ffb98012"),
    ("asn1-rs-impl", "0.2.0"): ("MIT OR Apache-2.0", ["MIT", "Apache-2.0"], "a20e5f7319c896737ad0f2557037817b91ad854f"),
    ("boringtun", "0.7.1"): ("BSD-3-Clause", ["BSD-3-Clause"], "051c9d47dc9c5cb36e461b7d36dcd673820dc98b"),
    ("r-efi", "7.2.0"): ("MIT OR Apache-2.0 OR LGPL-2.1-or-later", ["MIT", "Apache-2.0", "LGPL-2.1-or-later"], "c0371abfefa6e779867c378f62f750747e320ca9"),
    ("rsqlite-vfs", "0.2.0"): ("MIT", ["MIT"], "3d8318430bacd7d6a1aafdf5b5e54fb0fee8d451"),
    ("valuable", "0.1.1"): ("MIT", ["MIT"], "9efc29b6e58cef28f6566a47aa7e142a55fead77"),
}
def normalize_for_provenance(data):
    text = data.decode("utf-8").replace("\r\n", "\n").replace("\r", "\n")
    return ("\n".join(line.rstrip() for line in text.split("\n")).rstrip() + "\n").encode("utf-8")
manifest_keys = set()
for package in manifest_doc["packages"]:
    key = (package["name"], package["version"])
    manifest_keys.add(key)
    expected_expr, expected_options, expected_commit = expected_provenance[key]
    assert package["spdxExpression"] == expected_expr
    assert package["spdxOptions"] == expected_options
    assert package["upstream"]["commit"] == expected_commit
    assert package["crate"]["vcsCommit"] == expected_commit
    assert package["repository"].startswith("https://github.com/")
    entry = next(e for e in inv["packages"] if (e["name"], e["version"]) == key)
    prov = entry["licenseProvenance"]
    assert prov["status"] == "verified"
    assert prov["upstreamCommit"] == expected_commit
    assert prov["crateChecksum"] == entry["checksum"]
    assert prov["spdxExpression"] == expected_expr
    assert prov["spdxOptions"] == expected_options
    assert prov["manifestPath"] == ".github/scripts/desktop_license_provenance.json"
    assert entry["license"] == expected_expr and entry["licenseStatus"] == "traceable"
    assert prov["files"], key
    for text_record in package["licenseTexts"]:
        raw = (root / ".github/scripts/desktop_license_provenance" / text_record["storedText"]).read_bytes()
        normalized = normalize_for_provenance(raw)
        assert hashlib.sha256(raw).hexdigest() == text_record["rawSha256"]
        assert hashlib.sha256(normalized).hexdigest() == text_record["lfSha256"]
        assert len(raw) == text_record["rawBytes"] and len(normalized) == text_record["lfBytes"]
        assert text_record["url"].startswith("https://raw.githubusercontent.com/")
        assert f"/{expected_commit}/" in text_record["url"]
        assert text_record["storedText"] == f"texts/{package['name']}@{package['version']}/{text_record['path']}"
        assert text_record["spdx"] in expected_options or text_record["spdx"] == expected_expr
assert manifest_keys == set(expected_provenance)
assert all(
    entry["licenseProvenance"]["files"]
    for entry in inv["packages"]
    if entry["name"] in {"alloc-stdlib", "asn1-rs-impl", "boringtun", "r-efi", "rsqlite-vfs", "valuable"}
)
rune_a11y_review = inv["runeA11yReview"]
assert rune_a11y_review["status"] == "UNKNOWN"
assert rune_a11y_review["legalConclusion"] is False
assert rune_a11y_review["candidateCombinedSpdxExpression"] is None
assert rune_a11y_review["pinnedRev"] == pin["rune_rev"]
assert rune_a11y_review["workspaceDeclaredLicense"] == "MIT"
assert rune_a11y_review["packageLicenseField"] == {"workspace": True}
assert {f["path"] for f in rune_a11y_review["reviewFiles"]} >= {
    "crates/rune-a11y/Cargo.toml",
    "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
    "crates/rune-a11y/src/geometry.rs",
}
assert any(p["project"] == "AccessKit" and p["declaredOption"] == "Apache-2.0 OR MIT"
           for p in rune_a11y_review["identifiedDerivedPortions"])
assert any(p["project"] == "Chromium" and p["declaredOption"].startswith("BSD-style")
           for p in rune_a11y_review["identifiedDerivedPortions"])
assert any(p["project"] == "kurbo" and p["declaredOption"] == "Apache-2.0 OR MIT"
           for p in rune_a11y_review["identifiedDerivedPortions"])
assert rune_a11y_review["missingEvidence"]
assert "crates/rune-a11y/THIRD_PARTY_NOTICES.md" in {
    f["path"] for f in rune_a11y_review["reviewFiles"]
}
assert inv["summary"]["rune_a11y_provenance_errors"] == 0
assert rune_a11y_review["provenanceErrors"] == []
rune_prov_path = root / ".github/scripts/desktop_rune_a11y_provenance.json"
rune_prov_bytes = rune_prov_path.read_bytes()
rune_prov = json.loads(rune_prov_bytes)
assert rune_a11y_review["provenanceManifest"]["manifestSha256"] == hashlib.sha256(rune_prov_bytes).hexdigest()
assert inv["runeA11yProvenance"]["manifestSha256"] == hashlib.sha256(rune_prov_bytes).hexdigest()
assert rune_prov["status"] == "UNKNOWN" and rune_prov["legalConclusion"] is False
assert rune_prov["pinnedRuneRev"] == pin["rune_rev"]
ak_commits = [c["commit"] for c in rune_prov["accesskit"]["commits"]]
assert ak_commits == [
    "f3026222559c7f5f46d8f25cb7404de68eb149f0",
    "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8",
]
ak_crates = {
    c["commit"]: {crate["name"]: (crate["version"], crate["pathInVcs"]) for crate in c["crates"]}
    for c in rune_prov["accesskit"]["commits"]
}
assert ak_crates[ak_commits[0]] == {
    "accesskit": ("0.25.2", "accesskit"),
    "accesskit_macos": ("0.27.2", "adapters/macos"),
    "accesskit_atspi_common": ("0.21.1", "adapters/atspi-common"),
    "accesskit_unix": ("0.24.1", "adapters/unix"),
    "accesskit_windows": ("0.35.2", "adapters/windows"),
}
assert ak_crates[ak_commits[1]] == {
    "accesskit_consumer": ("0.39.3", "accesskit_consumer"),
    "accesskit_android": ("0.10.0", "adapters/android"),
}
ak_texts = {t["path"]: t for t in rune_prov["accesskit"]["licenseTexts"]}
assert set(ak_texts) == {"LICENSE-MIT", "LICENSE-APACHE", "LICENSE.chromium"}
assert ak_texts["LICENSE-MIT"]["rawSha256"] == "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3"
assert ak_texts["LICENSE-APACHE"]["rawSha256"] == "62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a"
assert ak_texts["LICENSE.chromium"]["rawSha256"] == "845022e0c1db1abb41a6ba4cd3c4b674ec290f3359d9d3c78ae558d4c0ed9308"
assert ak_texts["LICENSE.chromium"]["spdx"] is None
assert "BSD-style" in ak_texts["LICENSE.chromium"]["licenseName"]
for path, item in ak_texts.items():
    stored = root / ".github/scripts/desktop_license_provenance" / item["storedText"]
    raw = stored.read_bytes()
    assert hashlib.sha256(raw).hexdigest() == item["rawSha256"]
    assert item["url"] == f"https://raw.githubusercontent.com/AccessKit/accesskit/{ak_commits[0]}/{path}"
    assert item["commits"] == ak_commits
    assert item["storedText"] == f"texts/rune-a11y/accesskit/{path}"
assert rune_prov["kurbo"]["version"] == "0.8.3"
assert rune_prov["kurbo"]["vcsCommit"] == "1ca29449bb4e654baa45ee7f9b901d642c1efc1d"
assert rune_prov["kurbo"]["crateChecksum"] == "7a53776d271cfb873b17c618af0298445c88afc52837f3e948fa3fafd131f449"
assert rune_prov["kurbo"]["spdxExpression"] == "MIT OR Apache-2.0"
assert rune_prov["kurbo"]["spdxOptions"] == ["MIT", "Apache-2.0"]
assert any(b["runePath"] == "crates/rune-a11y/src/geometry.rs"
           for b in rune_prov["kurbo"]["fileBoundary"])
assert "48111521439b76c1a8687418a4b20f9b705eac6d" in " ".join(rune_prov["kurbo"]["evidence"])
kurbo_texts = {t["path"]: t for t in rune_prov["kurbo"]["licenseTexts"]}
assert set(kurbo_texts) == {"LICENSE-MIT", "LICENSE-APACHE"}
assert kurbo_texts["LICENSE-MIT"]["rawSha256"] == "23c23145f6eac25c28cdcc03d38506a5712a9a8cffb5bd5301457f6173ea696e"
assert kurbo_texts["LICENSE-APACHE"]["rawSha256"] == "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30"
for path, item in kurbo_texts.items():
    stored = root / ".github/scripts/desktop_license_provenance" / item["storedText"]
    assert hashlib.sha256(stored.read_bytes()).hexdigest() == item["rawSha256"]
    assert item["url"] == f"https://raw.githubusercontent.com/linebender/kurbo/1ca29449bb4e654baa45ee7f9b901d642c1efc1d/{path}"
    assert item["storedText"] == f"texts/rune-a11y/kurbo/{path}"
assert rune_prov["chromium"]["upstreamCommitPinned"] is False
assert rune_prov["chromium"]["upstreamCommit"] is None
assert rune_prov["chromium"]["status"] == "UNVERIFIED"
assert rune_prov["chromium"]["attribution"]["spdx"] is None
assert "BSD-style" in rune_prov["chromium"]["attribution"]["licenseName"]
assert rune_a11y_review["chromium"]["upstreamCommitPinned"] is False
assert rune_a11y_review["accesskit"]["commits"][0]["commit"] == ak_commits[0]
assert rune_a11y_review["kurbo"]["version"] == "0.8.3"
assert by_name["tokio"]["license"] == "MIT" and by_name["tokio"]["licenseStatus"] == "traceable"
assert by_name["tokio"]["licenseFiles"]
assert by_name["proxybot-desktop-spike"]["licenseStatus"] == "traceable"
assert by_name["proxybot-core"]["licenseStatus"] == "traceable"
assert by_name["proxybot-engine"]["licenseStatus"] == "traceable"
legacy = next(
    e for e in inv["packages"]
    if e["declaredLicenseRaw"] == "MIT/Apache-2.0" and e["licenseStatus"] == "traceable"
)
assert legacy["license"] == "MIT OR Apache-2.0"
invalid_hash = []
for entry in inv["packages"]:
    assert entry["source"] is not None or entry["kind"] == "workspace"
    assert "releaseGraph" in entry and "direct" in entry
    if entry["licenseStatus"] == "traceable":
        assert entry["license"] != "UNKNOWN"
        assert entry["licenseFiles"], entry["name"]
        assert entry["noticeFiles"], entry["name"]
        for f in entry["licenseFiles"]:
            p = out / f["bundlePath"]
            if not p.is_file() or hashlib.sha256(p.read_bytes()).hexdigest() != f["sha256"]:
                invalid_hash.append((entry["name"], f["bundlePath"]))
assert not invalid_hash, invalid_hash[:5]
for record in inv["bundle"]["files"]:
    p = out / record["path"]
    assert p.is_file(), record["path"]
    assert hashlib.sha256(p.read_bytes()).hexdigest() == record["sha256"]
    assert p.stat().st_size == record["bytes"]
notices = (out / "THIRD_PARTY_NOTICES.md").read_text()
licenses = (out / "THIRD_PARTY_LICENSES.md").read_text()
for uid in sorted(unknown_ids):
    assert uid in notices
assert "MIT AND BSD-3-Clause" in notices and "MIT AND OFL-1.1" in notices
assert "rune-a11y" in notices and "AccessKit" in notices
assert "Registry license provenance" in notices
assert ".github/scripts/desktop_license_provenance.json" in notices
assert "Verified packages:" in notices
assert "rune-a11y review mapping (UNKNOWN, no legal conclusion)" in notices
assert "kurbo" in notices and "Chromium" in notices
assert "AccessKit-bundled LICENSE.chromium" in notices
assert "Pinned rune-a11y upstream evidence" in notices
assert ".github/scripts/desktop_rune_a11y_provenance.json" in notices
assert "f3026222559c7f5f46d8f25cb7404de68eb149f0" in notices
assert "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8" in notices
assert "1ca29449bb4e654baa45ee7f9b901d642c1efc1d" in notices
assert "kurbo 0.8.3 license texts" in notices
assert "MIT License" in licenses
by_sbom = {c["name"]: c for c in sbom["components"]}
assert by_sbom["rune-svg"]["licenses"] == [{"expression": "MIT AND BSD-3-Clause"}]
assert by_sbom["rune-text-fonts"]["licenses"] == [{"expression": "MIT AND OFL-1.1"}]
assert by_sbom["rune-a11y"]["licenses"][0]["name"].startswith("UNKNOWN")
assert by_sbom["tokio"]["licenses"] == [{"license": {"id": "MIT"}}]
assert by_sbom["asn1-rs-impl"]["licenses"] == [{"expression": "MIT OR Apache-2.0"}]
assert by_sbom["r-efi"]["licenses"] == [{"expression": "MIT OR Apache-2.0 OR LGPL-2.1-or-later"}]
assert by_sbom["alloc-stdlib"]["licenses"] == [{"license": {"id": "BSD-3-Clause"}}]
assert by_sbom["valuable"]["licenses"] == [{"license": {"id": "MIT"}}]
asn1_props = {p["name"]: p["value"] for p in by_sbom["asn1-rs-impl"]["properties"]}
assert asn1_props["proxybot:license_provenance_manifest"] == ".github/scripts/desktop_license_provenance.json"
assert asn1_props["proxybot:license_provenance_commit"] == "a20e5f7319c896737ad0f2557037817b91ad854f"
assert asn1_props["proxybot:spdx_options"] == "MIT,Apache-2.0"
assert len(asn1_props["proxybot:license_provenance_raw_sha256"].split(",")) == 2
assert asn1_props["proxybot:license_provenance_lf_sha256"] == asn1_props["proxybot:license_provenance_raw_sha256"]
r_efi_props = {p["name"]: p["value"] for p in by_sbom["r-efi"]["properties"]}
assert r_efi_props["proxybot:spdx_options"] == "MIT,Apache-2.0,LGPL-2.1-or-later"
assert any(
    "RUNE-A11Y-THIRD_PARTY_NOTICES.md" in p["value"]
    for p in by_sbom["rune-a11y"]["properties"] if p["name"] == "proxybot:notice_files"
)
print("inventory/SBOM/license-notice bundle assertions passed")
PY
pass "deterministic desktop inventory/SBOM (counts derived from Cargo.lock; per-package Rune licenses/notices and UNKNOWN rune-a11y modeled)"
if python3 "$INVENTORY" --output-dir "$TMP/inventory-strict" --require-clear \
  > "$TMP/inventory-strict.out" 2>&1; then
  fail "inventory --require-clear accepted UNKNOWN license packages"
fi
grep -q '8 UNKNOWN license packages block stable' "$TMP/inventory-strict.out" || fail "UNKNOWN license stable block diagnostic missing"
pass "inventory --require-clear blocks stable while UNKNOWN rune-a11y and seven target-only Windows import-library licenses remain"
POLICY="$ROOT/.github/scripts/desktop_community_release_policy.json"
COMMUNITY_SCRIPT="$ROOT/.github/scripts/desktop_community_release_policy.py"
if python3 "$INVENTORY" --output-dir "$TMP/community-inventory" --require-clear \
  --community-release-policy "$POLICY" --verify-output \
  > "$TMP/community-inventory.out" 2>&1; then
  :
else
  cat "$TMP/community-inventory.out" >&2
  fail "community policy inventory generation failed"
fi
grep -q 'COMMUNITY_RELEASE_POLICY: PASS mode=open-source-community' "$TMP/community-inventory.out" || fail "community policy PASS marker missing"
python3 "$COMMUNITY_SCRIPT" validate-policy --policy "$POLICY" > "$TMP/community-validate.out" 2>&1 || fail "community policy validation failed"
grep -q 'COMMUNITY_POLICY_VALIDATE: PASS' "$TMP/community-validate.out" || fail "community policy validate marker missing"
python3 - "$TMP/community-inventory" "$ROOT" <<'PY'
import hashlib, json, sys
from pathlib import Path
out, root = Path(sys.argv[1]), Path(sys.argv[2])
inv = json.loads((out / "THIRD_PARTY_INVENTORY.json").read_text())
s = inv["summary"]
assert s["unknown_license_packages"] == 8
assert s["unknown_packages"] == [
    "license:rune-a11y@0.0.1",
    "license:winapi-i686-pc-windows-gnu@0.4.0",
    "license:winapi-x86_64-pc-windows-gnu@0.4.0",
    "license:windows_aarch64_msvc@0.36.1",
    "license:windows_i686_gnu@0.36.1",
    "license:windows_i686_msvc@0.36.1",
    "license:windows_x86_64_gnu@0.36.1",
    "license:windows_x86_64_msvc@0.36.1",
]
assert s["unknown_registry_packages"] == 7 and s["unknown_rune_packages"] == 1
assert s["traceable_packages"] == 321 - 8
assert s["clear_for_release"] is False
a11y = next(e for e in inv["packages"] if e["name"] == "rune-a11y" and e["version"] == "0.0.1")
assert a11y["license"] == "UNKNOWN" and a11y["licenseStatus"] == "unknown"
required = {
    "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3",
    "62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a",
    "845022e0c1db1abb41a6ba4cd3c4b674ec290f3359d9d3c78ae558d4c0ed9308",
    "23c23145f6eac25c28cdcc03d38506a5712a9a8cffb5bd5301457f6173ea696e",
    "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}
assert required <= {f["sha256"] for f in a11y["licenseFiles"]}
for h in required:
    p = out / f"licenses/texts/{h}.txt"
    assert p.is_file() and hashlib.sha256(p.read_bytes()).hexdigest() == h
notices = (out / "THIRD_PARTY_NOTICES.md").read_text()
licenses = (out / "THIRD_PARTY_LICENSES.md").read_text()
assert "rune-a11y" in notices and "AccessKit" in notices
for h in required:
    assert f"### SHA-256 `{h}`" in licenses
sbom = json.loads((out / "THIRD_PARTY_SBOM.cdx.json").read_text())
a11y_sbom = next(c for c in sbom["components"] if c["name"] == "rune-a11y")
assert a11y_sbom["licenses"][0]["name"].startswith("UNKNOWN")
print("community inventory assertions passed")
PY
if python3 "$INVENTORY" --output-dir "$TMP/community-missing-policy" --require-clear \
  --community-release-policy "$TMP/does-not-exist-policy.json" > "$TMP/community-missing-policy.out" 2>&1; then
  fail "community mode accepted a missing owner policy"
fi
grep -q 'owner-approved open-source community release policy missing' "$TMP/community-missing-policy.out" || fail "community missing-policy diagnostic missing"
python3 - "$POLICY" "$TMP/policy-wrong-version.json" <<'PY'
import json, sys
from pathlib import Path
data = json.loads(Path(sys.argv[1]).read_text())
data["policyVersion"] = "2"
Path(sys.argv[2]).write_text(json.dumps(data, indent=2) + "\n")
PY
if python3 "$INVENTORY" --output-dir "$TMP/community-wrong-policy" --require-clear \
  --community-release-policy "$TMP/policy-wrong-version.json" > "$TMP/community-wrong-policy.out" 2>&1; then
  fail "community mode accepted a wrong-version owner policy"
fi
grep -q 'policyVersion.*owner-approved value\|community release policy SHA-256 mismatch' "$TMP/community-wrong-policy.out" || fail "community wrong-policy diagnostic missing"
pass "open-source-community policy mode keeps rune-a11y UNKNOWN and bundles required texts; missing/tampered/wrong-version policy rejected; strict --require-clear unchanged"
python3 - "$ROOT" "$TMP/inventory" <<'PY'
import importlib.util, json, shutil, sys, tarfile, tempfile
from pathlib import Path

root, inv_dir = Path(sys.argv[1]), Path(sys.argv[2])
spec = importlib.util.spec_from_file_location("desktop_release_inventory", root / ".github/scripts/desktop_release_inventory.py")
mod = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = mod
spec.loader.exec_module(mod)
LicenseFile = mod.LicenseFile
LicenseError = mod.LicenseError

def textfile(name="LICENSE-MIT", text="MIT License\n"):
    norm = mod.normalize_license_text(text)
    return LicenseFile(name, norm, mod.sha256_text(norm), len(norm.encode()), "test")

def expect_raises(fn, needle):
    try:
        fn()
    except LicenseError as error:
        assert needle in str(error), (needle, str(error))
    else:
        raise AssertionError(f"expected LicenseError containing {needle!r}")

assert mod.parse_spdx_expression("MIT AND")[0] is None
assert mod.parse_spdx_expression("Not-A-License")[0] is None
assert mod.parse_spdx_expression("(MIT OR Apache-2.0")[0] is None
assert mod.parse_spdx_expression("MIT/Apache-2.0") == ("MIT OR Apache-2.0", "legacy-slash-normalized")
assert mod.resolve_registry_license("MIT AND", [textfile()])[1] == "unknown"
assert mod.resolve_registry_license("Not-A-License", [textfile()])[1] == "unknown"
empty_tar = Path(tempfile.mkdtemp()) / "missing-1.0.0.crate"
with tarfile.open(empty_tar, "w:gz") as archive:
    data = b"readme only"
    import io
    info = tarfile.TarInfo("missing-1.0.0/README.md")
    info.size = len(data)
    archive.addfile(info, io.BytesIO(data))
files, errors = mod.scan_crate_license_texts(empty_tar, "missing@1.0.0")
assert files == [] and errors == []
license_expr, status, reason = mod.resolve_registry_license("MIT", files)
assert status == "unknown" and "no LICENSE" in reason and license_expr == "MIT"
assert mod.resolve_rune_policy("rune-not-in-audited-policy", {})[1] == "unknown"
root_notices = {"LICENSE": textfile("LICENSE"), "THIRD_PARTY_NOTICES.md": textfile("THIRD_PARTY_NOTICES.md")}
expect_raises(lambda: mod.resolve_rune_policy("rune-svg", root_notices), "Rune notice missing")
expect_raises(lambda: mod.resolve_rune_policy("rune-text-fonts", root_notices), "Rune notice missing")
expect_raises(lambda: mod.resolve_rune_policy("rune-a11y", root_notices), "Rune notice missing")
expect_raises(
    lambda: mod.verify_required_files(
        {"desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md"}, set(), "desktop/licenses"
    ),
    "missing required files",
)
assert mod.resolve_rune_policy("rune-a11y", {
    **root_notices,
    "crates/rune-a11y/THIRD_PARTY_NOTICES.md": textfile("THIRD_PARTY_NOTICES.md"),
})[1] == "unknown"
tmp_copy = Path(tempfile.mkdtemp()) / "bundle"
shutil.copytree(inv_dir, tmp_copy)
inv = json.loads((tmp_copy / "THIRD_PARTY_INVENTORY.json").read_text())
mod.verify_bundle_integrity(tmp_copy, inv)
notices = tmp_copy / "THIRD_PARTY_NOTICES.md"
notices.write_text(notices.read_text() + "tampered\n")
expect_raises(lambda: mod.verify_bundle_integrity(tmp_copy, inv), "hash/bytes mismatch")
shutil.rmtree(tmp_copy)
shutil.copytree(inv_dir, tmp_copy)
license_text = next((tmp_copy / "licenses/texts").glob("*.txt"))
license_text.write_text(license_text.read_text() + "tampered\n")
expect_raises(lambda: mod.verify_bundle_integrity(tmp_copy, inv), "hash/bytes mismatch")
shutil.rmtree(tmp_copy)
hash_file = Path(tempfile.mkdtemp()) / "notice.txt"
hash_file.write_text("real\n")
expect_raises(lambda: mod.verify_hash(hash_file, "0" * 64, "test"), "SHA-256 mismatch")

# --- pinned license provenance: positive lookup plus fail-closed negatives ---
manifest_path = root / ".github/scripts/desktop_license_provenance.json"
provenance_dir = root / ".github/scripts/desktop_license_provenance"
base_state = mod.load_provenance_state(manifest_path, provenance_dir)
assert not base_state["errors"] and len(base_state["byKey"]) == 7
inputs = mod.read_inputs()
lock_by_key = {(p["name"], p["version"]): p for p in inputs["packages"]}
meta_by_key = inputs["metadata_packages"]
alloc_key = ("alloc-stdlib", "0.2.4")

def copy_provenance():
    temp = Path(tempfile.mkdtemp())
    manifest = temp / "desktop_license_provenance.json"
    texts = temp / "desktop_license_provenance"
    shutil.copy2(manifest_path, manifest)
    shutil.copytree(provenance_dir, texts)
    return temp, manifest, texts

def mutated_provenance(mutator, tamper=None):
    temp, manifest, texts = copy_provenance()
    doc = json.loads(manifest.read_text())
    entry = next(
        item for item in doc["packages"]
        if item["name"] == "alloc-stdlib" and item["version"] == "0.2.4"
    )
    mutator(doc, entry)
    manifest.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
    if tamper:
        tamper(texts)
    return temp, manifest, texts, mod.load_provenance_state(manifest, texts)

def find_entry(doc, name, version):
    return next(
        item for item in doc["packages"]
        if item["name"] == name and item["version"] == version
    )

missing_state = mod.load_provenance_state(
    Path(tempfile.mkdtemp()) / "missing.json", Path(tempfile.mkdtemp())
)
assert any("manifest missing" in error for error in missing_state["errors"])
assert not missing_state["byKey"]
texts, record, errors = mod.verify_provenance_entry(
    None, lock_by_key[alloc_key], meta_by_key[alloc_key]
)
assert texts == [] and record is None
assert any("missing pinned license provenance entry" in error for error in errors)

def tamper_stored(path):
    target = path / "texts/asn1-rs-impl@0.2.0/LICENSE-MIT"
    target.write_bytes(target.read_bytes() + b"tampered\n")

temp, manifest, texts_dir, state = mutated_provenance(lambda doc, entry: None, tamper_stored)
assert any("asn1-rs-impl@0.2.0" in error and "SHA-256 mismatch" in error for error in state["errors"])
assert ("asn1-rs-impl", "0.2.0") not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry["licenseTexts"][0].__setitem__("rawSha256", "0" * 64)
)
assert any("alloc-stdlib@0.2.4" in error and "raw SHA-256 mismatch" in error for error in state["errors"])
assert alloc_key not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry["licenseTexts"][0].__setitem__("url", "https://evil.example/LICENSE")
)
assert any("URL does not match the pinned official raw URL" in error for error in state["errors"])
assert alloc_key not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry.__setitem__("spdxOptions", ["MIT"])
)
assert any("spdxOptions must explicitly equal" in error for error in state["errors"])
assert alloc_key not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

def spoof_repository(doc, entry):
    entry["repository"] = "https://github.com/evil/alloc-stdlib"
    entry["licenseTexts"][0]["url"] = (
        "https://raw.githubusercontent.com/evil/alloc-stdlib/"
        "ae42d22078b98549e987d2f03d12df7b984fde47/LICENSE"
    )

temp, manifest, texts_dir, state = mutated_provenance(spoof_repository)
assert alloc_key in state["byKey"]
texts, record, errors = mod.verify_provenance_entry(
    state["byKey"][alloc_key], lock_by_key[alloc_key], meta_by_key[alloc_key]
)
assert any("repository differs from Cargo metadata official repository" in error for error in errors)
assert not texts
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry.__setitem__("version", "0.2.3")
)
stale = mod.provenance_stale_entries(state, inputs["packages"])
assert "alloc-stdlib@0.2.3" in stale
assert alloc_key not in state["byKey"]
texts, record, errors = mod.verify_provenance_entry(
    state["byKey"].get(alloc_key), lock_by_key[alloc_key], meta_by_key[alloc_key]
)
assert any("missing pinned license provenance entry" in error for error in errors)
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry["crate"].__setitem__("checksum", "0" * 64)
)
assert alloc_key in state["byKey"]
texts, record, errors = mod.verify_provenance_entry(
    state["byKey"][alloc_key], lock_by_key[alloc_key], meta_by_key[alloc_key]
)
assert any("checksum differs from Cargo.lock checksum" in error for error in errors)
shutil.rmtree(temp, ignore_errors=True)

crate = mod.crate_cache_path("alloc-stdlib", "0.2.4")
assert crate is not None and crate.is_file()
tampered_crate = Path(tempfile.mkdtemp()) / "alloc-stdlib-0.2.4.crate"
shutil.copy2(crate, tampered_crate)
tampered_crate.write_bytes(tampered_crate.read_bytes() + b"tampered")
texts, record, errors = mod.verify_provenance_entry(
    base_state["byKey"][alloc_key], lock_by_key[alloc_key], meta_by_key[alloc_key],
    crate_path=tampered_crate,
)
assert any("archive SHA-256 differs from Cargo.lock checksum" in error for error in errors)
assert not texts

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: None,
    lambda path: (path / "texts/alloc-stdlib@0.2.4/LICENSE").unlink(),
)
assert any("stored provenance text missing" in error for error in state["errors"])
assert alloc_key not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

temp, manifest, texts_dir, state = mutated_provenance(
    lambda doc, entry: entry.__setitem__("declaredLicenseRaw", "MIT")
)
assert any("spdxExpression must equal the normalized declared license" in error for error in state["errors"])
assert alloc_key not in state["byKey"]
shutil.rmtree(temp, ignore_errors=True)

def wrong_commit(doc, entry):
    bad_commit = "1" * 40
    entry["crate"]["vcsCommit"] = bad_commit
    entry["upstream"]["commit"] = bad_commit
    entry["licenseTexts"][0]["url"] = (
        f"https://raw.githubusercontent.com/dropbox/rust-alloc-no-stdlib/{bad_commit}/LICENSE"
    )

temp, manifest, texts_dir, state = mutated_provenance(wrong_commit)
assert alloc_key in state["byKey"]
texts, record, errors = mod.verify_provenance_entry(
    state["byKey"][alloc_key], lock_by_key[alloc_key], meta_by_key[alloc_key]
)
assert any("sha1 differs from manifest vcsCommit" in error for error in errors)
assert not texts
shutil.rmtree(temp, ignore_errors=True)

# End-to-end: a tampered/wrong provenance entry must leave its package UNKNOWN
# and make --require-clear fail, not silently clear it.
def run_mutated_manifest(mutator):
    temp, manifest, texts_dir = copy_provenance()
    doc = json.loads(manifest.read_text())
    mutator(doc)
    manifest.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
    original_manifest, original_dir = mod.PROVENANCE_MANIFEST, mod.PROVENANCE_DIR
    try:
        mod.PROVENANCE_MANIFEST = manifest
        mod.PROVENANCE_DIR = texts_dir
        mutated_inputs = mod.read_inputs()
        mutated_inv, _, _ = mod.build_outputs(mutated_inputs)
        return mutated_inv, mod.require_clear_failures(mutated_inv)
    finally:
        mod.PROVENANCE_MANIFEST = original_manifest
        mod.PROVENANCE_DIR = original_dir
        shutil.rmtree(temp, ignore_errors=True)

def wrong_r_efi_checksum(doc):
    find_entry(doc, "r-efi", "7.2.0")["crate"]["checksum"] = "0" * 64

mutated_inv, failures = run_mutated_manifest(wrong_r_efi_checksum)
r_efi_entry = next(e for e in mutated_inv["packages"] if e["name"] == "r-efi" and e["version"] == "7.2.0")
assert r_efi_entry["licenseStatus"] == "unknown"
assert any("license provenance rejected" in e["reason"] for e in mutated_inv["unknowns"] if e["id"] == "license:r-efi@7.2.0")
assert mutated_inv["summary"]["provenance_manifest_errors"] >= 1
assert any("license provenance issues block stable" in failure for failure in failures)

def stale_alloc_version(doc):
    find_entry(doc, "alloc-stdlib", "0.2.4")["version"] = "0.2.3"

mutated_inv, failures = run_mutated_manifest(stale_alloc_version)
assert mutated_inv["summary"]["stale_provenance_entries"] == 1
assert "alloc-stdlib@0.2.3" in mutated_inv["licenseProvenance"]["staleEntries"]
assert any(e["id"] == "license:alloc-stdlib@0.2.4" for e in mutated_inv["unknowns"])
assert any("stale provenance entry" in issue for issue in mutated_inv["licenseProvenance"]["issues"])
assert any("license provenance issues block stable" in failure for failure in failures)

# --- rune-a11y D6-I provenance: verified AccessKit/kurbo evidence, Chromium gap ---
rune_manifest_path = root / ".github/scripts/desktop_rune_a11y_provenance.json"
rune_provenance_dir = root / ".github/scripts/desktop_license_provenance"
rune_valid_rev = json.loads(rune_manifest_path.read_text())["pinnedRuneRev"]
rune_notice_sha = mod.RUNE_A11Y_NOTICE_SHA256
rune_base = mod.load_rune_a11y_provenance(
    rune_valid_rev, rune_notice_sha, rune_manifest_path, rune_provenance_dir
)
assert rune_base["errors"] == []
assert rune_base["state"]["status"] == "UNKNOWN"
assert rune_base["state"]["accesskit"]["commits"][0]["commit"] == "f3026222559c7f5f46d8f25cb7404de68eb149f0"
assert rune_base["state"]["accesskit"]["commits"][1]["commit"] == "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8"
assert rune_base["state"]["kurbo"]["version"] == "0.8.3"
assert rune_base["state"]["chromium"]["upstreamCommitPinned"] is False

def copy_rune_provenance():
    temp = Path(tempfile.mkdtemp())
    texts = temp / "desktop_license_provenance"
    shutil.copytree(rune_provenance_dir, texts)
    manifest = temp / "desktop_rune_a11y_provenance.json"
    shutil.copy2(rune_manifest_path, manifest)
    return temp, manifest, texts

def mutated_rune_provenance(mutator, notice_sha=None, tamper=None):
    temp, manifest, texts = copy_rune_provenance()
    doc = json.loads(manifest.read_text())
    mutator(doc)
    manifest.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
    if tamper:
        tamper(texts)
    result = mod.load_rune_a11y_provenance(
        rune_valid_rev, notice_sha or rune_notice_sha, manifest, texts
    )
    return temp, result

temp, result = mutated_rune_provenance(
    lambda doc: doc["accesskit"]["commits"][0]["crates"][0].__setitem__("version", "0.25.3")
)
assert any("crate versions/vcs paths differ" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: doc["kurbo"].__setitem__("version", "0.8.4")
)
assert any("kurbo version must be" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: doc["accesskit"].__setitem__("repository", "https://github.com/evil/accesskit")
)
assert any("accesskit repository must be the official" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: doc["accesskit"]["licenseTexts"][0].__setitem__(
        "url", "https://evil.example/LICENSE-MIT"
    )
)
assert any("URL does not match the pinned official raw URL" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: doc["kurbo"].__setitem__("vcsCommit", "0" * 40)
)
assert any("kurbo vcsCommit differs" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: None,
    tamper=lambda path: (path / "texts/rune-a11y/kurbo/LICENSE-MIT").unlink(),
)
assert any("stored text missing" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

def tamper_rune_accesskit_license(path):
    target = path / "texts/rune-a11y/accesskit/LICENSE-MIT"
    target.write_bytes(target.read_bytes() + b"tampered\n")

temp, result = mutated_rune_provenance(lambda doc: None, tamper=tamper_rune_accesskit_license)
assert any("raw SHA-256 differs from pinned upstream hash" in error for error in result["errors"])
assert any("raw hash/bytes differ from stored text" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(lambda doc: None, notice_sha="0" * 64)
assert any("pinned rune-a11y notice hash mismatch" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

temp, result = mutated_rune_provenance(
    lambda doc: doc.__setitem__("runeNoticeSha256", "0" * 64)
)
assert any("pinned rune-a11y notice hash mismatch" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

def try_to_clear_rune_a11y(doc):
    doc["status"] = "traceable"

temp, result = mutated_rune_provenance(try_to_clear_rune_a11y)
assert any("rune-a11y status must remain UNKNOWN" in error for error in result["errors"])
shutil.rmtree(temp, ignore_errors=True)

def try_to_pin_chromium(doc):
    doc["chromium"]["upstreamCommitPinned"] = True
    doc["chromium"]["upstreamCommit"] = "0" * 40
    doc["chromium"]["status"] = "VERIFIED"
    doc["chromium"]["attribution"]["spdx"] = "BSD-3-Clause"

temp, result = mutated_rune_provenance(try_to_pin_chromium)
errors = result["errors"]
assert any("Chromium upstream revision must remain explicitly unverified" in error for error in errors)
assert any("Chromium provenance status must remain UNVERIFIED" in error for error in errors)
assert any("SPDX option must be None" in error for error in errors)
shutil.rmtree(temp, ignore_errors=True)

# End-to-end: every key geometry/hash/declaration tamper must be reported in
# provenanceErrors, stay UNKNOWN, and block --require-clear.
def run_mutated_rune_inventory(mutator):
    temp, manifest, texts = copy_rune_provenance()
    doc = json.loads(manifest.read_text())
    mutator(doc)
    manifest.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
    original_rune_manifest, original_provenance_dir = mod.RUNE_A11Y_PROVENANCE, mod.PROVENANCE_DIR
    try:
        mod.RUNE_A11Y_PROVENANCE = manifest
        mod.PROVENANCE_DIR = texts
        mutated_inputs = mod.read_inputs()
        mutated_inv, _, _ = mod.build_outputs(mutated_inputs)
        return mutated_inv, mod.require_clear_failures(mutated_inv)
    finally:
        mod.RUNE_A11Y_PROVENANCE = original_rune_manifest
        mod.PROVENANCE_DIR = original_provenance_dir
        shutil.rmtree(temp, ignore_errors=True)

def set_geometry_field(field, value):
    def mutate(doc):
        doc["kurbo"]["fileBoundary"][0][field] = value
    return mutate

def set_accesskit_commit_field(field, value):
    def mutate(doc):
        doc["accesskit"]["commits"][0][field] = value
    return mutate

def set_nested(container, field, value):
    def mutate(doc):
        doc[container][field] = value
    return mutate

tamper_cases = [
    ("wrong accesskit version", lambda doc: doc["accesskit"]["commits"][0]["crates"][0].__setitem__("version", "0.25.3"), "crate versions/vcs paths differ"),
    ("geometry runeSha256", set_geometry_field("runeSha256", "0" * 64), "kurbo fileBoundary differs"),
    ("geometry accesskitSha256", set_geometry_field("accesskitSha256", "0" * 64), "kurbo fileBoundary differs"),
    ("geometry accesskit4811152Sha256", set_geometry_field("accesskit4811152Sha256", "0" * 64), "kurbo fileBoundary differs"),
    ("geometry accesskitCommit", set_geometry_field("accesskitCommit", "0" * 40), "kurbo fileBoundary differs"),
    ("geometry accesskitSourceCommit", set_geometry_field("accesskitSourceCommit", "0" * 40), "kurbo fileBoundary differs"),
    ("geometry note", set_geometry_field("note", "fake"), "kurbo fileBoundary differs"),
    ("accesskit tags", set_accesskit_commit_field("tags", ["fake"]), "tags differs from the audited metadata"),
    ("accesskit date", set_accesskit_commit_field("date", "fake"), "date differs from the audited metadata"),
    ("accesskit subject", set_accesskit_commit_field("subject", "fake"), "subject differs from the audited metadata"),
    ("accesskit evidence", set_accesskit_commit_field("evidence", ["fake"]), "accesskit commit"),
    ("accesskit boundary evidence", set_nested("accesskit", "boundaryEvidence", ["fake"]), "accesskit boundaryEvidence"),
    ("kurbo evidence", set_nested("kurbo", "evidence", ["fake"]), "kurbo evidence"),
    ("chromium headers", set_nested("chromium", "chromiumHeaderFilesAtAccessKit", ["fake"]), "Chromium header file list differs"),
    ("chromium evidence", set_nested("chromium", "evidence", ["fake"]), "Chromium provenance evidence"),
    ("chromium missingEvidence", set_nested("chromium", "missingEvidence", ["fake"]), "Chromium provenance missingEvidence"),
    ("chromium notice", set_nested("chromium", "noticeInPinnedRune", "fake"), "Chromium pinned Rune notice text differs"),
    ("chromium licenseName", lambda doc: doc["chromium"]["attribution"].__setitem__("licenseName", "fake"), "Chromium attribution licenseName differs"),
    ("top missingEvidence", lambda doc: doc.__setitem__("missingEvidence", ["fake"]), "pinned rune-a11y provenance missingEvidence"),
]
for label, mutator, needle in tamper_cases:
    mutated_inv, failures = run_mutated_rune_inventory(mutator)
    errors = mutated_inv["runeA11yReview"]["provenanceErrors"]
    assert mutated_inv["runeA11yReview"]["status"] == "UNKNOWN", label
    assert errors, label
    assert any(needle in error for error in errors), (label, needle, errors)
    assert mutated_inv["summary"]["rune_a11y_provenance_errors"] >= 1, label
    assert any(e["id"] == "license:rune-a11y@0.0.1" for e in mutated_inv["unknowns"]), label
    assert any("rune-a11y provenance issues block stable" in failure for failure in failures), (label, failures)

# --- open-source-community owner policy negatives and notice-preserved bundle ---
policy_path = root / ".github/scripts/desktop_community_release_policy.json"
policy_state = mod.load_community_release_policy(policy_path)
assert policy_state["errors"] == []
base_inputs = mod.read_inputs()
base_inv, base_sbom, base_files = mod.build_outputs(base_inputs)
assert mod.community_policy_failures(base_inv, base_sbom, base_files, policy_path) == []
assert mod.require_clear_failures(base_inv), "strict --require-clear must stay failing"

def mutated_policy_result(mutator):
    temp = Path(tempfile.mkdtemp())
    target = temp / "desktop_community_release_policy.json"
    shutil.copy2(policy_path, target)
    doc = json.loads(target.read_text())
    mutator(doc)
    target.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
    try:
        return mod.load_community_release_policy(target)
    finally:
        shutil.rmtree(temp, ignore_errors=True)

policy_tamper_cases = [
    ("policyVersion", lambda doc: doc.__setitem__("policyVersion", "2")),
    ("mode", lambda doc: doc.__setitem__("mode", "strict-commercial")),
    ("allowedUnknowns", lambda doc: doc.__setitem__("allowedUnknowns", [])),
    ("pinned", lambda doc: doc["pinned"].__setitem__("lockfileSha256", "0" * 64)),
    ("requiredTexts", lambda doc: doc["requiredTexts"].__setitem__("accesskit-LICENSE-MIT", "0" * 64)),
    ("releaseConstraints", lambda doc: doc["releaseConstraints"].__setitem__("signed", True)),
    ("appStore", lambda doc: doc["releaseConstraints"].__setitem__("appStore", True)),
    ("appleTrustClaim", lambda doc: doc["releaseConstraints"].__setitem__("appleTrustClaim", True)),
    ("ownerApproval", lambda doc: doc["ownerApproval"].__setitem__("approved", False)),
]
for label, mutator in policy_tamper_cases:
    result = mutated_policy_result(mutator)
    assert result["errors"], label
    assert any("community release policy" in error for error in result["errors"]), (label, result["errors"])
    assert any("SHA-256 mismatch" in error or "owner-approved value" in error for error in result["errors"]), (label, result["errors"])
missing_policy = mod.load_community_release_policy(Path(tempfile.mkdtemp()) / "missing-policy.json")
assert missing_policy["errors"] and any("policy missing" in error for error in missing_policy["errors"])

required_text_path = "licenses/texts/23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3.txt"
missing_text = {
    key: value for key, value in base_files.items() if key != required_text_path
}
failures = mod.community_policy_failures(base_inv, base_sbom, missing_text, policy_path)
assert any("required license text missing" in failure for failure in failures), failures
tampered_text = dict(base_files)
tampered_text[required_text_path] = b"tampered\n"
failures = mod.community_policy_failures(base_inv, base_sbom, tampered_text, policy_path)
assert any("required license text hash mismatch" in failure for failure in failures), failures
missing_raw = {
    key: value for key, value in base_files.items()
    if key != "licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md"
}
failures = mod.community_policy_failures(base_inv, base_sbom, missing_raw, policy_path)
assert any("required notice/bundle file missing" in failure for failure in failures), failures
tampered_raw = dict(base_files)
tampered_raw["licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md"] = b"tampered\n"
failures = mod.community_policy_failures(base_inv, base_sbom, tampered_raw, policy_path)
assert any("required notice/bundle file hash mismatch" in failure for failure in failures), failures

rewritten_inv = json.loads(json.dumps(base_inv))
rewritten_a11y = next(
    p for p in rewritten_inv["packages"] if p["name"] == "rune-a11y" and p["version"] == "0.0.1"
)
rewritten_a11y["license"] = "MIT"
rewritten_a11y["licenseStatus"] = "traceable"
failures = mod.community_policy_failures(rewritten_inv, base_sbom, base_files, policy_path)
assert any("rune-a11y must stay license UNKNOWN/unknown" in failure for failure in failures), failures
cleared_inv = json.loads(json.dumps(base_inv))
cleared_inv["summary"]["unknown_license_packages"] = 0
cleared_inv["summary"]["unknown_packages"] = []
failures = mod.community_policy_failures(cleared_inv, base_sbom, base_files, policy_path)
assert any("expected exactly 8 policy-allowed UNKNOWN packages" in failure for failure in failures), failures
rewritten_sbom = json.loads(json.dumps(base_sbom))
sbom_a11y = next(c for c in rewritten_sbom["components"] if c["name"] == "rune-a11y")
sbom_a11y["licenses"] = [{"license": {"id": "MIT"}}]
failures = mod.community_policy_failures(base_inv, rewritten_sbom, base_files, policy_path)
assert any("SBOM must retain rune-a11y UNKNOWN" in failure for failure in failures), failures
print("community policy/notice-preserved negatives passed")
print("negative rune-a11y hardcoded geometry/evidence declaration tests passed")

print("negative license/notice/hash tests passed")
print("negative provenance tests passed")
print("negative rune-a11y provenance tests passed")
PY
pass "negative license tests: wrong SPDX/missing text/unknown package rejected"
pass "negative Rune notice tests: missing BSD/OFL/A11y/root notice rejected (rune-a11y stays UNKNOWN)"
pass "negative notice/hash tests: tampered notices/license text/recorded hash rejected"
pass "negative provenance tests: missing/stale/wrong-version/hash-tampered/spoofed-source rejected; --require-clear blocks remaining UNKNOWN/errors"
pass "negative rune-a11y provenance tests: wrong version/missing text/hash/source/notice and hardcoded geometry/tags/evidence/Chromium headers/missingEvidence tamper rejected; UNKNOWN and --require-clear stay fail-closed"
pass "community policy negatives: policy field/hash tamper and missing/tampered notices/SBOM/UNKNOWN rewrites rejected; strict --require-clear unchanged"


# 4. Preview bundle/archive/manifest + fail-closed negative cases.
VERSION="$(python3 - "$ROOT/desktop/Cargo.toml" <<'PY'
import sys, tomllib
print(tomllib.load(open(sys.argv[1], "rb"))["package"]["version"])
PY
)"
COMMIT=0123456789abcdef0123456789abcdef01234567
TAG="desktop-v${VERSION}-preview.1"
python3 - "$TMP/fake-desktop-binary" "$TMP/fake-desktop-x64" "$TMP/fake-desktop-script" <<'PY'
import os, struct, sys
from pathlib import Path


def macho(path: str, cputype: int) -> None:
    # Minimal thin 64-bit little-endian Mach-O MH_EXECUTE header fixture.
    header = struct.pack("<IiiIIIII", 0xFEEDFACF, cputype, 0, 2, 0, 0, 0, 0)
    Path(path).write_bytes(header)
    os.chmod(path, 0o755)


macho(sys.argv[1], 0x0100000C)  # arm64
macho(sys.argv[2], 0x01000007)  # x86_64, must be rejected
Path(sys.argv[3]).write_text("#!/bin/sh\necho fake desktop binary\n")
os.chmod(sys.argv[3], 0o755)
PY
# D6-H package icon source negatives: missing/wrong magic/truncated/empty refuse packaging.
python3 - "$ROOT" "$TMP/inventory" "$TMP" "$VERSION" <<'PY'
import contextlib, importlib.util, io, pathlib, sys, tempfile, types
root, inv_dir, tmp = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
version = sys.argv[4]
sys.path.insert(0, str(root / ".github/scripts"))
spec = importlib.util.spec_from_file_location("desktop_release_package", root / ".github/scripts/desktop_release_package.py")
pkg = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pkg)
valid = (root / "desktop/assets/ProxyBot.icns").read_bytes()
work = pathlib.Path(tempfile.mkdtemp(prefix="d6h-icon-negative-"))

def expect_package_icon_failure(label, icon_path, needle):
    old = pkg.ICON_SOURCE
    pkg.ICON_SOURCE = icon_path
    try:
        args = types.SimpleNamespace(
            binary=str(tmp / "fake-desktop-binary"),
            tag=f"desktop-v{version}-preview.1",
            version=version,
            commit="0123456789abcdef0123456789abcdef01234567",
            channel="preview",
            output_dir=str(work / label),
            inventory_dir=str(inv_dir),
            signing_evidence=None,
        )
        stderr = io.StringIO()
        try:
            with contextlib.redirect_stderr(stderr):
                pkg.package(args)
        except SystemExit as exc:
            assert exc.code != 0
            output = stderr.getvalue()
            assert needle in output, f"{label} diagnostic missing {needle!r}: {output!r}"
        else:
            raise AssertionError(f"package accepted {label} icon source")
    finally:
        pkg.ICON_SOURCE = old

expect_package_icon_failure("missing", work / "missing.icns", "app icon missing")
for label, data, needle in [
    ("empty", b"", "empty ICNS app icon"),
    ("wrong-magic", b"NOTANICNS" + b"\0" * 32, "wrong ICNS app icon magic"),
    ("truncated", valid[:64], "truncated/trailing ICNS app icon"),
]:
    path = work / f"{label}.icns"
    path.write_bytes(data)
    expect_package_icon_failure(label, path, needle)
print("package icon source negative tests passed")
PY
pass "negative package icon source tests: missing/wrong-magic/truncated/empty icon refused"

PACKAGE_OUT="$TMP/package-out"
for bad_arch in x64 script; do
  if python3 "$PACKAGE" package \
    --binary "$TMP/fake-desktop-$bad_arch" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
    --channel preview --output-dir "$TMP/bad-arch-$bad_arch" --inventory-dir "$TMP/inventory" \
    > "$TMP/bad-arch-$bad_arch.out" 2>&1; then
    fail "package accepted $bad_arch binary instead of arm64 Mach-O"
  fi
  if [ "$bad_arch" = x64 ]; then
    grep -q 'not arm64' "$TMP/bad-arch-$bad_arch.out" || fail "x64 rejection diagnostic missing"
  else
    grep -q 'Mach-O' "$TMP/bad-arch-$bad_arch.out" || fail "script rejection diagnostic missing"
  fi
done
pass "package requires an arm64 Mach-O executable; x86_64 Mach-O and script fixtures rejected"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_OUT" --inventory-dir "$TMP/inventory" \
  --gateway-host-program "$TMP/fake-desktop-binary" \
  > "$TMP/package.out" 2>&1 || { cat "$TMP/package.out" >&2; fail "preview package failed"; }
grep -q 'DESKTOP_PACKAGE_OK' "$TMP/package.out" || fail "package success marker missing"
python3 "$PACKAGE" verify --artifact-dir "$PACKAGE_OUT" --channel preview \
  --expected-tag "$TAG" --expected-commit "$COMMIT" > "$TMP/verify.out" 2>&1 || { cat "$TMP/verify.out" >&2; fail "preview verify failed"; }
grep -qx 'DESKTOP_PREVIEW_VERIFY: PASS' "$TMP/verify.out" || fail "preview verify marker missing"
python3 "$COMMUNITY_SCRIPT" verify-artifact --artifact-dir "$PACKAGE_OUT" --policy "$POLICY" \
  > "$TMP/community-artifact.out" 2>&1 || { cat "$TMP/community-artifact.out" >&2; fail "community artifact policy verification failed"; }
grep -q 'COMMUNITY_ARTIFACT_VERIFY: PASS' "$TMP/community-artifact.out" || fail "community artifact verify marker missing"
cp -R "$PACKAGE_OUT" "$TMP/community-artifact-bad"
python3 - "$TMP/community-artifact-bad/release-manifest.json" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
doc = json.loads(p.read_text())
doc["release"]["channel"] = "stable"
doc["release"]["preview"] = False
p.write_text(json.dumps(doc, indent=2) + "\n")
PY
if python3 "$COMMUNITY_SCRIPT" verify-artifact --artifact-dir "$TMP/community-artifact-bad" --policy "$POLICY" \
  > "$TMP/community-artifact-stable.out" 2>&1; then
  fail "community artifact verifier accepted an unsigned Preview as stable"
fi
grep -q 'only permits an explicitly unsigned Preview channel' "$TMP/community-artifact-stable.out" || fail "community stable-claim diagnostic missing"
python3 - "$TMP/community-artifact-bad/release-manifest.json" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
doc = json.loads(p.read_text())
doc["release"]["channel"] = "preview"
doc["release"]["preview"] = True
doc["signing"] = {
    "status": "signed-notarized",
    "unsigned": False,
    "signed": True,
    "notarized": True,
    "stapled": True,
    "gatekeeper": True,
    "appleTrust": True,
    "evidence": {"selfAttested": True},
}
p.write_text(json.dumps(doc, indent=2) + "\n")
PY
if python3 "$COMMUNITY_SCRIPT" verify-artifact --artifact-dir "$TMP/community-artifact-bad" --policy "$POLICY" \
  > "$TMP/community-artifact-signed.out" 2>&1; then
  fail "community artifact verifier accepted signed/notarized claims"
fi
grep -q 'must be explicitly unsigned-preview-not-notarized' "$TMP/community-artifact-signed.out" || fail "community signed-claim diagnostic missing"
python3 - "$COMMUNITY_SCRIPT" "$POLICY" "$PACKAGE" "$TMP" "$PACKAGE_OUT" <<'PY'
import json, pathlib, shutil, subprocess, sys
community, policy, package, tmp, package_out = sys.argv[1:6]
tmp = pathlib.Path(tmp)
package_out = pathlib.Path(package_out)
base = json.loads((package_out / "release-manifest.json").read_text())

def run_case(label, mutate, needle):
    dest = tmp / f"community-meta-{label}"
    shutil.copytree(package_out, dest)
    doc = json.loads((dest / "release-manifest.json").read_text())
    mutate(doc)
    (dest / "release-manifest.json").write_text(json.dumps(doc, indent=2) + "\n")
    proc = subprocess.run(
        [sys.executable, community, "verify-artifact", "--artifact-dir", str(dest), "--policy", policy],
        capture_output=True, text=True, encoding="utf-8", errors="replace",
    )
    output = proc.stdout + proc.stderr
    assert proc.returncode != 0, f"{label}: community verifier accepted tampered manifest: {output}"
    assert "DESKTOP_COMMUNITY_POLICY_BLOCKED:" in output, (label, output)
    assert needle in output, (label, needle, output)
    print(f"negative community metadata {label} rejected")

cases = [
    ("version", lambda d: d["release"].__setitem__("version", "9.9.9"), "release.version differs"),
    ("tag", lambda d: d["release"].__setitem__("tag", "desktop-v0.0.1-preview.9"), "differs from release.tag"),
    ("preview-number", lambda d: d["release"].__setitem__("previewNumber", "9"), "release.previewNumber differs"),
    ("missing-version", lambda d: d["release"].pop("version"), "release.version is missing"),
    ("missing-tag", lambda d: d["release"].pop("tag"), "release.tag is missing"),
    ("missing-preview-number", lambda d: d["release"].pop("previewNumber"), "release.previewNumber is missing"),
    ("type-version", lambda d: d["release"].__setitem__("version", 1), "release.version is missing or not a string"),
    ("type-tag", lambda d: d["release"].__setitem__("tag", {}), "release.tag is missing or not a string"),
    ("type-preview-number", lambda d: d["release"].__setitem__("previewNumber", 1), "release.previewNumber is missing or not a string"),
]
for label, mutate, needle in cases:
    run_case(label, mutate, needle)
dest = tmp / "community-meta-version"
proc = subprocess.run(
    [sys.executable, package, "verify", "--artifact-dir", str(dest), "--channel", "preview"],
    capture_output=True, text=True, encoding="utf-8", errors="replace",
)
assert proc.returncode != 0 and "DESKTOP_RELEASE_BLOCKED:" in proc.stderr, (
    proc.returncode, proc.stdout, proc.stderr,
)
print("combined package verify still rejects manifest version tamper")
PY
pass "community artifact verifier rejects manifest release.version/tag/previewNumber tamper and missing/wrong-type fields; package verify preserved"
python3 - "$PACKAGE_OUT" "$TAG" "$VERSION" "$COMMIT" "$TMP/inventory/THIRD_PARTY_INVENTORY.json" <<'PY'
import hashlib, json, plistlib, tarfile, sys
from pathlib import Path
out = Path(sys.argv[1]); tag, version, commit = sys.argv[2:5]
inv = json.loads(Path(sys.argv[5]).read_text())
manifest = json.loads((out / "release-manifest.json").read_text())
assert manifest["release"] == {
    "channel": "preview", "preview": True, "tag": tag, "version": version,
    "previewNumber": "1", "commit": commit,
}
assert manifest["signing"]["status"] == "unsigned-preview-not-notarized"
assert manifest["signing"]["unsigned"] is True
assert manifest["signing"]["adHocSigned"] is True
assert manifest["signing"]["developerIdSigned"] is False
assert manifest["signing"]["notarized"] is False and manifest["signing"]["stapled"] is False and manifest["signing"]["gatekeeper"] is False
assert manifest["platforms"]["windows"]["status"] == "compile-boundary-only-not-a-preview-artifact"
assert manifest["platforms"]["windows"]["signing"] == "unsigned-not-configured"
assert manifest["archive"]["name"] == f"proxybot-desktop-{version}-preview-macos-arm64.tar.gz"
assert len(manifest["licenses"]["licenseFiles"]) == len(inv["licenses"])
assert manifest["licenses"]["unknownLicensePackages"] == inv["summary"]["unknown_license_packages"]
assert manifest["licenses"]["unknownRegistryPackages"] == inv["summary"]["unknown_registry_packages"]
assert manifest["licenses"]["unknownRunePackages"] == inv["summary"]["unknown_rune_packages"]
assert manifest["licenses"]["noticeRequiredPackages"] == inv["summary"]["notice_required_packages"]
assert manifest["licenses"]["thirdPartyLicenses"] == "THIRD_PARTY_LICENSES.md"
assert manifest["licenses"]["thirdPartyNoticesSha256"] == hashlib.sha256((out / "THIRD_PARTY_NOTICES.md").read_bytes()).hexdigest()
assert manifest["licenses"]["thirdPartyLicensesSha256"] == hashlib.sha256((out / "THIRD_PARTY_LICENSES.md").read_bytes()).hexdigest()
bundle_info = plistlib.loads((out / "ProxyBot.app/Contents/Info.plist").read_bytes())
assert bundle_info["CFBundleIconFile"] == "ProxyBot.icns"
assert bundle_info["CFBundleIconName"] == "ProxyBot"
bundle_icon = out / "ProxyBot.app/Contents/Resources/ProxyBot.icns"
assert bundle_icon.is_file() and bundle_icon.read_bytes()[:4] == b"icns"
assert manifest["icon"]["file"] == "ProxyBot.app/Contents/Resources/ProxyBot.icns"
assert manifest["icon"]["sha256"] == hashlib.sha256(bundle_icon.read_bytes()).hexdigest()
assert manifest["icon"]["bytes"] == bundle_icon.stat().st_size
assert manifest["icon"]["CFBundleIconFile"] == "ProxyBot.icns"
assert manifest["icon"]["CFBundleIconName"] == "ProxyBot"
host_meta = manifest["bundle"]["gatewayHostProgram"]
host_rel = "ProxyBot.app/Contents/Resources/bin/proxybot"
host_file = out / host_rel
assert host_meta == {
    "path": host_rel,
    "kind": "bundled-lite-cli-sidecar",
    "sha256": hashlib.sha256(host_file.read_bytes()).hexdigest(),
    "bytes": host_file.stat().st_size,
    "executable": True,
}
assert host_file.stat().st_mode & 0o111
assert host_file.read_bytes()[:4] == b"\xcf\xfa\xed\xfe"
assert host_file.read_bytes()[4:8] == (0x0100000C).to_bytes(4, "little")
assert any(r["path"] == host_rel
           and r["sha256"] == host_meta["sha256"]
           and r["bytes"] == host_meta["bytes"] for r in manifest["files"])
assert any(r["path"] == "ProxyBot.app/Contents/Resources/ProxyBot.icns"
           and r["sha256"] == manifest["icon"]["sha256"]
           and r["bytes"] == manifest["icon"]["bytes"] for r in manifest["files"])
helper_rel = "ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper"
helper_plist_rel = "ProxyBot.app/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist"
helper_file = out / helper_rel
helper_plist = out / helper_plist_rel
helper_meta = manifest["bundle"]["helperProgram"]
assert helper_meta == {
    "path": helper_rel,
    "kind": "contract-test-only-fixture",
    "sha256": hashlib.sha256(helper_file.read_bytes()).hexdigest(),
    "bytes": helper_file.stat().st_size,
    "executable": True,
    "plistPath": helper_plist_rel,
    "plistSha256": hashlib.sha256(helper_plist.read_bytes()).hexdigest(),
    "plistBytes": helper_plist.stat().st_size,
}, helper_meta
assert helper_file.stat().st_mode & 0o111
assert helper_file.read_bytes()[:4] == b"\xcf\xfa\xed\xfe"
assert helper_file.read_bytes()[4:8] == (0x0100000C).to_bytes(4, "little")
assert helper_plist.stat().st_mode & 0o111 == 0
helper_plist_doc = plistlib.loads(helper_plist.read_bytes())
assert helper_plist_doc["Label"] == "com.proxybot.desktop.helper"
assert helper_plist_doc["BundleProgram"] == "Contents/Library/HelperTools/ProxyBotHelper"
assert helper_plist_doc["RunAtLoad"] is True and helper_plist_doc["KeepAlive"] is True
assert helper_plist_doc["StandardOutPath"] == "/Library/Logs/ProxyBot/helper.log"
assert helper_plist_doc["StandardErrorPath"] == "/Library/Logs/ProxyBot/helper.log"
assert any(r["path"] == helper_rel
           and r["sha256"] == helper_meta["sha256"]
           and r["bytes"] == helper_meta["bytes"] for r in manifest["files"])
assert any(r["path"] == helper_plist_rel
           and r["sha256"] == helper_meta["plistSha256"]
           and r["bytes"] == helper_meta["plistBytes"] for r in manifest["files"])
with tarfile.open(out / manifest["archive"]["name"], "r:gz") as archive:
    members = {m.name: m for m in archive.getmembers()}
    names = set(members)
    binary_header = archive.extractfile(members["ProxyBot.app/Contents/MacOS/ProxyBot"]).read(32)
    host_member = members[host_rel]
    host_header = archive.extractfile(host_member).read(32)
    helper_member = members[helper_rel]
    helper_header = archive.extractfile(helper_member).read(32)
    assert helper_plist_rel in members
assert binary_header[:4] == b"\xcf\xfa\xed\xfe"
assert binary_header[4:8] == (0x0100000C).to_bytes(4, "little")
assert host_member.mode & 0o111, "tar must preserve the sidecar executable bit"
assert helper_member.mode & 0o111, "tar must preserve the privileged helper executable bit"
assert helper_header[:4] == b"\xcf\xfa\xed\xfe"
assert helper_header[4:8] == (0x0100000C).to_bytes(4, "little")
assert host_header[:4] == b"\xcf\xfa\xed\xfe"
assert host_header[4:8] == (0x0100000C).to_bytes(4, "little")
for required in [
    "ProxyBot.app/Contents/Info.plist", "ProxyBot.app/Contents/MacOS/ProxyBot",
    host_rel,
    "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json",
    "RELEASE-STATUS.txt", "LICENSE", "licenses/RUNE-LICENSE.txt", "licenses/Inter-LICENSE.txt",
    "licenses/IBMPlexMono-LICENSE.txt",
    "ProxyBot.app/Contents/Resources/ProxyBot.icns",
    "ProxyBot.app/Contents/Resources/THIRD_PARTY_LICENSES.md",
]:
    assert required in names, required
assert not any("proxybot-min" in name or name.startswith("minimal/") for name in names)
print("preview manifest/archive assertions passed")
PY
pass "unsigned Preview bundle/archive/checksums/source manifest and license/SBOM inclusion"
pass "open-source-community artifact policy passes unsigned Preview bundle and rejects stable/signed/notarized claims"

# Production packaging must require an explicitly supplied arm64 sidecar;
# the synthetic fixture is available only in the explicit contract-test mode.
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$TMP/prod-no-sidecar" --inventory-dir "$TMP/inventory" \
  > "$TMP/prod-no-sidecar.out" 2>&1; then
  fail "production package accepted a missing Gateway host sidecar"
fi
grep -q 'requires --gateway-host-program' "$TMP/prod-no-sidecar.out" || fail "production missing-sidecar diagnostic missing"
for bad_sidecar in x64 script; do
  if python3 "$PACKAGE" package \
    --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
    --channel preview --output-dir "$TMP/bad-sidecar-$bad_sidecar" --inventory-dir "$TMP/inventory" \
    --gateway-host-program "$TMP/fake-desktop-$bad_sidecar" \
    > "$TMP/bad-sidecar-$bad_sidecar.out" 2>&1; then
    fail "package accepted $bad_sidecar Gateway host sidecar"
  fi
  grep -q 'Gateway host sidecar' "$TMP/bad-sidecar-$bad_sidecar.out" || fail "$bad_sidecar sidecar diagnostic missing"
done
pass "package requires an explicit arm64 Gateway host sidecar; x86_64 and script sidecars rejected"

# The no-argument synthetic fixture is accepted only while the contract-test
# fake mode is enabled; production package/verify/policy reject that kind.
PACKAGE_FIXTURE_OUT="$TMP/package-fixture-out"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_FIXTURE_OUT" --inventory-dir "$TMP/inventory" \
  > "$TMP/package-fixture.out" 2>&1 || { cat "$TMP/package-fixture.out" >&2; fail "contract-test fixture package failed"; }
python3 - "$PACKAGE_FIXTURE_OUT" <<'PY'
import json, sys
from pathlib import Path
out = Path(sys.argv[1])
manifest = json.loads((out / "release-manifest.json").read_text())
host = manifest["bundle"]["gatewayHostProgram"]
assert host["kind"] == "contract-test-only-fixture", host
assert host["path"] == "ProxyBot.app/Contents/Resources/bin/proxybot"
assert host["executable"] is True
assert (out / host["path"]).is_file()
PY
python3 "$COMMUNITY_SCRIPT" verify-artifact --artifact-dir "$PACKAGE_FIXTURE_OUT" --policy "$POLICY" \
  > "$TMP/community-fixture.out" 2>&1 || { cat "$TMP/community-fixture.out" >&2; fail "contract-test fixture community policy failed"; }
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" verify \
  --artifact-dir "$PACKAGE_FIXTURE_OUT" --channel preview > "$TMP/prod-fixture-verify.out" 2>&1; then
  fail "production verify accepted the contract-test-only sidecar fixture"
fi
grep -q 'Gateway host sidecar metadata' "$TMP/prod-fixture-verify.out" || fail "production fixture verify diagnostic missing"
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$COMMUNITY_SCRIPT" verify-artifact \
  --artifact-dir "$PACKAGE_FIXTURE_OUT" --policy "$POLICY" > "$TMP/prod-fixture-policy.out" 2>&1; then
  fail "production community policy accepted the contract-test-only sidecar fixture"
fi
grep -q 'must declare the bundled arm64 Lite CLI Gateway host sidecar' "$TMP/prod-fixture-policy.out" || fail "production fixture policy diagnostic missing"
pass "contract-test-only sidecar fixture works only in fake mode; production verify/community policy reject it"

# MIN-96: production packaging requires the pinned sing-box runtime, its
# generated manifest and the GPL-3.0 corresponding source archive.
for case_name in no-singbox no-runtime-manifest no-source-archive; do
  args=(--binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT"
    --channel preview --output-dir "$TMP/prod-runtime-$case_name" --inventory-dir "$TMP/inventory"
    --gateway-host-program "$TMP/fake-desktop-binary"
    --helper-program "$TMP/fake-desktop-binary")
  if [ "$case_name" != "no-singbox" ]; then
    args+=(--singbox-program "$TMP/fake-desktop-binary")
  fi
  if [ "$case_name" = "no-source-archive" ]; then
    args+=(--runtime-manifest "$TMP/runtime-manifest-missing.json")
  fi
  if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" package "${args[@]}" \
    > "$TMP/prod-runtime-$case_name.out" 2>&1; then
    fail "production package accepted missing bundled runtime input: $case_name"
  fi
done
grep -q 'requires --singbox-program' "$TMP/prod-runtime-no-singbox.out" || fail "production missing-sing-box diagnostic missing"
grep -q 'requires --runtime-manifest' "$TMP/prod-runtime-no-runtime-manifest.out" || fail "production missing-runtime-manifest diagnostic missing"
grep -q 'requires --singbox-source-archive' "$TMP/prod-runtime-no-source-archive.out" || fail "production missing-source-archive diagnostic missing"
pass "production packaging requires --singbox-program, --runtime-manifest and --singbox-source-archive"

# Explicit fake-mode sing-box runtime/manifest/source fixtures exercise the real
# component set (bundled-sing-box-runtime / bundled-sing-box-source).
python3 - "$ROOT/desktop/scripts/check_bundled_runtime.py" "$TMP" "$VERSION" <<'PY'
import subprocess, sys
from pathlib import Path
check, tmp, version = sys.argv[1:4]
tmp = Path(tmp)
proc = subprocess.run(
    [sys.executable, check, "generate",
     "--gateway-host-program", str(tmp / "fake-desktop-binary"),
     "--singbox-program", str(tmp / "fake-desktop-binary"),
     "--output", str(tmp / "runtime-manifest.json"),
     "--desktop-version", version, "--fake"],
    capture_output=True, text=True,
)
assert proc.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in proc.stdout, proc.stdout + proc.stderr
print(proc.stdout.strip())
PY
printf 'contract-test-only sing-box corresponding source\n' > "$TMP/sing-box-1.14.4-source.tar.gz"
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$TMP/prod-no-helper" --inventory-dir "$TMP/inventory" \
  --gateway-host-program "$TMP/fake-desktop-binary" \
  --singbox-program "$TMP/fake-desktop-binary" \
  --runtime-manifest "$TMP/runtime-manifest.json" \
  --singbox-source-archive "$TMP/sing-box-1.14.4-source.tar.gz" \
  > "$TMP/prod-no-helper.out" 2>&1; then
  fail "production package accepted a missing privileged ProxyBot helper"
fi
grep -q 'requires --helper-program' "$TMP/prod-no-helper.out" || fail "production missing-helper diagnostic missing"
pass "production packaging requires --helper-program for the bundled privileged helper"
PACKAGE_RUNTIME_OUT="$TMP/package-runtime-out"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_RUNTIME_OUT" --inventory-dir "$TMP/inventory" \
  --gateway-host-program "$TMP/fake-desktop-binary" \
  --helper-program "$TMP/fake-desktop-binary" \
  --singbox-program "$TMP/fake-desktop-binary" \
  --runtime-manifest "$TMP/runtime-manifest.json" \
  --singbox-source-archive "$TMP/sing-box-1.14.4-source.tar.gz" \
  > "$TMP/package-runtime.out" 2>&1 || { cat "$TMP/package-runtime.out" >&2; fail "preview package with bundled runtime failed"; }
python3 "$PACKAGE" verify --artifact-dir "$PACKAGE_RUNTIME_OUT" --channel preview \
  --expected-tag "$TAG" --expected-commit "$COMMIT" > "$TMP/verify-runtime.out" 2>&1 || { cat "$TMP/verify-runtime.out" >&2; fail "preview verify with bundled runtime failed"; }
python3 - "$PACKAGE_RUNTIME_OUT" "$TMP/sing-box-1.14.4-source.tar.gz" "$TMP/fake-desktop-binary" <<'PY'
import hashlib, json, sys, tarfile
from pathlib import Path
out = Path(sys.argv[1]); source = Path(sys.argv[2]); binary = Path(sys.argv[3])
manifest = json.loads((out / "release-manifest.json").read_text())
bundle = manifest["bundle"]
assert bundle["singboxRuntime"]["kind"] == "bundled-sing-box-runtime"
assert bundle["singboxRuntime"]["path"] == "ProxyBot.app/Contents/Resources/bin/sing-box"
assert bundle["singboxRuntime"]["sha256"] == hashlib.sha256(binary.read_bytes()).hexdigest()
runtime = bundle["bundledRuntime"]
assert runtime["manifest"] == "ProxyBot.app/Contents/Resources/runtime/bundled-runtime.manifest.json"
components = {c["name"]: c for c in runtime["components"]}
assert components["sing-box"]["kind"] == "capture-runtime"
assert components["sing-box"]["version"] == "1.14.4"
assert components["sing-box"]["revision"] == "c005f35300ce76427dc285481ec5695f5b179cd2"
assert components["sing-box"]["buildTags"] == ["with_gvisor", "with_quic"]
assert components["sing-box"]["license"]["id"] == "GPL-3.0-only"
assert components["sing-box"]["license"]["sourceOffer"] == "licenses/SING-BOX-SOURCE-OFFER.md"
src = runtime["sourceArchive"]
assert src["kind"] == "bundled-sing-box-source"
assert src["name"] == "sing-box-1.14.4-source.tar.gz"
assert src["sha256"] == hashlib.sha256(source.read_bytes()).hexdigest()
assert src["bytes"] == source.stat().st_size
assert any(f["path"] == "licenses/SING-BOX-GPL-3.0.txt" for f in manifest["licenses"]["bundledRuntimeLicenseFiles"])
archive = out / manifest["archive"]["name"]
with tarfile.open(archive, "r:gz") as handle:
    names = {m.name: m for m in handle.getmembers()}
assert "ProxyBot.app/Contents/Resources/bin/sing-box" in names
assert "ProxyBot.app/Contents/Resources/runtime/bundled-runtime.manifest.json" in names
assert "ProxyBot.app/Contents/Resources/licenses/SING-BOX-GPL-3.0.txt" in names
assert "ProxyBot.app/Contents/Resources/licenses/SING-BOX-SOURCE-OFFER.md" in names
assert "ProxyBot.app/Contents/Resources/licenses/SING-BOX-NOTICES.md" in names
assert names["ProxyBot.app/Contents/Resources/bin/sing-box"].mode & 0o111
assert not any(name.endswith("source.tar.gz") for name in names)
print("bundled runtime release manifest/archive assertions passed")
PY
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" verify \
  --artifact-dir "$PACKAGE_OUT" --channel preview > "$TMP/prod-runtime-fixture.out" 2>&1; then
  fail "production verify accepted contract-test-only sing-box fixture"
fi
grep -q 'bundled sing-box runtime metadata' "$TMP/prod-runtime-fixture.out" || fail "production sing-box fixture diagnostic missing"
cp -R "$PACKAGE_RUNTIME_OUT" "$TMP/helper-fixture-out"
python3 - "$TMP/helper-fixture-out/release-manifest.json" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
doc = json.loads(p.read_text())
doc["bundle"]["helperProgram"]["kind"] = "contract-test-only-fixture"
p.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n")
PY
if env -u D6H_ALLOW_FAKE_ADHOC python3 "$PACKAGE" verify \
  --artifact-dir "$TMP/helper-fixture-out" --channel preview > "$TMP/prod-helper-fixture.out" 2>&1; then
  fail "production verify accepted contract-test-only privileged helper fixture"
fi
grep -q 'privileged helper metadata' "$TMP/prod-helper-fixture.out" || fail "production helper fixture diagnostic missing"
pass "bundled sing-box runtime, runtime manifest, GPL source archive and license material are packaged and verified; fixture kinds rejected in production"

# Rebuilding the same fake binary/tag/version/commit/inventory must produce
# byte-identical archive, sidecar and manifest (deterministic outputs).
PACKAGE_OUT2="$TMP/package-out-2"
python3 "$PACKAGE" package \
  --binary "$TMP/fake-desktop-binary" --tag "$TAG" --version "$VERSION" --commit "$COMMIT" \
  --channel preview --output-dir "$PACKAGE_OUT2" --inventory-dir "$TMP/inventory" \
  --gateway-host-program "$TMP/fake-desktop-binary" \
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

# Stable must remain unconditionally fail-closed even with an all-true JSON or
# a receipt-shaped JSON from another commit/artifact. No vars/evidence bypass.
python3 - "$TMP" "$VERSION" "$COMMIT" <<'PY'
import json, sys
from pathlib import Path
tmp = Path(sys.argv[1]); version, commit = sys.argv[2], sys.argv[3]
all_true = {
    "schemaVersion": 1,
    "channel": "stable",
    "tag": f"desktop-v{version}",
    "commit": commit,
    "bundleId": "com.proxybot.desktop",
    "version": version,
    "developerId": True,
    "hardenedRuntime": True,
    "codesignVerified": True,
    "notarizationStatus": "Accepted",
    "staplerValidated": True,
    "gatekeeperAccepted": True,
}
other_receipt = dict(all_true)
other_receipt.update({
    "tag": "desktop-v9.9.9",
    "commit": "f" * 40,
    "artifact": "proxybot-desktop-9.9.9-macos-arm64.tar.gz",
    "artifactSha256": "0" * 64,
})
(tmp / "stable-all-true.json").write_text(json.dumps(all_true, indent=2) + "\n")
(tmp / "stable-other-receipt.json").write_text(json.dumps(other_receipt, indent=2) + "\n")
PY
if python3 "$PACKAGE" stable-gate --tag "desktop-v${VERSION}" --version "$VERSION" --commit "$COMMIT" \
  --evidence "$TMP/stable-all-true.json" > "$TMP/stable-all-true.out" 2>&1; then
  fail "stable gate accepted hand-written all-true JSON"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-all-true.out" || fail "all-true JSON diagnostic missing"
grep -q 'DESKTOP_STABLE_GATE: PASS' "$TMP/stable-all-true.out" && fail "stable gate printed PASS for all-true JSON"
if python3 "$PACKAGE" stable-gate --tag "desktop-v${VERSION}" --version "$VERSION" --commit "$COMMIT" \
  --evidence "$TMP/stable-other-receipt.json" > "$TMP/stable-other-receipt.out" 2>&1; then
  fail "stable gate accepted receipt-shaped JSON from another commit/artifact"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-other-receipt.out" || fail "other-commit/artifact receipt diagnostic missing"
if python3 "$PACKAGE" package --binary "$TMP/fake-desktop-binary" --tag "desktop-v${VERSION}" --version "$VERSION" --commit "$COMMIT" \
  --channel stable --output-dir "$TMP/stable-out-alltrue" --inventory-dir "$TMP/inventory" \
  --signing-evidence "$TMP/stable-all-true.json" > "$TMP/stable-pkg-alltrue.out" 2>&1; then
  fail "package accepted hand-written all-true JSON for stable"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-pkg-alltrue.out" || fail "stable package all-true diagnostic missing"
if python3 "$PACKAGE" verify --artifact-dir "$PACKAGE_OUT" --channel stable \
  --signing-evidence "$TMP/stable-other-receipt.json" > "$TMP/stable-verify-other.out" 2>&1; then
  fail "verify accepted other commit/artifact receipt for stable"
fi
grep -q 'STABLE_GATE_BLOCKED' "$TMP/stable-verify-other.out" || fail "stable verify other-receipt diagnostic missing"
pass "unsigned Preview fails stable; all-true self-attested JSON and other commit/artifact receipts rejected by stable-gate/package/verify"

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
# extra unlisted file, wrong bundle id/version, non-regular links, duplicate, traversal,
# wrong architecture/malformed binary, previewNumber/archive-name mismatch. Each semantic
# mutation refreshes its archive hash so the intended check fails (not a stale sidecar).
python3 - "$ROOT" "$PACKAGE_OUT" "$TMP" "$PACKAGE" "$COMMUNITY_SCRIPT" "$POLICY" <<'PY'
import gzip, hashlib, io, json, plistlib, shutil, struct, subprocess, sys, tarfile
from pathlib import Path

root, package_out, tmp = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
package_script = Path(sys.argv[4])
community_script = Path(sys.argv[5])
policy_path = Path(sys.argv[6])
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


def read_entries(archive_path: Path) -> dict[str, bytes]:
    with tarfile.open(archive_path, "r:gz") as archive:
        return {m.name: archive.extractfile(m).read() for m in archive.getmembers() if m.isreg()}


def regular(name: str, data: bytes, mode_override: int | None = None):
    info = tarfile.TarInfo(name)
    info.size = len(data)
    info.mtime = 0
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    info.mode = (
        mode_override
        if mode_override is not None
        else (
            0o755
            if name
            in {
                "ProxyBot.app/Contents/MacOS/ProxyBot",
                "ProxyBot.app/Contents/Resources/bin/proxybot",
                "ProxyBot.app/Contents/Resources/bin/sing-box",
                "ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper",
            }
            else 0o644
        )
    )
    return info, data


def special(name: str, type_: bytes, linkname: str):
    info = tarfile.TarInfo(name)
    info.type = type_
    info.linkname = linkname
    info.size = 0
    info.mtime = 0
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    info.mode = 0o777
    return info, None


def macho(cputype: int) -> bytes:
    return struct.pack("<IiiIIIII", 0xFEEDFACF, cputype, 0, 2, 0, 0, 0, 0)


def write_tar(
    archive_path: Path,
    entries: dict[str, bytes],
    extra_members=(),
    duplicate: str | None = None,
    mode_overrides: dict[str, int] | None = None,
) -> None:
    mode_overrides = mode_overrides or {}
    with archive_path.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as archive:
                for name in sorted(entries):
                    info, data = regular(name, entries[name], mode_overrides.get(name))
                    archive.addfile(info, io.BytesIO(data))
                    if name == duplicate:
                        info2, data2 = regular(name, entries[name])
                        archive.addfile(info2, io.BytesIO(data2))
                for info, data in extra_members:
                    archive.addfile(info, io.BytesIO(data) if data is not None else None)


def mutate_archive(mode: str) -> Path:
    out = tmp / f"bad-{mode}"
    if out.exists():
        shutil.rmtree(out)
    shutil.copytree(package_out, out)
    manifest_path = out / "release-manifest.json"
    manifest = json.loads(manifest_path.read_text())
    archive_path = out / manifest["archive"]["name"]
    entries = read_entries(archive_path)
    extra_members = []
    duplicate = None
    mode_overrides: dict[str, int] = {}
    host_path = "ProxyBot.app/Contents/Resources/bin/proxybot"
    singbox_path = "ProxyBot.app/Contents/Resources/bin/sing-box"
    runtime_manifest_path = "ProxyBot.app/Contents/Resources/runtime/bundled-runtime.manifest.json"
    if mode == "tamper":
        with archive_path.open("ab") as handle:
            handle.write(b"tampered")
        return out
    if mode == "preview-number":
        manifest["release"]["previewNumber"] = "2"
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        return out
    if mode == "archive-name":
        manifest["archive"]["name"] = "proxybot-desktop-0.0.1-preview-wrong-macos-arm64.tar.gz"
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        return out
    if mode == "source-archive-missing":
        source_name = manifest["bundle"]["bundledRuntime"]["sourceArchive"]["name"]
        (out / source_name).unlink()
        return out
    if mode == "source-archive-tamper":
        source_name = manifest["bundle"]["bundledRuntime"]["sourceArchive"]["name"]
        with (out / source_name).open("ab") as handle:
            handle.write(b"tampered")
        return out
    if mode == "missing":
        entries.pop("THIRD_PARTY_INVENTORY.json", None)
        entries.pop("THIRD_PARTY_SBOM.cdx.json", None)
    elif mode in ("missing-icon", "wrong-icon-magic", "truncated-icon", "empty-icon",
                  "icon-field-wrong", "icon-name-wrong", "icon-untracked", "icon-metadata-missing"):
        icon_path = "ProxyBot.app/Contents/Resources/ProxyBot.icns"
        if mode == "missing-icon":
            entries.pop(icon_path, None)
        elif mode == "wrong-icon-magic":
            entries[icon_path] = b"NOTANICNS" + entries[icon_path][9:]
        elif mode == "truncated-icon":
            entries[icon_path] = entries[icon_path][:64]
        elif mode == "empty-icon":
            entries[icon_path] = b""
        elif mode in ("icon-field-wrong", "icon-name-wrong"):
            info = plistlib.loads(entries["ProxyBot.app/Contents/Info.plist"])
            if mode == "icon-field-wrong":
                info["CFBundleIconFile"] = "Wrong.icns"
            else:
                info["CFBundleIconName"] = "WrongIcon"
            entries["ProxyBot.app/Contents/Info.plist"] = plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
        icon_bytes = entries.get(icon_path)
        if icon_bytes is not None and mode in ("wrong-icon-magic", "truncated-icon", "empty-icon"):
            manifest["icon"]["sha256"] = hashlib.sha256(icon_bytes).hexdigest()
            manifest["icon"]["bytes"] = len(icon_bytes)
            manifest["files"] = [
                ({**r, "sha256": hashlib.sha256(icon_bytes).hexdigest(), "bytes": len(icon_bytes)}
                 if r["path"] == icon_path else r)
                for r in manifest["files"]
            ]
        if mode == "icon-field-wrong" or mode == "icon-name-wrong":
            for record in manifest["files"]:
                if record["path"] == "ProxyBot.app/Contents/Info.plist":
                    record["sha256"] = hashlib.sha256(entries[record["path"]]).hexdigest()
                    record["bytes"] = len(entries[record["path"]])
        if mode == "icon-untracked":
            manifest["files"] = [r for r in manifest["files"] if r["path"] != icon_path]
        if mode == "icon-metadata-missing":
            manifest.pop("icon", None)
    elif mode == "missing-bundle":
        entries.pop("THIRD_PARTY_LICENSES.md", None)
        entries.pop("THIRD_PARTY_NOTICES.md", None)
    elif mode == "lite":
        entries["proxybot-min-aarch64-apple-darwin.tar.gz"] = b"lite asset"
    elif mode == "extra-unlisted":
        entries["unlisted-extra.txt"] = b"unlisted extra file"
    elif mode == "bundle-id":
        info = plistlib.loads(entries["ProxyBot.app/Contents/Info.plist"])
        info["CFBundleIdentifier"] = "com.proxybot.wrong"
        entries["ProxyBot.app/Contents/Info.plist"] = plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
    elif mode == "bundle-version":
        info = plistlib.loads(entries["ProxyBot.app/Contents/Info.plist"])
        info["CFBundleShortVersionString"] = "9.9.9"
        info["CFBundleVersion"] = "9.9.9"
        entries["ProxyBot.app/Contents/Info.plist"] = plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
    elif mode == "wrong-arch":
        entries["ProxyBot.app/Contents/MacOS/ProxyBot"] = macho(0x01000007)
    elif mode == "malformed-binary":
        entries["ProxyBot.app/Contents/MacOS/ProxyBot"] = b"#!/bin/sh\necho bad\n"
    elif mode == "missing-sidecar":
        entries.pop(host_path, None)
    elif mode == "missing-singbox":
        entries.pop(singbox_path, None)
    elif mode == "missing-runtime-manifest":
        entries.pop(runtime_manifest_path, None)
    elif mode == "sidecar-not-executable":
        mode_overrides[host_path] = 0o644
    elif mode == "sidecar-wrong-arch":
        entries[host_path] = macho(0x01000007)
    elif mode == "sidecar-hash-mismatch":
        manifest["bundle"]["gatewayHostProgram"]["sha256"] = "0" * 64
    elif mode == "sidecar-bytes-mismatch":
        manifest["bundle"]["gatewayHostProgram"]["bytes"] += 1
    elif mode == "sidecar-wrong-kind":
        manifest["bundle"]["gatewayHostProgram"]["kind"] = "unknown-unbundled-program"
    elif mode == "sidecar-metadata-missing":
        manifest["bundle"].pop("gatewayHostProgram", None)
    elif mode == "sidecar-record-mismatch":
        for record in manifest["files"]:
            if record["path"] == host_path:
                record["sha256"] = "0" * 64
    elif mode == "symlink":
        extra_members.append(special("ProxyBot.app/Contents/MacOS/evil-link", tarfile.SYMTYPE, "/etc/passwd"))
    elif mode == "hardlink":
        extra_members.append(special("ProxyBot.app/Contents/MacOS/evil-hardlink", tarfile.LNKTYPE, "ProxyBot.app/Contents/MacOS/ProxyBot"))
    elif mode == "duplicate":
        duplicate = "LICENSE"
    elif mode == "traversal":
        extra_members.append(regular("../escape.txt", b"escape"))
    else:
        raise AssertionError(mode)
    write_tar(archive_path, entries, extra_members, duplicate, mode_overrides)
    if mode in (
        "missing", "missing-icon", "missing-bundle", "bundle-id", "bundle-version",
        "wrong-arch", "malformed-binary", "missing-sidecar", "sidecar-wrong-arch",
        "missing-singbox", "missing-runtime-manifest",
    ):
        for record in manifest["files"]:
            if record["path"] in entries:
                record["sha256"] = hashlib.sha256(entries[record["path"]]).hexdigest()
                record["bytes"] = len(entries[record["path"]])
        manifest["files"] = [r for r in manifest["files"] if r["path"] in entries]
        if mode == "sidecar-wrong-arch":
            manifest["bundle"]["gatewayHostProgram"]["sha256"] = hashlib.sha256(
                entries[host_path]
            ).hexdigest()
            manifest["bundle"]["gatewayHostProgram"]["bytes"] = len(entries[host_path])
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    elif mode in ("wrong-icon-magic", "truncated-icon", "empty-icon", "icon-field-wrong",
                  "icon-name-wrong", "icon-untracked", "icon-metadata-missing"):
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    elif mode in (
        "sidecar-hash-mismatch", "sidecar-bytes-mismatch", "sidecar-wrong-kind",
        "sidecar-metadata-missing", "sidecar-record-mismatch",
    ):
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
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


def expect_community_failure(mode: str, needles: list[str]) -> None:
    out = mutate_archive(mode)
    result = subprocess.run(
        [
            sys.executable,
            str(community_script),
            "verify-artifact",
            "--artifact-dir",
            str(out),
            "--policy",
            str(policy_path),
        ],
        capture_output=True,
        text=True,
    )
    assert result.returncode != 0, f"community policy accepted {mode}"
    output = result.stdout + result.stderr
    assert any(needle in output for needle in needles), f"{mode} community diagnostic: {output}"
    print(f"negative community {mode} rejected: {output.splitlines()[0] if output.splitlines() else ''}")

for mode, needles in [
    ("tamper", ["checksum mismatch"]),
    ("missing", ["missing required license/SBOM/bundle files"]),
    ("missing-bundle", ["missing required license/SBOM/bundle files"]),
    ("missing-icon", ["missing required license/SBOM/bundle files"]),
    ("wrong-icon-magic", ["wrong ICNS app icon magic"]),
    ("truncated-icon", ["truncated/trailing ICNS app icon"]),
    ("empty-icon", ["manifest app icon metadata has invalid bytes", "empty ICNS app icon"]),
    ("icon-field-wrong", ["CFBundleIconFile"]),
    ("icon-name-wrong", ["CFBundleIconName"]),
    ("icon-untracked", ["files not listed in manifest"]),
    ("icon-metadata-missing", ["manifest missing app icon metadata"]),
    ("lite", ["forbidden Lite/profile assets"]),
    ("extra-unlisted", ["files not listed in manifest"]),
    ("symlink", ["non-regular entry"]),
    ("hardlink", ["non-regular entry"]),
    ("duplicate", ["duplicate entries"]),
    ("traversal", ["path traversal"]),
    ("bundle-id", ["wrong bundle id"]),
    ("bundle-version", ["bundle version"]),
    ("wrong-arch", ["not arm64"]),
    ("malformed-binary", ["Mach-O executable"]),
    ("missing-sidecar", ["missing required license/SBOM/bundle files"]),
    ("missing-singbox", ["missing required license/SBOM/bundle files"]),
    ("missing-runtime-manifest", ["missing required license/SBOM/bundle files"]),
    ("source-archive-missing", ["missing bundled sing-box corresponding source archive"]),
    ("source-archive-tamper", ["corresponding source archive hash/bytes differs from manifest"]),
    ("sidecar-not-executable", ["Gateway host sidecar"]),
    ("sidecar-wrong-arch", ["Gateway host sidecar is not arm64"]),
    ("sidecar-hash-mismatch", ["Gateway host sidecar bytes/hash differs from manifest"]),
    ("sidecar-bytes-mismatch", ["Gateway host sidecar bytes/hash differs from manifest"]),
    ("sidecar-wrong-kind", ["Gateway host sidecar metadata is missing or invalid"]),
    ("sidecar-metadata-missing", ["Gateway host sidecar metadata is missing or invalid"]),
    ("sidecar-record-mismatch", ["manifest file checksum mismatch"]),
    ("preview-number", ["previewNumber differs from tag"]),
    ("archive-name", ["archive name"]),
]:
    expect_failure(mode, needles)

for mode, needles in [
    ("missing-sidecar", ["missing bundled Gateway host sidecar"]),
    ("sidecar-not-executable", ["lacks its executable mode bit"]),
    ("sidecar-wrong-arch", ["bundled Gateway host sidecar is not arm64"]),
    ("sidecar-hash-mismatch", ["hash/bytes differs from manifest"]),
    ("sidecar-bytes-mismatch", ["hash/bytes differs from manifest"]),
    ("sidecar-wrong-kind", ["must declare the bundled arm64 Lite CLI Gateway host sidecar"]),
    ("sidecar-metadata-missing", ["must declare the bundled arm64 Lite CLI Gateway host sidecar"]),
    ("sidecar-record-mismatch", ["manifest files record for the bundled Gateway host sidecar is missing or mismatched"]),
]:
    expect_community_failure(mode, needles)
PY
pass "negative archive tests: tamper checksum, missing license/SBOM/notice bundle/icon, wrong/truncated/empty ICNS, wrong Info.plist icon fields, untracked icon, missing icon metadata, Lite asset, extra unlisted file, wrong bundle id/version, links, duplicate, traversal, previewNumber/archive-name mismatch"
pass "negative binary tests: x86_64 Mach-O and malformed/script payload rejected by verify"
pass "negative sidecar tests: missing/non-executable/x86_64/hash/bytes/kind/metadata/files-record rejected by package verify and community policy"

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

# 6. T02 gate read-only published-artifact verification/CLI regression
# (synthetic fixtures + subprocess spy only; no packaging or App launch).
PYTHONDONTWRITEBYTECODE=1 python3 -I "$ROOT/desktop/scripts/test_desktop_gate_artifact.py" \
  > "$TMP/t02-readonly-gates.out" 2>&1 \
  || { cat "$TMP/t02-readonly-gates.out" >&2; fail "T02 read-only gate regression failed"; }
grep -q '^OK' "$TMP/t02-readonly-gates.out" \
  || fail "T02 read-only gate regression did not report OK"
pass "T02 gate read-only artifact CLI/verification regression"

# 7. Workflow YAML parse + security/semantic assertions (PyYAML).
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
if "cargo fetch --locked --manifest-path desktop/Cargo.toml" not in preview_text:
    raise SystemExit("preview workflow must fetch locked registry/Rune inputs before inventory")
if preview_text.count("--require-clear") < 2:
    raise SystemExit("preview workflow must run --require-clear license gate before build and release")
if preview_text.count("--community-release-policy") < 2:
    raise SystemExit("preview workflow must run the explicit owner-approved community release policy")
if preview_text.count("desktop_community_release_policy.py validate-policy") < 1:
    raise SystemExit("preview workflow must validate the owner-approved community policy")
if preview_text.count("desktop_community_release_policy.py verify-artifact") < 2:
    raise SystemExit("preview workflow must verify the community notice policy on the packaged artifact and before publish")
if "THIRD_PARTY_LICENSES.md" not in preview_text:
    raise SystemExit("preview workflow must upload generated THIRD_PARTY_LICENSES.md bundle")
if "licenses/**" not in preview_text:
    raise SystemExit("preview workflow must upload recursive licenses bundle")
for required_target_text in (
    "rustup target add aarch64-apple-darwin",
    "cargo build --release --locked --target aarch64-apple-darwin",
    "desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike",
):
    if required_target_text not in preview_text:
        raise SystemExit(f"preview workflow missing arm64 target requirement: {required_target_text}")
if "desktop/target/release/proxybot-desktop-spike" in preview_text:
    raise SystemExit("preview workflow still uses host-default binary path")
preview_jobs = parsed["preview"]["jobs"]
publish = preview_jobs.get("publish-preview", {})
if publish.get("runs-on") != "macos-latest":
    raise SystemExit("preview publisher must re-verify arm64 binaries on a macOS runner")
release_steps = [s for s in publish.get("steps", []) if "action-gh-release" in str(s.get("uses", ""))]
if not release_steps:
    raise SystemExit("preview workflow missing prerelease publish step")
with_block = release_steps[0].get("with", {})
if with_block.get("prerelease") is not True:
    raise SystemExit("preview release must set prerelease: true")
if "Preview" not in str(with_block.get("name", "")) or "UNSIGNED" not in str(with_block.get("name", "")):
    raise SystemExit("preview release title must say Preview and UNSIGNED")
published = [
    line.strip()
    for line in str(with_block.get("files", "")).splitlines()
    if line.strip()
]
if published != ["release-assets/proxybot-desktop-*-preview-*.tar.gz"]:
    raise SystemExit(
        "public Desktop Release must contain only the installation archive: "
        f"{published!r}"
    )
release_body = str(with_block.get("body", ""))
for required_body_text in [
    "OPEN-SOURCE COMMUNITY PREVIEW",
    "App Store",
    "Gatekeeper",
    "Apple trust",
    "not a stable/GA release",
    "rune-a11y",
]:
    if required_body_text not in release_body:
        raise SystemExit(f"preview release body missing community/unsigned limitation: {required_body_text}")
build_macos = preview_jobs.get("build-macos", {})
build_steps = build_macos.get("steps", [])
target_index = next(
    (i for i, step in enumerate(build_steps) if step.get("name") == "Add macOS arm64 Rust target"),
    None,
)
fetch_indices = [
    i for i, step in enumerate(build_steps)
    if "cargo fetch --locked --manifest-path desktop/Cargo.toml" in str(step.get("run", ""))
]
build_indices = [
    i for i, step in enumerate(build_steps)
    if "cargo build --release --locked --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml"
    in str(step.get("run", ""))
]
helper_build_indices = [
    i for i, step in enumerate(build_steps)
    if "cargo build --release --locked --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml --bin ProxyBotHelper"
    in str(step.get("run", ""))
]
inventory_indices = [
    i for i, step in enumerate(build_steps)
    if "desktop_release_inventory.py" in str(step.get("run", ""))
    and "--require-clear" in str(step.get("run", ""))
    and "--community-release-policy" in str(step.get("run", ""))
]
cache_indices = [
    i for i, step in enumerate(build_steps)
    if str(step.get("uses", "")).startswith("actions/cache@")
]
if target_index is None:
    raise SystemExit("preview build-macos missing Add macOS arm64 Rust target step")
if not fetch_indices:
    raise SystemExit("preview build-macos must run cargo fetch --locked for offline metadata inputs")
if len(fetch_indices) != 1:
    raise SystemExit(f"preview build-macos must have one locked cargo fetch step, got {fetch_indices}")
fetch_index = fetch_indices[0]
if not build_indices or not inventory_indices:
    raise SystemExit("preview build-macos missing build or inventory gate step")
if len(helper_build_indices) != 1:
    raise SystemExit("preview build-macos must build exactly one arm64 ProxyBotHelper release binary")
if not (build_indices[0] < helper_build_indices[0] < inventory_indices[0]):
    raise SystemExit("preview ProxyBotHelper build must run after the desktop build and before the inventory gate")
if not (target_index < fetch_index):
    raise SystemExit("preview build-macos fetch must run after Setup Rust/Add target")
if cache_indices and not (cache_indices[0] < fetch_index):
    raise SystemExit("preview build-macos fetch must run after cargo cache restore for cache reuse")
if not (fetch_index < build_indices[0] and fetch_index < inventory_indices[0]):
    raise SystemExit("preview build-macos fetch must run before build and inventory metadata gate")
if "secrets." in yaml.safe_dump(build_steps[fetch_index], sort_keys=True):
    raise SystemExit("preview build-macos locked cargo fetch must not reference secrets")
if "cargo fetch --locked --manifest-path minimal/Cargo.toml" not in str(
    build_steps[fetch_index].get("run", "")
):
    raise SystemExit("preview build-macos fetch must also prefetch the bundled Lite CLI inputs")
if cache_indices:
    cache_key = str(build_steps[cache_indices[0]].get("with", {}).get("key", ""))
    if "desktop/Cargo.lock" not in cache_key or "minimal/Cargo.lock" not in cache_key:
        raise SystemExit("preview build-macos cargo cache key must cover desktop and minimal lockfiles")
sidecar_build_indices = [
    i for i, step in enumerate(build_steps)
    if "cargo build --release --locked --target aarch64-apple-darwin" in str(step.get("run", ""))
    and "minimal/Cargo.toml" in str(step.get("run", ""))
    and "--target-dir desktop/target" in str(step.get("run", ""))
]
package_indices = [
    i for i, step in enumerate(build_steps)
    if "desktop_release_package.py package" in str(step.get("run", ""))
    and "--gateway-host-program" in str(step.get("run", ""))
    and "desktop/target/aarch64-apple-darwin/release/proxybot" in str(step.get("run", ""))
]
if len(sidecar_build_indices) != 1:
    raise SystemExit(
        "preview build-macos must build exactly one arm64 Lite CLI Gateway host sidecar into desktop/target"
    )
if len(package_indices) != 1:
    raise SystemExit("preview package step must pass the arm64 bundled proxybot sidecar to the packager")
if not (build_indices[0] < sidecar_build_indices[0] < inventory_indices[0]):
    raise SystemExit("preview sidecar build must run after the desktop build and before the inventory gate")
if not (inventory_indices[0] < package_indices[0]):
    raise SystemExit("preview sidecar package step must run after the inventory gate")
singbox_build_indices = [
    i for i, step in enumerate(build_steps)
    if "git -C \"$src\" archive" in str(step.get("run", ""))
    and "with_gvisor,with_quic" in str(step.get("run", ""))
    and "sing-box" in str(step.get("run", ""))
]
runtime_generate_indices = [
    i for i, step in enumerate(build_steps)
    if "check_bundled_runtime.py generate" in str(step.get("run", ""))
]
if len(singbox_build_indices) != 1:
    raise SystemExit("preview build-macos must build exactly one pinned GPL-3.0 sing-box runtime/source")
singbox_run = str(build_steps[singbox_build_indices[0]].get("run", ""))
for required in (
    "c005f35300ce76427dc285481ec5695f5b179cd2",
    "v1.14.4",
    "with_gvisor,with_quic",
    "sing-box-1.14.4-source.tar.gz",
):
    if required not in singbox_run:
        raise SystemExit(f"preview sing-box build step missing pinned input: {required}")
go_setup = [
    step for step in build_steps
    if str(step.get("uses", "")).startswith("actions/setup-go@")
    and str(step.get("with", {}).get("go-version")) == "1.26.10"
]
if len(go_setup) != 1:
    raise SystemExit("preview build-macos must pin Go 1.26.10 for the sing-box runtime build")
if len(runtime_generate_indices) != 1:
    raise SystemExit("preview build-macos must generate exactly one bundled runtime manifest")
runtime_generate_run = str(build_steps[runtime_generate_indices[0]].get("run", ""))
for required in (
    "check_bundled_runtime.py pin",
    "--gateway-host-program",
    "--singbox-program",
    "--desktop-version",
):
    if required not in runtime_generate_run:
        raise SystemExit(f"preview runtime manifest step missing: {required}")
package_run = str(build_steps[package_indices[0]].get("run", ""))
for required in (
    "--helper-program",
    "desktop/target/aarch64-apple-darwin/release/ProxyBotHelper",
    "--singbox-program",
    "--runtime-manifest",
    "--singbox-source-archive",
    "sing-box-1.14.4-source.tar.gz",
):
    if required not in package_run:
        raise SystemExit(f"preview package step must pass bundled runtime input: {required}")
if not (
    sidecar_build_indices[0]
    < singbox_build_indices[0]
    < runtime_generate_indices[0]
    < inventory_indices[0]
    < package_indices[0]
):
    raise SystemExit(
        "preview bundled runtime build/generate steps must run after the sidecar build "
        "and before the inventory/package gates"
    )
upload_steps = [
    step for step in build_steps
    if str(step.get("uses", "")).startswith("actions/upload-artifact@")
]
if not any("sing-box-*-source.tar.gz" in str(step.get("with", {}).get("path", "")) for step in upload_steps):
    raise SystemExit("preview artifact upload must include the sing-box corresponding source archive")
if "desktop/target/release/proxybot" in preview_text:
    raise SystemExit("preview workflow must not use the host-default proxybot CLI path")
if "desktop-v*" not in stable_text:
    raise SystemExit("stable workflow missing desktop-v* tag trigger")
if "vars." in stable_text or "DESKTOP_STABLE_SIGNING_EVIDENCE" in stable_text:
    raise SystemExit("stable workflow must not use mutable vars evidence bypass")
if "--evidence" in stable_text:
    raise SystemExit("stable workflow must not pass evidence JSON to stable gate")
stable = parsed["stable"]
required_stable_secrets = {
    "DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64", "DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD",
    "DESKTOP_MACOS_KEYCHAIN_PASSWORD", "DESKTOP_APPLE_NOTARY_KEY_ID",
    "DESKTOP_APPLE_NOTARY_ISSUER_ID", "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64",
}
allowed_stable_secrets = required_stable_secrets | {"DESKTOP_MACOS_SIGNING_IDENTITY"}
allowed_secret_step_names = (
    "Verify stable signing credential names",
    "credential-gated stable signing/notarization/staple/Gatekeeper dry-run",
)
secret_steps = []
for job_name, job in stable["jobs"].items():
    job_env = job.get("env") or {}
    for key, value in job_env.items():
        if "secrets." in str(value):
            raise SystemExit(f"stable job-level env exposes secret {job_name}/{key}")
    for step in job.get("steps", []):
        step_env = step.get("env") or {}
        refs = [k for k, v in step_env.items() if "secrets." in str(v)]
        step_name = step.get("name", "")
        step_dump = yaml.safe_dump(step, sort_keys=True)
        if refs:
            if not any(allowed in step_name for allowed in allowed_secret_step_names):
                raise SystemExit(f"stable secret env on disallowed step {job_name}/{step_name}")
            if not set(refs) <= allowed_stable_secrets:
                raise SystemExit(f"unexpected stable secret mapping: {refs}")
            if not required_stable_secrets <= set(refs):
                raise SystemExit(f"stable secret step {step_name} missing required secret mappings from its own env")
            secret_steps.append((job_name, step_name, set(refs)))
        if "secrets." in step_dump and not refs:
            raise SystemExit(f"secret reference outside approved stable signing step: {job_name}/{step_name}")
        step_run = str(step.get("run", ""))
        if any(marker in step_run for marker in (
            "cargo build", "desktop_release_inventory.py", "desktop_stable_sign.py verify", "upload-artifact",
        )) and ("secrets." in step_dump or refs):
            raise SystemExit(f"stable build/inventory/verify/upload step must not receive secrets: {job_name}/{step_name}")
if len(secret_steps) != 2:
    raise SystemExit(f"stable workflow must have exactly two step-level secret steps (preflight + signing), got {secret_steps}")
signing_job = stable["jobs"].get("stable-dry-run", {})
if "action-gh-release" in yaml.safe_dump(signing_job, sort_keys=True) or "contents: write" in yaml.safe_dump(signing_job, sort_keys=True):
    raise SystemExit("stable build/signing job must not publish or receive write permission")
publish_stable = stable["jobs"].get("publish-stable", {})
if publish_stable.get("permissions", {}).get("contents") != "write":
    raise SystemExit("stable publish job must have narrowly scoped contents: write")
if not any("action-gh-release" in str(s.get("uses", "")) for s in publish_stable.get("steps", [])):
    raise SystemExit("stable workflow missing verified signed publish job")
if not any("desktop_stable_sign.py verify" in str(s.get("run", "")) for s in publish_stable.get("steps", [])):
    raise SystemExit("stable publish job must re-verify the downloaded signed artifact")
if "desktop-signing-preflight.sh --require-stable" not in stable_text:
    raise SystemExit("stable workflow missing required signing preflight")
if "desktop_stable_sign.py sign" not in stable_text or "desktop_stable_sign.py verify" not in stable_text:
    raise SystemExit("stable workflow missing credential-gated signing/verification script")
if "--bin ProxyBotHelper" not in stable_text or "--helper-program" not in stable_text:
    raise SystemExit("stable workflow must build and pass ProxyBotHelper/helper plist inputs")
if "desktop/target/aarch64-apple-darwin/release/ProxyBotHelper" not in stable_text:
    raise SystemExit("stable workflow must pass the arm64 ProxyBotHelper release path")
if "--require-clear" not in stable_text:
    raise SystemExit("stable workflow missing license/notice closure gate")
if "stable-gate" in stable_text and "--evidence" in stable_text:
    raise SystemExit("stable workflow must not retain an evidence bypass")
if "desktop-stable-dry-run-not-published" not in stable_text:
    raise SystemExit("stable workflow must hand the verified dry-run artifact to a separate publish job")
if "--community-release-policy" in stable_text:
    raise SystemExit("stable workflow must retain strict --require-clear without community policy")
contract_workflow_text = paths["contract"].read_text()
if "secrets." in contract_workflow_text:
    raise SystemExit("contract test workflow must not reference secrets")
if "cargo fetch --locked --manifest-path desktop/Cargo.toml" not in contract_workflow_text:
    raise SystemExit("contract test workflow must fetch locked Desktop inputs before offline metadata gates")
contract_doc = yaml.safe_load(contract_workflow_text)
contract_jobs = contract_doc.get("jobs") or {}
sign_job = contract_jobs.get("stable-sign-fake-tools-sign") or {}
sign_steps = sign_job.get("steps") or []
if not any("desktop_stable_sign_functional_test.py" in str(s.get("run", ""))
           and "--phase sign" in str(s.get("run", "")) for s in sign_steps):
    raise SystemExit("contract workflow must run the functional fake-tools sign phase")
if not any(str(s.get("uses", "")).startswith("actions/upload-artifact@") for s in sign_steps):
    raise SystemExit("contract workflow must upload the fake-tools signed artifact")
download_job = contract_jobs.get("stable-sign-fake-tools-download-verify") or {}
download_steps = download_job.get("steps") or []
if download_job.get("needs") != "stable-sign-fake-tools-sign":
    raise SystemExit("fake-tools download verification must run in a separate dependent job")
if not any(str(s.get("uses", "")).startswith("actions/download-artifact@") for s in download_steps):
    raise SystemExit("fake-tools verify job must download the uploaded artifact")
if not any("desktop_stable_sign_functional_test.py" in str(s.get("run", ""))
           and "--phase verify-downloaded" in str(s.get("run", "")) for s in download_steps):
    raise SystemExit("fake-tools download job must run the verify-downloaded phase")
negative_job = contract_jobs.get("stable-sign-fake-tools-negative-regression") or {}
if not any("desktop_stable_sign_test.py" in str(s.get("run", ""))
           for s in negative_job.get("steps", [])):
    raise SystemExit("contract workflow must run the full fake-tools negative/receipt suite")
for path in paths.values():
    text = path.read_text()
    if "BEGIN PRIVATE KEY" in text or "BEGIN CERTIFICATE" in text:
        raise SystemExit(f"literal credential material in {path}")

# MIN-96/MIN-100 CI-only Desktop package dry-run workflow.
dryrun_path = root / ".github/workflows/desktop-package-dryrun.yml"
dryrun_text = dryrun_path.read_text()
try:
    dryrun = yaml.safe_load(dryrun_text)
except yaml.YAMLError as error:
    raise SystemExit(f"dry-run workflow YAML parse failed: {error}")
if not isinstance(dryrun, dict) or "jobs" not in dryrun:
    raise SystemExit("dry-run workflow has no jobs mapping")
if not set(dryrun["jobs"]) <= {"prepare", "supply-chain", "build-macos"}:
    raise SystemExit(f"dry-run workflow must not gain publish/tag jobs: {sorted(dryrun['jobs'])}")
if "publish" in dryrun["jobs"] or "release" in dryrun["jobs"] or "tag" in dryrun["jobs"]:
    raise SystemExit("dry-run workflow must not contain publish/release/tag jobs")
if any("action-gh-release" in str(s.get("uses", "")) for job in dryrun["jobs"].values() for s in job.get("steps", [])):
    raise SystemExit("dry-run workflow must never create a GitHub Release")
dryrun_code = "\n".join(
    line for line in dryrun_text.splitlines() if not line.lstrip().startswith("#")
)
for forbidden in ("contents: write", "git tag", "action-gh-release", "secrets."):
    if forbidden in dryrun_code:
        raise SystemExit(f"dry-run workflow code must not contain {forbidden!r}")
if "workflow_dispatch:" not in dryrun_text:
    raise SystemExit("dry-run workflow must support manual workflow_dispatch")
for required in (
    "package-dryrun",
    "desktop-v${version}-preview.9999",
    "retention-days: 7",
    "actions/upload-artifact@v7",
    "desktop_release_package.py package",
    "desktop_release_package.py verify",
    "--bin ProxyBotHelper",
    "--helper-program",
    "check_bundled_runtime.py pin",
    "check_bundled_runtime.py generate",
    "--singbox-source-archive",
    "sing-box-1.14.4-source.tar.gz",
    "DRY-RUN-NOTICE.txt",
    'rel.startswith("ProxyBot.app/")',
    "DRY-RUN-CHECKSUMS.sha256",
):
    if required not in dryrun_text:
        raise SystemExit(f"dry-run workflow missing required packaging/verification input: {required}")
if "preview.0" in dryrun_text:
    raise SystemExit("dry-run workflow uses illegal synthetic preview.0 identity")
import importlib.util, re
sys.path.insert(0, str(root / ".github/scripts"))
pkg_spec = importlib.util.spec_from_file_location(
    "desktop_release_package_dryrun", root / ".github/scripts/desktop_release_package.py"
)
pkg_mod = importlib.util.module_from_spec(pkg_spec)
pkg_spec.loader.exec_module(pkg_mod)
dry_tag_match = re.search(r'tag="desktop-v\$\{version\}-preview\.([0-9]+)"', dryrun_text)
if not dry_tag_match:
    raise SystemExit("dry-run workflow synthetic tag is not derived from package version")
synthetic_tag = f"desktop-v0.0.2-preview.{dry_tag_match.group(1)}"
parsed_tag = pkg_mod.parse_tag(synthetic_tag)
if parsed_tag != ("0.0.2", "preview", dry_tag_match.group(1)):
    raise SystemExit(f"dry-run synthetic tag does not parse as a legal preview identity: {parsed_tag}")
pkg_mod.validate_identity(synthetic_tag, "0.0.2", "preview")
print(f"dry-run synthetic tag accepted by packager: {synthetic_tag}")
print("workflow YAML/security assertions passed")
PY
pass "workflow YAML parse + preview unsigned/no-secrets + stable step-scoped secrets, full runtime signing inputs and separately verified publish job"
pass "preview build-macos runs secret-free cargo fetch --locked after target/cache setup and before build/inventory metadata"
pass "preview workflow builds the arm64 minimal CLI sidecar, passes it to the packager, and caches/locks both manifests"

echo "DESKTOP-RELEASE-CONTRACT RESULT: PASS=$PASS"
