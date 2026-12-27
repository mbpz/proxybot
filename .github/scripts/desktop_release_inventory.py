#!/usr/bin/env python3
"""Deterministic Desktop release dependency inventory + CycloneDX SBOM.

Inputs (read-only): desktop/rune-pin.json, desktop/Cargo.toml,
desktop/Cargo.git.toml, desktop/Cargo.lock, desktop/THIRD_PARTY_NOTICES.md,
desktop/licenses/*, root LICENSE, and minimal/Cargo.toml (for the no-Rune guard).
No network, clock or host path is written to the generated files.

Usage:
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR

The generated inventory deliberately marks transitive crates.io license metadata
as UNKNOWN where it has not been independently audited; Rune's six recorded
license/notice texts (Rune, Inter, IBM Plex Mono, rune-a11y, rune-svg) are
verified against desktop/rune-pin.json and copied into inventory metadata.
This is an engineering gate, not legal clearance.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DESKTOP = REPO / "desktop"
PIN = DESKTOP / "rune-pin.json"
MANIFEST = DESKTOP / "Cargo.toml"
GIT_MANIFEST = DESKTOP / "Cargo.git.toml"
LOCK = DESKTOP / "Cargo.lock"
THIRD_PARTY = DESKTOP / "THIRD_PARTY_NOTICES.md"
LICENSES_DIR = DESKTOP / "licenses"
ROOT_LICENSE = REPO / "LICENSE"
MINIMAL_MANIFEST = REPO / "minimal/Cargo.toml"
RUNE_URL = "https://github.com/anomalyco/rune"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fail(message: str) -> None:
    print(f"DESKTOP_RELEASE_INPUTS_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def load_toml(path: Path) -> dict:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def read_inputs() -> dict:
    for path in (
        PIN,
        MANIFEST,
        GIT_MANIFEST,
        LOCK,
        THIRD_PARTY,
        LICENSES_DIR,
        ROOT_LICENSE,
        MINIMAL_MANIFEST,
    ):
        if not path.exists():
            fail(f"missing release input {path.relative_to(REPO)}")

    pin = json.loads(PIN.read_text(encoding="utf-8"))
    rev = pin.get("rune_rev")
    if not isinstance(rev, str) or len(rev) != 40 or any(c not in "0123456789abcdef" for c in rev):
        fail("desktop/rune-pin.json rune_rev is not a full 40-character SHA")
    if pin.get("rune_git") != RUNE_URL:
        fail("desktop/rune-pin.json rune_git is not the pinned Rune URL")
    lock_hash = sha256(LOCK)
    if pin.get("cargo_lock_sha256") != lock_hash:
        fail(
            "desktop/rune-pin.json cargo_lock_sha256 does not match desktop/Cargo.lock; "
            "regenerate pin/lock input through MIN-47"
        )

    manifest = load_toml(MANIFEST)
    git_manifest = load_toml(GIT_MANIFEST)
    package = manifest.get("package") or {}
    package_name = package.get("name")
    version = package.get("version")
    if not package_name or not version:
        fail("desktop/Cargo.toml missing package.name/version")
    for label, data in (("Cargo.toml", manifest), ("Cargo.git.toml", git_manifest)):
        if data.get("patch") or data.get("replace"):
            fail(f"desktop/{label} contains patch/replace entries")
        rune = (data.get("dependencies") or {}).get("rune")
        if not isinstance(rune, dict):
            fail(f"desktop/{label} has no rune dependency")
        if rune.get("git") != RUNE_URL or rune.get("rev") != rev:
            fail(f"desktop/{label} rune git/rev does not match desktop/rune-pin.json")
        if "path" in rune:
            fail(f"desktop/{label} rune dependency is a path dependency")
        features = set(rune.get("features") or [])
        if features != set(pin.get("selected_features") or []):
            fail(f"desktop/{label} rune features differ from desktop/rune-pin.json")
        if set(rune.get("features") or []) != set(
            (git_manifest.get("dependencies") or {}).get("rune", {}).get("features") or []
        ):
            fail("Cargo.toml and Cargo.git.toml Rune feature sets differ")
    lock = load_toml(LOCK)
    packages = lock.get("package") or []
    by_name = {}
    for pkg in packages:
        by_name.setdefault(pkg.get("name"), []).append(pkg)
    if len(by_name.get(package_name, [])) != 1:
        fail(f"desktop/Cargo.lock must contain exactly one {package_name} package")
    if by_name[package_name][0].get("version") != version:
        fail("desktop/Cargo.lock package version differs from desktop/Cargo.toml")
    expected_source = f"git+{RUNE_URL}?rev={rev}#{rev}"
    git_packages = [p for p in packages if str(p.get("source", "")).startswith("git+")]
    rune_packages = [
        p
        for p in packages
        if p.get("name") == "rune"
        or str(p.get("name", "")).startswith("rune-")
        or p.get("name") == "procwatch"
    ]
    if len(git_packages) != 50 or len(rune_packages) != 50:
        fail(f"desktop/Cargo.lock must have 50 pinned Rune git packages (got {len(git_packages)}/{len(rune_packages)})")
    if any(p.get("source") != expected_source for p in git_packages):
        fail("a Rune git package in desktop/Cargo.lock is not at the pinned URL+rev")
    if any(p.get("name") == "psychoscript" for p in packages):
        fail("optional psychoscript must not be activated in the desktop lock")
    if any("path" in str(p.get("source", "")) for p in packages):
        fail("desktop/Cargo.lock contains a path source")
    if any("sing-box" in str(p.get("name", "")).lower() for p in packages):
        fail("desktop/Cargo.lock contains a sing-box package")
    registry = [p for p in packages if str(p.get("source", "")).startswith("registry+")]
    if any(not p.get("checksum") for p in registry):
        fail("desktop/Cargo.lock has a registry package without checksum")
    minimal_deps = load_toml(MINIMAL_MANIFEST).get("dependencies") or {}
    if any("rune" in str(name).lower() for name in minimal_deps):
        fail("minimal/Cargo.toml must not depend on Rune")
    if any(p.get("name") == "rune" for p in (load_toml(REPO / "minimal/Cargo.lock").get("package") or [])):
        fail("minimal/Cargo.lock must not contain Rune")

    licenses = []
    for entry in pin.get("licenses") or []:
        rel = entry.get("file")
        if not rel or not str(rel).startswith("desktop/licenses/"):
            fail("rune-pin.json contains an invalid license file path")
        path = REPO / rel
        if not path.is_file():
            fail(f"missing recorded license file {rel}")
        actual = sha256(path)
        if actual != entry.get("sha256"):
            fail(f"license hash mismatch for {rel}")
        licenses.append(
            {
                "file": rel,
                "sourcePath": entry.get("source_path"),
                "sha256": actual,
            }
        )
    if len(licenses) != 6:
        fail(f"expected 6 pinned Rune/asset license files, got {len(licenses)}")
    if not THIRD_PARTY.is_file() or not (DESKTOP / "licenses").is_dir():
        fail("desktop THIRD_PARTY_NOTICES.md/licenses missing")

    return {
        "pin": pin,
        "manifest": manifest,
        "package_name": package_name,
        "version": version,
        "lock": lock,
        "lock_hash": lock_hash,
        "packages": packages,
        "rune_packages": rune_packages,
        "registry": registry,
        "licenses": licenses,
        "third_party_sha256": sha256(THIRD_PARTY),
        "root_license_sha256": sha256(ROOT_LICENSE),
    }


def build_outputs(inputs: dict) -> tuple[dict, dict]:
    pin = inputs["pin"]
    package_name = inputs["package_name"]
    version = inputs["version"]
    packages = sorted(inputs["packages"], key=lambda p: (p.get("name", ""), p.get("version", "")))
    rune_names = {p["name"] for p in inputs["rune_packages"]}
    entries = []
    unknowns = []
    for pkg in packages:
        name = pkg.get("name", "")
        version_out = pkg.get("version", "")
        source = pkg.get("source")
        if name in rune_names:
            kind = "rune-git"
            license_expr = "MIT"
            license_source = "desktop/licenses/RUNE-LICENSE.txt (Rune workspace LICENSE, verified by rune-pin.json)"
        elif name == package_name:
            kind = "workspace"
            license_expr = "MIT"
            license_source = "LICENSE (ProxyBot MIT)"
        elif name == "tokio":
            kind = "registry"
            license_expr = "MIT"
            license_source = "desktop/THIRD_PARTY_NOTICES.md direct dependency"
        elif source:
            kind = "registry"
            license_expr = "UNKNOWN"
            license_source = "UNKNOWN: transitive crates.io license metadata not audited in this skeleton"
            unknowns.append(
                {
                    "id": f"license:{name}@{version_out}",
                    "status": "UNKNOWN",
                    "reason": "transitive crates.io license metadata not independently audited; full notice gate required before shipping",
                }
            )
        else:
            kind = "workspace"
            license_expr = "UNKNOWN"
            license_source = "UNKNOWN"
            unknowns.append(
                {
                    "id": f"license:{name}@{version_out}",
                    "status": "UNKNOWN",
                    "reason": "workspace package without recorded license metadata",
                }
            )
        entries.append(
            {
                "name": name,
                "version": version_out,
                "kind": kind,
                "source": source,
                "checksum": pkg.get("checksum"),
                "license": license_expr,
                "licenseStatus": "declared" if license_expr != "UNKNOWN" else "unknown",
                "licenseSource": license_source,
            }
        )

    inventory = {
        "schemaVersion": 1,
        "generator": ".github/scripts/desktop_release_inventory.py",
        "scope": {
            "product": "proxybot-desktop",
            "package": package_name,
            "version": version,
            "lockfile": "desktop/Cargo.lock",
            "lockfile_sha256": inputs["lock_hash"],
            "rune_pin": "desktop/rune-pin.json",
            "rune_url": pin.get("rune_git"),
            "rune_rev": pin.get("rune_rev"),
            "rune_selected_features": pin.get("selected_features"),
            "rune_active_crates": len(pin.get("active_crates") or []),
            "rune_verified_blob_count": pin.get("verified_blob_count"),
            "third_party_notices": "desktop/THIRD_PARTY_NOTICES.md",
            "third_party_notices_sha256": inputs["third_party_sha256"],
            "root_license_sha256": inputs["root_license_sha256"],
            "legal_advice": False,
        },
        "summary": {
            "lock_packages": len(packages),
            "rune_git_packages": len(inputs["rune_packages"]),
            "registry_packages": len(inputs["registry"]),
            "workspace_packages": sum(1 for p in packages if not p.get("source")),
            "recorded_license_files": len(inputs["licenses"]),
            "license_files_verified": True,
            "unknown_transitive_licenses": len(unknowns),
        },
        "licenses": inputs["licenses"],
        "packages": entries,
        "unknowns": sorted(unknowns, key=lambda item: item["id"]),
    }

    components = []
    for pkg in packages:
        if pkg.get("name") == package_name:
            continue
        name = pkg["name"]
        ver = pkg.get("version", "")
        rune = name in rune_names
        ref = f"{'rune' if rune else 'cargo'}:{name}@{ver}"
        license_name = "MIT" if rune else ("MIT" if name == "tokio" else "UNKNOWN")
        license_choice = (
            [{"license": {"id": "MIT"}}]
            if license_name == "MIT"
            else [{"license": {"name": "UNKNOWN — transitive metadata not audited"}}]
        )
        component = {
            "type": "library",
            "bom-ref": ref,
            "name": name,
            "version": ver,
            "purl": f"pkg:cargo/{name}@{ver}",
            "licenses": license_choice,
            "properties": [
                {"name": "proxybot:source", "value": str(pkg.get("source") or "workspace")},
                {"name": "proxybot:license_status", "value": "declared" if license_name == "MIT" else "unknown"},
            ],
        }
        if rune:
            component["externalReferences"] = [{"type": "vcs", "url": RUNE_URL}]
            component["properties"].append({"name": "proxybot:rune_rev", "value": pin.get("rune_rev")})
        if pkg.get("checksum"):
            component["properties"].append({"name": "proxybot:cargo_checksum", "value": pkg["checksum"]})
        components.append(component)
    components.sort(key=lambda item: item["bom-ref"])
    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "tools": {
                "components": [
                    {"type": "application", "name": "proxybot-desktop-release-inventory", "version": "1"}
                ]
            },
            "component": {
                "type": "application",
                "bom-ref": f"workspace:{package_name}@{version}",
                "name": package_name,
                "version": version,
                "licenses": [{"license": {"id": "MIT"}}],
            },
            "properties": [
                {"name": "proxybot:lockfile_sha256", "value": inputs["lock_hash"]},
                {"name": "proxybot:rune_rev", "value": pin.get("rune_rev")},
                {"name": "proxybot:inventory_schema", "value": "1"},
            ],
        },
        "components": components,
    }
    return inventory, sbom


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--verify-inputs", action="store_true")
    args = parser.parse_args()
    inputs = read_inputs()
    inventory, sbom = build_outputs(inputs)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    inv_path = args.output_dir / "THIRD_PARTY_INVENTORY.json"
    sbom_path = args.output_dir / "THIRD_PARTY_SBOM.cdx.json"
    inv_path.write_text(json.dumps(inventory, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    sbom_path.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(
        "DESKTOP_RELEASE_INPUTS: OK "
        f"packages={len(inputs['packages'])} rune_git={len(inputs['rune_packages'])} "
        f"registry={len(inputs['registry'])} licenses={len(inputs['licenses'])} "
        f"unknown_transitive={inventory['summary']['unknown_transitive_licenses']} "
        f"lock_sha256={inputs['lock_hash']}"
    )
    print(f"wrote {inv_path} ({inv_path.stat().st_size} bytes)")
    print(f"wrote {sbom_path} ({sbom_path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
