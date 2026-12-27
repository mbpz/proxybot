#!/usr/bin/env python3
"""Deterministic Desktop release dependency inventory + CycloneDX SBOM.

Inputs (read-only): desktop/rune-pin.json, desktop/Cargo.toml,
desktop/Cargo.git.toml, desktop/Cargo.lock, desktop/THIRD_PARTY_NOTICES.md,
desktop/licenses/*, root LICENSE, and minimal/Cargo.toml (for the no-Rune guard).
No network, clock or host path is written to the generated files.

Usage:
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR

The generated inventory deliberately marks transitive crates.io license metadata
and Rune packages whose notice obligations are not reduced to a cleared SPDX
expression (currently rune-a11y) as UNKNOWN. Rune packages are modeled
individually: the workspace MIT default only applies to an explicit audited
name list, with rune-svg (MIT AND BSD-3-Clause), rune-text-fonts (MIT AND
OFL-1.1) and rune-a11y (UNKNOWN third-party-notice review) handled separately.
Recorded license/notice texts are verified against desktop/rune-pin.json.
Counts and package sets are derived from desktop/Cargo.lock; they are not fixed
constants, so a D3 dependency-graph change must regenerate and re-evidence the
inventory. This is an engineering gate, not legal clearance.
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

REQUIRED_LICENSE_FILES = {
    "desktop/licenses/RUNE-LICENSE.txt",
    "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
    "desktop/licenses/Inter-LICENSE.txt",
    "desktop/licenses/IBMPlexMono-LICENSE.txt",
    "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
    "desktop/licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
}

# Explicit audited MIT list for the pinned Rune workspace crates. A new Rune
# crate outside this list (or below) is deliberately UNKNOWN until reviewed.
RUNE_KNOWN_MIT_NAMES = {
    "procwatch",
    "rune",
    "rune-alloc",
    "rune-codecs",
    "rune-core",
    "rune-cpu-boot",
    "rune-dbus",
    "rune-deflate",
    "rune-devtools",
    "rune-edit",
    "rune-el",
    "rune-font",
    "rune-gpu",
    "rune-host",
    "rune-image",
    "rune-json",
    "rune-justify",
    "rune-layout",
    "rune-media-av",
    "rune-media-surface",
    "rune-motion",
    "rune-objc",
    "rune-paint",
    "rune-present",
    "rune-preview",
    "rune-render-core",
    "rune-render-fx",
    "rune-runtime",
    "rune-runtime-a11y",
    "rune-runtime-paint",
    "rune-shape",
    "rune-shell",
    "rune-staging",
    "rune-text",
    "rune-text-raster",
    "rune-text-types",
    "rune-time",
    "rune-transfer",
    "rune-unicode",
    "rune-unix",
    "rune-vector",
    "rune-vk-ffi",
    "rune-wayland",
    "rune-win-com",
    "rune-win32",
    "rune-window",
    "rune-xkb",
}

RUNE_LICENSE_EXCEPTIONS = {
    "rune-svg": {
        "license": "MIT AND BSD-3-Clause",
        "licenseStatus": "declared",
        "licenseSource": (
            "Rune workspace LICENSE MIT plus pinned rune-svg "
            "LICENSE-BSD-3-CLAUSE (Cargo.toml declares MIT AND BSD-3-Clause)"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
            "desktop/licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
        ],
        "reason": "",
    },
    "rune-text-fonts": {
        "license": "MIT AND OFL-1.1",
        "licenseStatus": "declared",
        "licenseSource": (
            "Rune workspace LICENSE MIT plus bundled Inter and IBM Plex Mono "
            "OFL-1.1 texts (Cargo.toml declares MIT AND OFL-1.1)"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
            "desktop/licenses/Inter-LICENSE.txt",
            "desktop/licenses/IBMPlexMono-LICENSE.txt",
        ],
        "reason": "",
    },
    "rune-a11y": {
        "license": "UNKNOWN",
        "licenseStatus": "unknown",
        "licenseSource": (
            "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md: AccessKit "
            "(Apache-2.0 OR MIT), Chromium BSD-style and kurbo "
            "(Apache-2.0 OR MIT) portions require a reviewed notice/license "
            "composition; not reduced to a cleared SPDX expression here"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
        ],
        "reason": (
            "rune-a11y third-party notices (AccessKit Apache-2.0 OR MIT, "
            "Chromium BSD-style, kurbo Apache-2.0 OR MIT) require notice "
            "review; SPDX composition is not cleared"
        ),
    },
}

RUNE_SHARED_NOTICE = "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md"
RUNE_LICENSE_TEXT = "desktop/licenses/RUNE-LICENSE.txt"
THIRD_PARTY_NOTICES = "desktop/THIRD_PARTY_NOTICES.md"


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
    local_packages = {}
    for dep_name, dep in (manifest.get("dependencies") or {}).items():
        if isinstance(dep, dict) and "path" in dep:
            target = (DESKTOP / str(dep["path"])).resolve()
            if target != REPO and REPO not in target.parents:
                fail(f"desktop/Cargo.toml local path dependency {dep_name} escapes the repository")
            crate_manifest = target / "Cargo.toml"
            if not crate_manifest.is_file():
                fail(f"desktop local path dependency {dep_name} has no Cargo.toml")
            crate_package = load_toml(crate_manifest).get("package") or {}
            if crate_package.get("name") != dep_name:
                fail(f"desktop local path dependency {dep_name} package.name mismatch")
            local_packages[dep_name] = {
                "path": str(dep["path"]),
                "license": crate_package.get("license") or "UNKNOWN",
                "manifest": str(crate_manifest.relative_to(REPO)),
            }
    git_local = {
        dep_name: dep.get("path")
        for dep_name, dep in (git_manifest.get("dependencies") or {}).items()
        if isinstance(dep, dict) and "path" in dep
    }
    if git_local != {name: info["path"] for name, info in local_packages.items()}:
        fail("Cargo.toml and Cargo.git.toml local path dependencies differ")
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
    git_names = {p.get("name") for p in git_packages}
    rune_names = {p.get("name") for p in rune_packages}
    if not git_packages or git_names != rune_names:
        fail(
            "desktop/Cargo.lock must source the Rune package set exclusively "
            f"from pinned git (git={sorted(git_names)} rune={sorted(rune_names)})"
        )
    if any(p.get("source") != expected_source for p in rune_packages):
        fail("a Rune git package in desktop/Cargo.lock is not at the pinned URL+rev")
    active_crates = set(pin.get("active_crates") or [])
    if not active_crates or not active_crates <= rune_names:
        fail("desktop/rune-pin.json active_crates are not all present as Rune packages in Cargo.lock")
    if any(p.get("name") == "psychoscript" for p in packages):
        fail("optional psychoscript must not be activated in the desktop lock")
    if any("path" in str(p.get("source", "")) for p in packages):
        fail("desktop/Cargo.lock contains a path source")
    if any("sing-box" in str(p.get("name", "")).lower() for p in packages):
        fail("desktop/Cargo.lock contains a sing-box package")
    local_lock = [p for p in packages if not p.get("source")]
    expected_local = {package_name} | set(local_packages)
    if {p.get("name") for p in local_lock} != expected_local:
        fail(
            "desktop/Cargo.lock local path package set differs from the root "
            f"and desktop path dependencies: lock={sorted(p.get('name') for p in local_lock)} "
            f"expected={sorted(expected_local)}"
        )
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
    recorded_files = {item["file"] for item in licenses}
    missing_required = sorted(REQUIRED_LICENSE_FILES - recorded_files)
    if missing_required:
        fail(f"missing required pinned Rune/asset license files: {', '.join(missing_required)}")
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
        "local_packages": local_packages,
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
    local_packages = inputs.get("local_packages") or {}
    available_license_files = {item["file"] for item in inputs["licenses"]}

    def check_notice_files(files: list[str], owner: str) -> None:
        for rel in files:
            if rel.startswith("desktop/licenses/") and rel not in available_license_files:
                fail(f"{owner} references an unrecorded pinned license file {rel}")
            if not (REPO / rel).is_file():
                fail(f"{owner} references missing notice file {rel}")

    entries = []
    unknowns = []
    for pkg in packages:
        name = pkg.get("name", "")
        version_out = pkg.get("version", "")
        source = pkg.get("source")
        notice_files: list[str]
        if name in rune_names:
            kind = "rune-git"
            if name in RUNE_LICENSE_EXCEPTIONS:
                policy = RUNE_LICENSE_EXCEPTIONS[name]
                license_expr = policy["license"]
                license_status = policy["licenseStatus"]
                license_source = policy["licenseSource"]
                notice_files = sorted(policy["noticeFiles"])
                reason = policy["reason"]
            elif name in RUNE_KNOWN_MIT_NAMES:
                license_expr = "MIT"
                license_status = "declared"
                license_source = (
                    "desktop/licenses/RUNE-LICENSE.txt (Rune workspace LICENSE) "
                    "+ desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md"
                )
                notice_files = sorted([RUNE_LICENSE_TEXT, RUNE_SHARED_NOTICE])
                reason = ""
            else:
                license_expr = "UNKNOWN"
                license_status = "unknown"
                license_source = (
                    "UNKNOWN: Rune package not in the explicit audited per-package "
                    "license policy; review before stable"
                )
                notice_files = sorted([RUNE_LICENSE_TEXT, RUNE_SHARED_NOTICE])
                reason = "unrecognized Rune package license policy; review before shipping"
            check_notice_files(notice_files, name)
            notice_required = bool(notice_files)
            if license_status == "unknown":
                unknowns.append(
                    {
                        "id": f"license:{name}@{version_out}",
                        "kind": "rune",
                        "status": "UNKNOWN",
                        "reason": reason or "license policy requires review",
                    }
                )
        elif name == package_name or name in local_packages:
            kind = "workspace"
            if name == package_name:
                license_expr = "MIT"
                license_source = "LICENSE (ProxyBot MIT), desktop/THIRD_PARTY_NOTICES.md"
            else:
                local = local_packages[name]
                license_expr = local["license"]
                license_source = f"{local['manifest']} license = {license_expr}"
            notice_files = sorted(["LICENSE", THIRD_PARTY_NOTICES])
            if license_expr == "MIT":
                license_status = "declared"
                notice_required = True
                check_notice_files(notice_files, name)
            else:
                license_status = "unknown"
                notice_required = False
                unknowns.append(
                    {
                        "id": f"license:{name}@{version_out}",
                        "kind": "workspace",
                        "status": "UNKNOWN",
                        "reason": f"local workspace package license {license_expr!r} is not cleared as MIT",
                    }
                )
        elif name == "tokio":
            kind = "registry"
            license_expr = "MIT"
            license_status = "declared"
            license_source = "desktop/THIRD_PARTY_NOTICES.md direct dependency (tokio MIT)"
            notice_files = [THIRD_PARTY_NOTICES]
            notice_required = True
            check_notice_files(notice_files, name)
        elif source:
            kind = "registry"
            license_expr = "UNKNOWN"
            license_status = "unknown"
            license_source = "UNKNOWN: transitive crates.io license metadata not audited in this skeleton"
            notice_files = []
            notice_required = False
            unknowns.append(
                {
                    "id": f"license:{name}@{version_out}",
                    "kind": "registry",
                    "status": "UNKNOWN",
                    "reason": "transitive crates.io license metadata not independently audited; full notice gate required before shipping",
                }
            )
        else:
            kind = "workspace"
            license_expr = "UNKNOWN"
            license_status = "unknown"
            license_source = "UNKNOWN: workspace package without recorded license metadata"
            notice_files = []
            notice_required = False
            unknowns.append(
                {
                    "id": f"license:{name}@{version_out}",
                    "kind": "workspace",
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
                "licenseStatus": license_status,
                "licenseSource": license_source,
                "noticeRequired": notice_required,
                "noticeFiles": notice_files,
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
            "unknown_license_packages": len(unknowns),
            "unknown_registry_packages": sum(1 for u in unknowns if u["kind"] == "registry"),
            "unknown_rune_packages": sum(1 for u in unknowns if u["kind"] == "rune"),
            "notice_required_packages": sum(1 for e in entries if e["noticeRequired"]),
        },
        "licensePolicy": {
            "unknownBlocksStable": True,
            "runeDefault": (
                "MIT only for RUNE_KNOWN_MIT_NAMES plus Rune workspace LICENSE "
                "and root THIRD_PARTY_NOTICES; package-specific exceptions below; "
                "unrecognized Rune packages are UNKNOWN"
            ),
            "runeKnownMitPackages": sorted(RUNE_KNOWN_MIT_NAMES),
            "runeExceptions": {
                name: {
                    "license": policy["license"],
                    "licenseStatus": policy["licenseStatus"],
                    "noticeFiles": sorted(policy["noticeFiles"]),
                    "reason": policy["reason"],
                }
                for name, policy in sorted(RUNE_LICENSE_EXCEPTIONS.items())
            },
            "localWorkspacePackages": {
                name: {
                    "license": info["license"],
                    "manifest": info["manifest"],
                }
                for name, info in sorted(local_packages.items())
            },
        },
        "licenses": inputs["licenses"],
        "packages": entries,
        "unknowns": sorted(unknowns, key=lambda item: item["id"]),
    }

    components = []
    for entry in entries:
        if entry["name"] == package_name:
            continue
        name = entry["name"]
        ver = entry["version"]
        rune = entry["kind"] == "rune-git"
        ref = f"{'rune' if rune else 'cargo'}:{name}@{ver}"
        if entry["licenseStatus"] == "unknown":
            if rune:
                license_choice = [{"name": f"UNKNOWN — {name} third-party notices require review"}]
            else:
                license_choice = [{"name": "UNKNOWN — license metadata not audited"}]
        elif " AND " in entry["license"] or " OR " in entry["license"]:
            license_choice = [{"expression": entry["license"]}]
        else:
            license_choice = [{"license": {"id": entry["license"]}}]
        properties = [
            {"name": "proxybot:source", "value": str(entry["source"] or "workspace")},
            {"name": "proxybot:license_status", "value": entry["licenseStatus"]},
            {"name": "proxybot:notice_required", "value": "true" if entry["noticeRequired"] else "false"},
        ]
        if entry["noticeFiles"]:
            properties.append({"name": "proxybot:notice_files", "value": ",".join(entry["noticeFiles"])})
        component = {
            "type": "library",
            "bom-ref": ref,
            "name": name,
            "version": ver,
            "purl": f"pkg:cargo/{name}@{ver}",
            "licenses": license_choice,
            "properties": properties,
        }
        if rune:
            component["externalReferences"] = [{"type": "vcs", "url": RUNE_URL}]
            properties.append({"name": "proxybot:rune_rev", "value": pin.get("rune_rev")})
        if entry.get("checksum"):
            properties.append({"name": "proxybot:cargo_checksum", "value": entry["checksum"]})
        components.append(component)
    components.sort(key=lambda item: item["bom-ref"])
    inventory["summary"]["sbom_components"] = len(components)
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
    parser.add_argument(
        "--require-clear",
        action="store_true",
        help="fail closed if any package license/notice composition is UNKNOWN (stable gate)",
    )
    args = parser.parse_args()
    inputs = read_inputs()
    inventory, sbom = build_outputs(inputs)
    if args.require_clear and inventory["summary"]["unknown_license_packages"]:
        fail(
            f"{inventory['summary']['unknown_license_packages']} UNKNOWN license packages "
            "block stable; resolve unknown/notice review before stable"
        )
    args.output_dir.mkdir(parents=True, exist_ok=True)
    inv_path = args.output_dir / "THIRD_PARTY_INVENTORY.json"
    sbom_path = args.output_dir / "THIRD_PARTY_SBOM.cdx.json"
    inv_path.write_text(json.dumps(inventory, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    sbom_path.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(
        "DESKTOP_RELEASE_INPUTS: OK "
        f"packages={len(inputs['packages'])} rune_git={len(inputs['rune_packages'])} "
        f"registry={len(inputs['registry'])} licenses={len(inputs['licenses'])} "
        f"unknown_licenses={inventory['summary']['unknown_license_packages']} "
        f"unknown_registry={inventory['summary']['unknown_registry_packages']} "
        f"notice_required={inventory['summary']['notice_required_packages']} "
        f"sbom_components={inventory['summary']['sbom_components']} "
        f"lock_sha256={inputs['lock_hash']}"
    )
    print(f"wrote {inv_path} ({inv_path.stat().st_size} bytes)")
    print(f"wrote {sbom_path} ({sbom_path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
