#!/usr/bin/env python3
"""Read-only verification for published Desktop Preview artifacts.

T02 gates may consume an already-published CI artifact instead of building a
new App/tarball locally. This module never builds, packages, signs, or writes
back to the supplied artifact directory: it verifies the tag/commit/version,
manifest, tar/.sha256, every manifest file hash, the arm64 GUI and bundled
sidecar, and extracts the verified archive into an isolated temporary work
directory for the caller.
"""
from __future__ import annotations

import hashlib
import json
import plistlib
import re
import stat
import struct
import tarfile
from dataclasses import dataclass
from pathlib import Path

APP_NAME = "ProxyBot.app"
APP_REL = APP_NAME
EXECUTABLE = "ProxyBot"
GUI_REL = f"{APP_NAME}/Contents/MacOS/{EXECUTABLE}"
SIDECAR_REL = f"{APP_NAME}/Contents/Resources/bin/proxybot"
SIDECAR_KIND = "bundled-lite-cli-sidecar"
EXPECTED_BUNDLE_ID = "com.proxybot.desktop"
REQUIRED_ENTRIES = (
    "LICENSE",
    "RELEASE-STATUS.txt",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_SBOM.cdx.json",
    f"{APP_NAME}/Contents/Info.plist",
    GUI_REL,
    SIDECAR_REL,
)
FORBIDDEN_MARKERS = (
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
)


class ReadOnlyArtifactError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ReadOnlyArtifactError(message)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def macho_info(path: Path, label: str) -> dict[str, object]:
    require(path.is_file(), f"{label} missing: {path}")
    require(not path.is_symlink(), f"{label} must not be a symlink")
    mode = path.stat().st_mode
    require(stat.S_ISREG(mode) and bool(mode & 0o111), f"{label} is not an executable regular file")
    data = path.read_bytes()[:32]
    require(len(data) >= 32, f"{label} too small for Mach-O")
    magic = struct.unpack_from("<I", data, 0)[0]
    cputype = struct.unpack_from("<II", data, 4)[0]
    filetype = struct.unpack_from("<I", data, 12)[0]
    require(magic == 0xFEEDFACF, f"{label} is not thin 64-bit little-endian Mach-O")
    require(cputype == 0x0100000C, f"{label} is not arm64")
    require(filetype == 2, f"{label} is not MH_EXECUTE")
    return {
        "magic": hex(magic),
        "cputype": hex(cputype),
        "filetype": filetype,
        "executable": True,
        "bytes": path.stat().st_size,
        "sha256": sha256_file(path),
    }


def add_artifact_args(parser) -> None:
    group = parser.add_argument_group("read-only published artifact mode (no packaging)")
    group.add_argument(
        "--artifact-dir",
        type=Path,
        help=(
            "published CI artifact directory containing the tar, its .sha256, "
            "release-manifest.json and RELEASE-STATUS.txt; verified read-only"
        ),
    )
    group.add_argument(
        "--artifact-tar",
        type=Path,
        help=(
            "published CI tarball path; sibling .sha256/manifest/status are "
            "verified read-only and the archive is extracted only to temp work"
        ),
    )


def resolve_gate_mode(parser, args) -> str:
    old_binary = args.desktop_binary is not None
    old_sidecar = args.gateway_host_program is not None
    new_dir = args.artifact_dir is not None
    new_tar = args.artifact_tar is not None
    if new_dir or new_tar:
        if old_binary or old_sidecar:
            parser.error(
                "--artifact-dir/--artifact-tar are mutually exclusive with "
                "--desktop-binary/--gateway-host-program"
            )
        if sum((new_dir, new_tar)) != 1:
            parser.error("pass exactly one of --artifact-dir or --artifact-tar")
        return "readonly"
    if not (old_binary and old_sidecar):
        parser.error(
            "either both --desktop-binary/--gateway-host-program (packaging mode) "
            "or one of --artifact-dir/--artifact-tar (read-only published artifact mode) is required"
        )
    return "package"


def _parse_preview_tag(tag: str) -> tuple[str, str]:
    match = re.fullmatch(r"desktop-v(\d+\.\d+\.\d+)-preview\.(\d+)", tag)
    require(match is not None, f"tag must be desktop-vX.Y.Z-preview.N, got {tag!r}")
    return match.group(1), str(int(match.group(2)))


def _validate_member_name(name: str) -> None:
    require(isinstance(name, str) and bool(name), "archive member has an empty name")
    require("\x00" not in name, f"archive member name contains NUL: {name!r}")
    require(
        not name.startswith("/")
        and "\\" not in name
        and "//" not in name
        and not name.endswith("/")
        and all(part not in ("", ".", "..") for part in name.split("/")),
        f"unsafe archive member path: {name!r}",
    )


def _require_artifact_file(path: Path, label: str) -> None:
    require(not path.is_symlink(), f"{label} must not be a symlink")
    require(path.is_file(), f"{label} missing: {path.name}")


@dataclass(frozen=True)
class ReadOnlyArtifact:
    artifact_dir: Path
    archive_path: Path
    manifest: dict
    extracted: Path
    host_member_mode: int
    desktop_info: dict[str, object]
    sidecar_info: dict[str, object]
    mode: str


def prepare_readonly_artifact(
    *,
    artifact_dir: Path | None,
    artifact_tar: Path | None,
    expected_tag: str,
    expected_commit: str,
    expected_version: str,
    out_dir: Path,
    work_dir: Path,
) -> ReadOnlyArtifact:
    require(bool(expected_version), "expected version is required")
    require(
        re.fullmatch(r"[0-9a-f]{40}", expected_commit) is not None,
        "expected commit must be a full 40-char SHA",
    )
    tag_version, preview_number = _parse_preview_tag(expected_tag)
    require(
        tag_version == expected_version,
        f"tag version {tag_version} differs from expected version {expected_version}",
    )
    require(
        (artifact_dir is not None) != (artifact_tar is not None),
        "pass exactly one of artifact_dir or artifact_tar",
    )

    if artifact_tar is not None:
        raw_tar = Path(artifact_tar)
        require(not raw_tar.is_symlink(), "artifact tar must not be a symlink")
        provided_tar = raw_tar.resolve(strict=True)
        art_dir = provided_tar.parent
        mode = "artifact-tar"
    else:
        raw_dir = Path(artifact_dir)
        require(not raw_dir.is_symlink(), "artifact dir must not be a symlink")
        art_dir = raw_dir.resolve(strict=True)
        provided_tar = None
        mode = "artifact-dir"
    require(art_dir.is_dir(), f"artifact dir missing: {art_dir}")

    out_resolved = Path(out_dir).resolve()
    work_resolved = Path(work_dir).resolve()
    require(
        out_resolved != art_dir
        and art_dir not in out_resolved.parents
        and out_resolved not in art_dir.parents,
        "evidence output dir must be isolated from the read-only artifact dir",
    )
    require(
        work_resolved != art_dir and art_dir not in work_resolved.parents,
        "temporary work dir must be isolated from the read-only artifact dir",
    )

    manifest_path = art_dir / "release-manifest.json"
    _require_artifact_file(manifest_path, "release-manifest.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    require(isinstance(manifest, dict), "release-manifest.json is not an object")
    release = manifest.get("release") or {}
    source = manifest.get("source") or {}
    require(release.get("tag") == expected_tag, "manifest release tag differs from expected tag")
    require(release.get("commit") == expected_commit, "manifest release commit differs from expected commit")
    require(release.get("version") == expected_version, "manifest release version differs from expected version")
    require(
        release.get("channel") == "preview" and release.get("preview") is True,
        "manifest release must be an explicit preview",
    )
    require(
        str(release.get("previewNumber")) == preview_number,
        "manifest previewNumber differs from tag",
    )
    require(
        source.get("tag") == expected_tag
        and source.get("version") == expected_version
        and source.get("commit") == expected_commit,
        "manifest source mapping differs from expected tag/version/commit",
    )
    require(source.get("desktopDirectory") == "desktop", "manifest source.desktopDirectory must be desktop")

    bundle = manifest.get("bundle") or {}
    require(
        bundle.get("app") == APP_NAME
        and bundle.get("bundleId") == EXPECTED_BUNDLE_ID
        and bundle.get("executable") == EXECUTABLE
        and bundle.get("version") == expected_version,
        "manifest bundle identity/version differs from Desktop contract",
    )
    host_meta = bundle.get("gatewayHostProgram")
    require(
        isinstance(host_meta, dict)
        and host_meta.get("path") == SIDECAR_REL
        and host_meta.get("kind") == SIDECAR_KIND
        and host_meta.get("executable") is True
        and isinstance(host_meta.get("bytes"), int)
        and host_meta["bytes"] > 0
        and isinstance(host_meta.get("sha256"), str)
        and re.fullmatch(r"[0-9a-f]{64}", host_meta["sha256"]) is not None,
        "manifest Gateway host sidecar metadata is missing or invalid",
    )

    archive_name_expected = f"proxybot-desktop-{expected_version}-preview-macos-arm64.tar.gz"
    archive_info = manifest.get("archive") or {}
    require(archive_info.get("name") == archive_name_expected, "manifest archive name differs from tag-derived expected")
    require(
        isinstance(archive_info.get("bytes"), int) and archive_info["bytes"] > 0,
        "manifest archive bytes invalid",
    )
    require(
        isinstance(archive_info.get("sha256"), str)
        and re.fullmatch(r"[0-9a-f]{64}", archive_info["sha256"]) is not None,
        "manifest archive sha256 invalid",
    )
    platforms = manifest.get("platforms") or {}
    macos = platforms.get("macos") or {}
    require(
        macos.get("arch") == "arm64"
        and macos.get("artifact") == archive_name_expected
        and macos.get("preview") is True
        and macos.get("signing") == "unsigned-preview-not-notarized",
        "manifest macOS platform mapping does not match unsigned arm64 Preview contract",
    )
    signing = manifest.get("signing") or {}
    require(
        signing.get("status") == "unsigned-preview-not-notarized"
        and signing.get("unsigned") is True
        and signing.get("adHocSigned") is True
        and signing.get("developerIdSigned") is False
        and signing.get("notarized") is False
        and signing.get("stapled") is False
        and signing.get("gatekeeper") is False
        and signing.get("evidence") is None,
        "manifest signing fields do not match unsigned Preview contract",
    )

    archive_path = art_dir / archive_name_expected
    _require_artifact_file(archive_path, f"archive {archive_name_expected}")
    if provided_tar is not None:
        require(
            provided_tar == archive_path.resolve(),
            f"--artifact-tar must be the manifest archive {archive_name_expected} in its artifact dir",
        )
    require(
        archive_path.stat().st_size == archive_info["bytes"],
        "archive size differs from manifest",
    )
    actual_archive_hash = sha256_file(archive_path)
    require(actual_archive_hash == archive_info["sha256"], "archive sha256 differs from manifest")

    checksum_path = art_dir / f"{archive_name_expected}.sha256"
    _require_artifact_file(checksum_path, f"checksum sidecar {checksum_path.name}")
    checksum_parts = checksum_path.read_text(encoding="utf-8").strip().split()
    require(
        len(checksum_parts) >= 2
        and checksum_parts[0] == actual_archive_hash
        and checksum_parts[1] == archive_name_expected,
        "archive checksum sidecar mismatch",
    )

    status_path = art_dir / "RELEASE-STATUS.txt"
    _require_artifact_file(status_path, "RELEASE-STATUS.txt")
    status_text = status_path.read_text(encoding="utf-8")
    require(
        "UNSIGNED PREVIEW" in status_text and "not a stable/GA release" in status_text,
        "RELEASE-STATUS.txt lacks unsigned/not-stable Preview labels",
    )
    for key, expected in (
        ("tag", expected_tag),
        ("version", expected_version),
        ("commit", expected_commit),
        ("channel", "preview"),
    ):
        found = re.search(rf"(?:^|\s){re.escape(key)}=([^\s]+)", status_text)
        require(
            found is not None and found.group(1) == expected,
            f"RELEASE-STATUS.txt {key} differs from expected",
        )

    records = manifest.get("files")
    require(isinstance(records, list) and bool(records), "manifest files list missing or empty")
    record_by_path: dict[str, dict] = {}
    for record in records:
        require(isinstance(record, dict), "manifest file record is not an object")
        rel = record.get("path")
        _validate_member_name(rel)
        require(
            isinstance(record.get("bytes"), int) and record["bytes"] >= 0,
            f"manifest file record has invalid bytes: {rel}",
        )
        require(
            isinstance(record.get("sha256"), str)
            and re.fullmatch(r"[0-9a-f]{64}", record["sha256"]) is not None,
            f"manifest file record has invalid sha256: {rel}",
        )
        require(rel not in record_by_path, f"manifest files list contains duplicate path: {rel}")
        record_by_path[rel] = record
    missing_required = sorted(name for name in REQUIRED_ENTRIES if name not in record_by_path)
    require(not missing_required, f"manifest files list missing required entries: {missing_required}")
    forbidden = sorted(
        path for path in record_by_path if any(marker in path for marker in FORBIDDEN_MARKERS)
    )
    require(not forbidden, f"manifest contains forbidden Lite/profile assets: {forbidden[:5]}")

    extracted = work_resolved / "extracted"
    require(not extracted.exists(), "temporary extracted dir already exists")
    host_member_mode = 0
    with tarfile.open(archive_path, "r:gz") as handle:
        member_by_name: dict[str, tarfile.TarInfo] = {}
        for member in handle.getmembers():
            _validate_member_name(member.name)
            require(member.isreg(), f"archive contains non-regular entry: {member.name}")
            require(member.name not in member_by_name, f"archive contains duplicate entry: {member.name}")
            member_by_name[member.name] = member
        archive_names = set(member_by_name)
        manifest_names = set(record_by_path)
        extra = sorted(archive_names - manifest_names)
        require(not extra, f"archive contains files not listed in manifest: {extra[:5]}")
        unlisted = sorted(manifest_names - archive_names)
        require(not unlisted, f"manifest files missing from archive: {unlisted[:5]}")
        host_member = member_by_name[SIDECAR_REL]
        require(bool(host_member.mode & 0o111), "archive bundled sidecar lost executable mode")
        host_member_mode = host_member.mode
        extracted.mkdir(parents=True, exist_ok=False)
        handle.extractall(extracted, filter="data")
    require(
        sha256_file(archive_path) == actual_archive_hash,
        "archive changed during read-only extraction",
    )

    for rel, record in record_by_path.items():
        path = extracted / rel
        require(path.is_file() and not path.is_symlink(), f"manifest file missing from extraction: {rel}")
        require(path.stat().st_size == record["bytes"], f"manifest file bytes mismatch: {rel}")
        require(sha256_file(path) == record["sha256"], f"manifest file checksum mismatch: {rel}")

    info_path = extracted / APP_NAME / "Contents/Info.plist"
    info = plistlib.loads(info_path.read_bytes())
    require(info.get("CFBundleIdentifier") == EXPECTED_BUNDLE_ID, "bundle id differs from Desktop contract")
    require(
        info.get("CFBundleShortVersionString") == expected_version
        and info.get("CFBundleVersion") == expected_version,
        "bundle version differs from expected version",
    )
    require(info.get("CFBundleExecutable") == EXECUTABLE, "bundle executable name mismatch")

    desktop_info = macho_info(extracted / GUI_REL, "GUI arm64 binary")
    sidecar_info = macho_info(extracted / SIDECAR_REL, "bundled sidecar")
    require(
        sidecar_info["sha256"] == host_meta["sha256"] and sidecar_info["bytes"] == host_meta["bytes"],
        "bundled sidecar hash/bytes differs from manifest",
    )
    require(
        desktop_info["sha256"] == record_by_path[GUI_REL]["sha256"]
        and desktop_info["bytes"] == record_by_path[GUI_REL]["bytes"],
        "GUI binary hash/bytes differs from manifest",
    )
    host_record = record_by_path[SIDECAR_REL]
    require(
        host_record["sha256"] == host_meta["sha256"] and host_record["bytes"] == host_meta["bytes"],
        "manifest sidecar record differs from bundle gatewayHostProgram",
    )
    require(
        (extracted / SIDECAR_REL).stat().st_mode & stat.S_IXUSR,
        "extracted bundled sidecar is not executable",
    )

    return ReadOnlyArtifact(
        artifact_dir=art_dir,
        archive_path=archive_path,
        manifest=manifest,
        extracted=extracted,
        host_member_mode=host_member_mode,
        desktop_info=desktop_info,
        sidecar_info=sidecar_info,
        mode=mode,
    )
