#!/usr/bin/env python3
"""D6-J no-sudo Preview .app installer/uninstaller for verified unsigned arm64 artifacts.

Installs an already verified unsigned arm64 Preview artifact directory (the
archive + .sha256 sidecar + release-manifest.json + ProxyBot.app produced by
desktop_release_package.py) into a user-specified applications directory:

  install    verify archive/manifest/bundle/tag/version/checksum, extract to a
             same-filesystem hidden staging directory, then atomically rename
             to <applications-dir>/ProxyBot.app. Same-version replacement is an
             idempotent atomic repair. Existing non-ProxyBot/wrong-version
             targets are conflicts (no illegal overwrite); cross-version
             upgrade requires --allow-upgrade and a real verified newer artifact
             (never a fabricated version). The previous bundle is moved to a
             same-directory backup and restored on any swap/verification error.
  uninstall  remove only <applications-dir>/ProxyBot.app after validating its
             bundle identity; never touches user profile, CA, capture data or
             sibling entries.
  verify     read-only artifact verification.

No sudo, no signing/notarization/Gatekeeper claim, no network, no profile/data
directory argument, no modification outside the chosen applications directory.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import plistlib
import re
import shutil
import struct
import sys
import tarfile
import tempfile
import uuid
from pathlib import Path

BUNDLE_NAME = "ProxyBot.app"
BUNDLE_ID = "com.proxybot.desktop"
EXECUTABLE = "ProxyBot"
ICON_FILE = "ProxyBot.icns"
TAG_RE = re.compile(r"^desktop-v([0-9]+\.[0-9]+\.[0-9]+)(-preview\.([1-9][0-9]*))?$")
VERSION_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
REQUIRED_ARTIFACT_FILES = [
    "RELEASE-STATUS.txt",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "ProxyBot.app/Contents/Info.plist",
    "ProxyBot.app/Contents/MacOS/ProxyBot",
    "ProxyBot.app/Contents/Resources/ProxyBot.icns",
    "ProxyBot.app/Contents/Resources/RELEASE-STATUS.txt",
]
UNSIGNED_MARKERS = [
    "UNSIGNED PREVIEW",
    "NOT DEVELOPER ID SIGNED",
    "NOT NOTARIZED",
    "NOT STAPLED",
    "NOT GATEKEEPER-VERIFIED",
]


class InstallError(Exception):
    """Fail-closed installer error (never a signing/notarization claim)."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise InstallError(message)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_version(value: str, label: str) -> tuple[int, int, int]:
    require(isinstance(value, str) and bool(VERSION_RE.fullmatch(value)),
            f"{label} is not a valid X.Y.Z semantic version: {value!r}")
    return tuple(int(part) for part in value.split("."))  # type: ignore[return-value]


def atomic_rename(source: Path, destination: Path) -> None:
    """Single-filesystem rename boundary (tests may monkeypatch this for rollback)."""
    os.rename(source, destination)


def validate_archive_member_name(name: str) -> None:
    require(isinstance(name, str) and bool(name), "archive contains an empty member name")
    require("\x00" not in name and "\\" not in name, f"archive contains invalid path characters: {name!r}")
    require(not name.startswith("/"), f"archive contains an absolute path: {name!r}")
    parts = name.split("/")
    require(not any(part in ("", ".", "..") for part in parts),
            f"archive contains path traversal or non-canonical member: {name!r}")


def validate_macho_arm64(path: Path) -> None:
    require(path.is_file(), f"bundle executable missing: {path.name}")
    require(os.access(path, os.X_OK), "bundle executable is not executable")
    data = path.read_bytes()
    require(len(data) >= 32, "bundle executable is too small to be a Mach-O binary")
    magic, cputype, _cpusubtype, filetype, _ncmds, _sizeofcmds, _flags, _reserved = struct.unpack(
        "<IiiIIIII", data[:32]
    )
    require(magic == 0xFEEDFACF, f"bundle executable is not thin 64-bit little-endian Mach-O (magic={magic:#x})")
    require(cputype == 0x0100000C, f"bundle executable is not arm64 (cputype={cputype:#x})")
    require(filetype == 2, f"bundle executable is not MH_EXECUTE ({filetype})")


def validate_icns(data: bytes) -> None:
    require(bool(data), "bundle app icon is empty")
    require(len(data) >= 8, "bundle app icon is truncated")
    require(data[:4] == b"icns", f"bundle app icon has wrong magic {data[:4]!r}")
    declared = struct.unpack(">I", data[4:8])[0]
    require(declared == len(data), "bundle app icon length mismatch/truncated")
    off = 8
    chunks = 0
    while off < len(data):
        require(off + 8 <= len(data), "bundle app icon has truncated chunk header")
        chunk_len = struct.unpack(">I", data[off + 4:off + 8])[0]
        require(chunk_len >= 8 and off + chunk_len <= len(data),
                "bundle app icon has malformed/truncated chunk")
        chunks += 1
        off += chunk_len
    require(off == len(data) and chunks > 0, "bundle app icon has malformed chunk table")


def load_info_plist(app_dir: Path, label: str) -> dict:
    path = app_dir / "Contents/Info.plist"
    require(path.is_file() and not path.is_symlink(), f"{label}: Info.plist missing or symlink")
    try:
        return plistlib.loads(path.read_bytes())
    except Exception as error:
        raise InstallError(f"{label}: invalid Info.plist: {error}") from error


def validate_bundle_identity(app_dir: Path, expected_version: str | None = None) -> dict:
    info = load_info_plist(app_dir, BUNDLE_NAME)
    require(info.get("CFBundleIdentifier") == BUNDLE_ID,
            f"wrong bundle identifier {info.get('CFBundleIdentifier')!r}; expected {BUNDLE_ID!r}")
    require(info.get("CFBundleExecutable") == EXECUTABLE,
            f"wrong bundle executable {info.get('CFBundleExecutable')!r}; expected {EXECUTABLE!r}")
    version = info.get("CFBundleShortVersionString")
    parse_version(str(version), "bundle CFBundleShortVersionString")
    require(info.get("CFBundleVersion") == version,
            f"bundle CFBundleVersion {info.get('CFBundleVersion')!r} differs from short version {version!r}")
    if expected_version is not None:
        require(version == expected_version,
                f"bundle version {version!r} differs from expected/artifact version {expected_version!r}")
    require(info.get("CFBundleIconFile") == ICON_FILE,
            f"wrong CFBundleIconFile {info.get('CFBundleIconFile')!r}; expected {ICON_FILE!r}")
    require(info.get("CFBundleIconName") == "ProxyBot",
            f"wrong CFBundleIconName {info.get('CFBundleIconName')!r}; expected 'ProxyBot'")
    executable = app_dir / f"Contents/MacOS/{EXECUTABLE}"
    validate_macho_arm64(executable)
    icon_path = app_dir / f"Contents/Resources/{ICON_FILE}"
    require(icon_path.is_file() and not icon_path.is_symlink(), "bundle icon resource missing")
    validate_icns(icon_path.read_bytes())
    resources = app_dir / "Contents/Resources"
    status = resources / "RELEASE-STATUS.txt"
    require(status.is_file(), "bundle Resources/RELEASE-STATUS.txt missing")
    status_text = status.read_text(encoding="utf-8")
    for marker in UNSIGNED_MARKERS:
        require(marker in status_text, f"bundle RELEASE-STATUS.txt missing {marker!r}")
    return info


def verify_artifact(artifact_dir: Path, *, expected_tag: str | None = None,
                    expected_version: str | None = None,
                    expected_sha256: str | None = None,
                    extract_dir: Path | None = None) -> dict:
    artifact_dir = Path(artifact_dir)
    require(artifact_dir.is_dir(), f"artifact directory missing: {artifact_dir}")
    manifest_path = artifact_dir / "release-manifest.json"
    require(manifest_path.is_file(), "artifact release-manifest.json missing")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise InstallError(f"invalid release-manifest.json: {error}") from error
    release = manifest.get("release") or {}
    tag = release.get("tag")
    version = release.get("version")
    require(isinstance(tag, str), "manifest release.tag missing")
    match = TAG_RE.fullmatch(tag)
    require(match is not None, f"invalid Desktop tag in manifest: {tag!r}")
    tag_version, preview_suffix, preview_number = match.group(1), match.group(2), match.group(3)
    require(preview_suffix is not None and release.get("channel") == "preview" and release.get("preview") is True,
            "only explicit unsigned Preview artifacts can be installed by D6-J")
    require(tag_version == version, f"manifest tag version {tag_version!r} differs from version {version!r}")
    parse_version(str(version), "manifest version")
    require(release.get("previewNumber") == preview_number,
            "manifest previewNumber differs from tag")
    if expected_tag is not None:
        require(tag == expected_tag, f"tag mismatch: manifest {tag!r} != expected {expected_tag!r}")
    if expected_version is not None:
        require(version == expected_version,
                f"version mismatch: manifest {version!r} != expected {expected_version!r}")
    source = manifest.get("source") or {}
    require(source.get("tag") == tag and source.get("version") == version
            and isinstance(source.get("commit"), str)
            and bool(re.fullmatch(r"[0-9a-f]{40}", source["commit"])),
            "manifest source mapping differs from release tag/version/commit")
    require(release.get("commit") == source.get("commit"), "manifest release/source commit mismatch")
    signing = manifest.get("signing") or {}
    require(signing.get("status") == "unsigned-preview-not-notarized" and signing.get("unsigned") is True,
            "manifest is not explicitly unsigned-preview-not-notarized")
    require(signing.get("notarized") is False and signing.get("stapled") is False
            and signing.get("gatekeeper") is False and signing.get("evidence") is None,
            "manifest signing flags are not unsigned-preview-not-notarized/false")
    bundle = manifest.get("bundle") or {}
    require(bundle.get("app") == BUNDLE_NAME and bundle.get("bundleId") == BUNDLE_ID
            and bundle.get("executable") == EXECUTABLE and bundle.get("version") == version,
            "manifest bundle identity/version differs from Desktop contract")
    platforms = manifest.get("platforms") or {}
    macos = platforms.get("macos") or {}
    require(macos.get("arch") == "arm64" and macos.get("preview") is True
            and macos.get("signing") == "unsigned-preview-not-notarized",
            "manifest macOS platform must be unsigned arm64 Preview")
    windows = platforms.get("windows") or {}
    require(windows.get("artifact") is None
            and windows.get("status") == "compile-boundary-only-not-a-preview-artifact",
            "manifest Windows compile-boundary entry missing/wrong")

    archive_info = manifest.get("archive") or {}
    archive_name = archive_info.get("name")
    expected_archive_name = f"proxybot-desktop-{version}-preview-macos-arm64.tar.gz"
    require(archive_name == expected_archive_name,
            f"archive name {archive_name!r} differs from expected {expected_archive_name!r}")
    archive_path = artifact_dir / archive_name
    require(archive_path.is_file() and not archive_path.is_symlink(), "verified Preview archive missing")
    sidecar = artifact_dir / f"{archive_name}.sha256"
    require(sidecar.is_file(), "archive .sha256 sidecar missing")
    side_parts = sidecar.read_text(encoding="utf-8").strip().split()
    require(len(side_parts) >= 2 and side_parts[1] == archive_name, "malformed archive .sha256 sidecar")
    actual_sha = sha256_file(archive_path)
    require(side_parts[0] == actual_sha, "archive checksum mismatch against .sha256 sidecar")
    require(archive_info.get("sha256") == actual_sha, "archive checksum mismatch against manifest")
    require(archive_info.get("bytes") == archive_path.stat().st_size, "archive size mismatch against manifest")
    if expected_sha256 is not None:
        require(actual_sha == expected_sha256,
                f"archive checksum mismatch: actual {actual_sha} != expected {expected_sha256}")

    records = manifest.get("files") or []
    require(isinstance(records, list) and bool(records), "manifest files list missing/empty")
    manifest_map: dict[str, dict] = {}
    for record in records:
        rel = record.get("path")
        validate_archive_member_name(rel)
        require(rel not in manifest_map, f"duplicate manifest record: {rel}")
        require(isinstance(record.get("bytes"), int) and record["bytes"] >= 0,
                f"invalid manifest bytes for {rel}")
        require(isinstance(record.get("sha256"), str) and bool(re.fullmatch(r"[0-9a-f]{64}", record["sha256"])),
                f"invalid manifest sha256 for {rel}")
        manifest_map[rel] = record
    for required in REQUIRED_ARTIFACT_FILES:
        require(required in manifest_map, f"required Preview artifact file missing from manifest: {required}")
    icon_meta = manifest.get("icon") or {}
    require(icon_meta.get("file") == "ProxyBot.app/Contents/Resources/ProxyBot.icns"
            and icon_meta.get("format") == "icns"
            and icon_meta.get("sha256") == manifest_map[icon_meta["file"]]["sha256"]
            and icon_meta.get("bytes") == manifest_map[icon_meta["file"]]["bytes"],
            "manifest icon metadata does not match manifest file record")

    temp_root: Path | None = None
    cleanup_temp = False
    if extract_dir is None:
        temp_root = Path(tempfile.mkdtemp(prefix="d6j-verify-"))
        destination = temp_root
        cleanup_temp = True
    else:
        destination = Path(extract_dir)
        destination.mkdir(parents=True, exist_ok=True)
    try:
        with tarfile.open(archive_path, "r:gz") as archive:
            members = archive.getmembers()
            names: list[str] = []
            for member in members:
                validate_archive_member_name(member.name)
                require(member.isreg(), f"archive contains non-regular entry: {member.name}")
                names.append(member.name)
            require(len(names) == len(set(names)), "archive contains duplicate entries")
            require(set(names) == set(manifest_map),
                    "archive file set differs from manifest: "
                    f"extra={sorted(set(names) - set(manifest_map))[:3]} "
                    f"missing={sorted(set(manifest_map) - set(names))[:3]}")
            archive.extractall(destination, filter="data")
        actual_files = {
            path.relative_to(destination).as_posix()
            for path in destination.rglob("*") if path.is_file()
        }
        require(actual_files == set(manifest_map),
                "extracted file set differs from manifest")
        for rel, record in manifest_map.items():
            path = destination / rel
            require(not path.is_symlink(), f"extracted file is a symlink: {rel}")
            require(path.stat().st_size == record["bytes"], f"extracted bytes mismatch: {rel}")
            require(sha256_file(path) == record["sha256"], f"extracted sha256 mismatch: {rel}")
        app_dir = destination / BUNDLE_NAME
        require(app_dir.is_dir() and not app_dir.is_symlink(), "extracted ProxyBot.app missing")
        info = validate_bundle_identity(app_dir, version)
        status_text = (destination / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
        for marker in UNSIGNED_MARKERS:
            require(marker in status_text, f"top-level RELEASE-STATUS.txt missing {marker!r}")
        for rel in ("LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
                    "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json"):
            require((destination / rel).read_bytes() == (app_dir / "Contents/Resources" / rel).read_bytes(),
                    f"top-level and Resources copy differ: {rel}")
        return {
            "tag": tag,
            "version": version,
            "previewNumber": preview_number,
            "commit": source["commit"],
            "archive": archive_name,
            "archiveSha256": actual_sha,
            "archiveBytes": archive_path.stat().st_size,
            "manifestFileCount": len(manifest_map),
            "iconSha256": icon_meta["sha256"],
            "bundleId": BUNDLE_ID,
            "executable": EXECUTABLE,
            "displayName": bundle.get("displayName"),
            "signingStatus": signing["status"],
            "unsigned": True,
            "extractedRoot": str(destination),
            "manifest": manifest,
            "manifestMap": manifest_map,
            "infoPlist": info,
        }
    except Exception:
        if cleanup_temp and temp_root is not None:
            shutil.rmtree(temp_root, ignore_errors=True)
        raise
    finally:
        if cleanup_temp and temp_root is not None:
            shutil.rmtree(temp_root, ignore_errors=True)


def verify_installed_tree(app_dir: Path, manifest_map: dict[str, dict]) -> None:
    """Verify installed ProxyBot.app contents exactly match manifest ProxyBot.app records."""
    require(app_dir.is_dir() and not app_dir.is_symlink(), "installed ProxyBot.app is not a real directory")
    expected = {
        rel[len(BUNDLE_NAME) + 1:]: record
        for rel, record in manifest_map.items()
        if rel.startswith(BUNDLE_NAME + "/")
    }
    require(bool(expected), "manifest has no ProxyBot.app file records")
    actual = {}
    for path in sorted(app_dir.rglob("*"), key=lambda item: item.as_posix()):
        rel = path.relative_to(app_dir).as_posix()
        require(not path.is_symlink(), f"installed bundle contains symlink: {rel}")
        if path.is_file():
            actual[rel] = path
    require(set(actual) == set(expected),
            "installed bundle file set differs from manifest: "
            f"extra={sorted(set(actual) - set(expected))[:3]} missing={sorted(set(expected) - set(actual))[:3]}")
    for rel, record in expected.items():
        path = actual[rel]
        require(path.stat().st_size == record["bytes"], f"installed bundle bytes mismatch: {rel}")
        require(sha256_file(path) == record["sha256"], f"installed bundle sha256 mismatch: {rel}")


def inspect_existing_target(target: Path) -> tuple[str, str | None]:
    """Return ('absent', None), ('bundle', version) or ('conflict', reason)."""
    if not os.path.lexists(target):
        return "absent", None
    if target.is_symlink():
        raise InstallError(f"refusing illegal overwrite of symlink target: {BUNDLE_NAME}")
    if not target.is_dir():
        raise InstallError(f"refusing illegal overwrite of non-directory target: {BUNDLE_NAME}")
    info_path = target / "Contents/Info.plist"
    if not info_path.is_file() or info_path.is_symlink():
        raise InstallError(f"conflict: existing {BUNDLE_NAME} has no valid Info.plist; refusing illegal overwrite")
    try:
        info = plistlib.loads(info_path.read_bytes())
    except Exception as error:
        raise InstallError(f"conflict: existing {BUNDLE_NAME} Info.plist invalid: {error}") from error
    if info.get("CFBundleIdentifier") != BUNDLE_ID or info.get("CFBundleExecutable") != EXECUTABLE:
        raise InstallError(
            f"conflict: existing {BUNDLE_NAME} is not {BUNDLE_ID}/{EXECUTABLE}; refusing illegal overwrite"
        )
    existing_version = info.get("CFBundleShortVersionString")
    if not isinstance(existing_version, str) or not VERSION_RE.fullmatch(existing_version):
        raise InstallError("conflict: existing ProxyBot.app has invalid version; refusing illegal overwrite")
    if info.get("CFBundleVersion") != existing_version:
        raise InstallError("conflict: existing ProxyBot.app version keys differ; refusing illegal overwrite")
    # Repair is allowed only for a ProxyBot.app directory with the expected identity;
    # contents may be damaged/partial and will be atomically replaced by the verified bundle.
    return "bundle", existing_version


def resolve_applications_dir(raw: str | Path) -> Path:
    path = Path(raw).expanduser()
    if not path.is_absolute():
        path = Path.cwd() / path
    if os.path.lexists(path) and path.is_symlink():
        raise InstallError(f"applications directory must not be a symlink: {path}")
    if path.exists() and not path.is_dir():
        raise InstallError(f"applications directory is not a directory: {path}")
    try:
        path.mkdir(parents=True, exist_ok=True)
    except OSError as error:
        raise InstallError(f"cannot create/write applications directory {path}: {error}") from error
    if not os.access(path, os.W_OK | os.X_OK):
        raise InstallError(f"applications directory is not writable without sudo: {path}")
    return path.resolve()


def install_bundle(artifact_dir: Path, applications_dir: Path, *, expected_tag: str | None = None,
                   expected_version: str | None = None, expected_sha256: str | None = None,
                   allow_upgrade: bool = False) -> dict:
    apps = resolve_applications_dir(applications_dir)
    target = apps / BUNDLE_NAME
    existing_kind, existing_version = inspect_existing_target(target)
    staging = Path(tempfile.mkdtemp(prefix=".proxybot-install-", dir=apps))
    backup = apps / f".proxybot-backup-{uuid.uuid4().hex}"
    backup_moved = False
    staging_app = staging / BUNDLE_NAME
    try:
        info = verify_artifact(
            Path(artifact_dir),
            expected_tag=expected_tag,
            expected_version=expected_version,
            expected_sha256=expected_sha256,
            extract_dir=staging,
        )
        incoming_version = info["version"]
        if existing_kind == "bundle":
            existing_tuple = parse_version(existing_version or "", "existing version")
            incoming_tuple = parse_version(incoming_version, "incoming version")
            if existing_version == incoming_version:
                action = "repaired"
            elif allow_upgrade:
                require(incoming_tuple > existing_tuple,
                        f"upgrade refused: incoming version {incoming_version} is not newer than installed {existing_version}")
                action = "upgraded"
            else:
                raise InstallError(
                    f"conflict: existing ProxyBot.app version {existing_version} differs from incoming "
                    f"{incoming_version}; cross-version upgrade requires --allow-upgrade and a real verified "
                    "second-version artifact"
                )
        else:
            action = "installed"
        new_placed = False
        try:
            if existing_kind == "bundle":
                atomic_rename(target, backup)
                backup_moved = True
            atomic_rename(staging_app, target)
            new_placed = True
            verify_installed_tree(target, info["manifestMap"])
            validate_bundle_identity(target, incoming_version)
        except Exception:
            # Remove a partial/new target, then roll back the previous bundle if one was moved.
            if new_placed and os.path.lexists(target):
                if target.is_symlink() or target.is_file():
                    target.unlink()
                else:
                    shutil.rmtree(target)
            if backup_moved and backup.exists():
                atomic_rename(backup, target)
            backup_moved = False
            raise
        if backup.exists():
            shutil.rmtree(backup)
        backup_moved = False
        return {
            "action": action,
            "version": incoming_version,
            "tag": info["tag"],
            "commit": info["commit"],
            "archiveSha256": info["archiveSha256"],
            "iconSha256": info["iconSha256"],
            "bundleId": info["bundleId"],
            "executable": info["executable"],
            "signingStatus": info["signingStatus"],
            "applicationsDir": str(apps),
            "target": str(target),
            "repairedExisting": existing_kind == "bundle",
            "existingVersion": existing_version,
            "upgradeAllowed": bool(allow_upgrade),
            "sudoUsed": False,
        }
    except Exception:
        if backup_moved and backup.exists() and not os.path.lexists(target):
            atomic_rename(backup, target)
        raise
    finally:
        shutil.rmtree(staging, ignore_errors=True)
        if backup.exists() and not backup_moved and os.path.lexists(target):
            # A backup must never remain after a successful/failed operation.
            shutil.rmtree(backup, ignore_errors=True)


def uninstall_bundle(applications_dir: str | Path) -> dict:
    raw_apps = Path(applications_dir).expanduser()
    if not raw_apps.is_absolute():
        raw_apps = Path.cwd() / raw_apps
    if not os.path.lexists(raw_apps):
        return {"action": "already-absent", "removed": False, "applicationsDir": str(raw_apps),
                "target": str(raw_apps / BUNDLE_NAME), "profileDataTouched": False, "sudoUsed": False}
    apps = resolve_applications_dir(applications_dir)
    target = apps / BUNDLE_NAME
    if not os.path.lexists(target):
        return {"action": "already-absent", "removed": False, "applicationsDir": str(apps), "target": str(target),
                "profileDataTouched": False, "sudoUsed": False}
    if target.is_symlink():
        raise InstallError(f"refusing to uninstall symlink target: {BUNDLE_NAME}")
    if not target.is_dir():
        raise InstallError(f"refusing to uninstall non-directory target: {BUNDLE_NAME}")
    info_path = target / "Contents/Info.plist"
    if not info_path.is_file() or info_path.is_symlink():
        raise InstallError("refusing to uninstall: ProxyBot.app Info.plist missing")
    try:
        info = plistlib.loads(info_path.read_bytes())
    except Exception as error:
        raise InstallError(f"refusing to uninstall: ProxyBot.app Info.plist invalid: {error}") from error
    if info.get("CFBundleIdentifier") != BUNDLE_ID or info.get("CFBundleExecutable") != EXECUTABLE:
        raise InstallError("refusing to uninstall: target is not the installed ProxyBot.app bundle")
    shutil.rmtree(target)
    require(not os.path.lexists(target), "uninstall could not remove ProxyBot.app")
    return {
        "action": "removed",
        "removed": True,
        "version": info.get("CFBundleShortVersionString"),
        "applicationsDir": str(apps),
        "target": str(target),
        "profileDataTouched": False,
        "sudoUsed": False,
    }


def sanitize_result(result: dict) -> dict:
    # Paths are part of the CLI contract for the caller but are never required in evidence.
    return dict(result)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    verify_p = sub.add_parser("verify", help="verify a Preview artifact without installing")
    verify_p.add_argument("--artifact-dir", required=True, type=Path)
    verify_p.add_argument("--expected-tag")
    verify_p.add_argument("--expected-version")
    verify_p.add_argument("--expected-sha256")
    verify_p.add_argument("--json", action="store_true")

    install_p = sub.add_parser("install", help="verify and atomically install ProxyBot.app into an applications directory")
    install_p.add_argument("--artifact-dir", required=True, type=Path)
    install_p.add_argument("--applications-dir", required=True, type=Path)
    install_p.add_argument("--expected-tag")
    install_p.add_argument("--expected-version")
    install_p.add_argument("--expected-sha256")
    install_p.add_argument("--allow-upgrade", action="store_true",
                           help="allow replacing an older valid ProxyBot.app with a verified newer artifact")
    install_p.add_argument("--json", action="store_true")

    uninstall_p = sub.add_parser("uninstall", help="remove only the installed ProxyBot.app bundle")
    uninstall_p.add_argument("--applications-dir", required=True, type=Path)
    uninstall_p.add_argument("--json", action="store_true")

    args = parser.parse_args()
    try:
        if args.command == "verify":
            info = verify_artifact(
                args.artifact_dir,
                expected_tag=args.expected_tag,
                expected_version=args.expected_version,
                expected_sha256=args.expected_sha256,
            )
            result = {k: info[k] for k in (
                "tag", "version", "previewNumber", "commit", "archive", "archiveSha256", "archiveBytes",
                "manifestFileCount", "iconSha256", "bundleId", "executable", "displayName", "signingStatus",
                "unsigned",
            )}
            if args.json:
                print(json.dumps(result, indent=2, sort_keys=True))
            else:
                print(
                    f"D6J_ARTIFACT_VERIFY: PASS tag={result['tag']} version={result['version']} "
                    f"archive={result['archive']} archive_sha256={result['archiveSha256']} "
                    f"files={result['manifestFileCount']} bundle_id={result['bundleId']} "
                    f"signing={result['signingStatus']}"
                )
            return 0
        if args.command == "install":
            result = install_bundle(
                args.artifact_dir,
                args.applications_dir,
                expected_tag=args.expected_tag,
                expected_version=args.expected_version,
                expected_sha256=args.expected_sha256,
                allow_upgrade=args.allow_upgrade,
            )
            if args.json:
                print(json.dumps(result, indent=2, sort_keys=True))
            else:
                print(
                    f"D6J_INSTALL_OK: action={result['action']} version={result['version']} "
                    f"bundle_id={result['bundleId']} target={result['target']} "
                    f"sudo_used=false profile_data_touched=false"
                )
            return 0
        if args.command == "uninstall":
            result = uninstall_bundle(args.applications_dir)
            if args.json:
                print(json.dumps(result, indent=2, sort_keys=True))
            else:
                print(
                    f"D6J_UNINSTALL_OK: action={result['action']} removed={str(result['removed']).lower()} "
                    f"target={result['target']} sudo_used=false profile_data_touched=false"
                )
            return 0
        raise InstallError("unknown command")
    except InstallError as error:
        print(f"D6J_INSTALL_BLOCKED: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
