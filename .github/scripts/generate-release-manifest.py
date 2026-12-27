#!/usr/bin/env python3
"""Generate the release provenance manifest from verified release assets.

The publish job runs this after downloading build artifacts; it refuses to
write a manifest if any checksum sidecar, required archive entry, forbidden
sing-box entry, license/SBOM digest, or unsigned-community status report is
missing or invalid, or if a report claims Apple Developer ID signing,
notarization or Gatekeeper verification. Output is deterministic for a given
asset directory and source commit.

Usage:
  python3 .github/scripts/generate-release-manifest.py \
    --tag minimal-vX.Y.Z --version X.Y.Z --commit <sha> \
    --assets-dir release-assets --output release-assets/release-manifest.json
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path

REPO_ROOT = Path.cwd()
MACOS_TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
WINDOWS_TARGET = "x86_64-pc-windows-msvc"
REQUIRED_TAR_ENTRIES = {
    "proxybot",
    "LICENSE",
    "THIRD_PARTY.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "THIRD_PARTY_LICENSES.md",
    "uninstall.sh",
}
REQUIRED_ZIP_ENTRIES = {
    "proxybot.exe",
    "LICENSE",
    "THIRD_PARTY.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "THIRD_PARTY_LICENSES.md",
}
FORBIDDEN_ENTRY = re.compile(r"sing[-_]?box|gpl-?3|libgpl", re.I)
LICENSE_FILES = [
    "LICENSE",
    "minimal/THIRD_PARTY.md",
    "minimal/THIRD_PARTY_INVENTORY.json",
    "minimal/THIRD_PARTY_SBOM.cdx.json",
    "minimal/THIRD_PARTY_LICENSES.md",
    "minimal/Cargo.lock",
]


def fail(message: str) -> None:
    print(f"RELEASE_MANIFEST_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_sidecar(assets: Path, name: str) -> None:
    sidecar = assets / f"{name}.sha256"
    if not sidecar.is_file():
        fail(f"missing checksum sidecar {sidecar.name}")
    line = sidecar.read_text(encoding="utf-8", errors="replace").strip().splitlines()
    if not line:
        fail(f"empty checksum sidecar {sidecar.name}")
    parts = line[0].replace("\r", "").split()
    if len(parts) < 2 or parts[1] != name:
        fail(f"malformed checksum sidecar {sidecar.name}")
    actual = sha256(assets / name)
    if parts[0].lower() != actual:
        fail(f"checksum mismatch for {name}: sidecar {parts[0]} actual {actual}")


def archive_entries(path: Path) -> set[str]:
    if path.name.endswith(".tar.gz"):
        with tarfile.open(path, "r:gz") as archive:
            return {member.name for member in archive.getmembers() if member.isfile()}
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as archive:
            return {info.filename for info in archive.infolist() if not info.is_dir()}
    fail(f"unexpected archive type {path.name}")
    raise AssertionError


def verify_archives(assets: Path) -> None:
    archives = [f"proxybot-min-{target}.tar.gz" for target in MACOS_TARGETS] + [
        f"proxybot-min-{WINDOWS_TARGET}.zip"
    ]
    for name in archives:
        path = assets / name
        if not path.is_file():
            fail(f"missing release archive {name}")
        verify_sidecar(assets, name)
        entries = archive_entries(path)
        required = REQUIRED_ZIP_ENTRIES if name.endswith(".zip") else REQUIRED_TAR_ENTRIES
        missing = sorted(required - entries)
        if missing:
            fail(f"{name} missing required entries: {', '.join(missing)}")
        forbidden = sorted(entry for entry in entries if FORBIDDEN_ENTRY.search(entry))
        if forbidden:
            fail(f"{name} contains forbidden bundled GPL/sing-box entries: {', '.join(forbidden)}")


def verify_unsigned_reports(assets: Path) -> list[dict]:
    """Require explicit unsigned-community status; never accept forged signed claims."""
    reports = []
    required = {
        "distribution": "open-source-community",
        "signing": "unsigned-community",
        "developerIdSigned": False,
        "adHocSigningStep": False,
        "notarized": False,
        "stapled": False,
        "gatekeeperVerified": False,
        "status": "unsigned-community-not-notarized",
    }
    for target in MACOS_TARGETS:
        name = f"signing-report-{target}.json"
        path = assets / name
        if not path.is_file():
            fail(f"missing macOS unsigned-community status report {name}")
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as error:
            fail(f"invalid unsigned-community status report {name}: {error}")
        if not isinstance(data, dict):
            fail(f"{name}: report is not a JSON object")
        if data.get("target") != target:
            fail(f"{name}: target mismatch")
        for key, expected in required.items():
            if data.get(key) != expected:
                fail(f"{name}: expected {key}={expected!r}, got {data.get(key)!r}")
        for forbidden_key in ("notarization", "gatekeeper", "stapling", "hardenedRuntime", "codesignVerify"):
            if forbidden_key in data:
                fail(f"{name}: signed/notarized claim field {forbidden_key!r} is not allowed in an unsigned community report")
        reports.append({"target": target, "report": name, **required})
    return reports


def verify_installers(assets: Path) -> None:
    for name in ["install.sh", "uninstall.sh"]:
        if not (assets / name).is_file():
            fail(f"missing installer asset {name}")
        verify_sidecar(assets, name)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()

    if args.tag != f"minimal-v{args.version}":
        fail(f"tag {args.tag} does not match version {args.version}")
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        fail(f"commit must be a full 40-character SHA, got {args.commit}")
    if not args.assets_dir.is_dir():
        fail(f"assets directory not found: {args.assets_dir}")

    manifest = {
        "schemaVersion": 1,
        "release": {
            "tag": args.tag,
            "version": args.version,
            "commit": args.commit,
            "workflow": ".github/workflows/minimal-release.yml",
        },
        "source": {
            "repository": "mbpz/proxybot",
            "commit": args.commit,
            "tag": args.tag,
            "version": args.version,
        },
        "distribution": {
            "channel": "open-source-community",
            "appStore": False,
            "appleSigningRequired": False,
            "unsignedCommunityArtifacts": True,
        },
        "licenses": {},
        "signing": {
            "macos": verify_unsigned_reports(args.assets_dir),
            "windows": {
                "status": "unsigned",
                "note": "no Authenticode signing is configured; Windows release asset is checksum-verified only",
            },
        },
        "artifacts": [],
    }
    for relative in LICENSE_FILES:
        path = REPO_ROOT / relative
        if not path.is_file():
            fail(f"missing license/provenance source file {relative}")
        manifest["licenses"][relative] = {
            "sha256": sha256(path),
            "bytes": path.stat().st_size,
        }
    verify_archives(args.assets_dir)
    verify_installers(args.assets_dir)

    artifacts = []
    for path in sorted(args.assets_dir.iterdir(), key=lambda item: item.name):
        if not path.is_file() or path.name in {args.output.name, "release-manifest.json"}:
            continue
        artifacts.append(
            {
                "name": path.name,
                "bytes": path.stat().st_size,
                "sha256": sha256(path),
            }
        )
    manifest["artifacts"] = artifacts
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(
        f"RELEASE_MANIFEST_OK: tag={args.tag} commit={args.commit} "
        f"artifacts={len(artifacts)} macos_unsigned={len(manifest['signing']['macos'])}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
