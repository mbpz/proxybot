#!/usr/bin/env python3
"""D6-H ProxyBot app icon provenance, regeneration and read-only ICNS validation.

Canonical source: desktop/assets/ProxyBot.svg (project-owned cyber-neon design
recovered from ProxyBot git history commit 819ec87518261b79835a2f607935d5268203f72e
at icons/icon.svg). Generated artifact: desktop/assets/ProxyBot.icns, built with
native macOS sips + iconutil. No iconset directory or absolute path is committed.

Usage:
  python3 desktop/scripts/d6h-app-icon.py --check [--json-out PATH]
  python3 desktop/scripts/d6h-app-icon.py --regenerate [--icon PATH] [--source PATH]

`--check` is read-only: it verifies the source SHA/provenance, ICNS magic and
declared length, chunk structure/required representative chunk types, `file`,
`iconutil -c iconset` extraction in a temporary directory and `sips` pixel
dimensions for 16/32/64/128/256/512/1024 and @2x items. It never edits the repo.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ASSETS = ROOT / "desktop/assets"
DEFAULT_SOURCE = ASSETS / "ProxyBot.svg"
DEFAULT_ICON = ASSETS / "ProxyBot.icns"
SOURCE_COMMIT = "819ec87518261b79835a2f607935d5268203f72e"
SOURCE_REPO_PATH = "icons/icon.svg"
SOURCE_SHA256 = "c4e4163ff27bd2a9f9b624e1a9b1897d09a51eee1ab6c47968948665890e2fa0"
SPEC_PATH = "docs/history/superpowers/specs/2026-05-14-proxybot-update-icon-design.md"
LEGACY_ICON_COMMIT = "692c6c2f5404f1e16200ecf38f8f589d3238de30"
LEGACY_ICON_PATH = "src-tauri/icons/icon.icns"

# iconutil/iconset members required by D6-H2 (logical size and pixel dimensions).
ICONSET_MEMBERS = [
    ("icon_16x16.png", 16, 16, "16x16"),
    ("icon_16x16@2x.png", 32, 32, "16x16@2x"),
    ("icon_32x32.png", 32, 32, "32x32"),
    ("icon_32x32@2x.png", 64, 64, "32x32@2x"),
    ("icon_128x128.png", 128, 128, "128x128"),
    ("icon_128x128@2x.png", 256, 256, "128x128@2x"),
    ("icon_256x256.png", 256, 256, "256x256"),
    ("icon_256x256@2x.png", 512, 512, "256x256@2x"),
    ("icon_512x512.png", 512, 512, "512x512"),
    ("icon_512x512@2x.png", 1024, 1024, "512x512@2x"),
]
# ICNS chunk types that carry each representative size (legacy raw 16/32 or PNG).
REPRESENTATIVE_TYPES = {
    "16": {"icp4", "ic04"},
    "32": {"icp5", "ic05"},
    "64": {"icp6", "ic12"},
    "128": {"ic07"},
    "256": {"ic08", "ic13"},
    "512": {"ic09", "ic14"},
    "1024": {"ic10"},
}
# @2x / Retina chunk types emitted by iconutil for the 10-member iconset.
RETINA_TYPES = {"ic11", "ic12", "ic13", "ic14", "ic10"}


class IconError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise IconError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def run(cmd: list[str], timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
        timeout=timeout, check=False,
    )


def verify_source(source: Path) -> dict:
    require(source.is_file(), f"icon source SVG missing: {source}")
    data = source.read_bytes()
    digest = sha256_bytes(data)
    require(digest == SOURCE_SHA256,
            f"icon source SVG SHA-256 {digest} differs from audited project-owned source {SOURCE_SHA256}")
    require(b"<svg" in data and b"</svg>" in data, "icon source is not an SVG")
    git_proc = run(["git", "-C", str(ROOT), "show", f"{SOURCE_COMMIT}:{SOURCE_REPO_PATH}"])
    git_match = (
        git_proc.returncode == 0
        and sha256_bytes(git_proc.stdout.encode("utf-8")) == digest
    )
    spec_proc = run(["git", "-C", str(ROOT), "cat-file", "-e", f"HEAD:{SPEC_PATH}"])
    return {
        "path": "desktop/assets/ProxyBot.svg",
        "sha256": digest,
        "bytes": len(data),
        "sourceCommit": SOURCE_COMMIT,
        "sourceRepoPath": SOURCE_REPO_PATH,
        "sourceCommitBlobMatches": git_match,
        "designSpec": SPEC_PATH,
        "designSpecPresent": spec_proc.returncode == 0,
        "license": "MIT (repository LICENSE, Copyright (c) 2024-2026 ProxyBot Contributors)",
        "projectOwned": True,
    }


def parse_icns(data: bytes, label: str) -> dict:
    require(bool(data), f"{label}: empty ICNS file")
    require(len(data) >= 8, f"{label}: truncated ICNS header")
    require(data[:4] == b"icns", f"{label}: wrong ICNS magic {data[:4]!r} (expected b'icns')")
    declared = struct.unpack(">I", data[4:8])[0]
    require(declared >= 8, f"{label}: invalid declared ICNS length {declared}")
    require(declared == len(data),
            f"{label}: declared ICNS length {declared} != actual {len(data)} (truncated/trailing data)")
    chunks = []
    off = 8
    while off < len(data):
        require(off + 8 <= len(data), f"{label}: truncated ICNS chunk header at offset {off}")
        chunk_type_bytes = data[off:off + 4]
        chunk_len = struct.unpack(">I", data[off + 4:off + 8])[0]
        require(all(32 <= b < 127 for b in chunk_type_bytes),
                f"{label}: invalid chunk type bytes at offset {off}: {chunk_type_bytes!r}")
        require(chunk_len >= 8, f"{label}: invalid chunk length {chunk_len} for {chunk_type_bytes!r}")
        require(off + chunk_len <= len(data),
                f"{label}: truncated ICNS chunk {chunk_type_bytes!r} at offset {off}")
        payload = data[off + 8:off + chunk_len]
        require(bool(payload), f"{label}: empty ICNS chunk payload {chunk_type_bytes!r}")
        chunks.append({
            "type": chunk_type_bytes.decode("ascii"),
            "bytes": chunk_len,
            "payloadBytes": len(payload),
            "payloadMagic": "png" if payload[:8] == b"\x89PNG\r\n\x1a\n" else "raw/other",
        })
        off += chunk_len
    require(off == len(data), f"{label}: trailing bytes after ICNS chunks")
    require(bool(chunks), f"{label}: no ICNS chunks")
    types = {chunk["type"] for chunk in chunks}
    for size, allowed in REPRESENTATIVE_TYPES.items():
        require(bool(types & allowed),
                f"{label}: missing representative ICNS size {size} (accepted chunks {sorted(allowed)})")
    retina = sorted(types & RETINA_TYPES)
    require(len(retina) >= 4,
            f"{label}: missing Retina/@2x representative ICNS chunks (found {retina})")
    return {"chunks": chunks, "types": sorted(types), "retinaTypes": retina}


def sips_dimensions(path: Path) -> tuple[int, int]:
    proc = run(["sips", "-g", "pixelWidth", "-g", "pixelHeight", str(path)])
    require(proc.returncode == 0, f"sips failed for {path.name}: {proc.stderr.strip()}")
    width = height = None
    for line in proc.stdout.splitlines():
        parts = line.strip().split(":", 1)
        if len(parts) != 2:
            continue
        key, value = parts[0].strip(), parts[1].strip()
        if key == "pixelWidth":
            width = int(value)
        elif key == "pixelHeight":
            height = int(value)
    require(width is not None and height is not None,
            f"sips did not report dimensions for {path.name}: {proc.stdout}")
    return width, height


def validate_icon(icon: Path) -> dict:
    require(icon.is_file(), f"ProxyBot ICNS icon missing: {icon}")
    data = icon.read_bytes()
    digest = sha256_bytes(data)
    parsed = parse_icns(data, "ProxyBot.icns")
    display_path = "desktop/assets/ProxyBot.icns" if icon.resolve() == DEFAULT_ICON.resolve() else icon.name
    file_proc = run(["file", "-b", str(icon)])
    require(file_proc.returncode == 0 and "Mac OS X icon" in file_proc.stdout,
            f"file did not identify a Mac OS X icon: {file_proc.stdout.strip()}")
    require(str(len(data)) in file_proc.stdout or "bytes" in file_proc.stdout,
            f"file output missing icon size context: {file_proc.stdout.strip()}")
    file_output = file_proc.stdout.strip()
    # sips may not report pixel dimensions for a composite ICNS; iconutil proof below is authoritative.
    extracted = {}
    tmp = Path(tempfile.mkdtemp(prefix="d6h-icon-validate-"))
    try:
        iconset = tmp / "ProxyBot.iconset"
        proc = run(["iconutil", "-c", "iconset", str(icon), "-o", str(iconset)])
        require(proc.returncode == 0,
                f"iconutil -c iconset failed (non-empty/parseable ICNS required): {proc.stderr.strip()} {proc.stdout.strip()}")
        require(iconset.is_dir(), "iconutil did not create the temporary iconset")
        present = sorted(path.name for path in iconset.iterdir() if path.is_file())
        for name, width, height, label in ICONSET_MEMBERS:
            path = iconset / name
            require(path.is_file(), f"iconutil iconset missing {name} ({label})")
            require(path.stat().st_size > 0, f"iconutil extracted an empty {name}")
            width_actual, height_actual = sips_dimensions(path)
            require((width_actual, height_actual) == (width, height),
                    f"{name} dimensions {width_actual}x{height_actual} != expected {width}x{height}")
            file_proc = run(["file", str(path)])
            require(file_proc.returncode == 0 and "PNG image data" in file_proc.stdout,
                    f"iconutil extracted non-PNG {name}: {file_proc.stdout.strip()}")
            extracted[label] = {
                "file": name,
                "pixels": [width_actual, height_actual],
                "bytes": path.stat().st_size,
                "sha256": sha256_file(path),
            }
        extra = sorted(set(present) - {name for name, _, _, _ in ICONSET_MEMBERS})
        if extra:
            extracted["_extraFiles"] = extra
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return {
        "path": display_path,
        "sha256": digest,
        "bytes": len(data),
        "magic": "icns",
        "declaredLength": struct.unpack(">I", data[4:8])[0],
        "chunks": parsed["chunks"],
        "chunkTypes": parsed["types"],
        "retinaTypes": parsed["retinaTypes"],
        "fileOutput": file_output,
        "fileTool": f"file -b {display_path}: {file_output}",
        "iconutilExtracted": extracted,
        "requiredSizesVerified": [label for _, _, _, label in ICONSET_MEMBERS],
        "nonEmptyParseable": True,
        "iconsetCommitted": False,
    }


def validate_asset_directory() -> None:
    if not ASSETS.is_dir():
        return
    iconsets = [path for path in ASSETS.rglob("*.iconset") if path.is_dir()]
    require(not iconsets, f"iconset directories must not be committed under desktop/assets: {iconsets}")
    for path in ASSETS.rglob("*"):
        if path.is_file() and path.suffix in {".png", ".tiff", ".jpg"} and "test" not in path.name.lower():
            # Only the SVG source, generated ICNS and provenance README are committed.
            require(path.name in {"ProxyBot.icns", "ProxyBot.svg", "README.md"},
                    f"unexpected generated/raster icon file committed under desktop/assets: {path.name}")


def regenerate(source: Path, icon: Path) -> dict:
    source_info = verify_source(source)
    validate_asset_directory()
    tmp = Path(tempfile.mkdtemp(prefix="d6h-icon-regen-"))
    try:
        master = tmp / "master-1024.png"
        proc = run(["sips", "-s", "format", "png", str(source), "--out", str(master)])
        require(proc.returncode == 0 and master.is_file(),
                f"sips SVG rasterization failed: {proc.stderr.strip()} {proc.stdout.strip()}")
        require(sips_dimensions(master) == (1024, 1024), "rasterized icon is not 1024x1024")
        iconset = tmp / "ProxyBot.iconset"
        iconset.mkdir()
        for name, width, height, _label in ICONSET_MEMBERS:
            if (width, height) == (1024, 1024):
                shutil.copyfile(master, iconset / name)
            else:
                res = run(["sips", "-z", str(width), str(height), str(master), "--out", str(iconset / name)])
                require(res.returncode == 0 and (iconset / name).is_file(),
                        f"sips resize {name} failed: {res.stderr.strip()}")
        icon.parent.mkdir(parents=True, exist_ok=True)
        proc = run(["iconutil", "-c", "icns", str(iconset), "-o", str(icon)])
        require(proc.returncode == 0 and icon.is_file(),
                f"iconutil -c icns failed: {proc.stderr.strip()} {proc.stdout.strip()}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    validation = validate_icon(icon)
    return {"source": source_info, "icon": validation}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="read-only validation (default)")
    parser.add_argument("--regenerate", action="store_true", help="regenerate desktop/assets/ProxyBot.icns from SVG via temp iconset")
    parser.add_argument("--source", type=Path, default=DEFAULT_SOURCE)
    parser.add_argument("--icon", type=Path, default=DEFAULT_ICON)
    parser.add_argument("--json-out", type=Path, help="optional path to write validation JSON")
    args = parser.parse_args()
    try:
        validate_asset_directory()
        if args.regenerate:
            result = regenerate(args.source, args.icon)
        else:
            result = {"source": verify_source(args.source), "icon": validate_icon(args.icon)}
        require(result["source"]["sourceCommitBlobMatches"],
                "icon source SVG does not match the audited git-history blob; refusing unowned/third-party replacement")
        require(not any("iconset" in path.name.lower() for path in ASSETS.iterdir()),
                "iconset directories must not be committed")
        result["status"] = "D6H_APP_ICON_OK"
        if args.json_out:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
                                     encoding="utf-8")
        icon = result["icon"]
        print(
            "D6H_APP_ICON_OK "
            f"source_sha256={result['source']['sha256']} source_commit={result['source']['sourceCommit']} "
            f"icon_sha256={icon['sha256']} bytes={icon['bytes']} chunks={len(icon['chunks'])} "
            f"sizes={','.join(icon['requiredSizesVerified'])}"
        )
        return 0
    except IconError as error:
        print(f"D6H_APP_ICON_BLOCKED: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
