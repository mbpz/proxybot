#!/usr/bin/env python3
"""D6-G real arm64 Preview local verification gate (MIN-38).

Read-only verification against the current Desktop packager/inventory/workflow:
  1. optionally build `cargo build --release --locked --target aarch64-apple-darwin`
     into a temporary CARGO_TARGET_DIR (never desktop/target or desktop/artifacts);
  2. inspect the binary with file/lipo/otool and SHA-256;
  3. run the current desktop_release_inventory.py (local verification allows the
     explicitly listed UNKNOWN packages; --require-clear is NOT used and does not
     publish anything);
  4. run the current desktop_release_package.py package/verify to a temp dir;
  5. extract the archive to a temp location and validate identity, Info.plist,
     manifest hashes, full license/SBOM/notice bundle and unsigned-preview status;
  6. directly launch the extracted real arm64 bundle headlessly with temporary
     PB2_DATA_DIR and loopback ports for startup + lease/port release/reacquire,
     then run the existing read-only D3/D4/D5 headless gates against that same
     extracted binary (Traffic/D3 + Devices/Gateway/Setup);
  7. write a machine-readable evidence record, logs, blockers and MANIFEST.sha256.

This is a LOCAL TEMP LAUNCH ONLY. It is not a clean-external-Mac install, not a
LaunchServices/Gatekeeper acceptance, not Developer ID signing/notarization, and
not a release/publication path. No artifact is copied into the repository.
"""
from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import os
import pathlib
import plistlib
import re
import shutil
import socket
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "desktop"
VERSION_FILE = DESKTOP / "Cargo.toml"
LOCK = DESKTOP / "Cargo.lock"
PIN = DESKTOP / "rune-pin.json"
INVENTORY = ROOT / ".github/scripts/desktop_release_inventory.py"
PACKAGE = ROOT / ".github/scripts/desktop_release_package.py"
WORKFLOW = ROOT / ".github/workflows/desktop-preview-release.yml"
DEFAULT_TARGET_DIR = Path("/private/tmp/min38-d6g-target")
EXPECTED_BUNDLE_ID = "com.proxybot.desktop"
EXPECTED_EXECUTABLE = "ProxyBot"
EXPECTED_APP = "ProxyBot.app"
EXPECTED_DISPLAY_NAME = "ProxyBot Preview"


class VerifyError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise VerifyError(message)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run(cmd: list[str], *, env: dict[str, str] | None = None, cwd: Path = ROOT,
        timeout: int = 900) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        check=False,
    )


def clean_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("PB2_", "PROXYBOT_", "RUNE_"))
    }
    if extra:
        env.update(extra)
    return env


def sanitize(text: str, replacements: dict[str, str]) -> str:
    expanded = dict(replacements)
    for old, new in list(replacements.items()):
        if old.startswith("/var/") or old.startswith("/tmp/"):
            expanded["/private" + old] = new
    result = text
    for old, new in sorted(expanded.items(), key=lambda item: -len(item[0])):
        if old:
            result = result.replace(old, new)
    # Never commit host-specific temp/home/worktree paths in evidence logs.
    result = re.sub(r"/private/tmp/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/private/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/Users/[A-Za-z0-9._/-]+", "<home>/...", result)
    return result


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def write_json(path: Path, obj: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
                    encoding="utf-8")


def free_tcp_port(used: set[int] | None = None) -> int:
    used = used or set()
    for _ in range(50):
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        finally:
            sock.close()
        if port not in used:
            return port
    raise VerifyError("could not reserve distinct loopback ports")


def port_bindable(port: int) -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def profile_lock_released(lock_path: Path) -> bool:
    """Check the OS advisory profile lock is free (flock, or POSIX lockf fallback)."""
    if not lock_path.is_file():
        return False
    fd = os.open(lock_path, os.O_RDWR)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(fd, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            pass
        try:
            fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.lockf(fd, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            return False
    finally:
        os.close(fd)


def assert_png(path: Path, label: str) -> None:
    require(path.is_file(), f"{label} screenshot missing: {path.name}")
    require(path.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} screenshot is not a valid PNG")


def load_json(path: Path, label: str) -> dict:
    require(path.is_file(), f"{label} JSON missing: {path.name}")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise VerifyError(f"{label} JSON invalid: {error}") from error


def inspect_binary(binary: Path, replacements: dict[str, str]) -> dict:
    require(binary.is_file(), f"binary not found: {binary}")
    data = binary.read_bytes()
    digest = sha256_bytes(data)
    size = len(data)
    if len(data) < 32:
        raise VerifyError("binary too small for Mach-O header")
    magic, cputype, cpusubtype, filetype, ncmds, sizeofcmds, flags, _reserved = struct.unpack(
        "<IiiIIIII", data[:32]
    )
    require(magic == 0xFEEDFACF, f"binary is not thin 64-bit little-endian Mach-O (magic={magic:#x})")
    require(cputype == 0x0100000C, f"binary cputype is not arm64 ({cputype:#x})")
    require(filetype == 2, f"binary filetype is not MH_EXECUTE ({filetype})")
    file_proc = run(["file", str(binary)])
    lipo_proc = run(["lipo", "-info", str(binary)])
    otool_proc = run(["otool", "-hv", str(binary)])
    require(file_proc.returncode == 0 and "Mach-O 64-bit executable arm64" in file_proc.stdout,
            f"file did not report arm64 Mach-O executable: {file_proc.stdout.strip()}")
    require(lipo_proc.returncode == 0 and "arm64" in lipo_proc.stdout,
            f"lipo did not report arm64: {lipo_proc.stdout.strip()} {lipo_proc.stderr.strip()}")
    require("ARM64" in otool_proc.stdout.upper(),
            f"otool did not report ARM64 header: {otool_proc.stdout.strip()}")
    return {
        "path": binary.name,
        "sha256": digest,
        "bytes": size,
        "machO": {
            "magic": "0xfeedfacf",
            "cputype": "0x0100000c (arm64)",
            "cpusubtype": cpusubtype,
            "filetype": "MH_EXECUTE (2)",
            "ncmds": ncmds,
            "sizeofcmds": sizeofcmds,
            "flags": flags,
        },
        "file": sanitize(file_proc.stdout.strip(), replacements),
        "lipoInfo": sanitize(lipo_proc.stdout.strip(), replacements),
        "otoolHeader": sanitize(otool_proc.stdout.strip(), replacements),
    }


def codesign_inspection(binary: Path, replacements: dict[str, str]) -> dict:
    """Informational only: never a Developer ID/notarization/Gatekeeper claim."""
    codesign = shutil.which("codesign") or "/usr/bin/codesign"
    if not Path(codesign).exists():
        return {"available": False, "note": "codesign tool unavailable; not a signing claim"}
    proc = run([codesign, "-dv", "--verbose=4", str(binary)], timeout=30)
    output = sanitize((proc.stdout or "") + (proc.stderr or ""), replacements).strip()
    signature_lines = [line for line in output.splitlines() if "Signature=" in line or "Authority=" in line]
    return {
        "available": True,
        "returncode": proc.returncode,
        "output": output,
        "signatureLines": signature_lines,
        "note": (
            "Informational inspection only. No Developer ID signing, notarization, "
            "stapling or Gatekeeper verification is claimed; see RELEASE-STATUS.txt "
            "and release-manifest.json unsigned-preview-not-notarized."
        ),
    }


def headless_env(profile: Path, proxy_port: int, transparent_port: int,
                 status_file: Path | None = None) -> dict[str, str]:
    extra = {
        "PB2_DATA_DIR": str(profile),
        "PROXYBOT_DATA_DIR": str(profile),
        "PB2_BIND_LOOPBACK": "1",
        "PB2_PROXY_PORT": str(proxy_port),
        "PB2_TRANSPARENT_PORT": str(transparent_port),
        "PB2_WEB_PORT": "0",
        "PB2_CA_PORT": "0",
        "PB2_SPIKE_HEARTBEAT_MS": "0",
        "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
        "PB2_WORKER_EVENT_REFRESH_MS": "10",
    }
    if status_file is not None:
        extra["PB2_SPIKE_STATUS_FILE"] = str(status_file)
    return clean_env(extra)


def run_headless_launch(binary: Path, out_dir: Path, label: str, profile: Path,
                        ports: tuple[int, int], replacements: dict[str, str]) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    snap = out_dir / f"{label}.png"
    tree = out_dir / f"{label}-tree.json"
    status_file = out_dir / f"{label}-status.json"
    cmd = [
        str(binary),
        "--snap", str(snap),
        "--tree", str(tree),
        "--size", "920x720",
        "--scale", "1",
        "--theme", "light",
        "--at", "0.8",
        "--settle",
    ]
    proc = run(cmd, env=headless_env(profile, ports[0], ports[1], status_file), timeout=120)
    require(proc.returncode == 0,
            f"{label} headless launch failed rc={proc.returncode}: "
            f"{sanitize((proc.stderr or proc.stdout), replacements)[-1000:]}")
    assert_png(snap, label)
    tree_doc = load_json(tree, f"{label} tree")
    status = load_json(status_file, f"{label} status")
    require(not tree_doc.get("warnings"), f"{label} tree warnings: {tree_doc.get('warnings')}")
    tree_text = json.dumps(tree_doc, ensure_ascii=False)
    for key in ("app-root", "nav-traffic", "nav-devices", "nav-gateway", "nav-setup",
                "bridge-status"):
        require(key in tree_text, f"{label} tree missing {key}")
    require("traffic-ready" in tree_text or "traffic-empty" in tree_text,
            f"{label} tree did not render a ready/empty Traffic page")
    require(status.get("backend") == "proxybot-engine", f"{label} backend is not real proxybot-engine: {status.get('backend')!r}")
    require(status.get("backend_error_kind") is None,
            f"{label} backend_error_kind is not null: {status.get('backend_error_kind')!r}")
    require(status.get("phase") == "stopped", f"{label} phase is not stopped: {status.get('phase')!r}")
    require(status.get("bridge_joined") is True, f"{label} bridge was not joined")
    require(status.get("tasks_stopped") is True, f"{label} bridge tasks were not stopped")
    require(status.get("bridge_closed") is True, f"{label} bridge was not closed")
    require(status.get("quit_cleanup_count") == 1, f"{label} cleanup count != 1")
    require(status.get("tasks_started", 0) >= 1, f"{label} bridge worker never started")
    require(status.get("route") == "traffic", f"{label} startup route is not traffic: {status.get('route')!r}")
    require(status.get("window_width") == 920 and status.get("window_height") == 720,
            f"{label} unexpected window dimensions")
    return {
        "tree": tree_doc,
        "status": status,
        "snap": snap,
        "treePath": tree,
        "statusPath": status_file,
        "stdout": sanitize(proc.stdout or "", replacements),
        "stderr": sanitize(proc.stderr or "", replacements),
    }


def validate_bundle(extracted: Path, manifest: dict, inventory: dict, sbom: dict,
                    replacements: dict[str, str]) -> dict:
    app = extracted / EXPECTED_APP
    resources = app / "Contents/Resources"
    executable = app / f"Contents/MacOS/{EXPECTED_EXECUTABLE}"
    require(executable.is_file() and os.access(executable, os.X_OK), "bundle executable missing/non-executable")
    info_path = app / "Contents/Info.plist"
    info = plistlib.loads(info_path.read_bytes())
    expected_info = {
        "CFBundleIdentifier": EXPECTED_BUNDLE_ID,
        "CFBundleExecutable": EXPECTED_EXECUTABLE,
        "CFBundleName": "ProxyBot",
        "CFBundleDisplayName": EXPECTED_DISPLAY_NAME,
        "CFBundlePackageType": "APPL",
        "CFBundleIconFile": "ProxyBot.icns",
        "CFBundleIconName": "ProxyBot",
        "CFBundleShortVersionString": manifest["release"]["version"],
        "CFBundleVersion": manifest["release"]["version"],
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
    }
    for key, expected in expected_info.items():
        require(info.get(key) == expected,
                f"Info.plist {key}={info.get(key)!r} expected {expected!r}")
    icon_keys = [key for key in ("CFBundleIconFile", "CFBundleIconName") if key in info]
    icns_files = sorted(path.relative_to(extracted).as_posix() for path in extracted.rglob("*.icns"))
    icon_rel = "ProxyBot.app/Contents/Resources/ProxyBot.icns"
    require(icns_files == [icon_rel], f"expected exactly one bundled ProxyBot.icns, found {icns_files}")
    require(icon_keys == ["CFBundleIconFile", "CFBundleIconName"],
            f"Info.plist icon keys mismatch: {icon_keys}")
    require(info.get("CFBundleIconFile") == "ProxyBot.icns",
            f"wrong CFBundleIconFile: {info.get('CFBundleIconFile')!r}")
    require(info.get("CFBundleIconName") == "ProxyBot",
            f"wrong CFBundleIconName: {info.get('CFBundleIconName')!r}")
    icon_path = extracted / icon_rel
    source_icon = DESKTOP / "assets/ProxyBot.icns"
    require(source_icon.is_file(), "desktop/assets/ProxyBot.icns source asset missing")
    source_icon_bytes = source_icon.read_bytes()
    icon_bytes = icon_path.read_bytes()
    require(bool(icon_bytes) and icon_bytes[:4] == b"icns", "bundled ProxyBot.icns has wrong magic")
    require(struct.unpack(">I", icon_bytes[4:8])[0] == len(icon_bytes),
            "bundled ProxyBot.icns declared length mismatch/truncated")
    require(sha256_bytes(source_icon_bytes) == sha256_bytes(icon_bytes),
            "bundled ProxyBot.icns differs from committed desktop/assets/ProxyBot.icns")
    icon_meta = manifest.get("icon") or {}
    require(icon_meta.get("file") == icon_rel, f"manifest icon.file mismatch: {icon_meta.get('file')!r}")
    require(icon_meta.get("resourceName") == "ProxyBot.icns", "manifest icon.resourceName mismatch")
    require(icon_meta.get("name") == "ProxyBot", "manifest icon.name mismatch")
    require(icon_meta.get("source") == "desktop/assets/ProxyBot.icns", "manifest icon.source mismatch")
    require(icon_meta.get("format") == "icns", "manifest icon.format mismatch")
    require(icon_meta.get("sha256") == sha256_bytes(icon_bytes), "manifest icon.sha256 mismatch")
    require(icon_meta.get("bytes") == len(icon_bytes), "manifest icon.bytes mismatch")
    require(icon_meta.get("CFBundleIconFile") == "ProxyBot.icns", "manifest icon CFBundleIconFile mismatch")
    require(icon_meta.get("CFBundleIconName") == "ProxyBot", "manifest icon CFBundleIconName mismatch")
    icon_resources = {
        "CFBundleIconFile": info.get("CFBundleIconFile"),
        "CFBundleIconName": info.get("CFBundleIconName"),
        "iconKeysPresent": icon_keys,
        "icnsFiles": icns_files,
        "resourcePath": icon_rel,
        "resourceSha256": sha256_bytes(icon_bytes),
        "resourceBytes": len(icon_bytes),
        "sourceAsset": "desktop/assets/ProxyBot.icns",
        "sourceSha256": sha256_bytes(source_icon_bytes),
        "bundleMatchesCommittedSource": True,
        "manifestIcon": icon_meta,
        "present": True,
        "gap": None,
    }

    status_text = (extracted / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
    for marker in ("UNSIGNED PREVIEW", "NOT DEVELOPER ID SIGNED", "NOT NOTARIZED",
                   "NOT STAPLED", "NOT GATEKEEPER-VERIFIED"):
        require(marker in status_text, f"RELEASE-STATUS.txt missing {marker}")
    signing = manifest.get("signing") or {}
    require(signing.get("status") == "unsigned-preview-not-notarized", "signing status mismatch")
    require(signing.get("unsigned") is True and signing.get("notarized") is False
            and signing.get("stapled") is False and signing.get("gatekeeper") is False,
            "unsigned preview signing flags mismatch")
    require((manifest.get("release") or {}).get("channel") == "preview", "manifest channel not preview")
    require((manifest.get("release") or {}).get("preview") is True, "manifest preview flag not true")
    require((manifest.get("platforms") or {}).get("windows", {}).get("status")
            == "compile-boundary-only-not-a-preview-artifact",
            "Windows compile-boundary entry missing/wrong")
    require((manifest.get("platforms") or {}).get("windows", {}).get("artifact") is None,
            "Windows artifact should be null")

    # Manifest file set/hash validation independent of the packager's verifier.
    archive_files = manifest.get("files") or []
    manifest_map = {}
    for record in archive_files:
        rel = record["path"]
        require(rel not in manifest_map, f"duplicate manifest record {rel}")
        path = extracted / rel
        require(path.is_file(), f"manifest file missing from extracted archive: {rel}")
        require(path.stat().st_size == record["bytes"], f"manifest bytes mismatch: {rel}")
        require(sha256_file(path) == record["sha256"], f"manifest sha256 mismatch: {rel}")
        manifest_map[rel] = record
    actual_files = {
        path.relative_to(extracted).as_posix()
        for path in extracted.rglob("*")
        if path.is_file()
    }
    require(actual_files == set(manifest_map),
            f"extracted archive file set differs from manifest: "
            f"extra={sorted(actual_files - set(manifest_map))[:5]} missing={sorted(set(manifest_map) - actual_files)[:5]}")
    # The current community packager ad-hoc signs the app bundle (not Developer
    # ID). Its CodeResources record is therefore part of the manifest and is
    # allowed only when the manifest explicitly declares that non-Apple step.
    code_signature_files = {
        name for name in actual_files if "_CodeSignature/" in name
    }
    allowed_code_signature_files = (
        {"ProxyBot.app/Contents/_CodeSignature/CodeResources"}
        if signing.get("adHocSigned") is True else set()
    )
    require(code_signature_files <= allowed_code_signature_files,
            "bundle unexpectedly contains undeclared _CodeSignature files")
    require(not any(name.endswith("embedded.provisionprofile") for name in actual_files),
            "bundle unexpectedly contains embedded.provisionprofile")

    # License/notice/SBOM bundle validation (top-level + Resources copies).
    required_files = [
        "LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
        "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json", "RELEASE-STATUS.txt",
        "licenses/RUNE-LICENSE.txt", "licenses/RUNE-THIRD_PARTY_NOTICES.md",
        "licenses/Inter-LICENSE.txt", "licenses/IBMPlexMono-LICENSE.txt",
        "licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
        "licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
        "ProxyBot.app/Contents/Info.plist",
        "ProxyBot.app/Contents/MacOS/ProxyBot",
        "ProxyBot.app/Contents/Resources/ProxyBot.icns",
        "ProxyBot.app/Contents/Resources/LICENSE",
        "ProxyBot.app/Contents/Resources/THIRD_PARTY_NOTICES.md",
        "ProxyBot.app/Contents/Resources/THIRD_PARTY_LICENSES.md",
        "ProxyBot.app/Contents/Resources/THIRD_PARTY_INVENTORY.json",
        "ProxyBot.app/Contents/Resources/THIRD_PARTY_SBOM.cdx.json",
    ]
    for rel in required_files:
        require(rel in manifest_map, f"required bundle file missing: {rel}")
    for rel in ("LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
                "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json", "RELEASE-STATUS.txt"):
        require((extracted / rel).read_bytes() == (resources / rel).read_bytes(),
                f"top-level and Resources copy differ: {rel}")
    for rel in sorted(name for name in manifest_map if name.startswith("licenses/")):
        resource_rel = f"ProxyBot.app/Contents/Resources/{rel}"
        require(resource_rel in manifest_map, f"Resources copy missing: {resource_rel}")
        require((extracted / rel).read_bytes() == (extracted / resource_rel).read_bytes(),
                f"top-level and Resources license bundle copy differ: {rel}")
    licenses_meta = manifest.get("licenses") or {}
    require(licenses_meta.get("thirdPartyNotices") == "THIRD_PARTY_NOTICES.md", "notices path mismatch")
    require(licenses_meta.get("thirdPartyLicenses") == "THIRD_PARTY_LICENSES.md", "licenses path mismatch")
    require(licenses_meta.get("thirdPartyNoticesSha256") == sha256_file(extracted / "THIRD_PARTY_NOTICES.md"),
            "notices hash mismatch")
    require(licenses_meta.get("thirdPartyLicensesSha256") == sha256_file(extracted / "THIRD_PARTY_LICENSES.md"),
            "licenses hash mismatch")
    for item in licenses_meta.get("licenseFiles") or []:
        rel = item["path"]
        require(rel in manifest_map, f"manifest licenseFiles path missing: {rel}")
        require(sha256_file(extracted / rel) == item["sha256"], f"license file hash mismatch: {rel}")
    require(len(licenses_meta.get("licenseFiles") or []) == len(inventory.get("licenses") or []),
            "manifest licenseFiles count differs from inventory pinned license list")
    require(licenses_meta.get("inventorySha256") == sha256_file(extracted / "THIRD_PARTY_INVENTORY.json"),
            "inventory hash mismatch")
    require(licenses_meta.get("sbomSha256") == sha256_file(extracted / "THIRD_PARTY_SBOM.cdx.json"),
            "SBOM hash mismatch")
    bundle_meta = inventory.get("bundle") or {}
    bundle_records = bundle_meta.get("files") or []
    require(bundle_records, "inventory bundle.files is empty")
    bundle_missing = []
    bundle_mismatch = []
    for record in bundle_records:
        rel = record["path"]
        path = extracted / rel
        if not path.is_file():
            bundle_missing.append(rel)
        elif sha256_file(path) != record["sha256"] or path.stat().st_size != record["bytes"]:
            bundle_mismatch.append(rel)
    require(not bundle_missing and not bundle_mismatch,
            f"license/notice bundle integrity failed: missing={bundle_missing[:3]} mismatch={bundle_mismatch[:3]}")
    require(licenses_meta.get("bundleFileCount") == len(bundle_records),
            "manifest bundleFileCount differs from inventory bundle files")
    licenses_text = (extracted / "THIRD_PARTY_LICENSES.md").read_text(encoding="utf-8")
    notices_text = (extracted / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8")
    require("MIT License" in licenses_text, "THIRD_PARTY_LICENSES.md lacks license texts")
    require("MIT AND BSD-3-Clause" in notices_text and "MIT AND OFL-1.1" in notices_text,
            "Rune obligations missing from THIRD_PARTY_NOTICES.md")
    require("AccessKit" in notices_text and "rune-a11y" in notices_text,
            "rune-a11y UNKNOWN notice missing from THIRD_PARTY_NOTICES.md")

    summary = inventory.get("summary") or {}
    unknowns = inventory.get("unknowns") or []
    lock_package_count = len(tomllib.load(LOCK.open("rb"))["package"])
    require(summary.get("lock_packages") == lock_package_count,
            f"inventory lock_packages {summary.get('lock_packages')} != current lock {lock_package_count}")
    require(summary.get("unknown_license_packages") == len(unknowns),
            "inventory unknown count mismatch")
    require(summary.get("clear_for_release") is False if unknowns else True,
            "inventory clear_for_release inconsistent with unknowns")
    require(summary.get("lockfile_sha256", inventory.get("scope", {}).get("lockfile_sha256"))
            == sha256_file(LOCK), "inventory lockfile hash differs from desktop/Cargo.lock")
    require(summary.get("license_files_verified") is True, "pinned license verification failed")
    require(summary.get("sbom_components") == len(sbom.get("components") or []),
            "inventory/SBOM component count mismatch")
    require(sbom.get("bomFormat") == "CycloneDX" and sbom.get("specVersion") == "1.5",
            "SBOM format/spec mismatch")
    require(not any(c.get("name") == "sing-box" for c in sbom.get("components") or []),
            "SBOM unexpectedly contains sing-box")
    for key, summary_key in (
        ("unknownLicensePackages", "unknown_license_packages"),
        ("unknownRegistryPackages", "unknown_registry_packages"),
        ("unknownRunePackages", "unknown_rune_packages"),
        ("noticeRequiredPackages", "notice_required_packages"),
    ):
        require(licenses_meta.get(key) == summary.get(summary_key),
                f"manifest {key} differs from inventory {summary_key}")
    unknown_ids = sorted(item.get("id", "") for item in unknowns)
    unknown_local_only = {
        "registry_no_license_text_count": summary.get("unknown_registry_packages", 0),
        "rune_unknown_count": summary.get("unknown_rune_packages", 0),
        "unknown_ids": unknown_ids,
        "note": (
            "Local verification package/verify only; the explicitly listed UNKNOWN "
            "packages are preserved and --require-clear/Publish remains blocked."
        ),
    }

    codesign_bin = codesign_inspection(executable, replacements)
    codesign_bundle = codesign_inspection(app, replacements)
    return {
        "bundle": {
            "app": EXPECTED_APP,
            "bundleId": info.get("CFBundleIdentifier"),
            "executable": EXPECTED_EXECUTABLE,
            "displayName": info.get("CFBundleDisplayName"),
            "version": info.get("CFBundleShortVersionString"),
            "bundleVersion": info.get("CFBundleVersion"),
            "minimumSystemVersion": info.get("LSMinimumSystemVersion"),
            "packageType": info.get("CFBundlePackageType"),
            "highResolutionCapable": info.get("NSHighResolutionCapable"),
        },
        "infoPlist": {
            "path": "ProxyBot.app/Contents/Info.plist",
            "bytes": info_path.stat().st_size,
            "sha256": sha256_file(info_path),
            "keys": sorted(info.keys()),
            "iconResources": icon_resources,
        },
        "unsignedStatus": {
            "manifestSigning": signing,
            "releaseStatusMarkers": ["UNSIGNED PREVIEW", "NOT DEVELOPER ID SIGNED",
                                     "NOT NOTARIZED", "NOT STAPLED", "NOT GATEKEEPER-VERIFIED"],
            "releaseStatusText": status_text.strip(),
            "developerIdSignedClaim": False,
            "notarizedClaim": False,
            "gatekeeperVerifiedClaim": False,
            "codesignInspectionBinary": codesign_bin,
            "codesignInspectionBundle": codesign_bundle,
            "adHocLinkerSignatureObserved": any(
                "adhoc" in line.lower() for line in codesign_bin.get("signatureLines", [])
            ),
            "developerIdAuthorityObserved": any(
                "Authority=Developer ID" in line
                for line in (codesign_bundle.get("output") or "").splitlines()
            ),
        },
        "manifest": {
            "archive": manifest.get("archive"),
            "release": manifest.get("release"),
            "source": manifest.get("source"),
            "fileCount": len(manifest_map),
            "allFilesHashVerified": True,
            "licenseFilesCount": len(licenses_meta.get("licenseFiles") or []),
            "bundleFileCount": len(bundle_records),
            "icon": icon_meta,
        },
        "licenseNoticeBundle": {
            "inventorySummary": summary,
            "unknowns": unknown_local_only,
            "sbomComponents": len(sbom.get("components") or []),
            "pinnedLicenseFiles": [item["path"] for item in licenses_meta.get("licenseFiles") or []],
            "bundleFilesVerified": len(bundle_records),
            "noticesSha256": licenses_meta.get("thirdPartyNoticesSha256"),
            "licensesSha256": licenses_meta.get("thirdPartyLicensesSha256"),
            "inventorySha256": licenses_meta.get("inventorySha256"),
            "sbomSha256": licenses_meta.get("sbomSha256"),
            "allVerified": True,
        },
        "workflow": {
            "path": ".github/workflows/desktop-preview-release.yml",
            "sha256": sha256_file(WORKFLOW),
            "arm64BuildCommandPresent": (
                "cargo build --release --locked --target aarch64-apple-darwin "
                "--manifest-path desktop/Cargo.toml" in WORKFLOW.read_text(encoding="utf-8")
            ),
            "requireClearGatePresent": "--require-clear" in WORKFLOW.read_text(encoding="utf-8"),
            "note": "Read-only check; no workflow run, tag, release or publication occurred.",
        },
    }


def sanitize_generated_temp_paths(out_dir: Path) -> None:
    """Redact per-run temp profile roots embedded by nested real-binary gates."""
    temp_gate = re.compile(
        r"(?:/private)?/var/folders/[^\s\"'<>]+?/T/(proxybot-[A-Za-z0-9_.-]+)"
    )
    for path in sorted(out_dir.rglob("*")):
        if not path.is_file() or path.suffix == ".png" or path.name == "MANIFEST.sha256":
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        cleaned = temp_gate.sub(lambda match: f"<tmp>/{match.group(1)}", text)
        if cleaned != text:
            path.write_text(cleaned, encoding="utf-8")


def scan_no_host_paths(out_dir: Path, out_dir_text: str) -> None:
    needles = ["/Users/", "/private/tmp/", "/var/folders/"]
    allowed_suffixes = {".png"}
    for path in sorted(out_dir.rglob("*")):
        if not path.is_file() or path.suffix in allowed_suffixes or path.name == "MANIFEST.sha256":
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for needle in needles:
            require(needle not in text or (needle == "/private/tmp/" and not re.search(r"/private/tmp/\S+", text)),
                    f"host absolute path leaked in evidence file {path.relative_to(out_dir)}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="pre-built arm64 release binary (or omit with --build)")
    parser.add_argument(
        "--gateway-host-program",
        type=Path,
        default=ROOT / "minimal/target/release/proxybot",
        help="arm64 minimal CLI sidecar bundled at Resources/bin/proxybot",
    )
    parser.add_argument(
        "--singbox-program",
        type=Path,
        help="arm64 pinned GPL-3.0 sing-box runtime bundled at Resources/bin/sing-box",
    )
    parser.add_argument(
        "--singbox-source-archive",
        type=Path,
        help="pinned sing-box corresponding-source tarball published with the artifact",
    )
    parser.add_argument("--build", action="store_true",
                        help="run cargo build --release --locked --target aarch64-apple-darwin into --target-dir")
    parser.add_argument("--target-dir", type=Path, default=DEFAULT_TARGET_DIR,
                        help="temporary CARGO_TARGET_DIR used only with --build")
    parser.add_argument("--build-log", type=Path, help="optional existing cargo build log to record (sanitized)")
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--commit", help="commit recorded in package metadata (default: current HEAD)")
    parser.add_argument("--tag", help="synthetic local Preview tag (default: desktop-v<version>-preview.1)")
    args = parser.parse_args()

    if not args.build and args.binary is None:
        raise VerifyError("provide --binary or --build")

    out_dir = args.output_dir.resolve()
    for forbidden in (ROOT / "minimal", ROOT / "desktop/artifacts", ROOT / "crates"):
        if out_dir == forbidden or forbidden in out_dir.parents:
            raise VerifyError(f"refusing evidence output under forbidden path {forbidden.relative_to(ROOT)}")
    if args.build:
        target_dir = args.target_dir.resolve()
        for forbidden in (ROOT / "minimal", ROOT / "desktop/artifacts", ROOT / "crates", ROOT / "desktop/target"):
            if target_dir == forbidden or forbidden in target_dir.parents:
                raise VerifyError(f"refusing temp CARGO_TARGET_DIR under {forbidden}")
    out_dir.mkdir(parents=True, exist_ok=True)
    for known in ("startup", "reacquire", "d3-headless", "d4-traffic", "d5-headless",
                  "package", "inventory"):
        target = out_dir / known
        if target.is_dir():
            shutil.rmtree(target)

    version = tomllib.load(VERSION_FILE.open("rb"))["package"]["version"]
    package_name = tomllib.load(VERSION_FILE.open("rb"))["package"]["name"]
    pin = json.loads(PIN.read_text(encoding="utf-8"))
    commit = args.commit or run(["git", "rev-parse", "HEAD"]).stdout.strip()
    require(bool(re.fullmatch(r"[0-9a-f]{40}", commit)), "commit must be a full 40-char SHA")
    tag = args.tag or f"desktop-v{version}-preview.1"
    require(tag.startswith(f"desktop-v{version}-preview."), f"tag {tag} does not match desktop-v{version}-preview.N")

    work = Path(tempfile.mkdtemp(prefix="proxybot-d6g-"))
    replacements = {
        str(ROOT): "<worktree>",
        str(work): "<tmp-work>",
        str(args.target_dir): "<temp-target>",
        str(args.output_dir): "<evidence-out>",
        os.path.expanduser("~"): "<home>",
    }
    try:
        build_log_text = ""
        build_command = (
            "CARGO_TARGET_DIR=<temp-target> cargo build --release --locked "
            "--target aarch64-apple-darwin --manifest-path desktop/Cargo.toml"
        )
        if args.build:
            target_dir = args.target_dir.resolve()
            target_dir.mkdir(parents=True, exist_ok=True)
            env = clean_env({"CARGO_TARGET_DIR": str(target_dir)})
            build_proc = run(
                ["cargo", "build", "--release", "--locked", "--target", "aarch64-apple-darwin",
                 "--manifest-path", "desktop/Cargo.toml"],
                env=env,
                timeout=1800,
            )
            build_log_text = sanitize((build_proc.stdout or "") + (build_proc.stderr or ""), replacements)
            require(build_proc.returncode == 0,
                    f"cargo build failed rc={build_proc.returncode}: {build_log_text[-1500:]}")
            binary = target_dir / "aarch64-apple-darwin/release/proxybot-desktop-spike"
        else:
            binary = args.binary.resolve()
            if args.build_log and args.build_log.is_file():
                build_log_text = sanitize(args.build_log.read_text(encoding="utf-8", errors="replace"), replacements)
            else:
                build_log_text = (
                    "Pre-built arm64 binary supplied; build command to reproduce:\n"
                    f"{build_command}\n"
                )
        write_text(out_dir / "build/cargo-build.log", build_log_text)
        write_json(out_dir / "build/build-record.json", {
            "command": build_command,
            "builtInThisRun": bool(args.build),
            "targetDirectory": "<temp-target>",
            "binarySupplied": not args.build,
            "binarySha256": sha256_file(binary),
        })

        environment_text = "\n".join([
            "issue=MIN-38 / PB2-D6-G real arm64 Preview local verification",
            f"date={__import__('datetime').date.today().isoformat()}",
            f"host_os={__import__('platform').platform()}",
            f"host_machine={__import__('platform').machine()}",
            f"mac_ver={__import__('platform').mac_ver()[0]}",
            f"rustc={run(['rustc', '--version']).stdout.strip()}",
            f"cargo={run(['cargo', '--version']).stdout.strip()}",
            f"branch={run(['git', 'branch', '--show-current']).stdout.strip()}",
            f"source_commit_recorded={commit}",
            f"worktree_head={run(['git', 'rev-parse', 'HEAD']).stdout.strip()}",
            f"desktop_package={package_name} {version}",
            f"desktop_lock_sha256={sha256_file(LOCK)}",
            f"rune_rev={pin.get('rune_rev')}",
            f"target=aarch64-apple-darwin (host native arm64={os.uname().machine})",
            f"cargo_target_dir=<temp-target> (temporary; not desktop/target or desktop/artifacts)",
            "local_temp_launch_only=true",
            "clean_external_mac_install=false (BLOCKED/not claimed)",
            "codesign_notarization_gatekeeper_claimed=false",
            "release_published=false",
        ]) + "\n"
        write_text(out_dir / "environment.txt", environment_text)

        binary_info = inspect_binary(binary, replacements)
        write_json(out_dir / "binary-inspection.json", binary_info)
        write_text(out_dir / "binary-inspection.txt", "\n".join([
            f"binary=<temp-target>/aarch64-apple-darwin/release/{binary.name}",
            f"sha256={binary_info['sha256']}",
            f"bytes={binary_info['bytes']}",
            f"file={binary_info['file']}",
            f"lipo={binary_info['lipoInfo']}",
            "mach-o:",
            json.dumps(binary_info["machO"], indent=2, sort_keys=True),
            "otool -hv:",
            binary_info["otoolHeader"],
        ]) + "\n")

        inventory_dir = work / "inventory"
        inv_proc = run([sys.executable, str(INVENTORY), "--output-dir", str(inventory_dir)])
        inv_log = sanitize((inv_proc.stdout or "") + (inv_proc.stderr or ""), replacements)
        write_text(out_dir / "inventory/inventory-generation.log", inv_log)
        require(inv_proc.returncode == 0,
                f"inventory failed rc={inv_proc.returncode}: {inv_log[-1000:]}")
        inventory = load_json(inventory_dir / "THIRD_PARTY_INVENTORY.json", "inventory")
        sbom = load_json(inventory_dir / "THIRD_PARTY_SBOM.cdx.json", "SBOM")
        write_json(out_dir / "inventory/inventory-summary.json", {
            "generator": ".github/scripts/desktop_release_inventory.py",
            "requireClearUsed": False,
            "localVerificationAllowsUnknown": True,
            "summary": inventory.get("summary"),
            "unknowns": inventory.get("unknowns"),
            "bundle": inventory.get("bundle"),
            "scope": inventory.get("scope"),
        })

        package_dir = work / "package"
        if args.singbox_program is None or args.singbox_source_archive is None:
            raise VerifyError(
                "local packaging requires --singbox-program and --singbox-source-archive "
                "for the bundled GPL-3.0 runtime"
            )
        runtime_manifest = work / "bundled-runtime.manifest.json"
        runtime_gen = run([
            sys.executable, str(ROOT / "desktop/scripts/check_bundled_runtime.py"), "generate",
            "--gateway-host-program", str(args.gateway_host_program.resolve()),
            "--singbox-program", str(args.singbox_program.resolve()),
            "--output", str(runtime_manifest),
            "--desktop-version", version,
        ])
        write_text(out_dir / "package/runtime-manifest.log",
                    sanitize((runtime_gen.stdout or "") + (runtime_gen.stderr or ""), replacements))
        require(runtime_gen.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in runtime_gen.stdout,
                f"bundled runtime manifest generation failed rc={runtime_gen.returncode}")
        package_proc = run([
            sys.executable, str(PACKAGE), "package",
            "--binary", str(binary),
            "--gateway-host-program", str(args.gateway_host_program.resolve()),
            "--singbox-program", str(args.singbox_program.resolve()),
            "--runtime-manifest", str(runtime_manifest),
            "--singbox-source-archive", str(args.singbox_source_archive.resolve()),
            "--tag", tag,
            "--version", version,
            "--commit", commit,
            "--channel", "preview",
            "--output-dir", str(package_dir),
            "--inventory-dir", str(inventory_dir),
        ])
        package_log = sanitize((package_proc.stdout or "") + (package_proc.stderr or ""), replacements)
        write_text(out_dir / "package/package.log", package_log)
        require(package_proc.returncode == 0,
                f"package failed rc={package_proc.returncode}: {package_log[-1500:]}")
        require("DESKTOP_PACKAGE_OK" in package_proc.stdout, "package success marker missing")
        verify_proc = run([
            sys.executable, str(PACKAGE), "verify",
            "--artifact-dir", str(package_dir),
            "--channel", "preview",
            "--expected-tag", tag,
            "--expected-commit", commit,
        ])
        verify_log = sanitize((verify_proc.stdout or "") + (verify_proc.stderr or ""), replacements)
        write_text(out_dir / "package/verify.log", verify_log)
        require(verify_proc.returncode == 0,
                f"package verify failed rc={verify_proc.returncode}: {verify_log[-1500:]}")
        require("DESKTOP_PREVIEW_VERIFY: PASS" in verify_proc.stdout, "verify pass marker missing")

        manifest = load_json(package_dir / "release-manifest.json", "release manifest")
        archive_name = manifest["archive"]["name"]
        archive_path = package_dir / archive_name
        require(archive_path.is_file(), f"archive missing: {archive_name}")
        require(sha256_file(archive_path) == manifest["archive"]["sha256"], "archive sha256 mismatch")
        require(archive_path.stat().st_size == manifest["archive"]["bytes"], "archive bytes mismatch")
        sidecar = package_dir / f"{archive_name}.sha256"
        require(sidecar.is_file() and sidecar.read_text().split()[0] == manifest["archive"]["sha256"],
                "archive sidecar mismatch")
        shutil.copyfile(package_dir / "release-manifest.json", out_dir / "package/release-manifest.json")
        shutil.copyfile(package_dir / "RELEASE-STATUS.txt", out_dir / "package/RELEASE-STATUS.txt")
        write_text(out_dir / "package/archive-sha256.txt", sidecar.read_text())
        archive_members = []
        with tarfile.open(archive_path, "r:gz") as archive:
            members = archive.getmembers()
            for member in members:
                require(member.isreg(), f"archive non-regular entry: {member.name}")
                archive_members.append({
                    "path": member.name,
                    "bytes": member.size,
                })
            archive_members.sort(key=lambda item: item["path"])
        write_text(out_dir / "package/archive-contents.txt",
                   "\n".join(f"{item['bytes']:>10}  {item['path']}" for item in archive_members) + "\n")

        unpacked = work / "unpacked"
        unpacked.mkdir(parents=True, exist_ok=True)
        with tarfile.open(archive_path, "r:gz") as archive:
            archive.extractall(unpacked, filter="data")
        extracted_app = unpacked / EXPECTED_APP
        extracted_binary = extracted_app / f"Contents/MacOS/{EXPECTED_EXECUTABLE}"
        require(extracted_binary.is_file(), "extracted bundle executable missing")
        # Packaging applies the bundle's linker/ad-hoc step, so the packaged
        # executable is expected to differ from the pre-package cargo output.
        # Verify it against the immutable package manifest record instead.
        manifest_executable = next(
            (item for item in manifest["files"]
             if item.get("path") == "ProxyBot.app/Contents/MacOS/ProxyBot"),
            None,
        )
        require(manifest_executable is not None,
                "packaged executable missing from release manifest")
        packaged_executable_sha256 = sha256_file(extracted_binary)
        require(packaged_executable_sha256 == manifest_executable["sha256"]
                and extracted_binary.stat().st_size == manifest_executable["bytes"],
                "extracted bundle binary differs from packaged manifest record")
        shutil.copyfile(extracted_app / "Contents/Info.plist", out_dir / "package/Info.plist")

        bundle_validation = validate_bundle(unpacked, manifest, inventory, sbom, replacements)
        write_json(out_dir / "bundle-validation.json", bundle_validation)

        # Direct launch of the extracted real arm64 bundle from a temp location.
        profile = work / "profile"
        proxy_port = free_tcp_port()
        transparent_port = free_tcp_port({proxy_port})
        ports = (proxy_port, transparent_port)
        startup = run_headless_launch(
            extracted_binary, out_dir / "startup", "startup", profile, ports, replacements
        )
        lock_path = profile / "profile.lock"
        require(lock_path.is_file(), "profile.lock was not created")
        lock_released = profile_lock_released(lock_path)
        require(lock_released, "profile lease lock was not released after startup launch exit")
        ports_released = {str(port): port_bindable(port) for port in ports}
        require(all(ports_released.values()), f"loopback ports not released: {ports_released}")
        profile_files = sorted(path.name for path in profile.iterdir())
        startup_check = {
            "label": "startup",
            "bundleExecutable": "ProxyBot.app/Contents/MacOS/ProxyBot",
            "profileTemp": True,
            "ports": {"proxy": ports[0], "transparent": ports[1]},
            "lockPath": "profile/profile.lock",
            "lockReleased": lock_released,
            "portsReleased": ports_released,
            "profileFiles": profile_files,
            "profileDiscoveryPublished": "profile.json" in profile_files,
            "backend": startup["status"].get("backend"),
            "backendErrorKind": startup["status"].get("backend_error_kind"),
            "phase": startup["status"].get("phase"),
            "route": startup["status"].get("route"),
            "bridgeJoined": startup["status"].get("bridge_joined"),
            "tasksStopped": startup["status"].get("tasks_stopped"),
            "bridgeClosed": startup["status"].get("bridge_closed"),
            "quitCleanupCount": startup["status"].get("quit_cleanup_count"),
            "tasksStarted": startup["status"].get("tasks_started"),
            "setupMs": startup["status"].get("setup_ms"),
            "firstPollMs": startup["status"].get("first_poll_ms"),
            "treeKeysPresent": True,
            "treeWarnings": startup["tree"].get("warnings") or [],
            "trafficPageReady": ("traffic-ready" in json.dumps(startup["tree"], ensure_ascii=False)
                                 or "traffic-empty" in json.dumps(startup["tree"], ensure_ascii=False)),
        }
        reacquire = run_headless_launch(
            extracted_binary, out_dir / "reacquire", "reacquire", profile, ports, replacements
        )
        reacquire_lock_released = profile_lock_released(lock_path)
        require(reacquire_lock_released, "profile lease lock was not released after reacquire exit")
        reacquire_ports_released = {str(port): port_bindable(port) for port in ports}
        require(all(reacquire_ports_released.values()),
                f"loopback ports not released after reacquire: {reacquire_ports_released}")
        reacquire_check = {
            "label": "reacquire",
            "sameProfileAndPorts": True,
            "leaseReacquired": True,
            "lockReleasedAfterExit": reacquire_lock_released,
            "portsReleasedAfterExit": reacquire_ports_released,
            "backend": reacquire["status"].get("backend"),
            "phase": reacquire["status"].get("phase"),
            "bridgeJoined": reacquire["status"].get("bridge_joined"),
            "tasksStopped": reacquire["status"].get("tasks_stopped"),
            "bridgeClosed": reacquire["status"].get("bridge_closed"),
            "quitCleanupCount": reacquire["status"].get("quit_cleanup_count"),
        }

        # Existing read-only headless gates against the extracted real bundle.
        gate_env = clean_env()
        d3_dir = out_dir / "d3-headless"
        d3_proc = run(["bash", str(DESKTOP / "scripts/headless-gate.sh"),
                       str(extracted_binary), str(d3_dir)], env=gate_env, timeout=300)
        d3_log = sanitize((d3_proc.stdout or "") + (d3_proc.stderr or ""), replacements)
        write_text(out_dir / "d3-headless/gate.log", d3_log)
        require(d3_proc.returncode == 0, f"D3 headless gate failed rc={d3_proc.returncode}: {d3_log[-1500:]}")
        for name in ("light.png", "script-setup.png", "script-final.png"):
            assert_png(d3_dir / name, f"d3 {name}")
        d3_setup_text = (d3_dir / "script-setup-tree.json").read_text(encoding="utf-8")
        d3_light_text = (d3_dir / "light-tree.json").read_text(encoding="utf-8")
        require("proxybot-engine" in d3_setup_text, "D3 setup tree missing real proxybot-engine marker")
        require("traffic-ready" in d3_light_text, "D3 light tree missing real traffic-ready")
        d3_check = {
            "gate": "desktop/scripts/headless-gate.sh",
            "passed": True,
            "realEngineMarkerInSetupTree": True,
            "trafficReady": True,
            "pagesCovered": ["startup/traffic", "devices", "gateway", "setup/diagnostics", "confirm-clear"],
        }

        d4_dir = out_dir / "d4-traffic"
        d4_proc = run(["bash", str(DESKTOP / "scripts/d4-traffic-gate.sh"),
                       str(extracted_binary), str(d4_dir)], env=gate_env, timeout=300)
        d4_log = sanitize((d4_proc.stdout or "") + (d4_proc.stderr or ""), replacements)
        write_text(out_dir / "d4-traffic/gate.log", d4_log)
        require(d4_proc.returncode == 0, f"D4 traffic gate failed rc={d4_proc.returncode}: {d4_log[-1500:]}")
        for name in ("regular.png", "narrow.png"):
            assert_png(d4_dir / name, f"d4 {name}")
        d4_status = load_json(d4_dir / "regular-status.json", "d4 regular status")
        require(d4_status.get("backend") == "proxybot-engine", "D4 status backend not proxybot-engine")
        require(d4_status.get("phase") == "stopped", "D4 phase not stopped")
        require(d4_status.get("bridge_joined") is True and d4_status.get("tasks_stopped") is True,
                "D4 bridge cleanup not complete")
        d4_check = {
            "gate": "desktop/scripts/d4-traffic-gate.sh",
            "passed": True,
            "realEngineBackend": d4_status.get("backend"),
            "phase": d4_status.get("phase"),
            "trafficFilterActive": d4_status.get("traffic_filter_active"),
            "pagesCovered": ["traffic", "traffic-filter/detail/pause/older/export", "narrow"],
        }

        d5_dir = out_dir / "d5-headless"
        d5_proc = run(["bash", str(DESKTOP / "scripts/d5-headless-gate.sh"),
                       str(extracted_binary), str(d5_dir)], env=gate_env, timeout=300)
        d5_log = sanitize((d5_proc.stdout or "") + (d5_proc.stderr or ""), replacements)
        write_text(out_dir / "d5-headless/gate.log", d5_log)
        require(d5_proc.returncode == 0, f"D5 headless gate failed rc={d5_proc.returncode}: {d5_log[-1500:]}")
        for name in ("devices", "gateway", "peer-hidden", "final", "navigated"):
            assert_png(d5_dir / f"{name}.png", f"d5 {name}")
        d5_statuses = {}
        for name in ("devices", "gateway", "peer-hidden", "final", "navigated"):
            status = load_json(d5_dir / f"{name}-status.json", f"d5 {name} status")
            require(status.get("backend") == "proxybot-engine", f"D5 {name} backend not proxybot-engine")
            require(status.get("phase") == "stopped", f"D5 {name} phase not stopped")
            require(status.get("bridge_joined") is True and status.get("tasks_stopped") is True
                    and status.get("bridge_closed") is True,
                    f"D5 {name} bridge cleanup not complete")
            d5_statuses[name] = {
                "backend": status.get("backend"),
                "phase": status.get("phase"),
                "route": status.get("route"),
                "bridgeJoined": status.get("bridge_joined"),
                "tasksStopped": status.get("tasks_stopped"),
                "bridgeClosed": status.get("bridge_closed"),
                "quitCleanupCount": status.get("quit_cleanup_count"),
                "backendErrorKind": status.get("backend_error_kind"),
            }
        for tree_name in ("devices-tree.json", "gateway-tree.json", "peer-hidden-tree.json",
                          "final-tree.json", "navigated-tree.json"):
            tree_text = (d5_dir / tree_name).read_text(encoding="utf-8")
            require("PrivateKey" not in tree_text, f"D5 {tree_name} leaked PrivateKey")
        for path in d5_dir.glob("*.json"):
            require("PrivateKey" not in path.read_text(encoding="utf-8"),
                    f"D5 evidence leaked PrivateKey: {path.name}")
        d5_check = {
            "gate": "desktop/scripts/d5-headless-gate.sh",
            "passed": True,
            "pagesCovered": ["devices", "gateway", "setup"],
            "realEngineBackend": "proxybot-engine",
            "statuses": d5_statuses,
            "secretScanPassed": True,
        }

        launch = {
            "scope": "local temporary extracted-bundle direct launch (not clean external Mac install)",
            "launchMethod": "direct executable invocation from temp extracted ProxyBot.app/Contents/MacOS/ProxyBot",
            "launchServicesUsed": False,
            "cleanExternalMacInstall": False,
            "profileTemp": True,
            "loopbackOnly": True,
            "startup": startup_check,
            "reacquire": reacquire_check,
            "gates": {"d3": d3_check, "d4": d4_check, "d5": d5_check},
            "allPassed": True,
        }
        write_json(out_dir / "launch-validation.json", launch)

        write_text(out_dir / "blockers.txt", "\n".join([
            "MIN-38 D6-G BLOCKED / NOT CLAIMED",
            "- Clean external Mac install/launch/uninstall/upgrade: BLOCKED (local temp extracted launch only)",
            "- LaunchServices/Spotlight/Dock/Finder open and Gatekeeper acceptance: BLOCKED / not run",
            "- Developer ID signing, hardened runtime, notarization, stapling: BLOCKED / not claimed",
            "- Windows real-window/runtime Preview artifact and signing: BLOCKED (compile-boundary only)",
            "- Physical iPhone/Android/desktop WireGuard Gateway onboarding/handshake: BLOCKED (MIN-24)",
            "- Real privileged Gateway start/stop with root/TUN/pf/launchd/WireGuard daemon: NOT RUN",
            "- App icon resources: present and validated (ProxyBot.icns via CFBundleIconFile/CFBundleIconName; hash matches desktop/assets source)",
            "- Release tag/Release/GA/publication: NOT DONE; local synthetic tag/manifest only",
            "- License closure: local verify/package allowed explicit UNKNOWN list; --require-clear/Publish still blocked",
            f"- Real binary checksum: {binary_info['sha256']} ({binary_info['bytes']} bytes)",
        ]) + "\n")
        write_text(out_dir / "scope.txt", "\n".join([
            "issue=MIN-38 / PB2-D6-G real arm64 Preview local verification",
            f"source_commit_recorded={commit}",
            f"branch={run(['git', 'branch', '--show-current']).stdout.strip()}",
            "workspace=<repo-root>",
            f"compiled_binary_sha256={binary_info['sha256']}",
            "source_snapshot=current working tree; packaging/linker step may change the packaged executable hash, which is verified against release-manifest.json",
            "read_only_used=.github/scripts/desktop_release_inventory.py .github/scripts/desktop_release_package.py .github/workflows/desktop-preview-release.yml desktop/scripts/{headless,d4-traffic,d5-headless}-gate.sh",
            "publication=no tag/Release/push/publication performed by this gate; synthetic local preview metadata only",
            "evidence_policy=current real release binaries; temp artifacts/profiles only; embedded per-run temp paths redacted before MANIFEST; no secrets/private keys copied",
            "status=local verification evidence; supervisor acceptance independent",
        ]) + "\n")

        # Remove any empty temporary work artifacts before manifest (temp remains outside repo).
        sanitize_generated_temp_paths(out_dir)
        scan_no_host_paths(out_dir, str(out_dir))
        manifest_lines = []
        for path in sorted(p for p in out_dir.rglob("*") if p.is_file() and p.name != "MANIFEST.sha256"):
            rel = path.relative_to(out_dir).as_posix()
            manifest_lines.append(f"{sha256_file(path)}  ./{rel}")
        write_text(out_dir / "MANIFEST.sha256", "\n".join(manifest_lines) + "\n")

        print(
            "D6G_ARM64_PREVIEW_VERIFY: PASS "
            f"binary_sha256={binary_info['sha256']} bytes={binary_info['bytes']} "
            f"tag={tag} commit={commit} version={version} "
            f"inventory_traceable={inventory['summary']['traceable_packages']} "
            f"inventory_unknown={inventory['summary']['unknown_license_packages']} "
            f"pinned_license_files={len(bundle_validation['licenseNoticeBundle']['pinnedLicenseFiles'])} "
            f"bundle_text_files={bundle_validation['manifest']['bundleFileCount']} "
            f"archive={archive_name} archive_sha256={manifest['archive']['sha256']} "
            f"evidence={out_dir}"
        )
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except VerifyError as error:
        print(f"D6G_ARM64_PREVIEW_BLOCKED: {error}", file=sys.stderr)
        raise SystemExit(1)
