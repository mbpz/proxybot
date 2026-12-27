#!/usr/bin/env python3
"""Desktop Preview bundle/archive/checksum/manifest packager and fail-closed verifier.

This is a deterministic Preview release skeleton:
- packages an already-built desktop binary into a ProxyBot.app bundle;
- includes LICENSE, desktop THIRD_PARTY_NOTICES.md, the six pinned Rune/Inter/Plex
  license files, the deterministic desktop inventory and CycloneDX SBOM;
- refuses to write into Lite (`minimal/`) or existing desktop artifact directories;
- writes an unsigned Preview manifest with explicit preview/unsigned/not-notarized
  flags, or a stable manifest only when real signing/notarization evidence is supplied;
- `verify` rejects missing licenses/SBOM, tampered checksums/files, wrong bundle
  id/version, forbidden Lite asset entries, and unsigned/preview artifacts claimed
  as stable.

No network, codesign, notarytool, stapler or Gatekeeper call is made here.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import plistlib
import re
import shutil
import sys
import tarfile
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DESKTOP = REPO / "desktop"
EXPECTED_BUNDLE_ID = "com.proxybot.desktop"
APP_NAME = "ProxyBot"
EXECUTABLE = "ProxyBot"
TAG_RE = re.compile(r"^desktop-v([0-9]+\.[0-9]+\.[0-9]+)(?:-preview\.([1-9][0-9]*))?$")
REQUIRED_TOP_LEVEL = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "RELEASE-STATUS.txt",
    "licenses/RUNE-LICENSE.txt",
    "licenses/RUNE-THIRD_PARTY_NOTICES.md",
    "licenses/Inter-LICENSE.txt",
    "licenses/IBMPlexMono-LICENSE.txt",
    "licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
    "licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
]
REQUIRED_APP = [
    f"{APP_NAME}.app/Contents/Info.plist",
    f"{APP_NAME}.app/Contents/MacOS/{EXECUTABLE}",
    f"{APP_NAME}.app/Contents/Resources/LICENSE",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_NOTICES.md",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_INVENTORY.json",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_SBOM.cdx.json",
]


def fail(message: str) -> None:
    print(f"DESKTOP_RELEASE_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def parse_tag(tag: str) -> tuple[str, str, str]:
    match = TAG_RE.match(tag)
    if not match:
        fail(f"invalid desktop tag {tag!r}; expected desktop-vX.Y.Z[-preview.N]")
    version = match.group(1)
    channel = "preview" if match.group(2) else "stable"
    return version, channel, match.group(2) or ""


def validate_identity(tag: str, version: str, channel: str) -> None:
    tag_version, tag_channel, _ = parse_tag(tag)
    if tag_version != version:
        fail(f"tag version {tag_version} differs from requested version {version}")
    if tag_channel != channel:
        fail(f"tag {tag} is {tag_channel} but requested channel is {channel}")
    if channel == "preview" and "-preview." not in tag:
        fail("preview channel requires a -preview.N tag")


def desktop_package_version() -> str:
    import tomllib
    with (DESKTOP / "Cargo.toml").open("rb") as handle:
        data = tomllib.load(handle)
    version = (data.get("package") or {}).get("version")
    if not version:
        fail("desktop/Cargo.toml missing package.version")
    return str(version)


def load_inventory(inventory_dir: Path, version: str) -> tuple[dict, dict, bytes, bytes]:
    inv_path = inventory_dir / "THIRD_PARTY_INVENTORY.json"
    sbom_path = inventory_dir / "THIRD_PARTY_SBOM.cdx.json"
    if not inv_path.is_file() or not sbom_path.is_file():
        fail("missing inventory/SBOM files; run desktop_release_inventory.py first")
    inv_bytes = inv_path.read_bytes()
    sbom_bytes = sbom_path.read_bytes()
    try:
        inventory = json.loads(inv_bytes)
        sbom = json.loads(sbom_bytes)
    except json.JSONDecodeError as error:
        fail(f"invalid inventory/SBOM JSON: {error}")
    if inventory.get("summary", {}).get("lock_packages") != 74:
        fail("desktop inventory lock package count is not 74")
    if inventory.get("scope", {}).get("version") != version:
        fail("desktop inventory version differs from package version")
    if inventory.get("scope", {}).get("lockfile_sha256") != sha256_file(DESKTOP / "Cargo.lock"):
        fail("desktop inventory lockfile hash is stale")
    if sbom.get("bomFormat") != "CycloneDX" or sbom.get("specVersion") != "1.5":
        fail("desktop SBOM is not CycloneDX 1.5")
    if sbom.get("metadata", {}).get("component", {}).get("version") != version:
        fail("desktop SBOM component version differs from package version")
    return inventory, sbom, inv_bytes, sbom_bytes


def signing_evidence(path: str | None, version: str, channel: str) -> dict | None:
    if channel == "preview":
        if path:
            fail("preview must not be passed signing evidence; preview is explicitly unsigned")
        return None
    if not path:
        fail("STABLE_GATE_BLOCKED: stable package requires Developer ID/hardened-runtime/notarization/stapling/Gatekeeper evidence")
    evidence_path = Path(path)
    if not evidence_path.is_file():
        fail("STABLE_GATE_BLOCKED: signing evidence file not found")
    try:
        evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        fail(f"STABLE_GATE_BLOCKED: invalid signing evidence JSON: {error}")
    checks = {
        "schemaVersion": 1,
        "channel": "stable",
        "bundleId": EXPECTED_BUNDLE_ID,
        "version": version,
        "developerId": True,
        "hardenedRuntime": True,
        "codesignVerified": True,
        "notarizationStatus": "Accepted",
        "staplerValidated": True,
        "gatekeeperAccepted": True,
    }
    for key, expected in checks.items():
        if evidence.get(key) != expected:
            fail(f"STABLE_GATE_BLOCKED: signing evidence {key} must be {expected!r}")
    evidence_sha = sha256_file(evidence_path)
    return {"evidenceSha256": evidence_sha, "checks": checks}


def write_text(path: Path, text: str, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(mode)


def copy_file(src: Path, dst: Path, mode: int | None = None) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)
    dst.chmod(mode if mode is not None else (src.stat().st_mode & 0o777))


def archive_files(root: Path) -> list[str]:
    return sorted(
        path.relative_to(root).as_posix()
        for path in root.rglob("*")
        if path.is_file() and path.name != "release-manifest.json" and not path.name.endswith(".sha256")
    )


def make_deterministic_tar(archive: Path, root: Path, names: list[str]) -> None:
    with archive.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as tar:
                for name in names:
                    path = root / name
                    data = path.read_bytes()
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    info.mtime = 0
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mode = 0o755 if name.endswith(f"/Contents/MacOS/{EXECUTABLE}") else 0o644
                    tar.addfile(info, __import__("io").BytesIO(data))


def package(args: argparse.Namespace) -> int:
    version, channel, preview_number = parse_tag(args.tag)
    validate_identity(args.tag, args.version, args.channel)
    if args.channel != channel:
        fail("channel argument/tag mismatch")
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        fail("commit must be a full 40-character SHA")
    if args.version != desktop_package_version():
        fail(
            f"requested version {args.version} differs from desktop/Cargo.toml package.version "
            f"{desktop_package_version()}"
        )
    binary = Path(args.binary)
    if not binary.is_file():
        fail(f"binary not found: {binary}")
    output = Path(args.output_dir).resolve()
    for forbidden in (REPO / "minimal", REPO / "desktop/artifacts", REPO / "crates"):
        if output == forbidden or forbidden in output.parents:
            fail(f"refusing to write Desktop release output under {forbidden.relative_to(REPO)} (Lite/historical artifact overwrite guard)")
    if output.exists() and any(output.iterdir()):
        fail(f"output directory must be empty/new: {output}")
    inventory, sbom, inv_bytes, sbom_bytes = load_inventory(Path(args.inventory_dir), args.version)
    evidence = signing_evidence(args.signing_evidence, args.version, args.channel)
    output.mkdir(parents=True, exist_ok=True)

    app = output / f"{APP_NAME}.app"
    resources = app / "Contents/Resources"
    (app / "Contents/MacOS").mkdir(parents=True, exist_ok=True)
    resources.mkdir(parents=True, exist_ok=True)
    copy_file(binary, app / "Contents/MacOS" / EXECUTABLE, mode=0o755)
    copy_file(REPO / "LICENSE", output / "LICENSE")
    copy_file(REPO / "LICENSE", resources / "LICENSE")
    copy_file(DESKTOP / "THIRD_PARTY_NOTICES.md", output / "THIRD_PARTY_NOTICES.md")
    copy_file(DESKTOP / "THIRD_PARTY_NOTICES.md", resources / "THIRD_PARTY_NOTICES.md")
    for source in sorted((DESKTOP / "licenses").iterdir()):
        if source.is_file():
            copy_file(source, output / "licenses" / source.name)
            copy_file(source, resources / "licenses" / source.name)
    (output / "THIRD_PARTY_INVENTORY.json").write_bytes(inv_bytes)
    (output / "THIRD_PARTY_SBOM.cdx.json").write_bytes(sbom_bytes)
    (resources / "THIRD_PARTY_INVENTORY.json").write_bytes(inv_bytes)
    (resources / "THIRD_PARTY_SBOM.cdx.json").write_bytes(sbom_bytes)

    display_name = "ProxyBot Preview" if args.channel == "preview" else "ProxyBot"
    info = {
        "CFBundleName": APP_NAME,
        "CFBundleDisplayName": display_name,
        "CFBundleIdentifier": EXPECTED_BUNDLE_ID,
        "CFBundleExecutable": EXECUTABLE,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": args.version,
        "CFBundleVersion": args.version,
        "CFBundleInfoDictionaryVersion": "6.0",
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True))
    if args.channel == "preview":
        status_text = (
            "ProxyBot Desktop Preview — UNSIGNED PREVIEW, NOT DEVELOPER ID SIGNED, NOT NOTARIZED, NOT STAPLED, NOT GATEKEEPER-VERIFIED\n"
            f"tag={args.tag} version={args.version} commit={args.commit} channel=preview preview={preview_number}\n"
            "This is not a stable/GA release. Apple signing/notarization/Gatekeeper gates are BLOCKED/not claimed.\n"
        )
    else:
        assert evidence is not None
        status_text = (
            "ProxyBot Desktop stable — signing/notarization evidence supplied (skeleton gate)\n"
            f"tag={args.tag} version={args.version} commit={args.commit} channel=stable\n"
            "codesign/hardened-runtime/notarization/stapler/Gatekeeper evidence is recorded in release-manifest.json.\n"
        )
    write_text(output / "RELEASE-STATUS.txt", status_text)
    write_text(resources / "RELEASE-STATUS.txt", status_text)

    names = archive_files(output)
    archive_name = f"proxybot-desktop-{args.version}-{args.channel}-macos-arm64.tar.gz"
    archive = output / archive_name
    make_deterministic_tar(archive, output, names)
    archive_hash = sha256_file(archive)
    sidecar = output / f"{archive_name}.sha256"
    sidecar.write_text(f"{archive_hash}  {archive_name}\n", encoding="utf-8")

    file_records = []
    for name in names:
        path = output / name
        file_records.append({"path": name, "bytes": path.stat().st_size, "sha256": sha256_file(path)})
    manifest = {
        "schemaVersion": 1,
        "release": {
            "channel": args.channel,
            "preview": args.channel == "preview",
            "tag": args.tag,
            "version": args.version,
            "previewNumber": preview_number or None,
            "commit": args.commit,
        },
        "source": {
            "repository": "mbpz/proxybot",
            "desktopDirectory": "desktop",
            "tag": args.tag,
            "version": args.version,
            "commit": args.commit,
        },
        "bundle": {
            "app": f"{APP_NAME}.app",
            "bundleId": EXPECTED_BUNDLE_ID,
            "executable": EXECUTABLE,
            "version": args.version,
            "displayName": display_name,
        },
        "signing": {
            "status": "unsigned-preview-not-notarized" if args.channel == "preview" else "signed-notarized",
            "unsigned": args.channel == "preview",
            "notarized": args.channel != "preview",
            "stapled": args.channel != "preview",
            "gatekeeper": args.channel != "preview",
            "evidence": evidence,
        },
        "platforms": {
            "macos": {
                "arch": "arm64",
                "artifact": archive_name,
                "preview": args.channel == "preview",
                "signing": "unsigned-preview-not-notarized" if args.channel == "preview" else "signed-notarized",
            },
            "windows": {
                "arch": "x64",
                "artifact": None,
                "status": "compile-boundary-only-not-a-preview-artifact",
                "preview": False,
                "signing": "unsigned-not-configured",
                "note": "Rune bundle Windows capability is unverified; MIN-47 Windows evidence is compile-only; no Windows Preview artifact is produced by this workflow skeleton",
            },
        },
        "licenses": {
            "thirdPartyNotices": "THIRD_PARTY_NOTICES.md",
            "thirdPartyNoticesSha256": sha256_file(DESKTOP / "THIRD_PARTY_NOTICES.md"),
            "inventory": "THIRD_PARTY_INVENTORY.json",
            "inventorySha256": sha256_bytes(inv_bytes),
            "sbom": "THIRD_PARTY_SBOM.cdx.json",
            "sbomSha256": sha256_bytes(sbom_bytes),
            "licenseFiles": [
                {
                    "path": str(item["file"]).removeprefix("desktop/"),
                    "sha256": item["sha256"],
                }
                for item in inventory["licenses"]
            ],
            "unknownTransitiveLicenses": inventory["summary"]["unknown_transitive_licenses"],
        },
        "archive": {"name": archive_name, "bytes": archive.stat().st_size, "sha256": archive_hash},
        "files": file_records,
    }
    manifest_path = output / "release-manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(
        f"DESKTOP_PACKAGE_OK: tag={args.tag} version={args.version} channel={args.channel} "
        f"archive={archive_name} sha256={archive_hash} files={len(file_records)}"
    )
    print(f"manifest={manifest_path}")
    return 0


def verify_archive(artifact_dir: Path, channel: str, expected_tag: str | None, expected_commit: str | None, signing_evidence_path: str | None) -> dict:
    manifest_path = artifact_dir / "release-manifest.json"
    if not manifest_path.is_file():
        fail("missing release-manifest.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    release = manifest.get("release") or {}
    tag = release.get("tag", "")
    version, tag_channel, _ = parse_tag(tag)
    if expected_tag and tag != expected_tag:
        fail(f"manifest tag {tag} differs from expected {expected_tag}")
    if expected_commit and release.get("commit") != expected_commit:
        fail("manifest commit differs from expected commit")
    if channel == "stable" and tag_channel != "stable":
        fail("STABLE_GATE_BLOCKED: preview/unsigned artifact cannot be verified as stable")
    if tag_channel != channel or release.get("channel") != channel:
        fail(f"manifest channel/tag mismatch: expected {channel}")
    if release.get("version") != version:
        fail("manifest version differs from tag version")
    source = manifest.get("source") or {}
    if (
        source.get("tag") != tag
        or source.get("version") != version
        or source.get("commit") != release.get("commit")
    ):
        fail("manifest source mapping differs from release tag/version/commit")
    bundle = manifest.get("bundle") or {}
    if (
        bundle.get("app") != f"{APP_NAME}.app"
        or bundle.get("bundleId") != EXPECTED_BUNDLE_ID
        or bundle.get("executable") != EXECUTABLE
        or bundle.get("version") != version
    ):
        fail("manifest bundle identity/version differs from Desktop contract")
    signing = manifest.get("signing") or {}
    if channel == "preview":
        required_false = ("notarized", "stapled", "gatekeeper")
        if release.get("preview") is not True:
            fail("preview manifest must set preview=true")
        if signing.get("status") != "unsigned-preview-not-notarized" or signing.get("unsigned") is not True:
            fail("preview manifest must be explicitly unsigned-preview-not-notarized")
        if any(signing.get(key) is not False for key in required_false):
            fail("preview manifest must set notarized/stapled/gatekeeper=false")
        if signing.get("evidence") is not None:
            fail("preview manifest must not carry signing evidence")
    else:
        if release.get("preview") is not False:
            fail("STABLE_GATE_BLOCKED: unsigned/preview artifact cannot pass stable verification")
        if signing.get("status") != "signed-notarized" or signing.get("unsigned") is not False:
            fail("STABLE_GATE_BLOCKED: stable artifact must be signed and not unsigned/preview")
        if not all(signing.get(key) is True for key in ("notarized", "stapled", "gatekeeper")):
            fail("STABLE_GATE_BLOCKED: stable matrix requires notarized/stapled/gatekeeper=true")
        if not signing_evidence_path:
            fail("STABLE_GATE_BLOCKED: stable verification requires signing evidence")
        evidence_path = Path(signing_evidence_path)
        if not evidence_path.is_file():
            fail("STABLE_GATE_BLOCKED: signing evidence file not found")
        evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
        checks = {
            "schemaVersion": 1,
            "channel": "stable",
            "bundleId": EXPECTED_BUNDLE_ID,
            "version": version,
            "developerId": True,
            "hardenedRuntime": True,
            "codesignVerified": True,
            "notarizationStatus": "Accepted",
            "staplerValidated": True,
            "gatekeeperAccepted": True,
        }
        for key, expected in checks.items():
            if evidence.get(key) != expected:
                fail(f"STABLE_GATE_BLOCKED: signing evidence {key} must be {expected!r}")
        if signing.get("evidence", {}).get("evidenceSha256") != sha256_file(evidence_path):
            fail("STABLE_GATE_BLOCKED: signing evidence hash mismatch")

    archive_info = manifest.get("archive") or {}
    archive_name = archive_info.get("name", "")
    if channel == "preview" and "-preview-" not in archive_name:
        fail("preview archive name must contain -preview-")
    if channel == "stable" and "-preview-" in archive_name:
        fail("STABLE_GATE_BLOCKED: stable package must not use a preview archive")
    archive = artifact_dir / archive_name
    if not archive.is_file():
        fail(f"missing archive {archive_name}")
    sidecar = artifact_dir / f"{archive_name}.sha256"
    if not sidecar.is_file():
        fail(f"missing checksum sidecar {sidecar.name}")
    side_parts = sidecar.read_text(encoding="utf-8").strip().split()
    if len(side_parts) < 2 or side_parts[1] != archive_name:
        fail("malformed archive checksum sidecar")
    actual_archive_hash = sha256_file(archive)
    if side_parts[0] != actual_archive_hash or archive_info.get("sha256") != actual_archive_hash:
        fail("archive checksum mismatch")
    if archive_info.get("bytes") != archive.stat().st_size:
        fail("archive size mismatch")
    root = Path(tempfile.mkdtemp(prefix="desktop-release-verify-"))
    with tarfile.open(archive, "r:gz") as handle:
        members = [m for m in handle.getmembers() if m.isfile()]
        names = [m.name for m in members]
        if len(names) != len(set(names)):
            fail("archive contains duplicate entries")
        required = set(REQUIRED_TOP_LEVEL + REQUIRED_APP)
        missing = sorted(name for name in required if name not in names)
        if missing:
            fail(f"archive missing required license/SBOM/bundle files: {', '.join(missing)}")
        forbidden_patterns = [
            "proxybot-min",
            "minimal/",
            "/minimal/",
            "install.sh",
            "uninstall.sh",
            "ca.key",
            "history.sqlite",
            "peers.json",
            "/rules/",
            "profile.json",
        ]
        forbidden = sorted(
            name for name in names if any(pattern in name for pattern in forbidden_patterns)
        )
        if forbidden:
            fail(f"archive contains forbidden Lite/profile assets: {', '.join(forbidden[:5])}")
        handle.extractall(root, filter="data")
    # Verify every manifest file hash after extraction (Tamper check).
    for record in manifest.get("files") or []:
        path = root / record["path"]
        if not path.is_file():
            fail(f"manifest file missing from archive: {record['path']}")
        if sha256_file(path) != record["sha256"] or path.stat().st_size != record["bytes"]:
            fail(f"manifest file checksum mismatch: {record['path']}")
    # Info.plist identity/version checks.
    info_path = root / f"{APP_NAME}.app/Contents/Info.plist"
    info = plistlib.loads(info_path.read_bytes())
    if info.get("CFBundleIdentifier") != EXPECTED_BUNDLE_ID:
        fail(f"wrong bundle id {info.get('CFBundleIdentifier')!r}; expected {EXPECTED_BUNDLE_ID!r}")
    if info.get("CFBundleShortVersionString") != version or info.get("CFBundleVersion") != version:
        fail("bundle version does not match release version")
    if info.get("CFBundleExecutable") != EXECUTABLE:
        fail("bundle executable name mismatch")
    # License/SBOM content checks.
    for item in manifest.get("licenses", {}).get("licenseFiles", []):
        path = root / item["path"]
        if not path.is_file() or sha256_file(path) != item["sha256"]:
            fail(f"license file missing or tampered: {item['path']}")
    inventory = json.loads((root / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
    sbom = json.loads((root / "THIRD_PARTY_SBOM.cdx.json").read_text(encoding="utf-8"))
    if inventory.get("scope", {}).get("version") != version:
        fail("inventory version mismatch")
    if sbom.get("bomFormat") != "CycloneDX" or sbom.get("metadata", {}).get("component", {}).get("version") != version:
        fail("SBOM version mismatch")
    if manifest.get("licenses", {}).get("inventorySha256") != sha256_file(root / "THIRD_PARTY_INVENTORY.json"):
        fail("inventory checksum mismatch")
    if manifest.get("licenses", {}).get("sbomSha256") != sha256_file(root / "THIRD_PARTY_SBOM.cdx.json"):
        fail("SBOM checksum mismatch")
    status_text = (root / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
    if channel == "preview" and "UNSIGNED PREVIEW" not in status_text:
        fail("preview archive RELEASE-STATUS.txt must explicitly say UNSIGNED PREVIEW")
    if channel == "stable" and "UNSIGNED PREVIEW" in status_text:
        fail("STABLE_GATE_BLOCKED: stable archive contains unsigned preview status")
    shutil.rmtree(root, ignore_errors=True)
    return manifest


def verify(args: argparse.Namespace) -> int:
    if args.channel not in ("preview", "stable"):
        fail("verify channel must be preview or stable")
    verify_archive(
        Path(args.artifact_dir),
        args.channel,
        args.expected_tag,
        args.expected_commit,
        args.signing_evidence,
    )
    marker = "DESKTOP_PREVIEW_VERIFY: PASS" if args.channel == "preview" else "DESKTOP_STABLE_VERIFY: PASS"
    print(marker)
    return 0


def stable_gate(args: argparse.Namespace) -> int:
    version, channel, _ = parse_tag(args.tag)
    if channel != "stable":
        fail("stable-gate only accepts stable desktop-vX.Y.Z tags")
    if args.version != version:
        fail("stable-gate version/tag mismatch")
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        fail("stable-gate commit must be a full SHA")
    if not args.evidence or not Path(args.evidence).is_file():
        fail("STABLE_GATE_BLOCKED: missing signed/notarized/stapled/Gatekeeper evidence; unsigned stable release is forbidden")
    evidence = json.loads(Path(args.evidence).read_text(encoding="utf-8"))
    checks = {
        "schemaVersion": 1,
        "channel": "stable",
        "bundleId": EXPECTED_BUNDLE_ID,
        "version": version,
        "developerId": True,
        "hardenedRuntime": True,
        "codesignVerified": True,
        "notarizationStatus": "Accepted",
        "staplerValidated": True,
        "gatekeeperAccepted": True,
    }
    for key, expected in checks.items():
        if evidence.get(key) != expected:
            fail(f"STABLE_GATE_BLOCKED: signing evidence {key} must be {expected!r}")
    print("DESKTOP_STABLE_GATE: PASS (evidence fields verified; this skeleton performs no real signing/notarization)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    pkg = sub.add_parser("package")
    pkg.add_argument("--binary", required=True)
    pkg.add_argument("--tag", required=True)
    pkg.add_argument("--version", required=True)
    pkg.add_argument("--commit", required=True)
    pkg.add_argument("--channel", required=True, choices=["preview", "stable"])
    pkg.add_argument("--output-dir", required=True)
    pkg.add_argument("--inventory-dir", required=True)
    pkg.add_argument("--signing-evidence")
    pkg.set_defaults(func=package)
    ver = sub.add_parser("verify")
    ver.add_argument("--artifact-dir", required=True)
    ver.add_argument("--channel", required=True, choices=["preview", "stable"])
    ver.add_argument("--expected-tag")
    ver.add_argument("--expected-commit")
    ver.add_argument("--signing-evidence")
    ver.set_defaults(func=verify)
    gate = sub.add_parser("stable-gate")
    gate.add_argument("--tag", required=True)
    gate.add_argument("--version", required=True)
    gate.add_argument("--commit", required=True)
    gate.add_argument("--evidence")
    gate.set_defaults(func=stable_gate)
    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
