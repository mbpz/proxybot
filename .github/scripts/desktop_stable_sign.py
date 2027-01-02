#!/usr/bin/env python3
"""D6-K credential-gated Desktop stable signing/notarization/staple/Gatekeeper orchestration.

Without Apple credentials/tools, or with any missing/failed tool output, this
script fails closed. With credentials it stages an unsigned stable candidate
locally, creates a temporary keychain (removed on every exit path), signs the
ProxyBot.app with a real Developer ID Application identity + hardened runtime +
secure timestamp, submits a zip to notarytool --wait, staples/validates the
ticket, checks spctl Gatekeeper, and emits a final signed/notarized/stapled
stable archive + checksum + manifest + tool-output receipt (all final-byte
bound). No Preview/unsigned artifact is reused and no Release is published.
"""
from __future__ import annotations

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import plistlib
import re
import shutil
import signal
import struct
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DESKTOP = REPO / "desktop"
LOCK = DESKTOP / "Cargo.lock"
ICON_SOURCE = DESKTOP / "assets/ProxyBot.icns"
ROOT_LICENSE = REPO / "LICENSE"
BUNDLE_NAME = "ProxyBot.app"
BUNDLE_ID = "com.proxybot.desktop"
EXECUTABLE = "ProxyBot"
ICON_NAME = "ProxyBot"
ICON_RESOURCE = "ProxyBot.icns"
ICON_BUNDLE_PATH = f"{BUNDLE_NAME}/Contents/Resources/{ICON_RESOURCE}"
RUNTIME_BIN_DIR = f"{BUNDLE_NAME}/Contents/Resources/bin"
RUNTIME_MANIFEST_PATH = f"{BUNDLE_NAME}/Contents/Resources/runtime/bundled-runtime.manifest.json"
GATEWAY_HOST_PATH = f"{RUNTIME_BIN_DIR}/proxybot"
SINGBOX_PATH = f"{RUNTIME_BIN_DIR}/sing-box"
HELPER_LABEL = "com.proxybot.desktop.helper"
HELPER_PLIST_NAME = "com.proxybot.desktop.helper.plist"
HELPER_PROGRAM_RELATIVE = "Contents/Library/HelperTools/ProxyBotHelper"
HELPER_PLIST_RELATIVE = f"Contents/Library/LaunchDaemons/{HELPER_PLIST_NAME}"
HELPER_PATH = f"{BUNDLE_NAME}/{HELPER_PROGRAM_RELATIVE}"
HELPER_PLIST_PATH = f"{BUNDLE_NAME}/{HELPER_PLIST_RELATIVE}"
HELPER_KIND = "bundled-privileged-helper"
HELPER_LOG_PATH = "/Library/Logs/ProxyBot/helper.log"
SINGBOX_SOURCE_NAME = "sing-box-1.14.4-source.tar.gz"
STABLE_TAG_RE = re.compile(r"^desktop-v([0-9]+\.[0-9]+\.[0-9]+)$")
VERSION_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
RECEIPT_NAME = "stable-signing-receipt.json"
MANIFEST_NAME = "release-manifest.json"
REQUIRED_SECRETS = [
    "DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64",
    "DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD",
    "DESKTOP_MACOS_KEYCHAIN_PASSWORD",
    "DESKTOP_APPLE_NOTARY_KEY_ID",
    "DESKTOP_APPLE_NOTARY_ISSUER_ID",
    "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64",
]
SENSITIVE_ENV = REQUIRED_SECRETS
SYSTEM_TOOL_PATHS = {
    "codesign": "/usr/bin/codesign",
    "security": "/usr/bin/security",
    "xcrun": "/usr/bin/xcrun",
    "spctl": "/usr/sbin/spctl",
    "ditto": "/usr/bin/ditto",
    "python3": "/usr/bin/python3",
}
TEST_ONLY_FAKE_MARKER = "TEST_ONLY_FAKE_TOOLS"
PRIVATE_KEY_MARKERS = [
    "-----BEGIN PRIVATE KEY-----",
    "-----BEGIN RSA PRIVATE KEY-----",
    "-----BEGIN EC PRIVATE KEY-----",
    "-----BEGIN ENCRYPTED PRIVATE KEY-----",
    "PRIVATE KEY-----",
]
REQUIRED_ARCHIVE_FILES = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "RELEASE-STATUS.txt",
    f"{BUNDLE_NAME}/Contents/Info.plist",
    f"{BUNDLE_NAME}/Contents/MacOS/{EXECUTABLE}",
    f"{BUNDLE_NAME}/Contents/Resources/{ICON_RESOURCE}",
    f"{BUNDLE_NAME}/Contents/Resources/RELEASE-STATUS.txt",
    f"{BUNDLE_NAME}/Contents/Resources/LICENSE",
    f"{BUNDLE_NAME}/Contents/Resources/THIRD_PARTY_NOTICES.md",
    f"{BUNDLE_NAME}/Contents/Resources/THIRD_PARTY_LICENSES.md",
    f"{BUNDLE_NAME}/Contents/Resources/THIRD_PARTY_INVENTORY.json",
    f"{BUNDLE_NAME}/Contents/Resources/THIRD_PARTY_SBOM.cdx.json",
    f"{BUNDLE_NAME}/Contents/Resources/licenses/SING-BOX-GPL-3.0.txt",
    f"{BUNDLE_NAME}/Contents/Resources/licenses/SING-BOX-NOTICES.md",
    f"{BUNDLE_NAME}/Contents/Resources/licenses/SING-BOX-SOURCE-OFFER.md",
    GATEWAY_HOST_PATH,
    SINGBOX_PATH,
    HELPER_PATH,
    HELPER_PLIST_PATH,
    RUNTIME_MANIFEST_PATH,
    SINGBOX_SOURCE_NAME,
    f"{BUNDLE_NAME}/Contents/_CodeSignature/CodeResources",
]


def render_helper_plist() -> bytes:
    """Fixed helper LaunchDaemon plist, byte-identical to
    desktop/src/host_service.rs::render_helper_plist()."""
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" '
        '"http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n'
        '<plist version="1.0">\n'
        "<dict>\n"
        "    <key>Label</key>\n"
        f"    <string>{HELPER_LABEL}</string>\n"
        "    <key>BundleProgram</key>\n"
        f"    <string>{HELPER_PROGRAM_RELATIVE}</string>\n"
        "    <key>RunAtLoad</key>\n"
        "    <true/>\n"
        "    <key>KeepAlive</key>\n"
        "    <true/>\n"
        "    <key>ProcessType</key>\n"
        "    <string>Interactive</string>\n"
        "    <key>ThrottleInterval</key>\n"
        "    <integer>5</integer>\n"
        "    <key>StandardOutPath</key>\n"
        f"    <string>{HELPER_LOG_PATH}</string>\n"
        "    <key>StandardErrorPath</key>\n"
        f"    <string>{HELPER_LOG_PATH}</string>\n"
        "</dict>\n"
        "</plist>\n"
    ).encode("utf-8")


class StableError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise StableError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_json(path: Path, obj: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def copy_file(source: Path, destination: Path, mode: int | None = None) -> None:
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(mode if mode is not None else (source.stat().st_mode & 0o777))


def parse_stable_identity(tag: str, version: str, commit: str) -> str:
    match = STABLE_TAG_RE.fullmatch(tag or "")
    require(match is not None, f"invalid stable Desktop tag {tag!r}; expected desktop-vX.Y.Z (preview tags rejected)")
    tag_version = match.group(1)
    require(VERSION_RE.fullmatch(version or ""), f"invalid version {version!r}")
    require(tag_version == version, f"tag version {tag_version!r} differs from version {version!r}")
    require(bool(re.fullmatch(r"[0-9a-f]{40}", commit or "")), "commit must be a full 40-character SHA")
    return tag_version


def validate_macho_arm64(path: Path) -> None:
    require(path.is_file(), f"arm64 binary missing: {path.name}")
    data = path.read_bytes()
    require(len(data) >= 32, "binary too small for Mach-O header")
    magic, cputype, _sub, filetype, _ncmds, _sizeof, _flags, _res = struct.unpack("<IiiIIIII", data[:32])
    require(magic == 0xFEEDFACF, f"binary is not thin 64-bit little-endian Mach-O (magic={magic:#x})")
    require(cputype == 0x0100000C, f"binary is not arm64 (cputype={cputype:#x})")
    require(filetype == 2, f"binary is not MH_EXECUTE ({filetype})")


def validate_icns(data: bytes) -> None:
    require(bool(data), "icon is empty")
    require(len(data) >= 8 and data[:4] == b"icns", "icon has wrong ICNS magic")
    declared = struct.unpack(">I", data[4:8])[0]
    require(declared == len(data), "icon ICNS length mismatch/truncated")
    off = 8
    chunks = 0
    while off < len(data):
        require(off + 8 <= len(data), "icon has truncated chunk header")
        chunk_len = struct.unpack(">I", data[off + 4:off + 8])[0]
        require(chunk_len >= 8 and off + chunk_len <= len(data), "icon has malformed/truncated chunk")
        chunks += 1
        off += chunk_len
    require(off == len(data) and chunks > 0, "icon malformed chunk table")


def require_credentials() -> None:
    missing = [name for name in REQUIRED_SECRETS if not os.environ.get(name)]
    if missing:
        raise StableError("missing required Apple signing/notarization credential names: " + ", ".join(missing))


def resolve_trusted_tools(fake_tool_dir: str | None = None) -> dict[str, str]:
    """Resolve only fixed macOS system tool paths; fake tools require explicit test-only marker/flag."""
    if fake_tool_dir:
        directory = Path(fake_tool_dir).resolve()
        require(directory.is_dir(), f"test-only fake tool directory missing: {directory}")
        require((directory / TEST_ONLY_FAKE_MARKER).is_file(),
                "test-only fake tool directory missing TEST_ONLY_FAKE_TOOLS marker; refusing inherited PATH activation")
        tools = {name: str(directory / name) for name in SYSTEM_TOOL_PATHS}
    else:
        tools = dict(SYSTEM_TOOL_PATHS)
    missing = [name for name, path in tools.items()
               if not Path(path).is_file() or not os.access(path, os.X_OK)]
    if missing:
        raise StableError("missing required macOS signing/notarization tools (fixed trusted paths): " + ", ".join(missing))
    return tools


def sensitive_values() -> list[str]:
    values: list[str] = []
    for name in SENSITIVE_ENV:
        value = os.environ.get(name, "")
        if value:
            values.append(value)
    # Include decoded credential bytes/text and common derived forms so a tool that prints
    # decoded P8/P12 content (not only the base64 env value) is caught.
    for name in ("DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64", "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64"):
        raw = os.environ.get(name, "")
        if not raw:
            continue
        try:
            decoded = base64.b64decode(raw, validate=True)
        except Exception:
            continue
        if not decoded:
            continue
        for err in ("ignore", "replace"):
            text = decoded.decode("utf-8", errors=err)
            if len(text) >= 4:
                values.append(text)
                stripped = text.strip()
                if len(stripped) >= 4 and stripped not in values:
                    values.append(stripped)
                for line in text.splitlines():
                    line = line.strip()
                    if len(line) >= 8 and line not in values:
                        values.append(line)
        # Also catch base64 of decoded text form.
        text = decoded.decode("utf-8", errors="ignore")
        if len(text) >= 4:
            derived_b64 = base64.b64encode(text.encode("utf-8")).decode("ascii")
            if derived_b64 not in values:
                values.append(derived_b64)
    return values


def check_secret_leak(text: str, label: str, values: list[str]) -> None:
    for value in values:
        if len(value) >= 4 and value in text:
            raise StableError(f"secret material leaked in {label}; refusing to continue")
    upper = text.upper()
    for marker in PRIVATE_KEY_MARKERS:
        if marker in upper:
            raise StableError(f"private-key/PEM material detected in {label}; refusing to continue")


def sanitized_tool_env() -> dict[str, str]:
    """Child tools receive no DESKTOP_* credential env; credentials passed explicitly."""
    return {key: value for key, value in os.environ.items() if not key.startswith("DESKTOP_")}


def normalize_output(text: str, replacements: list[tuple[str, str]]) -> str:
    result = text
    for old, new in sorted(replacements, key=lambda item: -len(item[0])):
        if old:
            result = result.replace(old, new)
    result = re.sub(r"/private/tmp/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/private/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/Users/[A-Za-z0-9._/-]+", "<home>/...", result)
    return result


def tool_run(cmd: list[str], *, label: str, secrets: list[str], replacements: list[tuple[str, str]],
             timeout: int | None = None) -> dict:
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=sanitized_tool_env(),
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired as error:
        raise StableError(f"{label} timed out after {timeout}s") from error
    except OSError as error:
        raise StableError(f"{label} could not execute: {error}") from error
    raw_out = proc.stdout or ""
    raw_err = proc.stderr or ""
    check_secret_leak(raw_out + raw_err, label, secrets)
    stdout = normalize_output(raw_out, replacements)
    stderr = normalize_output(raw_err, replacements)
    return {
        "label": label,
        "command": cmd[0],
        "returncode": proc.returncode,
        "stdout": stdout,
        "stderr": stderr,
        "text": stdout + stderr,
    }


def require_tool_ok(result: dict) -> None:
    if result["returncode"] != 0:
        raise StableError(f"{result['label']} failed with exit code {result['returncode']}")


def parse_codesign_inspect(text: str) -> dict:
    authority = ""
    team = ""
    timestamp = ""
    identifier = ""
    flags_line = ""
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("Authority=Developer ID Application:") and not authority:
            authority = stripped.split("=", 1)[1]
        elif stripped.startswith("TeamIdentifier="):
            team = stripped.split("=", 1)[1]
        elif stripped.startswith("Timestamp="):
            timestamp = stripped.split("=", 1)[1]
        elif stripped.startswith("Identifier="):
            identifier = stripped.split("=", 1)[1]
        elif stripped.startswith("flags="):
            flags_line = stripped
    require(authority.startswith("Developer ID Application:"),
            "codesign output lacks Developer ID Application authority")
    require(bool(team) and team != "not set", "codesign output lacks Developer ID TeamIdentifier")
    require(bool(timestamp), "codesign output lacks secure Timestamp")
    require("runtime" in flags_line.lower(), "codesign output lacks hardened runtime flag")
    require(identifier == BUNDLE_ID, f"codesign Identifier {identifier!r} differs from {BUNDLE_ID!r}")
    return {
        "authority": authority,
        "teamIdentifier": team,
        "timestamp": timestamp,
        "identifier": identifier,
        "flagsLine": flags_line,
        "hardenedRuntimeFlagObserved": "runtime" in flags_line.lower(),
    }


def parse_notary_json(text: str) -> dict:
    try:
        doc = json.loads(text.strip())
    except json.JSONDecodeError as error:
        raise StableError(f"notarytool output is not valid JSON: {error}") from error
    require(isinstance(doc, dict), "notarytool output is not a JSON object")
    status = doc.get("status")
    submission_id = doc.get("id")
    require(status == "Accepted", f"notarization status is not Accepted: {status!r}")
    require(isinstance(submission_id, str) and bool(submission_id.strip()),
            "notarytool output lacks submission id")
    return {
        "status": status,
        "submissionId": submission_id,
        "message": doc.get("message"),
    }


def parse_spctl(text: str) -> str:
    lower = text.lower()
    if "rejected" in lower or "accepted" not in lower:
        raise StableError("spctl Gatekeeper assessment was not accepted")
    return "accepted"


def parse_stapler_validate(text: str) -> None:
    require(bool(text.strip()), "stapler validate produced no tool output")
    lower = text.lower()
    require(any(word in lower for word in ("worked", "valid", "success", "passed")),
            "stapler validate output did not confirm validation")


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
                    executable = (
                        name.endswith(f"/Contents/MacOS/{EXECUTABLE}")
                        or name.endswith("/Contents/Resources/bin/proxybot")
                        or name.endswith("/Contents/Resources/bin/sing-box")
                        or name == HELPER_PATH
                    )
                    info.mode = 0o755 if executable else 0o644
                    tar.addfile(info, io.BytesIO(data))


def require_cleared_inventory(inventory: dict, *, allow_test_fixture: bool = False) -> None:
    """Reuse inventory's fail-closed clearance rules; no unresolved inventory may be signed."""
    scripts_dir = str(Path(__file__).resolve().parent)
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
    try:
        from desktop_release_inventory import require_clear_failures
    except ImportError as error:
        raise StableError(f"cannot import inventory clearance gate: {error}") from error
    failures = list(require_clear_failures(inventory))
    summary = inventory.get("summary") or {}
    for key in ("unknown_registry_packages", "unknown_rune_packages", "unknown_workspace_packages"):
        if summary.get(key, 0):
            failures.append(f"inventory summary {key}={summary.get(key)}")
    if summary.get("unknown_packages"):
        failures.append("inventory summary unknown_packages is not empty")
    if summary.get("provenance_manifest_errors", 0):
        failures.append("inventory provenance_manifest_errors is non-zero")
    if summary.get("stale_provenance_entries", 0):
        failures.append("inventory stale_provenance_entries is non-zero")
    provenance = inventory.get("licenseProvenance") or {}
    if provenance.get("issues"):
        failures.append("inventory licenseProvenance issues present")
    if provenance.get("staleEntries"):
        failures.append("inventory licenseProvenance staleEntries present")
    if inventory.get("unknowns"):
        failures.append("inventory unknowns list is not empty")
    if inventory.get("testOnlyClearedFixture") and not allow_test_fixture:
        failures.append("test-only cleared inventory fixture cannot be used for production signing")
    if failures:
        raise StableError("stable signing requires a cleared license inventory: " + "; ".join(failures[:10]))


def validate_inventory_dir(inventory_dir: Path, version: str, *, allow_test_fixture: bool = False) -> tuple[dict, dict]:
    require(inventory_dir.is_dir(), f"inventory directory missing: {inventory_dir}")
    required = [
        "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json",
        "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md", "LICENSE", "licenses",
    ]
    for name in required:
        require((inventory_dir / name).exists(), f"inventory bundle missing {name}")
    try:
        inventory = json.loads((inventory_dir / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
        sbom = json.loads((inventory_dir / "THIRD_PARTY_SBOM.cdx.json").read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise StableError(f"inventory/SBOM JSON invalid: {error}") from error
    require(inventory.get("scope", {}).get("version") == version,
            "inventory version differs from stable release version")
    require(inventory.get("scope", {}).get("lockfile_sha256") == sha256_file(LOCK),
            "inventory lockfile hash differs from desktop/Cargo.lock")
    require(inventory.get("summary", {}).get("license_files_verified") is True,
            "inventory pinned license verification is not true")
    require(sbom.get("bomFormat") == "CycloneDX" and sbom.get("specVersion") == "1.5",
            "SBOM is not CycloneDX 1.5")
    # Reuse the existing bundle integrity check (read-only import).
    scripts_dir = str(Path(__file__).resolve().parent)
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
    try:
        from desktop_release_inventory import LicenseError, verify_bundle_integrity
    except ImportError as error:
        raise StableError(f"cannot import inventory bundle verifier: {error}") from error
    try:
        verify_bundle_integrity(inventory_dir, inventory, strict=True)
    except LicenseError as error:
        raise StableError(f"inventory license/notice bundle integrity failed: {error}") from error
    for item in inventory.get("licenses") or []:
        rel = str(item.get("file", ""))
        require(rel.startswith("desktop/licenses/"), "inventory contains invalid pinned license path")
        name = Path(rel).name
        copy = inventory_dir / "licenses" / name
        require(copy.is_file() and sha256_file(copy) == item.get("sha256"),
                f"pinned license copy mismatch: {name}")
    require_cleared_inventory(inventory, allow_test_fixture=allow_test_fixture)
    return inventory, sbom


def verify_bundled_runtime(resources: Path, version: str, *, fake: bool = False) -> dict:
    checker = DESKTOP / "scripts/check_bundled_runtime.py"
    require(checker.is_file(), "bundled runtime verifier is missing")
    command = [sys.executable, str(checker), "verify", "--resources-dir", str(resources),
               "--desktop-version", version]
    if fake:
        command.append("--fake")
    result = subprocess.run(
        command,
        capture_output=True, text=True, check=False,
        env={**sanitized_tool_env(), "PYTHONDONTWRITEBYTECODE": "1"},
    )
    output = (result.stdout or "") + (result.stderr or "")
    require(result.returncode == 0 and "BUNDLED_RUNTIME_VERIFY_OK" in output,
            f"bundled runtime verification failed: {output.strip()[:500]}")
    manifest = json.loads((resources / "runtime/bundled-runtime.manifest.json").read_text(encoding="utf-8"))
    require(isinstance(manifest, dict) and isinstance(manifest.get("components"), list),
            "bundled runtime manifest shape invalid")
    return manifest


def regenerate_bundled_runtime(resources: Path, version: str, *, fake: bool = False) -> dict:
    """Regenerate the runtime manifest from signed nested binaries.

    codesign embeds a signature into Mach-O executables, changing their bytes
    and therefore their SHA-256.  The manifest copied from the pre-sign build
    must be rebuilt from the final signed payloads before the app itself is
    sealed, otherwise post-sign verification (and notarization) observes a
    stale hash.  The manifest path and version are fixed and still checked
    against the pinned component set by the runtime checker.
    """
    checker = DESKTOP / "scripts/check_bundled_runtime.py"
    require(checker.is_file(), "bundled runtime generator is missing")
    command = [
        sys.executable, str(checker), "generate",
        "--gateway-host-program", str(resources / "bin/proxybot"),
        "--singbox-program", str(resources / "bin/sing-box"),
        "--output", str(resources / "runtime/bundled-runtime.manifest.json"),
        "--desktop-version", version,
    ]
    if fake:
        command.append("--fake")
    result = subprocess.run(
        command,
        capture_output=True, text=True, check=False,
        env={**sanitized_tool_env(), "PYTHONDONTWRITEBYTECODE": "1"},
    )
    output = (result.stdout or "") + (result.stderr or "")
    require(result.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in output,
            f"bundled runtime manifest regeneration failed: {output.strip()[:500]}")
    manifest = json.loads((resources / "runtime/bundled-runtime.manifest.json").read_text(encoding="utf-8"))
    require(isinstance(manifest, dict) and isinstance(manifest.get("components"), list),
            "regenerated bundled runtime manifest shape invalid")
    return manifest


def stage_candidate(binary: Path, inventory_dir: Path, dist_root: Path, tag: str, version: str,
                    commit: str, replacements: list[tuple[str, str]], *,
                    gateway_host_program: Path, singbox_program: Path, helper_program: Path,
                    runtime_manifest: Path, singbox_source_archive: Path,
                    allow_test_fixture: bool = False) -> dict:
    validate_macho_arm64(binary)
    inventory, sbom = validate_inventory_dir(inventory_dir, version, allow_test_fixture=allow_test_fixture)
    require(ICON_SOURCE.is_file(), "desktop/assets/ProxyBot.icns missing")
    icon_bytes = ICON_SOURCE.read_bytes()
    validate_icns(icon_bytes)
    resources = dist_root / BUNDLE_NAME / "Contents/Resources"
    macos = dist_root / BUNDLE_NAME / "Contents/MacOS"
    macos.mkdir(parents=True, exist_ok=True)
    resources.mkdir(parents=True, exist_ok=True)
    copy_file(binary, macos / EXECUTABLE, mode=0o755)
    copy_file(ICON_SOURCE, resources / ICON_RESOURCE, mode=0o644)
    copy_file(ROOT_LICENSE, dist_root / "LICENSE")
    copy_file(ROOT_LICENSE, resources / "LICENSE")
    for root_name in ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
                      "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json"):
        source = inventory_dir / root_name
        require(source.is_file(), f"inventory output missing {root_name}")
        copy_file(source, dist_root / root_name)
        copy_file(source, resources / root_name)
    for source in sorted(path for path in (inventory_dir / "licenses").rglob("*") if path.is_file()):
        rel = source.relative_to(inventory_dir / "licenses")
        copy_file(source, dist_root / "licenses" / rel)
        copy_file(source, resources / "licenses" / rel)
    # The embedded runtime pin references distribution materials that are not
    # Cargo dependencies (notably sing-box GPL-3.0 text/notices/source offer).
    # They must travel at both the archive root and inside Resources, exactly
    # where the runtime verifier and the GPL source offer say they live.
    runtime_pin_path = DESKTOP / "runtime/bundled-runtime.pin.json"
    require(runtime_pin_path.is_file(), "bundled runtime pin is missing")
    runtime_pin = json.loads(runtime_pin_path.read_text(encoding="utf-8"))
    for component in runtime_pin.get("components") or []:
        license_info = component.get("license") or {}
        for material_key in ("text", "sourceOffer", "notices"):
            rel = license_info.get(material_key)
            if not rel or rel == "LICENSE":
                continue
            require(isinstance(rel, str) and not rel.startswith("/") and ".." not in Path(rel).parts,
                    f"bundled runtime license path is unsafe: {rel!r}")
            source = DESKTOP / rel
            require(source.is_file() and source.stat().st_size > 0,
                    f"bundled runtime distribution material missing: {rel}")
            copy_file(source, dist_root / rel, mode=0o644)
            copy_file(source, resources / rel, mode=0o644)
    for label, program in (("gateway host sidecar", gateway_host_program),
                           ("pinned sing-box runtime", singbox_program)):
        require(program.is_file(), f"{label} missing")
        validate_macho_arm64(program)
        copy_file(program, resources / "bin" / program.name, mode=0o755)
    require((resources / "bin/proxybot").is_file() and (resources / "bin/sing-box").is_file(),
            "bundled runtime binary names differ from the signed layout")
    require(helper_program.is_file(), "privileged helper program missing")
    validate_macho_arm64(helper_program)
    copy_file(helper_program, dist_root / HELPER_PATH, mode=0o755)
    helper_plist = dist_root / HELPER_PLIST_PATH
    helper_plist.parent.mkdir(parents=True, exist_ok=True)
    helper_plist.write_bytes(render_helper_plist())
    helper_plist.chmod(0o644)
    require(runtime_manifest.is_file(), "bundled runtime manifest missing")
    copy_file(runtime_manifest, resources / "runtime/bundled-runtime.manifest.json", mode=0o644)
    require(singbox_source_archive.is_file() and singbox_source_archive.name == SINGBOX_SOURCE_NAME,
            f"corresponding-source archive missing or misnamed; expected {SINGBOX_SOURCE_NAME}")
    copy_file(singbox_source_archive, dist_root / SINGBOX_SOURCE_NAME, mode=0o644)
    runtime = verify_bundled_runtime(resources, version, fake=allow_test_fixture)
    info = {
        "CFBundleName": "ProxyBot",
        "CFBundleDisplayName": "ProxyBot",
        "CFBundleIdentifier": BUNDLE_ID,
        "CFBundleExecutable": EXECUTABLE,
        "CFBundlePackageType": "APPL",
        "CFBundleIconFile": ICON_RESOURCE,
        "CFBundleIconName": ICON_NAME,
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "CFBundleInfoDictionaryVersion": "6.0",
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
    }
    (dist_root / BUNDLE_NAME / "Contents/Info.plist").write_bytes(
        plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True)
    )
    neutral_status = (
        "ProxyBot Desktop Stable\n"
        f"tag={tag} version={version} commit={commit}\n"
        "Developer ID signing, notarization, stapling and Gatekeeper verification are required; "
        "the authoritative tool-output receipt is stable-signing-receipt.json alongside the final archive.\n"
    )
    require("UNSIGNED PREVIEW" not in neutral_status, "stable status must not be preview/unsigned")
    write_text(dist_root / "RELEASE-STATUS.txt", neutral_status)
    write_text(resources / "RELEASE-STATUS.txt", neutral_status)
    # Candidate pre-sign validation.
    require((dist_root / BUNDLE_NAME / "Contents/MacOS" / EXECUTABLE).is_file(), "staged executable missing")
    return {
        "inventory": inventory,
        "sbom": sbom,
        "iconSha256": sha256_bytes(icon_bytes),
        "infoPlist": info,
        "runtimeManifest": runtime,
        "runtimeManifestSha256": sha256_file(resources / "runtime/bundled-runtime.manifest.json"),
        "sourceArchiveSha256": sha256_file(dist_root / SINGBOX_SOURCE_NAME),
    }


def final_status_text(tag: str, version: str, commit: str, notary_id: str, authority: str) -> str:
    return (
        "ProxyBot Desktop Stable — Developer ID Application signed, notarized, stapled, Gatekeeper accepted\n"
        f"tag={tag} version={version} commit={commit} notary_submission={notary_id}\n"
        f"codesign_authority={authority}\n"
        "Authoritative tool-output receipt: stable-signing-receipt.json; final archive/manifest bind these bytes.\n"
        "No Preview/unsigned artifact is reused; this script does not publish a GitHub Release.\n"
    )


def sign_command(args: argparse.Namespace) -> int:
    parse_stable_identity(args.tag, args.version, args.commit)
    binary = Path(args.binary)
    gateway_host_program = Path(args.gateway_host_program)
    singbox_program = Path(args.singbox_program)
    helper_program = Path(args.helper_program)
    runtime_manifest = Path(args.runtime_manifest)
    singbox_source_archive = Path(args.singbox_source_archive)
    inventory_dir = Path(args.inventory_dir)
    output_dir = Path(args.output_dir)
    for forbidden in (REPO / "minimal", REPO / "desktop/artifacts", REPO / "crates"):
        if output_dir.resolve() == forbidden or forbidden in output_dir.resolve().parents:
            raise StableError(f"refusing output under forbidden path {forbidden.relative_to(REPO)}")
    if output_dir.exists() and any(output_dir.iterdir()):
        raise StableError(f"output directory must be empty/new: {output_dir}")
    require(binary.is_file(), f"binary missing: {binary}")
    require(args.notary_timeout_seconds > 0, "notary timeout must be positive")
    require_credentials()
    tools = resolve_trusted_tools(args.test_only_fake_tool_dir)
    allow_test_fixture = bool(args.test_only_fake_tool_dir)
    secrets = sensitive_values()
    work = Path(tempfile.mkdtemp(prefix="proxybot-stable-work-"))
    signing_tmp = work / "signing"
    final_stage: Path | None = None
    old_handlers: dict[int, object] = {}

    def _signal_handler(signum, _frame):
        raise StableError(f"interrupted by signal {signum}")

    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        try:
            old_handlers[sig] = signal.signal(sig, _signal_handler)
        except (ValueError, OSError):
            pass
    try:
        dist_root = work / "dist"
        dist_root.mkdir(parents=True)
        resources = dist_root / BUNDLE_NAME / "Contents/Resources"
        replacements = [
            (str(work), "<tmp-work>"),
            (str(dist_root / BUNDLE_NAME), "<bundle>/ProxyBot.app"),
            (str(output_dir), "<output-dir>"),
            (str(REPO), "<worktree>"),
            (os.path.expanduser("~"), "<home>"),
        ]
        inventory_info = stage_candidate(
            binary, inventory_dir, dist_root, args.tag, args.version, args.commit, replacements,
            gateway_host_program=gateway_host_program,
            singbox_program=singbox_program,
            helper_program=helper_program,
            runtime_manifest=runtime_manifest,
            singbox_source_archive=singbox_source_archive,
            allow_test_fixture=allow_test_fixture,
        )
        # Temp keychain + credentials, always cleaned in finally.
        signing_tmp.mkdir(mode=0o700)
        keychain = signing_tmp / "proxybot-stable.keychain-db"
        p12_path = signing_tmp / "developer-id.p12"
        notary_key_path = signing_tmp / "notary-key.p8"
        notary_zip = signing_tmp / "notarize.zip"
        try:
            p12_bytes = base64.b64decode(os.environ["DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64"], validate=True)
            p8_bytes = base64.b64decode(os.environ["DESKTOP_APPLE_NOTARY_KEY_P8_BASE64"], validate=True)
        except Exception as error:
            raise StableError("invalid base64 signing/notarization credential material") from error
        require(bool(p12_bytes), "decoded Developer ID p12 is empty")
        require(bool(p8_bytes), "decoded notary API key is empty")
        p12_path.write_bytes(p12_bytes)
        p12_path.chmod(0o600)
        notary_key_path.write_bytes(p8_bytes)
        notary_key_path.chmod(0o600)
        kc_password = os.environ["DESKTOP_MACOS_KEYCHAIN_PASSWORD"]
        p12_password = os.environ["DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD"]
        try:
            create_kc = tool_run([tools["security"], "create-keychain", "-p", kc_password, str(keychain)],
                                 label="security create-keychain", secrets=secrets, replacements=replacements)
            require_tool_ok(create_kc)
            for cmd, label in [
                ([tools["security"], "set-keychain-settings", "-lut", "21600", str(keychain)], "security set-keychain-settings"),
                ([tools["security"], "unlock-keychain", "-p", kc_password, str(keychain)], "security unlock-keychain"),
                ([tools["security"], "import", str(p12_path), "-k", str(keychain), "-P", p12_password,
                  "-T", tools["codesign"], "-T", tools["security"]], "security import"),
                ([tools["security"], "set-key-partition-list", "-S", "apple-tool:,apple:,codesign:", "-s",
                  "-k", kc_password, str(keychain)], "security set-key-partition-list"),
            ]:
                res = tool_run(cmd, label=label, secrets=secrets, replacements=replacements)
                require_tool_ok(res)
            identity = os.environ.get("DESKTOP_MACOS_SIGNING_IDENTITY", "").strip()
            if not identity:
                found = tool_run([tools["security"], "find-identity", "-v", "-p", "codesigning", str(keychain)],
                                 label="security find-identity", secrets=secrets, replacements=replacements)
                require_tool_ok(found)
                ids = re.findall(r'"((?:Developer ID Application: )[^"]+)"', found["stdout"] + found["stderr"])
                require(bool(ids), "no Developer ID Application identity in temporary keychain")
                identity = ids[0]
            require(identity.startswith("Developer ID Application:"),
                    "signing identity must be a Developer ID Application identity")
            app = dist_root / BUNDLE_NAME
            # Sign nested executable payloads first. Notarization rejects an
            # archive whose embedded sidecars retain unsigned/ad-hoc signatures.
            nested_sign_results = []
            for nested in (
                resources / "bin/proxybot",
                resources / "bin/sing-box",
                dist_root / HELPER_PATH,
            ):
                nested_res = tool_run([
                    tools["codesign"], "--force", "--options", "runtime", "--timestamp",
                    "--keychain", str(keychain), "--sign", identity, str(nested),
                ], label=f"codesign sign {nested.name}", secrets=secrets, replacements=replacements)
                require_tool_ok(nested_res)
                nested_sign_results.append({
                    "name": nested.name,
                    "signExitCode": nested_res["returncode"],
                    "rawOutputSha256": sha256_bytes(nested_res["text"].encode("utf-8")),
                })
            # Signing changes the nested Mach-O bytes, so the embedded runtime
            # manifest must describe the signed payloads, not the pre-sign ones.
            inventory_info["runtimeManifest"] = regenerate_bundled_runtime(
                resources, args.version, fake=allow_test_fixture)
            inventory_info["runtimeManifestSha256"] = sha256_file(
                resources / "runtime/bundled-runtime.manifest.json")
            sign_res = tool_run([
                tools["codesign"], "--force", "--options", "runtime", "--timestamp",
                "--keychain", str(keychain), "--sign", identity, str(app),
            ], label="codesign sign", secrets=secrets, replacements=replacements)
            require_tool_ok(sign_res)
            verify_res = tool_run([tools["codesign"], "--verify", "--deep", "--strict", "--verbose=2", str(app)],
                                  label="codesign verify", secrets=secrets, replacements=replacements)
            require_tool_ok(verify_res)
            inspect_res = tool_run([tools["codesign"], "-d", "--verbose=4", str(app)],
                                   label="codesign inspect", secrets=secrets, replacements=replacements)
            require_tool_ok(inspect_res)
            codesign_parsed = parse_codesign_inspect(inspect_res["text"])

            ditto_res = tool_run([tools["ditto"], "-c", "-k", "--keepParent", str(app), str(notary_zip)],
                                 label="ditto notarize zip", secrets=secrets, replacements=replacements)
            require_tool_ok(ditto_res)
            require(notary_zip.is_file() and notary_zip.stat().st_size > 0, "ditto did not create notarization zip")
            notary_res = tool_run([
                tools["xcrun"], "notarytool", "submit", str(notary_zip),
                "--key", str(notary_key_path),
                "--key-id", os.environ["DESKTOP_APPLE_NOTARY_KEY_ID"],
                "--issuer", os.environ["DESKTOP_APPLE_NOTARY_ISSUER_ID"],
                "--wait", "--output-format", "json",
            ], label="notarytool submit --wait", secrets=secrets, replacements=replacements,
                timeout=args.notary_timeout_seconds)
            require_tool_ok(notary_res)
            notary_parsed = parse_notary_json(notary_res["stdout"])

            staple_res = tool_run([tools["xcrun"], "stapler", "staple", str(app)],
                                  label="stapler staple", secrets=secrets, replacements=replacements)
            require_tool_ok(staple_res)
            validate_res = tool_run([tools["xcrun"], "stapler", "validate", str(app)],
                                    label="stapler validate", secrets=secrets, replacements=replacements)
            require_tool_ok(validate_res)
            parse_stapler_validate(validate_res["text"])
            post_staple_verify = tool_run([tools["codesign"], "--verify", "--deep", "--strict", "--verbose=2", str(app)],
                                          label="codesign verify after stapler", secrets=secrets, replacements=replacements)
            require_tool_ok(post_staple_verify)
            spctl_res = tool_run([tools["spctl"], "--assess", "--type", "execute", "--verbose=4", str(app)],
                                 label="spctl Gatekeeper", secrets=secrets, replacements=replacements)
            require_tool_ok(spctl_res)
            spctl_assessment = parse_spctl(spctl_res["text"])
        finally:
            try:
                if keychain.exists():
                    tool_run([tools["security"], "delete-keychain", str(keychain)], label="security delete-keychain",
                             secrets=secrets, replacements=replacements)
            except Exception:
                pass
            shutil.rmtree(signing_tmp, ignore_errors=True)

        # Final signed/stapled bundle must survive verification and contain a real _CodeSignature.
        code_resources = dist_root / BUNDLE_NAME / "Contents/_CodeSignature/CodeResources"
        require(code_resources.is_file() and code_resources.stat().st_size > 0,
                "signed bundle has no Contents/_CodeSignature/CodeResources")

        # Write final top-level status (outside signed app), then build final deterministic archive.
        authority = codesign_parsed["authority"]
        write_text(dist_root / "RELEASE-STATUS.txt",
                   final_status_text(args.tag, args.version, args.commit, notary_parsed["submissionId"], authority))
        files = sorted(
            path.relative_to(dist_root).as_posix()
            for path in dist_root.rglob("*") if path.is_file()
        )
        require(all(not (dist_root / rel).is_symlink() for rel in files),
                "final stable bundle contains symlink")
        for required in REQUIRED_ARCHIVE_FILES:
            require(required in files, f"final archive missing required file {required}")
        archive_name = f"proxybot-desktop-{args.version}-stable-macos-arm64.tar.gz"
        final_stage = output_dir.parent / f".desktop-stable-stage-{os.getpid()}-{__import__('uuid').uuid4().hex}"
        output_dir.parent.mkdir(parents=True, exist_ok=True)
        final_stage.mkdir(parents=True)
        # Copy final dist_root into output staging.
        shutil.copytree(dist_root, final_stage, dirs_exist_ok=True)
        archive_path = final_stage / archive_name
        make_deterministic_tar(archive_path, dist_root, files)
        archive_bytes = archive_path.read_bytes()
        archive_sha = sha256_bytes(archive_bytes)
        sidecar = final_stage / f"{archive_name}.sha256"
        sidecar.write_text(f"{archive_sha}  {archive_name}\n", encoding="utf-8")
        file_records = []
        for rel in files:
            path = dist_root / rel
            file_records.append({"path": rel, "bytes": path.stat().st_size, "sha256": sha256_file(path)})
        # Receipt from real tool outputs/exit codes, bound to final artifact bytes/tag/version/commit.
        receipt = {
            "schemaVersion": 1,
            "kind": "proxybot-desktop-stable-signing-receipt",
            "tag": args.tag,
            "version": args.version,
            "commit": args.commit,
            "artifact": {"name": archive_name, "bytes": len(archive_bytes), "sha256": archive_sha},
            "tools": {
                "codesign": {
                    "executable": "codesign",
                    "signExitCode": sign_res["returncode"],
                    "verifyExitCode": verify_res["returncode"],
                    "inspectExitCode": inspect_res["returncode"],
                    "verifyAfterStapleExitCode": post_staple_verify["returncode"],
                    "rawVerifyOutput": verify_res["text"],
                    "rawVerifyOutputSha256": sha256_bytes(verify_res["text"].encode("utf-8")),
                    "rawInspectOutput": inspect_res["text"],
                    "rawInspectOutputSha256": sha256_bytes(inspect_res["text"].encode("utf-8")),
                    "parsed": codesign_parsed,
                    "nestedSignatures": nested_sign_results,
                },
                "notarytool": {
                    "executable": "xcrun notarytool",
                    "operation": "submit --wait --output-format json",
                    "exitCode": notary_res["returncode"],
                    "rawOutput": notary_res["stdout"],
                    "rawOutputSha256": sha256_bytes(notary_res["stdout"].encode("utf-8")),
                    "parsed": notary_parsed,
                },
                "stapler": {
                    "executable": "xcrun stapler",
                    "stapleExitCode": staple_res["returncode"],
                    "validateExitCode": validate_res["returncode"],
                    "rawStapleOutput": staple_res["text"],
                    "rawStapleOutputSha256": sha256_bytes(staple_res["text"].encode("utf-8")),
                    "rawValidateOutput": validate_res["text"],
                    "rawValidateOutputSha256": sha256_bytes(validate_res["text"].encode("utf-8")),
                },
                "spctl": {
                    "executable": "spctl",
                    "operation": "--assess --type execute --verbose=4",
                    "exitCode": spctl_res["returncode"],
                    "rawOutput": spctl_res["text"],
                    "rawOutputSha256": sha256_bytes(spctl_res["text"].encode("utf-8")),
                    "parsedAssessment": spctl_assessment,
                },
            },
        }
        receipt_bytes = (json.dumps(receipt, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")
        receipt_sha = sha256_bytes(receipt_bytes)
        (final_stage / RECEIPT_NAME).write_bytes(receipt_bytes)
        manifest = {
            "schemaVersion": 1,
            "release": {"channel": "stable", "preview": False, "tag": args.tag,
                        "version": args.version, "commit": args.commit},
            "source": {"repository": "mbpz/proxybot", "desktopDirectory": "desktop",
                       "tag": args.tag, "version": args.version, "commit": args.commit},
            "bundle": {"app": BUNDLE_NAME, "bundleId": BUNDLE_ID, "executable": EXECUTABLE,
                       "version": args.version, "displayName": "ProxyBot",
                       "helperProgram": {
                           "path": HELPER_PATH,
                           "plistPath": HELPER_PLIST_PATH,
                           "kind": HELPER_KIND,
                           "sha256": sha256_file(dist_root / HELPER_PATH),
                           "bytes": (dist_root / HELPER_PATH).stat().st_size,
                           "executable": True,
                           "plistSha256": sha256_file(dist_root / HELPER_PLIST_PATH),
                           "plistBytes": (dist_root / HELPER_PLIST_PATH).stat().st_size,
                       },
                       "bundledRuntime": {
                           "manifest": RUNTIME_MANIFEST_PATH,
                           "manifestSha256": inventory_info["runtimeManifestSha256"],
                           "components": [c.get("name") for c in inventory_info["runtimeManifest"].get("components", [])],
                           "sourceArchive": {
                               "path": SINGBOX_SOURCE_NAME,
                               "bytes": (dist_root / SINGBOX_SOURCE_NAME).stat().st_size,
                               "sha256": inventory_info["sourceArchiveSha256"],
                           },
                       }},
            "signing": {
                "status": "developer-id-signed-notarized-stapled-gatekeeper-verified",
                "receipt": RECEIPT_NAME,
                "receiptSha256": receipt_sha,
                "authority": codesign_parsed["authority"],
                "notarizationStatus": notary_parsed["status"],
                "notarySubmissionId": notary_parsed["submissionId"],
                "toolExitCodes": {
                    "codesignSign": sign_res["returncode"],
                    "codesignVerify": verify_res["returncode"],
                    "notarytool": notary_res["returncode"],
                    "staplerStaple": staple_res["returncode"],
                    "staplerValidate": validate_res["returncode"],
                    "codesignVerifyAfterStaple": post_staple_verify["returncode"],
                    "spctl": spctl_res["returncode"],
                },
            },
            "platforms": {
                "macos": {"arch": "arm64", "artifact": archive_name, "channel": "stable",
                          "signing": "developer-id-signed-notarized-stapled-gatekeeper-verified"},
                "windows": {"arch": "x64", "artifact": None,
                            "status": "compile-boundary-only-not-a-preview-artifact",
                            "signing": "unsigned-not-configured"},
            },
            "icon": {
                "file": ICON_BUNDLE_PATH,
                "sha256": inventory_info["iconSha256"],
                "bytes": ICON_SOURCE.stat().st_size,
            },
            "archive": {"name": archive_name, "bytes": len(archive_bytes), "sha256": archive_sha},
            "files": file_records,
        }
        write_json(final_stage / MANIFEST_NAME, manifest)
        # Secret-leak scan over final staged files before exposing output.
        for path in sorted(final_stage.rglob("*")):
            if path.is_file():
                data = path.read_bytes()
                try:
                    text = data.decode("utf-8")
                except UnicodeDecodeError:
                    # Binary payloads (Mach-O/ICNS/PNG) are not text outputs; skip only non-UTF8 binary.
                    continue
                check_secret_leak(text, f"final output {path.name}", secrets)
        if output_dir.exists():
            if any(output_dir.iterdir()):
                raise StableError(f"output directory became non-empty: {output_dir}")
            output_dir.rmdir()
        os.rename(final_stage, output_dir)
        final_stage = None
        print(
            f"DESKTOP_STABLE_SIGNING: PASS tag={args.tag} version={args.version} commit={args.commit} "
            f"archive={archive_name} archive_sha256={archive_sha} receipt_sha256={receipt_sha} "
            f"authority={codesign_parsed['authority']} notary_status={notary_parsed['status']} "
            f"notary_id={notary_parsed['submissionId']} spctl={spctl_assessment} release_published=false"
        )
        return 0
    finally:
        for sig, handler in old_handlers.items():
            try:
                signal.signal(sig, handler)
            except (ValueError, OSError):
                pass
        if final_stage is not None and final_stage.exists():
            shutil.rmtree(final_stage, ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)


def validate_manifest_file_set(artifact_dir: Path, manifest: dict) -> dict:
    archive_info = manifest.get("archive") or {}
    archive_name = archive_info.get("name")
    release = manifest.get("release") or {}
    version = release.get("version")
    expected_archive = f"proxybot-desktop-{version}-stable-macos-arm64.tar.gz"
    require(archive_name == expected_archive,
            f"stable archive name {archive_name!r} differs from expected {expected_archive!r}")
    archive_path = artifact_dir / archive_name
    require(archive_path.is_file(), f"stable archive missing: {archive_name}")
    sidecar = artifact_dir / f"{archive_name}.sha256"
    require(sidecar.is_file(), "stable archive .sha256 sidecar missing")
    parts = sidecar.read_text(encoding="utf-8").strip().split()
    actual_sha = sha256_file(archive_path)
    require(len(parts) >= 2 and parts[1] == archive_name, "malformed stable archive sidecar")
    require(parts[0] == actual_sha == archive_info.get("sha256"), "stable archive checksum mismatch")
    require(archive_info.get("bytes") == archive_path.stat().st_size, "stable archive bytes mismatch")
    records = manifest.get("files") or []
    require(isinstance(records, list) and bool(records), "stable manifest files missing/empty")
    manifest_map: dict[str, dict] = {}
    for record in records:
        rel = record.get("path")
        require(isinstance(rel, str) and rel and not rel.startswith("/")
                and ".." not in Path(rel).parts and "\\" not in rel,
                "stable manifest contains invalid path")
        require(rel not in manifest_map, f"duplicate stable manifest record: {rel}")
        require(isinstance(record.get("bytes"), int) and record["bytes"] >= 0
                and isinstance(record.get("sha256"), str)
                and bool(re.fullmatch(r"[0-9a-f]{64}", record["sha256"])),
                f"invalid stable manifest file record: {rel}")
        manifest_map[rel] = record
    for required in REQUIRED_ARCHIVE_FILES:
        require(required in manifest_map, f"stable manifest missing required file: {required}")
    return {"archivePath": archive_path, "manifestMap": manifest_map, "archiveSha": actual_sha}


def verify_command(args: argparse.Namespace) -> int:
    parse_stable_identity(args.tag, args.version, args.commit)
    trusted_tools = resolve_trusted_tools(args.test_only_fake_tool_dir)
    allow_test_fixture = bool(args.test_only_fake_tool_dir)
    artifact_dir = Path(args.artifact_dir)
    require(artifact_dir.is_dir(), f"stable artifact dir missing: {artifact_dir}")
    manifest_path = artifact_dir / MANIFEST_NAME
    require(manifest_path.is_file(), "stable release-manifest.json missing")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise StableError(f"invalid stable manifest JSON: {error}") from error
    release = manifest.get("release") or {}
    require(release.get("channel") == "stable", "manifest channel is not stable")
    require(release.get("preview") is False, "manifest must set preview=false for stable")
    require(release.get("tag") == args.tag, f"manifest tag {release.get('tag')!r} differs from expected {args.tag!r}")
    require(release.get("version") == args.version, "manifest version differs from expected")
    require(release.get("commit") == args.commit, "manifest commit differs from expected")
    source = manifest.get("source") or {}
    require(source.get("tag") == args.tag and source.get("version") == args.version
            and source.get("commit") == args.commit,
            "manifest source mapping differs from tag/version/commit")
    bundle = manifest.get("bundle") or {}
    require(bundle.get("app") == BUNDLE_NAME and bundle.get("bundleId") == BUNDLE_ID
            and bundle.get("executable") == EXECUTABLE and bundle.get("version") == args.version,
            "stable manifest bundle identity/version mismatch")
    signing = manifest.get("signing") or {}
    require(signing.get("status") == "developer-id-signed-notarized-stapled-gatekeeper-verified",
            "manifest signing status is not the verified stable status")
    receipt_name = signing.get("receipt")
    require(receipt_name == RECEIPT_NAME, "manifest signing receipt path mismatch")
    receipt_path = artifact_dir / receipt_name
    require(receipt_path.is_file(), "stable signing receipt missing")
    receipt_bytes = receipt_path.read_bytes()
    require(sha256_bytes(receipt_bytes) == signing.get("receiptSha256"),
            "stable receipt hash differs from manifest")
    try:
        receipt = json.loads(receipt_bytes)
    except json.JSONDecodeError as error:
        raise StableError(f"stable receipt JSON invalid: {error}") from error
    info = validate_manifest_file_set(artifact_dir, manifest)
    if args.expected_sha256 is not None:
        require(info["archiveSha"] == args.expected_sha256,
                f"stable archive checksum mismatch: actual {info['archiveSha']} != expected {args.expected_sha256}")
    archive_path = info["archivePath"]
    manifest_map = info["manifestMap"]
    archive_sha = info["archiveSha"]
    archive_bytes = archive_path.stat().st_size
    require(receipt.get("schemaVersion") == 1
            and receipt.get("kind") == "proxybot-desktop-stable-signing-receipt",
            "receipt schema/kind invalid")
    require(receipt.get("tag") == args.tag and receipt.get("version") == args.version
            and receipt.get("commit") == args.commit,
            "receipt tag/version/commit differs from expected")
    artifact = receipt.get("artifact") or {}
    require(artifact.get("name") == manifest["archive"]["name"]
            and artifact.get("bytes") == archive_bytes
            and artifact.get("sha256") == archive_sha,
            "receipt artifact does not bind final stable archive bytes/checksum")
    tools = receipt.get("tools") or {}
    codesign = tools.get("codesign") or {}
    notarytool = tools.get("notarytool") or {}
    stapler = tools.get("stapler") or {}
    spctl = tools.get("spctl") or {}
    # Receipt must contain real tool outputs/exit codes, never only boolean claims.
    for field in ("signExitCode", "verifyExitCode", "inspectExitCode", "verifyAfterStapleExitCode"):
        require(codesign.get(field) == 0, f"receipt codesign {field} is not 0")
    nested_signatures = codesign.get("nestedSignatures")
    require(isinstance(nested_signatures, list) and len(nested_signatures) == 3,
            "receipt nested binary signature records missing")
    nested_names = []
    for record in nested_signatures:
        require(isinstance(record, dict), "receipt nested binary signature record must be an object")
        nested_names.append(record.get("name"))
        require(record.get("signExitCode") == 0,
                f"receipt nested binary signature failed: {record.get('name')!r}")
        digest = record.get("rawOutputSha256")
        require(isinstance(digest, str) and bool(re.fullmatch(r"[0-9a-f]{64}", digest)),
                f"receipt nested binary signature digest invalid: {record.get('name')!r}")
    require(nested_names == ["proxybot", "sing-box", "ProxyBotHelper"],
            "receipt nested binary signature records do not match the bundled payloads")
    require(isinstance(codesign.get("rawInspectOutput"), str)
            and bool(codesign["rawInspectOutput"].strip()),
            "receipt codesign raw inspect output missing")
    require(codesign.get("rawInspectOutputSha256")
            == sha256_bytes(codesign["rawInspectOutput"].encode("utf-8")),
            "receipt codesign raw inspect output hash mismatch")
    require(isinstance(codesign.get("rawVerifyOutput"), str)
            and codesign.get("rawVerifyOutputSha256")
            == sha256_bytes(codesign["rawVerifyOutput"].encode("utf-8")),
            "receipt codesign raw verify output/hash invalid")
    parsed_cs = parse_codesign_inspect(codesign["rawInspectOutput"])
    require(parsed_cs["authority"] == codesign.get("parsed", {}).get("authority")
            and parsed_cs["teamIdentifier"] == codesign.get("parsed", {}).get("teamIdentifier")
            and parsed_cs["timestamp"] == codesign.get("parsed", {}).get("timestamp")
            and parsed_cs["identifier"] == codesign.get("parsed", {}).get("identifier"),
            "receipt codesign parsed fields do not match raw tool output")
    require(parsed_cs["authority"] == signing.get("authority")
            and notarytool.get("exitCode") == 0,
            "receipt codesign authority / notarytool exit code mismatch")
    require(isinstance(notarytool.get("rawOutput"), str), "receipt notarytool raw output missing")
    require(notarytool.get("rawOutputSha256")
            == sha256_bytes(notarytool["rawOutput"].encode("utf-8")),
            "receipt notarytool raw output hash mismatch")
    parsed_notary = parse_notary_json(notarytool["rawOutput"])
    require(parsed_notary["status"] == notarytool.get("parsed", {}).get("status") == "Accepted"
            and parsed_notary["submissionId"] == notarytool.get("parsed", {}).get("submissionId")
            and parsed_notary["status"] == signing.get("notarizationStatus")
            and parsed_notary["submissionId"] == signing.get("notarySubmissionId"),
            "receipt notarytool parsed fields/status do not match raw tool output")
    require(stapler.get("stapleExitCode") == 0 and stapler.get("validateExitCode") == 0,
            "receipt stapler exit codes are not both 0")
    require(isinstance(stapler.get("rawValidateOutput"), str)
            and stapler.get("rawValidateOutputSha256")
            == sha256_bytes(stapler["rawValidateOutput"].encode("utf-8")),
            "receipt stapler validate output/hash invalid")
    parse_stapler_validate(stapler["rawValidateOutput"])
    require(isinstance(stapler.get("rawStapleOutput"), str)
            and stapler.get("rawStapleOutputSha256")
            == sha256_bytes(stapler["rawStapleOutput"].encode("utf-8")),
            "receipt stapler staple output/hash invalid")
    require(spctl.get("exitCode") == 0, "receipt spctl exit code is not 0")
    require(isinstance(spctl.get("rawOutput"), str)
            and spctl.get("rawOutputSha256") == sha256_bytes(spctl["rawOutput"].encode("utf-8")),
            "receipt spctl output/hash invalid")
    require(parse_spctl(spctl["rawOutput"]) == spctl.get("parsedAssessment") == "accepted",
            "receipt spctl assessment mismatch")
    # Extract and verify final archive contents/hashes; retain arm64/Mach-O/bundle/icon/license checks.
    tmp = Path(tempfile.mkdtemp(prefix="d6k-verify-"))
    try:
        with tarfile.open(archive_path, "r:gz") as archive:
            members = archive.getmembers()
            names = []
            archive_modes = {}
            for member in members:
                require(member.isreg(), f"stable archive contains non-regular entry: {member.name}")
                require(not member.name.startswith("/") and ".." not in Path(member.name).parts,
                        f"stable archive invalid path: {member.name}")
                names.append(member.name)
                archive_modes[member.name] = member.mode
            require(len(names) == len(set(names)), "stable archive contains duplicate entries")
            require(set(names) == set(manifest_map),
                    "stable archive file set differs from manifest")
            archive.extractall(tmp, filter="data")
        actual = {p.relative_to(tmp).as_posix() for p in tmp.rglob("*") if p.is_file()}
        require(actual == set(manifest_map), "extracted stable file set differs from manifest")
        for rel, record in manifest_map.items():
            path = tmp / rel
            require(path.stat().st_size == record["bytes"] and sha256_file(path) == record["sha256"],
                    f"stable manifest file checksum mismatch: {rel}")
        app = tmp / BUNDLE_NAME
        resources = app / "Contents/Resources"
        info_path = app / "Contents/Info.plist"
        plist = plistlib.loads(info_path.read_bytes())
        require(plist.get("CFBundleIdentifier") == BUNDLE_ID
                and plist.get("CFBundleExecutable") == EXECUTABLE
                and plist.get("CFBundleShortVersionString") == args.version
                and plist.get("CFBundleVersion") == args.version
                and plist.get("CFBundleIconFile") == ICON_RESOURCE
                and plist.get("CFBundleIconName") == ICON_NAME,
                "stable bundle Info.plist identity/version/icon mismatch")
        validate_macho_arm64(app / "Contents/MacOS" / EXECUTABLE)
        validate_macho_arm64(resources / "bin/proxybot")
        validate_macho_arm64(resources / "bin/sing-box")
        helper_path = app / HELPER_PROGRAM_RELATIVE
        require(helper_path.is_file(), "stable bundled privileged helper missing")
        require(bool(archive_modes.get(HELPER_PATH, 0) & 0o111),
                "stable archive lost privileged helper executable mode")
        require(bool(helper_path.stat().st_mode & 0o111),
                "stable extracted privileged helper is not executable")
        validate_macho_arm64(helper_path)
        helper_plist_path = app / HELPER_PLIST_RELATIVE
        require(helper_plist_path.is_file(), "stable bundled helper LaunchDaemon plist missing")
        require(helper_plist_path.read_bytes() == render_helper_plist(),
                "stable bundled helper plist differs from the fixed helper contract")
        helper_meta = bundle.get("helperProgram") or {}
        require(
            helper_meta.get("path") == HELPER_PATH
            and helper_meta.get("plistPath") == HELPER_PLIST_PATH
            and helper_meta.get("kind") == HELPER_KIND
            and helper_meta.get("executable") is True
            and helper_meta.get("sha256") == sha256_file(helper_path)
            and helper_meta.get("bytes") == helper_path.stat().st_size
            and helper_meta.get("plistSha256") == sha256_file(helper_plist_path)
            and helper_meta.get("plistBytes") == helper_plist_path.stat().st_size,
            "stable privileged helper metadata binding mismatch",
        )
        verify_bundled_runtime(resources, args.version, fake=allow_test_fixture)
        bundled = bundle.get("bundledRuntime") or {}
        require(bundled.get("manifest") == RUNTIME_MANIFEST_PATH
                and bundled.get("manifestSha256") == sha256_file(resources / "runtime/bundled-runtime.manifest.json"),
                "stable bundled-runtime manifest binding mismatch")
        source_info = bundled.get("sourceArchive") or {}
        source_path = tmp / SINGBOX_SOURCE_NAME
        require(source_info.get("path") == SINGBOX_SOURCE_NAME
                and source_info.get("bytes") == source_path.stat().st_size
                and source_info.get("sha256") == sha256_file(source_path),
                "stable bundled-runtime corresponding-source binding mismatch")
        icon_path = app / "Contents/Resources" / ICON_RESOURCE
        validate_icns(icon_path.read_bytes())
        require(manifest.get("icon", {}).get("sha256") == sha256_file(icon_path)
                and manifest.get("icon", {}).get("bytes") == icon_path.stat().st_size,
                "stable icon hash/bytes differ from manifest")
        status_top = (tmp / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
        status_app = (resources / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
        require("UNSIGNED PREVIEW" not in status_top and "UNSIGNED PREVIEW" not in status_app,
                "stable artifact contains unsigned Preview status")
        require("ProxyBot Desktop Stable" in status_top and "ProxyBot Desktop Stable" in status_app,
                "stable release status missing")
        for rel in ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
                    "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json"):
            require((tmp / rel).read_bytes() == (resources / rel).read_bytes(),
                    f"stable top-level/Resources copy differs: {rel}")
        inventory = json.loads((resources / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
        require(inventory.get("scope", {}).get("version") == args.version
                and inventory.get("scope", {}).get("lockfile_sha256") == sha256_file(LOCK),
                "stable inventory version/lock hash mismatch")
        require((resources / "THIRD_PARTY_SBOM.cdx.json").is_file(), "stable SBOM missing")
        require_cleared_inventory(inventory, allow_test_fixture=allow_test_fixture)
        scripts_dir = str(Path(__file__).resolve().parent)
        if scripts_dir not in sys.path:
            sys.path.insert(0, scripts_dir)
        try:
            from desktop_release_inventory import LicenseError, verify_bundle_integrity
        except ImportError as error:
            raise StableError(f"cannot import inventory verifier: {error}") from error
        try:
            verify_bundle_integrity(resources, inventory, strict=False)
        except LicenseError as error:
            raise StableError(f"stable license/notice bundle integrity failed: {error}") from error
        # Re-check non-secret macOS verification tools on the extracted stapled app.
        replacements = [(str(tmp), "<verify-tmp>")]
        verify_res = tool_run([trusted_tools["codesign"], "--verify", "--deep", "--strict", "--verbose=2", str(app)],
                              label="codesign verify recheck", secrets=[], replacements=replacements)
        require_tool_ok(verify_res)
        inspect_res = tool_run([trusted_tools["codesign"], "-d", "--verbose=4", str(app)],
                               label="codesign inspect recheck", secrets=[], replacements=replacements)
        require_tool_ok(inspect_res)
        recheck_cs = parse_codesign_inspect(inspect_res["text"])
        require(recheck_cs["authority"] == parsed_cs["authority"]
                and recheck_cs["teamIdentifier"] == parsed_cs["teamIdentifier"]
                and recheck_cs["identifier"] == parsed_cs["identifier"],
                "codesign recheck authority/team/identifier differs from receipt")
        staple_recheck = tool_run([trusted_tools["xcrun"], "stapler", "validate", str(app)],
                                  label="stapler validate recheck", secrets=[], replacements=replacements)
        require_tool_ok(staple_recheck)
        parse_stapler_validate(staple_recheck["text"])
        spctl_recheck = tool_run([trusted_tools["spctl"], "--assess", "--type", "execute", "--verbose=4", str(app)],
                                 label="spctl recheck", secrets=[], replacements=replacements)
        require_tool_ok(spctl_recheck)
        parse_spctl(spctl_recheck["text"])
        print(
            f"DESKTOP_STABLE_VERIFY: PASS tag={args.tag} version={args.version} commit={args.commit} "
            f"archive={manifest['archive']['name']} archive_sha256={archive_sha} receipt_sha256={signing['receiptSha256']} "
            f"authority={parsed_cs['authority']} notary_status={parsed_notary['status']}"
        )
        return 0
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sign = sub.add_parser("sign", help="credential-gated stable sign/notarize/staple/Gatekeeper dry-run")
    sign.add_argument("--binary", required=True)
    sign.add_argument("--gateway-host-program", required=True)
    sign.add_argument("--singbox-program", required=True)
    sign.add_argument("--helper-program", required=True)
    sign.add_argument("--runtime-manifest", required=True)
    sign.add_argument("--singbox-source-archive", required=True)
    sign.add_argument("--inventory-dir", required=True)
    sign.add_argument("--tag", required=True)
    sign.add_argument("--version", required=True)
    sign.add_argument("--commit", required=True)
    sign.add_argument("--output-dir", required=True)
    sign.add_argument("--notary-timeout-seconds", type=int, default=1800)
    sign.add_argument("--test-only-fake-tool-dir",
                      help="TEST ONLY: explicit fake tool directory (requires TEST_ONLY_FAKE_TOOLS marker); production uses fixed system paths")
    verify = sub.add_parser("verify", help="verify final stable archive/manifest/receipt and tool signatures")
    verify.add_argument("--artifact-dir", required=True)
    verify.add_argument("--tag", required=True)
    verify.add_argument("--version", required=True)
    verify.add_argument("--commit", required=True)
    verify.add_argument("--expected-sha256")
    verify.add_argument("--test-only-fake-tool-dir",
                        help="TEST ONLY: explicit fake tool directory (requires TEST_ONLY_FAKE_TOOLS marker); production uses fixed system paths")
    args = parser.parse_args()
    try:
        if args.command == "sign":
            return sign_command(args)
        if args.command == "verify":
            return verify_command(args)
        raise StableError("unknown command")
    except StableError as error:
        print(f"DESKTOP_STABLE_BLOCKED: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
