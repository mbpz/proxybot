#!/usr/bin/env python3
"""Owner-approved open-source community Desktop Preview policy checks.

This script does not change strict/commercial --require-clear behavior or
D6-K stable signing. It validates the pinned notice-preserved community policy
and verifies that an unsigned Preview archive contains all required license
texts, RUNE-A11Y notice, registry notices and SBOM. It never signs, notarizes,
contacts Apple or publishes anything.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import re
import struct
import sys
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INVENTORY_SCRIPT = ROOT / ".github/scripts/desktop_release_inventory.py"
APP_RESOURCES = "ProxyBot.app/Contents/Resources/"
GATEWAY_HOST_APP_PATH = "bin/proxybot"
GATEWAY_HOST_BUNDLE_PATH = APP_RESOURCES + GATEWAY_HOST_APP_PATH
GATEWAY_HOST_KIND = "bundled-lite-cli-sidecar"
GATEWAY_HOST_FIXTURE_KIND = "contract-test-only-fixture"


def fail(message: str) -> None:
    print(f"DESKTOP_COMMUNITY_POLICY_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def allowed_gateway_host_kinds() -> set[str]:
    kinds = {GATEWAY_HOST_KIND}
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        kinds.add(GATEWAY_HOST_FIXTURE_KIND)
    return kinds


def validate_macho_arm64_bytes(data: bytes, label: str) -> None:
    """Validate an in-archive thin arm64 Mach-O executable header."""
    if len(data) < 32:
        fail(f"{label} is too small to be a 64-bit Mach-O executable")
    magic = struct.unpack_from("<I", data, 0)[0]
    if magic != 0xFEEDFACF:
        fail(f"{label} is not a 64-bit little-endian Mach-O executable")
    cputype, _cpusubtype = struct.unpack_from("<II", data, 4)
    filetype = struct.unpack_from("<I", data, 12)[0]
    if cputype != 0x0100000C:
        fail(
            f"{label} is not arm64 (Mach-O cputype "
            f"0x{cputype:08x}; expected 0x0100000c)"
        )
    if filetype != 2:
        fail(
            f"{label} is not a Mach-O executable "
            f"(filetype {filetype}; expected 2 MH_EXECUTE)"
        )


def load_inventory_module():
    spec = importlib.util.spec_from_file_location("desktop_release_inventory", INVENTORY_SCRIPT)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def validate_policy(policy_path: Path) -> int:
    module = load_inventory_module()
    result = module.load_community_release_policy(policy_path)
    if result["errors"]:
        fail("; ".join(result["errors"][:12]))
    print(
        "COMMUNITY_POLICY_VALIDATE: PASS "
        f"mode=open-source-community channel=preview "
        f"sha256={result['policySha256']} unsigned=true notarized=false "
        "appleTrustClaim=false appStore=false strict_require_clear_default=preserved"
    )
    return 0


def verify_artifact(artifact_dir: Path, policy_path: Path) -> int:
    module = load_inventory_module()
    policy_result = module.load_community_release_policy(policy_path)
    if policy_result["errors"]:
        fail("; ".join(policy_result["errors"][:12]))
    manifest_path = artifact_dir / "release-manifest.json"
    if not manifest_path.is_file():
        fail("missing release-manifest.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    release = manifest.get("release") or {}
    signing = manifest.get("signing") or {}
    if release.get("channel") != "preview" or release.get("preview") is not True:
        fail("community policy only permits an explicitly unsigned Preview channel")
    if signing.get("status") != "unsigned-preview-not-notarized" or signing.get("unsigned") is not True:
        fail("Preview manifest must be explicitly unsigned-preview-not-notarized")
    if signing.get("adHocSigned") is not True or signing.get("developerIdSigned") is not False:
        fail("Preview manifest must record an ad-hoc bundle signature and developerIdSigned=false")
    for key in ("notarized", "stapled", "gatekeeper"):
        if signing.get(key) is not False:
            fail(f"Preview manifest must set {key}=false")
    if signing.get("evidence") is not None:
        fail("Preview manifest must not carry Apple signing/notarization evidence")
    if signing.get("signed") is True or signing.get("appleTrust") is True:
        fail("Preview manifest must not claim Apple signing or trust")
    host_meta = (manifest.get("bundle") or {}).get("gatewayHostProgram")
    if (
        not isinstance(host_meta, dict)
        or host_meta.get("path") != GATEWAY_HOST_BUNDLE_PATH
        or host_meta.get("kind") not in allowed_gateway_host_kinds()
        or host_meta.get("executable") is not True
        or not isinstance(host_meta.get("bytes"), int)
        or host_meta.get("bytes", 0) <= 0
        or not isinstance(host_meta.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", host_meta["sha256"])
    ):
        fail("Preview manifest must declare the bundled arm64 Lite CLI Gateway host sidecar")
    host_kind = host_meta["kind"]
    host_sha256 = host_meta["sha256"]
    host_bytes = host_meta["bytes"]
    archive_info = manifest.get("archive") or {}
    archive_name = archive_info.get("name")
    if not isinstance(archive_name, str) or not archive_name.endswith("-preview-macos-arm64.tar.gz"):
        fail("community artifact archive name is not an unsigned Preview arm64 archive")
    archive_path = artifact_dir / archive_name
    if not archive_path.is_file():
        fail(f"missing Preview archive {archive_name}")
    if manifest.get("archive", {}).get("sha256") != sha256(archive_path.read_bytes()):
        fail("Preview archive checksum differs from release manifest")
    sidecar = artifact_dir / f"{archive_name}.sha256"
    if sidecar.is_file():
        parts = sidecar.read_text(encoding="utf-8").strip().split()
        if len(parts) < 2 or parts[1] != archive_name or parts[0] != sha256(archive_path.read_bytes()):
            fail("Preview checksum sidecar mismatch")
    top: dict[str, bytes] = {}
    app: dict[str, bytes] = {}
    modes: dict[str, int] = {}
    with tarfile.open(archive_path, "r:gz") as handle:
        for member in handle.getmembers():
            if not member.isreg():
                fail(f"Preview archive contains non-regular entry: {member.name}")
            data = handle.extractfile(member).read()
            modes[member.name] = member.mode
            if member.name.startswith(APP_RESOURCES):
                app[member.name[len(APP_RESOURCES):]] = data
            elif not member.name.startswith("ProxyBot.app/"):
                top[member.name] = data
    required_top = set(policy_result["policy"]["requiredReleaseFiles"])
    required_top.update(policy_result["policy"]["requiredRawBundleFiles"])
    for path, expected_hash in policy_result["policy"]["requiredRawBundleFiles"].items():
        required_top.add(path)
    for expected_hash in policy_result["policy"]["requiredTexts"].values():
        required_top.add(f"licenses/texts/{expected_hash}.txt")
    missing_top = sorted(path for path in required_top if path not in top)
    if missing_top:
        fail(f"Preview archive missing required notice/license/SBOM files: {', '.join(missing_top)}")
    for path in sorted(required_top):
        if path not in app:
            fail(f"Preview app bundle missing required notice/license/SBOM file: {path}")
        if app[path] != top[path]:
            fail(f"Preview app bundle copy differs from archive file: {path}")
    sidecar = app.get(GATEWAY_HOST_APP_PATH)
    if sidecar is None:
        fail("Preview app bundle missing bundled Gateway host sidecar at Resources/bin/proxybot")
    if sha256(sidecar) != host_sha256 or len(sidecar) != host_bytes:
        fail("Preview app bundle bundled Gateway host sidecar hash/bytes differs from manifest")
    if not (modes.get(GATEWAY_HOST_BUNDLE_PATH, 0) & 0o111):
        fail("Preview archive bundled Gateway host sidecar lacks its executable mode bit")
    host_records = [
        record
        for record in manifest.get("files") or []
        if record.get("path") == GATEWAY_HOST_BUNDLE_PATH
    ]
    if (
        len(host_records) != 1
        or host_records[0].get("sha256") != host_sha256
        or host_records[0].get("bytes") != host_bytes
    ):
        fail("Preview manifest files record for the bundled Gateway host sidecar is missing or mismatched")
    if host_kind == GATEWAY_HOST_KIND:
        validate_macho_arm64_bytes(sidecar, "bundled Gateway host sidecar")
    for path, expected_hash in policy_result["policy"]["requiredRawBundleFiles"].items():
        if sha256(top[path]) != expected_hash:
            fail(f"Preview archive required notice/text hash mismatch: {path}")
    for label, expected_hash in policy_result["policy"]["requiredTexts"].items():
        bundle_path = f"licenses/texts/{expected_hash}.txt"
        if sha256(top[bundle_path]) != expected_hash:
            fail(f"Preview archive required full text hash mismatch: {label}")
    try:
        inventory = json.loads(top["THIRD_PARTY_INVENTORY.json"].decode("utf-8"))
        sbom = json.loads(top["THIRD_PARTY_SBOM.cdx.json"].decode("utf-8"))
    except (KeyError, UnicodeDecodeError, json.JSONDecodeError) as error:
        fail(f"Preview archive inventory/SBOM unreadable: {error}")
    failures = module.community_policy_failures(inventory, sbom, top, policy_path)
    if failures:
        fail("; ".join(failures[:12]))
    license_meta = manifest.get("licenses") or {}
    if license_meta.get("unknownLicensePackages") != inventory["summary"]["unknown_license_packages"]:
        fail("manifest unknown license package count differs from inventory")
    if license_meta.get("unknownRunePackages") != inventory["summary"]["unknown_rune_packages"]:
        fail("manifest unknown Rune count differs from inventory")
    if license_meta.get("sbomSha256") != sha256(top["THIRD_PARTY_SBOM.cdx.json"]):
        fail("manifest SBOM hash differs from archive SBOM")
    if license_meta.get("inventorySha256") != sha256(top["THIRD_PARTY_INVENTORY.json"]):
        fail("manifest inventory hash differs from archive inventory")
    status_text = top.get("RELEASE-STATUS.txt", b"").decode("utf-8", errors="replace")
    if "not a stable/GA release" not in status_text or "notarization" not in status_text:
        fail("RELEASE-STATUS.txt lacks unsigned/not-stable community Preview labels")
    print(
        "COMMUNITY_ARTIFACT_VERIFY: PASS channel=preview unsigned=true "
        "notarized=false gatekeeper=false appleTrustClaim=false appStore=false "
        "notice_preserved=true rune_a11y=UNKNOWN "
        f"required_texts={len(policy_result['policy']['requiredTexts'])}"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    validate = sub.add_parser("validate-policy")
    validate.add_argument("--policy", required=True, type=Path)
    verify = sub.add_parser("verify-artifact")
    verify.add_argument("--artifact-dir", required=True, type=Path)
    verify.add_argument("--policy", required=True, type=Path)
    args = parser.parse_args()
    if args.command == "validate-policy":
        return validate_policy(args.policy)
    return verify_artifact(args.artifact_dir, args.policy)


if __name__ == "__main__":
    raise SystemExit(main())
