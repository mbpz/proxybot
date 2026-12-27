#!/usr/bin/env python3
"""Generate deterministic Gateway dependency inventory, SBOM and license-text bundle.

Inputs are the checked-in `minimal/Cargo.toml` / `minimal/Cargo.lock`, Cargo
metadata/tree for the three release targets, `deny.toml`, and the license files
shipped in the locked `.crate` packages. No network, clock, host path or
environment-specific value is written into the generated files.

Usage:
    python3 minimal/tools/generate_license_inventory.py           # write
    python3 minimal/tools/generate_license_inventory.py --check   # verify current

Generated files:
    minimal/THIRD_PARTY_INVENTORY.json
    minimal/THIRD_PARTY_SBOM.cdx.json
    minimal/THIRD_PARTY_LICENSES.md
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MANIFEST = REPO / "minimal/Cargo.toml"
LOCK = REPO / "minimal/Cargo.lock"
DENY = REPO / "deny.toml"
TARGETS = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
]
OUT_INVENTORY = REPO / "minimal/THIRD_PARTY_INVENTORY.json"
OUT_SBOM = REPO / "minimal/THIRD_PARTY_SBOM.cdx.json"
OUT_LICENSES = REPO / "minimal/THIRD_PARTY_LICENSES.md"
LICENSE_FILE_RE = re.compile(
    r"(?i)^(licen[cs]e|copying|notice|unlicense)([-._].*)?$"
)


def run_cargo(args: list[str]) -> str:
    command = ["cargo", *args]
    try:
        result = subprocess.run(
            command,
            cwd=REPO,
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
    except subprocess.CalledProcessError as error:
        sys.stderr.write(error.stderr or "")
        raise SystemExit(f"command failed: {' '.join(command)}")
    return result.stdout


def load_metadata() -> dict:
    text = run_cargo(
        [
            "metadata",
            "--locked",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
            "minimal/Cargo.toml",
        ]
    )
    return json.loads(text)


def release_target_packages() -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    by_package: dict[str, list[str]] = {}
    per_target: dict[str, list[str]] = {}
    for target in TARGETS:
        text = run_cargo(
            [
                "tree",
                "--locked",
                "--offline",
                "--manifest-path",
                "minimal/Cargo.toml",
                "--target",
                target,
                "--edges",
                "normal,build",
                "--prefix",
                "none",
                "--format",
                "{p}",
            ]
        )
        names: set[str] = set()
        for line in text.splitlines():
            match = re.match(r"^(\S+) v(\S+)", line.strip())
            if not match:
                continue
            key = f"{match.group(1)}@{match.group(2)}"
            names.add(key)
            by_package.setdefault(key, [])
            if target not in by_package[key]:
                by_package[key].append(target)
        per_target[target] = sorted(names)
    for value in by_package.values():
        value.sort()
    return by_package, per_target


def read_deny_policy() -> dict:
    if not DENY.is_file():
        return {}
    with DENY.open("rb") as handle:
        data = tomllib.load(handle)
    licenses = data.get("licenses", {})
    advisories = data.get("advisories", {})
    return {
        "config": "deny.toml",
        "allow": sorted(licenses.get("allow", [])),
        "exceptions": licenses.get("exceptions", []),
        "confidenceThreshold": licenses.get("confidence-threshold"),
        "advisoryIgnore": advisories.get("ignore", []),
        "targets": data.get("graph", {}).get("targets", []),
    }


def crate_cache_file(name: str, version: str) -> Path | None:
    home = Path(os.path.expanduser("~/.cargo/registry/cache"))
    if not home.is_dir():
        return None
    matches = sorted(home.glob(f"*/{name}-{version}.crate"))
    return matches[0] if matches else None


def license_files_for(name: str, version: str) -> tuple[list[str], list[tuple[str, str]], list[str]]:
    """Return (file names, text entries, unknown reasons).

    Both the `.crate` archive cache (after `cargo fetch`) and an extracted
    registry source directory are supported. Output is sorted and independent
    of which source was used.
    """
    files: list[tuple[str, str]] = []
    unknown: list[str] = []
    crate = crate_cache_file(name, version)
    if crate is not None:
        try:
            with tarfile.open(crate, "r:gz") as archive:
                for member in sorted(archive.getmembers(), key=lambda item: item.name):
                    base = Path(member.name).name
                    if not member.isfile() or not LICENSE_FILE_RE.match(base):
                        continue
                    handle = archive.extractfile(member)
                    if handle is None:
                        continue
                    data = handle.read().decode("utf-8", errors="replace")
                    data = data.replace("\r\n", "\n").replace("\r", "\n")
                    files.append((base, data))
        except (tarfile.TarError, OSError) as error:
            unknown.append(f"cannot read crate archive: {error}")
    if not files:
        home = Path(os.path.expanduser("~/.cargo/registry/src"))
        dirs = sorted(home.glob(f"*/{name}-{version}"))
        if dirs:
            for path in sorted(dirs[0].iterdir(), key=lambda item: item.name):
                if path.is_file() and LICENSE_FILE_RE.match(path.name):
                    data = path.read_text(encoding="utf-8", errors="replace")
                    data = data.replace("\r\n", "\n").replace("\r", "\n")
                    files.append((path.name, data))
    if not files:
        unknown.append("package ships no license/notice file; license text UNKNOWN")
    names = sorted(name for name, _ in files)
    return names, sorted(files), unknown


def is_spdx_expression(expression: str) -> bool:
    # Cargo crates in this graph use legacy slash expressions such as
    # `MIT/Apache-2.0` that are not valid SPDX. Everything else is emitted as
    # an SPDX expression in CycloneDX; slash legacy expressions use license.name.
    return "/" not in expression and expression.strip() != ""


def cdx_licenses(expression: str) -> list[dict]:
    if not expression:
        return []
    if is_spdx_expression(expression):
        return [{"expression": expression}]
    return [{"license": {"name": expression}}]


def build_outputs() -> dict[Path, str]:
    metadata = load_metadata()
    root = next(
        package
        for package in metadata["packages"]
        if package["name"] == "proxybot-min"
    )
    lock_bytes = LOCK.read_bytes()
    lock_data = tomllib.loads(lock_bytes.decode("utf-8"))
    lock_packages = {(p["name"], p["version"]): p for p in lock_data.get("package", [])}
    metadata_packages = {
        (p["name"], p["version"]): p for p in metadata["packages"]
    }
    release_by_package, per_target = release_target_packages()
    release_keys = set(release_by_package)
    external_release = sorted(
        key
        for key in release_keys
        if metadata_packages[tuple(key.split("@", 1))].get("source") is not None
    )
    direct = set()
    for dependency in root.get("dependencies", []):
        if dependency.get("kind") is None:
            direct.add(dependency["name"])

    packages = []
    unknowns = []
    license_files: list[tuple[str, str, str, str, str, list[tuple[str, str]], list[str]]] = []
    license_expressions: dict[str, int] = {}
    missing_text: list[str] = []
    for (name, version), metadata_package in sorted(metadata_packages.items()):
        key = f"{name}@{version}"
        source = metadata_package.get("source")
        expression = metadata_package.get("license") or ""
        if expression:
            license_expressions[expression] = license_expressions.get(expression, 0) + 1
        in_release = key in release_keys
        file_names: list[str] = []
        unknown: list[str] = []
        if source is not None and in_release:
            file_names, entries, unknown = license_files_for(name, version)
            license_files.append(
                (
                    name,
                    version,
                    expression,
                    source,
                    metadata_package.get("repository") or "",
                    entries,
                    unknown,
                )
            )
            if unknown:
                missing_text.append(key)
                for reason in unknown:
                    unknowns.append(
                        {
                            "id": f"license_text:{key}",
                            "status": "UNKNOWN",
                            "reason": reason,
                            "declared_license": expression or None,
                            "repository": metadata_package.get("repository"),
                        }
                    )
        elif not expression:
            unknowns.append(
                {
                    "id": f"license_expression:{key}",
                    "status": "UNKNOWN",
                    "reason": "Cargo metadata has no declared license expression",
                }
            )
        packages.append(
            {
                "name": name,
                "version": version,
                "key": key,
                "license": expression or "UNKNOWN",
                "license_status": "declared" if expression else "unknown",
                "workspace": source is None,
                "direct": name in direct,
                "source": source,
                "checksum": lock_packages.get((name, version), {}).get("checksum"),
                "repository": metadata_package.get("repository"),
                "inReleaseGraph": in_release,
                "targets": release_by_package.get(key, []),
                "license_files": file_names,
                "license_text_status": (
                    "not_required_not_in_release_graph"
                    if not in_release
                    else ("bundled" if not unknown else "unknown")
                ),
            }
        )

    summary = {
        "locked_packages": len(metadata_packages),
        "external_locked_packages": sum(
            1 for p in metadata_packages.values() if p.get("source") is not None
        ),
        "workspace_packages": sum(
            1 for p in metadata_packages.values() if p.get("source") is None
        ),
        "release_graph_packages_per_target": {
            target: len(per_target[target]) for target in TARGETS
        },
        "release_graph_union": len(release_keys),
        "runtime_external_release_graph": len(external_release),
        "release_graph_direct_external": sorted(
            name
            for name in direct
            if any(key.startswith(name + "@") for key in external_release)
        ),
        "missing_license_metadata": sum(
            1
            for p in metadata_packages.values()
            if p.get("source") is not None and not p.get("license")
        ),
        "release_graph_missing_license_text": len(missing_text),
        "release_graph_missing_license_text_packages": missing_text,
        "license_expression_counts": dict(sorted(license_expressions.items())),
    }

    inventory = {
        "schemaVersion": 1,
        "generator": "minimal/tools/generate_license_inventory.py",
        "scope": {
            "manifest": "minimal/Cargo.toml",
            "package": "proxybot-min",
            "version": root["version"],
            "lockfile": "minimal/Cargo.lock",
            "lockfile_sha256": hashlib.sha256(lock_bytes).hexdigest(),
            "release_targets": TARGETS,
            "edges": "normal,build (dev-dependencies and unreachable target crates excluded from release graph)",
            "defaults": "Cargo.lock as checked in at this commit; no feature flags beyond package defaults",
            "legal_advice": False,
        },
        "policy": read_deny_policy(),
        "summary": summary,
        "packages": packages,
        "unknowns": sorted(unknowns, key=lambda item: item["id"]),
        "artifacts": {
            "sbom": "minimal/THIRD_PARTY_SBOM.cdx.json",
            "license_texts": "minimal/THIRD_PARTY_LICENSES.md",
        },
    }

    components = []
    for key in external_release:
        name, version = key.split("@", 1)
        pkg = metadata_packages[(name, version)]
        expression = pkg.get("license") or ""
        component = {
            "type": "library",
            "bom-ref": key,
            "name": name,
            "version": version,
            "purl": f"pkg:cargo/{name}@{version}",
            "licenses": cdx_licenses(expression),
            "properties": [
                {"name": "proxybot:release_graph_targets", "value": ",".join(release_by_package[key])},
                {"name": "proxybot:license_declared", "value": expression or "UNKNOWN"},
            ],
        }
        if pkg.get("checksum"):
            component["hashes"] = [
                {
                    "alg": "SHA-256",
                    "content": base64.b64decode(pkg["checksum"]).hex(),
                }
            ]
        if pkg.get("repository"):
            component["externalReferences"] = [
                {"type": "vcs", "url": pkg["repository"]}
            ]
        components.append(component)
    components.sort(key=lambda item: item["bom-ref"])
    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "proxybot-license-inventory",
                        "version": "1",
                    }
                ]
            },
            "component": {
                "type": "application",
                "bom-ref": f"proxybot-min@{root['version']}",
                "name": "proxybot-min",
                "version": root["version"],
                "licenses": [{"license": {"id": "MIT"}}],
            },
            "properties": [
                {"name": "proxybot:lockfile_sha256", "value": hashlib.sha256(lock_bytes).hexdigest()},
                {"name": "proxybot:release_targets", "value": ",".join(TARGETS)},
                {"name": "proxybot:inventory_schema", "value": "1"},
            ],
        },
        "components": components,
    }

    lines = [
        "# Third-party license texts and notices (generated)",
        "",
        "Generated by `minimal/tools/generate_license_inventory.py` from the locked",
        "release dependency graph in `minimal/Cargo.lock`. Do not edit this file by",
        "hand; run the generator (`--check` verifies it is current).",
        "",
        "This bundle collects the license/notice files shipped inside the `.crate`",
        "packages (or their extracted Cargo registry source) for the locked external",
        "crates reachable by the three release targets (`aarch64-apple-darwin`,",
        "`x86_64-apple-darwin`, `x86_64-pc-windows-msvc`) through normal/build",
        "edges. The declared SPDX expressions come from Cargo metadata and are",
        "enforced by `deny.toml` / cargo-deny. ProxyBot's own MIT license is in the",
        "repository/archive `LICENSE`.",
        "",
        "Crates whose package ships no license/notice file are marked **UNKNOWN**",
        "below and in `THIRD_PARTY_INVENTORY.json`; their declared expression and",
        "repository are shown but the actual text has not been independently",
        "verified. This is an inventory/notice bundle, not legal advice, and it does",
        "not replace qualified review before external or commercial distribution.",
        "",
        "## sing-box (not distributed)",
        "",
        "ProxyBot does not bundle, redistribute or modify sing-box. The SingBox",
        "Beta compatibility Gateway path invokes a separately installed, unmodified",
        "GPL-3.0 sing-box binary supplied by the operator; it is not linked into the",
        "Rust binary and is not in any release archive. The Rust-native WireGuard",
        "Release Candidate opt-in path does not use sing-box. The legacy `gateway",
        "start` default selection remains SingBox Beta compatibility until the",
        "MIN-26 GA decision (see `docs/gateway-compatibility-migration.md`).",
        "",
        f"Release graph: {len(release_keys)} packages ({len(external_release)} external + 3 workspace);",
        f"locked packages: {len(metadata_packages)} ({summary['external_locked_packages']} external).",
        f"Lockfile SHA-256: `{hashlib.sha256(lock_bytes).hexdigest()}`.",
        "",
        "## License texts by crate",
        "",
    ]
    for name, version, expression, source, repository, entries, unknown in sorted(
        license_files, key=lambda item: (item[0], item[1])
    ):
        lines.append(f"### `{name}` {version}")
        lines.append("")
        lines.append(f"- Declared license: `{expression or 'UNKNOWN'}`")
        lines.append(f"- Source: `{source}`")
        if repository:
            lines.append(f"- Repository: {repository}")
        lines.append(f"- License files: {', '.join(f'`{f}`' for f, _ in entries) if entries else '**UNKNOWN**'}")
        if unknown:
            lines.append(f"- UNKNOWN: {'; '.join(unknown)}")
        lines.append("")
        for filename, text in entries:
            lines.append(f"#### `{filename}`")
            lines.append("")
            lines.append("```text")
            lines.append(text.rstrip("\n"))
            lines.append("```")
            lines.append("")

    outputs = {
        OUT_INVENTORY: json.dumps(inventory, indent=2, sort_keys=True) + "\n",
        OUT_SBOM: json.dumps(sbom, indent=2, sort_keys=True) + "\n",
        OUT_LICENSES: "\n".join(lines).rstrip() + "\n",
    }
    return outputs


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="verify the checked-in generated files are current instead of writing",
    )
    args = parser.parse_args()
    outputs = build_outputs()
    stale = []
    for path, content in outputs.items():
        if args.check:
            expected = content.encode("utf-8")
            if not path.is_file() or path.read_bytes() != expected:
                stale.append(path.relative_to(REPO))
        else:
            path.write_text(content, encoding="utf-8")
    if stale:
        for path in stale:
            print(f"STALE: {path}", file=sys.stderr)
        print(
            "run: python3 minimal/tools/generate_license_inventory.py",
            file=sys.stderr,
        )
        return 1
    if args.check:
        print("LICENSE_INVENTORY_CHECK: OK")
        inventory = json.loads(OUT_INVENTORY.read_text(encoding="utf-8"))
        summary = inventory["summary"]
        print(
            "locked={locked_packages} external={external_locked_packages} "
            "release_union={release_graph_union} "
            "release_external={runtime_external_release_graph} "
            "missing_text={release_graph_missing_license_text}".format(**summary)
        )
    else:
        for path in outputs:
            print(f"wrote {path.relative_to(REPO)} ({path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
