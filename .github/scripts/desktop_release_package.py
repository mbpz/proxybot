#!/usr/bin/env python3
"""Desktop Preview bundle/archive/checksum/manifest packager and fail-closed verifier.

This is a deterministic Preview release skeleton:
- packages an already-built arm64 Mach-O desktop binary into a ProxyBot.app bundle;
- includes LICENSE, desktop THIRD_PARTY_NOTICES.md, the pinned Rune/Inter/Plex
  license files, the deterministic desktop inventory and CycloneDX SBOM, and
  the project-owned ProxyBot.icns app icon with CFBundleIconFile/CFBundleIconName;
- refuses to write into Lite (`minimal/`) or existing desktop artifact directories;
- writes an unsigned Preview manifest with explicit preview/unsigned/not-notarized
  flags only; stable packaging/verification and stable-gate are unconditionally
  blocked until a real signing/notarization/Gatekeeper chain exists (no JSON
  evidence bypass or self-attested PASS);
- `verify` rejects missing licenses/SBOM, tampered checksums/files, wrong bundle
  id/version/architecture, archive entries outside the manifest, links/non-regular
  entries/duplicates/path traversal, and unsigned/preview artifacts claimed as
  stable.

No network, notarization, stapling or Gatekeeper acceptance is claimed. macOS
Preview packaging applies a credential-free ad-hoc bundle signature so the
download is structurally valid; this is not Developer ID signing.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import importlib.util
import json
import os
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

from desktop_release_inventory import LicenseError, verify_bundle_integrity

REPO = Path(__file__).resolve().parents[2]
DESKTOP = REPO / "desktop"
LOCK_FILE = DESKTOP / "Cargo.lock"
EXPECTED_BUNDLE_ID = "com.proxybot.desktop"
APP_NAME = "ProxyBot"
EXECUTABLE = "ProxyBot"
ICON_SOURCE = DESKTOP / "assets" / "ProxyBot.icns"
ICON_RESOURCE_NAME = "ProxyBot.icns"
ICON_NAME = "ProxyBot"
ICON_BUNDLE_PATH = f"{APP_NAME}.app/Contents/Resources/{ICON_RESOURCE_NAME}"
GATEWAY_HOST_BUNDLE_PATH = f"{APP_NAME}.app/Contents/Resources/bin/proxybot"
GATEWAY_HOST_KIND = "bundled-lite-cli-sidecar"
GATEWAY_HOST_FIXTURE_KIND = "contract-test-only-fixture"
SINGBOX_BUNDLE_PATH = f"{APP_NAME}.app/Contents/Resources/bin/sing-box"
SINGBOX_KIND = "bundled-sing-box-runtime"
SINGBOX_SOURCE_ARCHIVE_KIND = "bundled-sing-box-source"
SINGBOX_FIXTURE_KIND = "contract-test-only-fixture"
HELPER_LABEL = "com.proxybot.desktop.helper"
HELPER_PLIST_NAME = "com.proxybot.desktop.helper.plist"
HELPER_PROGRAM_RELATIVE = "Contents/Library/HelperTools/ProxyBotHelper"
HELPER_PLIST_RELATIVE = f"Contents/Library/LaunchDaemons/{HELPER_PLIST_NAME}"
HELPER_BUNDLE_PATH = f"{APP_NAME}.app/{HELPER_PROGRAM_RELATIVE}"
HELPER_PLIST_BUNDLE_PATH = f"{APP_NAME}.app/{HELPER_PLIST_RELATIVE}"
HELPER_KIND = "bundled-privileged-helper"
HELPER_FIXTURE_KIND = "contract-test-only-fixture"
HELPER_LOG_PATH = "/Library/Logs/ProxyBot/helper.log"
RUNTIME_PIN_PATH = DESKTOP / "runtime" / "bundled-runtime.pin.json"
RUNTIME_MANIFEST_RESOURCE_PATH = "runtime/bundled-runtime.manifest.json"
RUNTIME_MANIFEST_BUNDLE_PATH = f"{APP_NAME}.app/Contents/Resources/{RUNTIME_MANIFEST_RESOURCE_PATH}"
RUNTIME_LICENSE_FILES = [
    "licenses/SING-BOX-GPL-3.0.txt",
    "licenses/SING-BOX-SOURCE-OFFER.md",
    "licenses/SING-BOX-NOTICES.md",
]


def _load_bundled_runtime_module():
    script = REPO / "desktop" / "scripts" / "check_bundled_runtime.py"
    spec = importlib.util.spec_from_file_location("check_bundled_runtime", script)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


BUNDLED_RUNTIME = _load_bundled_runtime_module()
ICNS_REPRESENTATIVE_TYPES = {
    "16": {"icp4", "ic04"},
    "32": {"icp5", "ic05"},
    "64": {"icp6", "ic12"},
    "128": {"ic07"},
    "256": {"ic08", "ic13"},
    "512": {"ic09", "ic14"},
    "1024": {"ic10"},
}
TAG_RE = re.compile(r"^desktop-v([0-9]+\.[0-9]+\.[0-9]+)(?:-preview\.([1-9][0-9]*))?$")
REQUIRED_TOP_LEVEL = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "RELEASE-STATUS.txt",
    "licenses/RUNE-LICENSE.txt",
    "licenses/RUNE-THIRD_PARTY_NOTICES.md",
    "licenses/Inter-LICENSE.txt",
    "licenses/IBMPlexMono-LICENSE.txt",
    "licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
    "licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
    *RUNTIME_LICENSE_FILES,
]
REQUIRED_APP = [
    f"{APP_NAME}.app/Contents/Info.plist",
    f"{APP_NAME}.app/Contents/MacOS/{EXECUTABLE}",
    f"{APP_NAME}.app/Contents/_CodeSignature/CodeResources",
    GATEWAY_HOST_BUNDLE_PATH,
    HELPER_BUNDLE_PATH,
    HELPER_PLIST_BUNDLE_PATH,
    f"{APP_NAME}.app/Contents/Resources/LICENSE",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_NOTICES.md",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_LICENSES.md",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_INVENTORY.json",
    f"{APP_NAME}.app/Contents/Resources/THIRD_PARTY_SBOM.cdx.json",
    ICON_BUNDLE_PATH,
    SINGBOX_BUNDLE_PATH,
    RUNTIME_MANIFEST_BUNDLE_PATH,
    *[f"{APP_NAME}.app/Contents/Resources/{rel}" for rel in RUNTIME_LICENSE_FILES],
]


def fail(message: str) -> None:
    print(f"DESKTOP_RELEASE_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def allowed_gateway_host_kinds() -> set[str]:
    kinds = {GATEWAY_HOST_KIND}
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        kinds.add(GATEWAY_HOST_FIXTURE_KIND)
    return kinds


def allowed_singbox_kinds() -> set[str]:
    kinds = {SINGBOX_KIND}
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        kinds.add(SINGBOX_FIXTURE_KIND)
    return kinds


def allowed_helper_kinds() -> set[str]:
    kinds = {HELPER_KIND}
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        kinds.add(HELPER_FIXTURE_KIND)
    return kinds


def allowed_source_archive_kinds() -> set[str]:
    kinds = {SINGBOX_SOURCE_ARCHIVE_KIND}
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        kinds.add(SINGBOX_FIXTURE_KIND)
    return kinds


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


def load_runtime_pin() -> dict:
    try:
        return BUNDLED_RUNTIME.load_pin(RUNTIME_PIN_PATH)
    except BUNDLED_RUNTIME.BundledRuntimeError as error:
        fail(f"bundled runtime pin invalid: {error}")
    raise AssertionError("unreachable")


def runtime_pin_components(pin: dict) -> dict[str, dict]:
    return {component["name"]: component for component in pin["components"]}


def adhoc_sign_preview_bundle(app: Path) -> str:
    """Apply a credential-free ad-hoc bundle signature; never claim Apple trust."""
    codesign_path = Path("/usr/bin/codesign")
    if os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        sigdir = app / "Contents/_CodeSignature"
        sigdir.mkdir(parents=True, exist_ok=True)
        (sigdir / "CodeResources").write_text(
            "contract-test-only ad-hoc CodeResources fixture; not a release signature\n",
            encoding="utf-8",
        )
        return "contract-test-only-ad-hoc-fixture"
    if sys.platform == "darwin":
        if not codesign_path.is_file():
            fail("macOS Preview requires /usr/bin/codesign for ad-hoc bundle signing")
        sign = subprocess.run(
            [str(codesign_path), "--force", "--deep", "--sign", "-", "--identifier", EXPECTED_BUNDLE_ID,
             "--timestamp=none", str(app)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
        )
        if sign.returncode != 0:
            fail(f"ad-hoc codesign failed: {(sign.stderr or sign.stdout).strip()[-500:]}")
        verify = subprocess.run(
            [str(codesign_path), "--verify", "--deep", "--strict", "--verbose=2", str(app)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
        )
        if verify.returncode != 0:
            fail(f"ad-hoc codesign verification failed: {(verify.stderr or verify.stdout).strip()[-500:]}")
        inspect = subprocess.run(
            [str(codesign_path), "-d", "--verbose=4", str(app)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
        )
        inspect_text = (inspect.stdout or "") + (inspect.stderr or "")
        required = (f"Identifier={EXPECTED_BUNDLE_ID}", "Signature=adhoc", "TeamIdentifier=not set")
        if inspect.returncode != 0 or any(value not in inspect_text for value in required):
            fail("ad-hoc codesign inspect output does not match the Preview bundle identity")
        return "adhoc-bundle-signed-not-developer-id-not-notarized"
    # Production release packaging only runs on macOS. Ubuntu contract tests set
    # D6H_ALLOW_FAKE_ADHOC explicitly above.
    fail("ad-hoc bundle signing requires macOS /usr/bin/codesign; fake mode is contract-test only")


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


def validate_macho_arm64(path: Path, label: str = "desktop binary") -> None:
    """Require a real thin 64-bit little-endian arm64 Mach-O executable.

    A shell script, x86_64 Mach-O, fat/universal archive or malformed file is
    rejected. The test suite uses a minimal synthetic header fixture; this
    check is deliberately about architecture/format, not runtime execution.
    """
    if not path.is_file():
        fail(f"{label} is not a regular file: {path}")
    st = path.stat()
    if not stat.S_ISREG(st.st_mode):
        fail(f"{label} is not a regular file: {path}")
    if not (st.st_mode & 0o111):
        fail(f"{label} must have an executable mode bit")
    with path.open("rb") as handle:
        data = handle.read(32)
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


def validate_inventory_against_lock(inventory: dict, sbom: dict) -> None:
    """Derive package/component/license counts from current inputs, never constants."""
    import tomllib

    with (DESKTOP / "Cargo.toml").open("rb") as handle:
        manifest = tomllib.load(handle)
    with LOCK_FILE.open("rb") as handle:
        lock = tomllib.load(handle)
    packages = lock.get("package") or []
    package_name = (manifest.get("package") or {}).get("name")
    root_packages = [p for p in packages if p.get("name") == package_name]
    if len(root_packages) != 1:
        fail(f"desktop/Cargo.lock must contain exactly one {package_name} package")
    expected = {
        "lock_packages": len(packages),
        "rune_git_packages": len(
            [
                p
                for p in packages
                if str(p.get("source", "")).startswith("git+")
            ]
        ),
        "registry_packages": len(
            [p for p in packages if str(p.get("source", "")).startswith("registry+")]
        ),
        "workspace_packages": len([p for p in packages if not p.get("source")]),
    }
    component_keys = {
        (p.get("name"), p.get("version"))
        for p in packages
        if p.get("name") != package_name
    }
    expected["sbom_components"] = len(component_keys)
    summary = inventory.get("summary") or {}
    for key, value in expected.items():
        if summary.get(key) != value:
            fail(
                f"desktop inventory {key}={summary.get(key)!r} differs from "
                f"Cargo.lock-derived expected {value}"
            )
    unknown_entries = inventory.get("unknowns") or []
    if summary.get("unknown_license_packages") != len(unknown_entries):
        fail("desktop inventory unknown_license_packages differs from unknowns list")
    if summary.get("unknown_registry_packages") != sum(
        1 for item in unknown_entries if item.get("kind") == "registry"
    ):
        fail("desktop inventory unknown_registry_packages differs from unknowns list")
    if summary.get("unknown_rune_packages") != sum(
        1 for item in unknown_entries if item.get("kind") == "rune"
    ):
        fail("desktop inventory unknown_rune_packages differs from unknowns list")
    inventory_keys = sorted(
        (p.get("name"), p.get("version"), p.get("source") or "")
        for p in (inventory.get("packages") or [])
    )
    lock_keys = sorted(
        (p.get("name"), p.get("version"), p.get("source") or "") for p in packages
    )
    if inventory_keys != lock_keys:
        fail("desktop inventory package set does not match current desktop/Cargo.lock")
    sbom_keys = {
        (c.get("name"), c.get("version"))
        for c in (sbom.get("components") or [])
    }
    if sbom_keys != component_keys:
        fail("desktop SBOM components do not match current desktop/Cargo.lock")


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
    if inventory.get("scope", {}).get("version") != version:
        fail("desktop inventory version differs from package version")
    if inventory.get("scope", {}).get("lockfile_sha256") != sha256_file(DESKTOP / "Cargo.lock"):
        fail("desktop inventory lockfile hash is stale")
    if sbom.get("bomFormat") != "CycloneDX" or sbom.get("specVersion") != "1.5":
        fail("desktop SBOM is not CycloneDX 1.5")
    if sbom.get("metadata", {}).get("component", {}).get("version") != version:
        fail("desktop SBOM component version differs from package version")
    validate_inventory_against_lock(inventory, sbom)
    for item in inventory.get("licenses") or []:
        rel = item.get("file")
        if not isinstance(rel, str):
            fail("desktop inventory contains an invalid license file record")
        path = REPO / rel
        if not path.is_file() or sha256_file(path) != item.get("sha256"):
            fail(f"desktop inventory license file hash is stale: {rel}")
    try:
        verify_bundle_integrity(inventory_dir, inventory)
    except LicenseError as error:
        fail(f"desktop license/notice bundle integrity check failed: {error}")
    return inventory, sbom, inv_bytes, sbom_bytes


def signing_evidence(path: str | None, version: str, channel: str) -> dict | None:
    if channel == "preview":
        if path:
            fail("preview must not be passed signing evidence; preview is explicitly unsigned")
        return None
    fail(
        "STABLE_GATE_BLOCKED: real Developer ID/hardened-runtime/notarization/"
        "stapling/Gatekeeper signing chain is not implemented; no evidence JSON "
        "or self-attested receipt is accepted for stable"
    )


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
                    info.mode = (
                        0o755
                        if name
                        in {
                            f"{APP_NAME}.app/Contents/MacOS/{EXECUTABLE}",
                            GATEWAY_HOST_BUNDLE_PATH,
                            SINGBOX_BUNDLE_PATH,
                            HELPER_BUNDLE_PATH,
                        }
                        else 0o644
                    )
                    tar.addfile(info, __import__("io").BytesIO(data))


def validate_icns_bytes(data: bytes, label: str = "ProxyBot.icns") -> dict:
    """Validate a real non-empty/parseable ICNS with required representative sizes."""
    if not data:
        fail(f"{label}: empty ICNS app icon")
    if len(data) < 8:
        fail(f"{label}: truncated ICNS app icon header")
    if data[:4] != b"icns":
        fail(f"{label}: wrong ICNS app icon magic {data[:4]!r}; expected b'icns'")
    declared = struct.unpack(">I", data[4:8])[0]
    if declared != len(data):
        fail(f"{label}: truncated/trailing ICNS app icon (declared {declared} != actual {len(data)})")
    if declared < 8:
        fail(f"{label}: invalid ICNS app icon declared length {declared}")
    chunks = []
    off = 8
    while off < len(data):
        if off + 8 > len(data):
            fail(f"{label}: truncated ICNS app icon chunk header at offset {off}")
        chunk_type = data[off:off + 4]
        chunk_len = struct.unpack(">I", data[off + 4:off + 8])[0]
        if chunk_len < 8 or off + chunk_len > len(data):
            fail(f"{label}: truncated ICNS app icon chunk {chunk_type!r} at offset {off}")
        payload = data[off + 8:off + chunk_len]
        if not payload:
            fail(f"{label}: empty ICNS app icon chunk {chunk_type!r}")
        chunks.append({"type": chunk_type.decode("ascii", errors="replace"), "bytes": chunk_len})
        off += chunk_len
    if off != len(data) or not chunks:
        fail(f"{label}: malformed ICNS app icon chunk table")
    types = {chunk["type"] for chunk in chunks}
    for size, allowed in sorted(ICNS_REPRESENTATIVE_TYPES.items()):
        if not (types & allowed):
            fail(
                f"{label}: incomplete ICNS app icon: missing representative size {size} "
                f"(accepted chunks {sorted(allowed)})"
            )
    return {
        "sha256": sha256_bytes(data),
        "bytes": len(data),
        "chunkCount": len(chunks),
        "chunkTypes": sorted(types),
    }


def load_icon_source(path: Path | None = None) -> tuple[Path, bytes, dict]:
    source = path if path is not None else ICON_SOURCE
    if not source.is_file():
        fail(f"app icon missing: {source}")
    data = source.read_bytes()
    info = validate_icns_bytes(data, source.name)
    return source, data, info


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
    if args.channel != "preview":
        fail(
            "STABLE_GATE_BLOCKED: real signing/notarization chain is not implemented; "
            "stable packaging is disabled and self-attested evidence is never accepted"
        )
    binary = Path(args.binary)
    if not binary.is_file():
        fail(f"binary not found: {binary}")
    validate_macho_arm64(binary)
    output = Path(args.output_dir).resolve()
    for forbidden in (REPO / "minimal", REPO / "desktop/artifacts", REPO / "crates"):
        if output == forbidden or forbidden in output.parents:
            fail(f"refusing to write Desktop release output under {forbidden.relative_to(REPO)} (Lite/historical artifact overwrite guard)")
    if output.exists() and any(output.iterdir()):
        fail(f"output directory must be empty/new: {output}")
    inventory, sbom, inv_bytes, sbom_bytes = load_inventory(Path(args.inventory_dir), args.version)
    icon_source, icon_bytes, icon_info = load_icon_source()
    evidence = signing_evidence(args.signing_evidence, args.version, args.channel)
    runtime_pin = load_runtime_pin()
    fake_mode = os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1"
    runtime_manifest_arg = getattr(args, "runtime_manifest", None)
    singbox_arg = getattr(args, "singbox_program", None)
    source_archive_arg = getattr(args, "singbox_source_archive", None)
    output.mkdir(parents=True, exist_ok=True)

    app = output / f"{APP_NAME}.app"
    resources = app / "Contents/Resources"
    (app / "Contents/MacOS").mkdir(parents=True, exist_ok=True)
    resources.mkdir(parents=True, exist_ok=True)
    copy_file(binary, app / "Contents/MacOS" / EXECUTABLE, mode=0o755)
    copy_file(icon_source, resources / ICON_RESOURCE_NAME, mode=0o644)
    gateway_host_arg = getattr(args, "gateway_host_program", None)
    gateway_host_bundle = output / GATEWAY_HOST_BUNDLE_PATH
    gateway_host_bundle.parent.mkdir(parents=True, exist_ok=True)
    if gateway_host_arg:
        gateway_host_source = Path(gateway_host_arg)
        if not gateway_host_source.is_file():
            fail(f"Gateway host sidecar program not found: {gateway_host_source}")
        validate_macho_arm64(gateway_host_source, "Gateway host sidecar")
        copy_file(gateway_host_source, gateway_host_bundle, mode=0o755)
        gateway_host_kind = GATEWAY_HOST_KIND
    elif os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1":
        gateway_host_bundle.write_text(
            "contract-test-only bundled Gateway host sidecar fixture\n",
            encoding="utf-8",
        )
        gateway_host_bundle.chmod(0o755)
        gateway_host_kind = GATEWAY_HOST_FIXTURE_KIND
    else:
        fail(
            "macOS Preview packaging requires --gateway-host-program "
            "(arm64 minimal CLI sidecar at Resources/bin/proxybot)"
        )
    gateway_host_bytes = gateway_host_bundle.read_bytes()
    if not fake_mode:
        if not singbox_arg:
            fail(
                "macOS Preview packaging requires --singbox-program "
                "(arm64 pinned sing-box runtime at Resources/bin/sing-box)"
            )
        if not runtime_manifest_arg:
            fail(
                "macOS Preview packaging requires --runtime-manifest "
                "(generated by desktop/scripts/check_bundled_runtime.py generate)"
            )
        if not source_archive_arg:
            fail(
                "macOS Preview packaging requires --singbox-source-archive "
                f"({runtime_pin['sourceArchive']['name']}: complete pinned sing-box source "
                "for GPL-3.0)"
            )
    singbox_bundle = output / SINGBOX_BUNDLE_PATH
    singbox_bundle.parent.mkdir(parents=True, exist_ok=True)
    if singbox_arg:
        singbox_source = Path(singbox_arg)
        if not singbox_source.is_file():
            fail(f"bundled sing-box runtime not found: {singbox_source}")
        validate_macho_arm64(singbox_source, "bundled sing-box runtime")
        copy_file(singbox_source, singbox_bundle, mode=0o755)
        singbox_kind = SINGBOX_KIND
    elif fake_mode:
        # Contract-test-only arm64 Mach-O header fixture.
        singbox_bundle.write_bytes(
            struct.pack("<IiiIIIII", 0xFEEDFACF, 0x0100000C, 0, 2, 0, 0, 0, 0)
        )
        singbox_bundle.chmod(0o755)
        singbox_kind = SINGBOX_FIXTURE_KIND
    else:
        fail(
            "macOS Preview packaging requires --singbox-program "
            "(arm64 pinned sing-box runtime at Resources/bin/sing-box)"
        )
    singbox_bytes = singbox_bundle.read_bytes()
    helper_arg = getattr(args, "helper_program", None)
    helper_bundle = output / HELPER_BUNDLE_PATH
    helper_bundle.parent.mkdir(parents=True, exist_ok=True)
    if helper_arg:
        helper_source = Path(helper_arg)
        if not helper_source.is_file():
            fail(f"bundled privileged helper program not found: {helper_source}")
        validate_macho_arm64(helper_source, "bundled privileged helper")
        copy_file(helper_source, helper_bundle, mode=0o755)
        helper_kind = HELPER_KIND
    elif fake_mode:
        # Contract-test-only arm64 Mach-O header fixture.
        helper_bundle.write_bytes(
            struct.pack("<IiiIIIII", 0xFEEDFACF, 0x0100000C, 0, 2, 0, 0, 0, 0)
        )
        helper_bundle.chmod(0o755)
        helper_kind = HELPER_FIXTURE_KIND
    else:
        fail(
            "macOS Preview packaging requires --helper-program "
            "(arm64 privileged ProxyBotHelper at Contents/Library/HelperTools/ProxyBotHelper)"
        )
    helper_bytes = helper_bundle.read_bytes()
    helper_plist_bytes = render_helper_plist()
    helper_plist_path = output / HELPER_PLIST_BUNDLE_PATH
    helper_plist_path.parent.mkdir(parents=True, exist_ok=True)
    helper_plist_path.write_bytes(helper_plist_bytes)
    helper_plist_path.chmod(0o644)
    copy_file(REPO / "LICENSE", output / "LICENSE")
    copy_file(REPO / "LICENSE", resources / "LICENSE")
    inventory_dir = Path(args.inventory_dir)
    copy_file(inventory_dir / "THIRD_PARTY_NOTICES.md", output / "THIRD_PARTY_NOTICES.md")
    copy_file(inventory_dir / "THIRD_PARTY_NOTICES.md", resources / "THIRD_PARTY_NOTICES.md")
    copy_file(inventory_dir / "THIRD_PARTY_LICENSES.md", output / "THIRD_PARTY_LICENSES.md")
    copy_file(inventory_dir / "THIRD_PARTY_LICENSES.md", resources / "THIRD_PARTY_LICENSES.md")
    for source in sorted(path for path in (inventory_dir / "licenses").rglob("*") if path.is_file()):
        rel = source.relative_to(inventory_dir / "licenses")
        copy_file(source, output / "licenses" / rel)
        copy_file(source, resources / "licenses" / rel)
    for rel in RUNTIME_LICENSE_FILES:
        source = DESKTOP / rel
        if not source.is_file() or source.stat().st_size <= 0:
            fail(f"bundled runtime license/source material missing: desktop/{rel}")
        copy_file(source, output / rel, mode=0o644)
        copy_file(source, resources / rel, mode=0o644)
    try:
        generated_runtime = BUNDLED_RUNTIME.generate_runtime_manifest(
            runtime_pin,
            args.version,
            gateway_host_bundle,
            singbox_bundle,
            fake=fake_mode,
        )
    except BUNDLED_RUNTIME.BundledRuntimeError as error:
        fail(f"bundled runtime validation failed: {error}")
    if runtime_manifest_arg:
        runtime_manifest_source = Path(runtime_manifest_arg)
        if not runtime_manifest_source.is_file():
            fail(f"bundled runtime manifest not found: {runtime_manifest_source}")
        try:
            provided_runtime = json.loads(runtime_manifest_source.read_text(encoding="utf-8"))
            BUNDLED_RUNTIME.validate_runtime_manifest(provided_runtime, runtime_pin, args.version)
        except (json.JSONDecodeError, BUNDLED_RUNTIME.BundledRuntimeError) as error:
            fail(f"bundled runtime manifest is invalid: {error}")
        if provided_runtime != generated_runtime:
            fail(
                "bundled runtime manifest does not match the packaged sidecar/sing-box "
                "binaries, versions or pin"
            )
    elif not fake_mode:
        fail(
            "macOS Preview packaging requires --runtime-manifest "
            "(generated by desktop/scripts/check_bundled_runtime.py generate)"
        )
    runtime_manifest_bytes = (
        json.dumps(generated_runtime, indent=2, sort_keys=True) + "\n"
    ).encode("utf-8")
    runtime_manifest_path = output / RUNTIME_MANIFEST_BUNDLE_PATH
    runtime_manifest_path.parent.mkdir(parents=True, exist_ok=True)
    runtime_manifest_path.write_bytes(runtime_manifest_bytes)
    runtime_manifest_path.chmod(0o644)
    (output / "THIRD_PARTY_INVENTORY.json").write_bytes(inv_bytes)
    (output / "THIRD_PARTY_SBOM.cdx.json").write_bytes(sbom_bytes)
    (resources / "THIRD_PARTY_INVENTORY.json").write_bytes(inv_bytes)
    (resources / "THIRD_PARTY_SBOM.cdx.json").write_bytes(sbom_bytes)

    display_name = "ProxyBot Preview"
    info = {
        "CFBundleName": APP_NAME,
        "CFBundleDisplayName": display_name,
        "CFBundleIdentifier": EXPECTED_BUNDLE_ID,
        "CFBundleExecutable": EXECUTABLE,
        "CFBundlePackageType": "APPL",
        "CFBundleIconFile": ICON_RESOURCE_NAME,
        "CFBundleIconName": ICON_NAME,
        "CFBundleShortVersionString": args.version,
        "CFBundleVersion": args.version,
        "CFBundleInfoDictionaryVersion": "6.0",
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info, fmt=plistlib.FMT_XML, sort_keys=True))
    status_text = (
        "ProxyBot Desktop Preview — UNSIGNED PREVIEW (AD-HOC BUNDLE SIGNED FOR INTEGRITY ONLY), NOT DEVELOPER ID SIGNED, NOT NOTARIZED, NOT STAPLED, NOT GATEKEEPER-VERIFIED\n"
        f"tag={args.tag} version={args.version} commit={args.commit} channel=preview preview={preview_number}\n"
        "This is not a stable/GA release. Apple signing/notarization/Gatekeeper gates are BLOCKED/not claimed.\n"
    )
    write_text(output / "RELEASE-STATUS.txt", status_text)
    write_text(resources / "RELEASE-STATUS.txt", status_text)

    adhoc_signature = adhoc_sign_preview_bundle(app)

    names = archive_files(output)
    archive_name = f"proxybot-desktop-{args.version}-{args.channel}-macos-arm64.tar.gz"
    archive = output / archive_name
    make_deterministic_tar(archive, output, names)
    archive_hash = sha256_file(archive)
    sidecar = output / f"{archive_name}.sha256"
    sidecar.write_text(f"{archive_hash}  {archive_name}\n", encoding="utf-8")

    # GPL-3.0 corresponding source: published next to the app archive (never
    # inside it) and hashed in the release manifest. Production packaging must
    # supply the exact pinned source tarball.
    expected_source_name = runtime_pin["sourceArchive"]["name"]
    if source_archive_arg:
        source_archive_source = Path(source_archive_arg)
        if not source_archive_source.is_file():
            fail(f"sing-box corresponding source archive not found: {source_archive_source}")
        if source_archive_source.name != expected_source_name:
            fail(
                "sing-box corresponding source archive must be named "
                f"{expected_source_name!r} (got {source_archive_source.name!r})"
            )
        source_archive_data = source_archive_source.read_bytes()
        source_archive_kind = SINGBOX_SOURCE_ARCHIVE_KIND
    elif fake_mode:
        source_archive_data = b"contract-test-only sing-box corresponding-source fixture\n"
        source_archive_kind = SINGBOX_FIXTURE_KIND
    else:
        fail(
            "macOS Preview packaging requires --singbox-source-archive "
            f"({expected_source_name}: complete pinned sing-box source for GPL-3.0)"
        )
    if not source_archive_data:
        fail("sing-box corresponding source archive is empty")
    source_archive_dest = output / expected_source_name
    source_archive_dest.write_bytes(source_archive_data)
    source_archive_dest.chmod(0o644)

    runtime_components = [
        {
            "name": entry["name"],
            "kind": entry["kind"],
            "version": entry["version"],
            "revision": entry.get("revision"),
            "buildTags": entry.get("buildTags"),
            "arch": entry["arch"],
            "sha256": entry["sha256"],
            "bytes": entry["bytes"],
            "path": f"{APP_NAME}.app/Contents/Resources/{entry['path']}",
            "executable": True,
            "license": entry["license"],
        }
        for entry in generated_runtime["components"]
    ]

    file_records = []
    for name in names:
        path = output / name
        file_records.append({"path": name, "bytes": path.stat().st_size, "sha256": sha256_file(path)})
    manifest = {
        "schemaVersion": 1,
        "release": {
            "channel": "preview",
            "preview": True,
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
            "gatewayHostProgram": {
                "path": GATEWAY_HOST_BUNDLE_PATH,
                "kind": gateway_host_kind,
                "sha256": sha256_bytes(gateway_host_bytes),
                "bytes": len(gateway_host_bytes),
                "executable": True,
            },
            "singboxRuntime": {
                "path": SINGBOX_BUNDLE_PATH,
                "kind": singbox_kind,
                "sha256": sha256_bytes(singbox_bytes),
                "bytes": len(singbox_bytes),
                "executable": True,
            },
            "helperProgram": {
                "path": HELPER_BUNDLE_PATH,
                "kind": helper_kind,
                "sha256": sha256_bytes(helper_bytes),
                "bytes": len(helper_bytes),
                "executable": True,
                "plistPath": HELPER_PLIST_BUNDLE_PATH,
                "plistSha256": sha256_bytes(helper_plist_bytes),
                "plistBytes": len(helper_plist_bytes),
            },
            "bundledRuntime": {
                "manifest": RUNTIME_MANIFEST_BUNDLE_PATH,
                "manifestResourcePath": RUNTIME_MANIFEST_RESOURCE_PATH,
                "manifestSha256": sha256_bytes(runtime_manifest_bytes),
                "platform": runtime_pin["platform"],
                "arch": runtime_pin["arch"],
                "components": runtime_components,
                "sourceArchive": {
                    "name": expected_source_name,
                    "sha256": sha256_bytes(source_archive_data),
                    "bytes": len(source_archive_data),
                    "revision": runtime_pin["sourceArchive"]["revision"],
                    "upstream": runtime_pin["sourceArchive"]["upstream"],
                    "kind": source_archive_kind,
                },
                "sourceOffer": "licenses/SING-BOX-SOURCE-OFFER.md",
            },
        },
        "icon": {
            "file": ICON_BUNDLE_PATH,
            "resourceName": ICON_RESOURCE_NAME,
            "name": ICON_NAME,
            "source": "desktop/assets/ProxyBot.icns",
            "format": "icns",
            "sha256": sha256_bytes(icon_bytes),
            "bytes": len(icon_bytes),
            "chunkCount": icon_info["chunkCount"],
            "CFBundleIconFile": ICON_RESOURCE_NAME,
            "CFBundleIconName": ICON_NAME,
        },
        "signing": {
            "status": "unsigned-preview-not-notarized",
            "unsigned": True,
            "developerIdSigned": False,
            "adHocSigned": True,
            "adHocSignature": adhoc_signature,
            "notarized": False,
            "stapled": False,
            "gatekeeper": False,
            "evidence": evidence,
        },
        "platforms": {
            "macos": {
                "arch": "arm64",
                "artifact": archive_name,
                "preview": True,
                "signing": "unsigned-preview-not-notarized",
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
            "thirdPartyNoticesSha256": sha256_file(inventory_dir / "THIRD_PARTY_NOTICES.md"),
            "thirdPartyLicenses": "THIRD_PARTY_LICENSES.md",
            "thirdPartyLicensesSha256": sha256_file(inventory_dir / "THIRD_PARTY_LICENSES.md"),
            "bundleFileCount": len((inventory.get("bundle") or {}).get("files") or []),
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
            "unknownLicensePackages": inventory["summary"]["unknown_license_packages"],
            "unknownRegistryPackages": inventory["summary"]["unknown_registry_packages"],
            "unknownRunePackages": inventory["summary"]["unknown_rune_packages"],
            "noticeRequiredPackages": inventory["summary"]["notice_required_packages"],
            "bundledRuntimeLicenseFiles": [
                {"path": rel, "sha256": sha256_file(output / rel)}
                for rel in RUNTIME_LICENSE_FILES
            ],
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


def validate_archive_entry_name(name: str) -> None:
    if not isinstance(name, str) or not name:
        fail("archive contains an empty entry name")
    if "\x00" in name or "\\" in name:
        fail(f"archive contains invalid path characters: {name!r}")
    if name.startswith("/"):
        fail(f"archive contains an absolute path: {name}")
    parts = name.split("/")
    if any(part in ("", ".", "..") for part in parts):
        fail(f"archive contains path traversal or non-canonical entry: {name!r}")


def validate_bundled_runtime_metadata(bundle: dict, runtime_pin: dict, version: str) -> dict:
    """Validate release-manifest runtime component/source/license metadata."""
    singbox_meta = bundle.get("singboxRuntime")
    if (
        not isinstance(singbox_meta, dict)
        or singbox_meta.get("path") != SINGBOX_BUNDLE_PATH
        or singbox_meta.get("kind") not in allowed_singbox_kinds()
        or singbox_meta.get("executable") is not True
        or not isinstance(singbox_meta.get("bytes"), int)
        or singbox_meta["bytes"] <= 0
        or not isinstance(singbox_meta.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", singbox_meta["sha256"])
    ):
        fail("manifest bundled sing-box runtime metadata is missing or invalid")
    runtime_meta = bundle.get("bundledRuntime")
    if not isinstance(runtime_meta, dict):
        fail("manifest bundledRuntime metadata is missing")
    if (
        runtime_meta.get("manifest") != RUNTIME_MANIFEST_BUNDLE_PATH
        or runtime_meta.get("manifestResourcePath") != RUNTIME_MANIFEST_RESOURCE_PATH
    ):
        fail("manifest bundledRuntime manifest path differs from Desktop contract")
    if not isinstance(runtime_meta.get("manifestSha256"), str) or not re.fullmatch(
        r"[0-9a-f]{64}", runtime_meta["manifestSha256"]
    ):
        fail("manifest bundledRuntime manifestSha256 is missing or invalid")
    if (
        runtime_meta.get("platform") != runtime_pin["platform"]
        or runtime_meta.get("arch") != runtime_pin["arch"]
    ):
        fail("manifest bundledRuntime platform/arch differs from the pinned runtime")
    if runtime_meta.get("sourceOffer") != "licenses/SING-BOX-SOURCE-OFFER.md":
        fail("manifest bundledRuntime sourceOffer differs from Desktop contract")
    components = runtime_meta.get("components")
    if not isinstance(components, list):
        fail("manifest bundledRuntime components are missing")
    pinned_by_name = runtime_pin_components(runtime_pin)
    entries: dict[str, dict] = {}
    for component in components:
        if not isinstance(component, dict):
            fail("manifest bundledRuntime component must be an object")
        name = component.get("name")
        if not isinstance(name, str) or name not in pinned_by_name or name in entries:
            fail(f"manifest bundledRuntime component name is missing/duplicate: {name!r}")
        pinned = pinned_by_name[name]
        expected_version = (
            version
            if pinned.get("versionSource") == "desktop-package"
            else pinned["version"]
        )
        expected_license = {
            key: value
            for key, value in pinned["license"].items()
            if key in ("id", "text", "sourceOffer", "notices")
        }
        if (
            component.get("kind") != pinned["kind"]
            or component.get("path")
            != f"{APP_NAME}.app/Contents/Resources/{pinned['path']}"
            or component.get("version") != expected_version
            or component.get("arch") != runtime_pin["arch"]
            or component.get("executable") is not True
            or component.get("license") != expected_license
            or not isinstance(component.get("sha256"), str)
            or not re.fullmatch(r"[0-9a-f]{64}", component["sha256"])
            or not isinstance(component.get("bytes"), int)
            or component["bytes"] <= 0
        ):
            fail(f"manifest bundledRuntime component {name} metadata is invalid")
        if name == "sing-box" and (
            component.get("revision") != pinned["revision"]
            or component.get("buildTags") != list(pinned["buildTags"])
        ):
            fail("manifest bundledRuntime sing-box revision/buildTags differ from the pin")
        entries[name] = component
    if set(entries) != set(pinned_by_name):
        fail("manifest bundledRuntime components differ from the pinned component set")
    # Cross-consistency between `bundledRuntime.components` and the
    # `gatewayHostProgram`/`singboxRuntime` copies is enforced during
    # extraction against the actual archive bytes (each metadata block must
    # independently match the packaged file and the embedded runtime manifest).
    source = runtime_meta.get("sourceArchive")
    pinned_source = runtime_pin["sourceArchive"]
    if (
        not isinstance(source, dict)
        or source.get("name") != pinned_source["name"]
        or source.get("revision") != pinned_source["revision"]
        or source.get("upstream") != pinned_source["upstream"]
        or source.get("kind") not in allowed_source_archive_kinds()
        or not isinstance(source.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", source["sha256"])
        or not isinstance(source.get("bytes"), int)
        or source["bytes"] <= 0
    ):
        fail("manifest bundledRuntime sourceArchive metadata is missing or invalid")
    return runtime_meta


def verify_archive(artifact_dir: Path, channel: str, expected_tag: str | None, expected_commit: str | None, signing_evidence_path: str | None) -> dict:
    # Stable verification is intentionally unavailable until a real signing /
    # notarization / stapler / Gatekeeper chain exists. No JSON evidence path
    # may turn this into PASS.
    if channel == "stable":
        fail(
            "STABLE_GATE_BLOCKED: real Developer ID/codesign/hardened-runtime/"
            "notarization/stapler/Gatekeeper signing chain is not implemented; "
            "stable artifacts and self-attested or other-commit/artifact receipts "
            "are never accepted"
        )
    if signing_evidence_path:
        fail("preview verification must not accept signing evidence; preview is explicitly unsigned")
    manifest_path = artifact_dir / "release-manifest.json"
    if not manifest_path.is_file():
        fail("missing release-manifest.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    release = manifest.get("release") or {}
    tag = release.get("tag", "")
    version, tag_channel, tag_preview = parse_tag(tag)
    if expected_tag and tag != expected_tag:
        fail(f"manifest tag {tag} differs from expected {expected_tag}")
    if expected_commit and release.get("commit") != expected_commit:
        fail("manifest commit differs from expected commit")
    if tag_channel != channel or release.get("channel") != channel:
        fail(f"manifest channel/tag mismatch: expected {channel}")
    if release.get("version") != version:
        fail("manifest version differs from tag version")
    if release.get("previewNumber") != (tag_preview or None):
        fail("manifest previewNumber differs from tag")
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
    host_meta = bundle.get("gatewayHostProgram")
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
        fail("manifest Gateway host sidecar metadata is missing or invalid")
    host_kind = host_meta["kind"]
    host_sha256 = host_meta["sha256"]
    host_bytes = host_meta["bytes"]
    runtime_pin = load_runtime_pin()
    runtime_meta = validate_bundled_runtime_metadata(bundle, runtime_pin, version)
    helper_meta = bundle.get("helperProgram")
    if (
        not isinstance(helper_meta, dict)
        or helper_meta.get("path") != HELPER_BUNDLE_PATH
        or helper_meta.get("kind") not in allowed_helper_kinds()
        or helper_meta.get("executable") is not True
        or not isinstance(helper_meta.get("bytes"), int)
        or helper_meta.get("bytes", 0) <= 0
        or not isinstance(helper_meta.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", helper_meta["sha256"])
        or helper_meta.get("plistPath") != HELPER_PLIST_BUNDLE_PATH
        or not isinstance(helper_meta.get("plistSha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", helper_meta["plistSha256"])
        or not isinstance(helper_meta.get("plistBytes"), int)
        or helper_meta.get("plistBytes", 0) <= 0
    ):
        fail("manifest privileged helper metadata is missing or invalid")
    helper_kind = helper_meta["kind"]
    helper_sha256 = helper_meta["sha256"]
    helper_bytes = helper_meta["bytes"]
    helper_plist_sha256 = helper_meta["plistSha256"]
    helper_plist_bytes = helper_meta["plistBytes"]
    icon_meta = manifest.get("icon")
    if not isinstance(icon_meta, dict):
        fail("manifest missing app icon metadata")
    if (
        icon_meta.get("file") != ICON_BUNDLE_PATH
        or icon_meta.get("resourceName") != ICON_RESOURCE_NAME
        or icon_meta.get("name") != ICON_NAME
        or icon_meta.get("source") != "desktop/assets/ProxyBot.icns"
        or icon_meta.get("format") != "icns"
        or icon_meta.get("CFBundleIconFile") != ICON_RESOURCE_NAME
        or icon_meta.get("CFBundleIconName") != ICON_NAME
    ):
        fail("manifest app icon metadata differs from Desktop contract")
    if not isinstance(icon_meta.get("sha256"), str) or not re.fullmatch(r"[0-9a-f]{64}", icon_meta["sha256"]):
        fail("manifest app icon metadata has invalid sha256")
    if not isinstance(icon_meta.get("bytes"), int) or icon_meta["bytes"] <= 0:
        fail("manifest app icon metadata has invalid bytes")
    signing = manifest.get("signing") or {}
    required_false = ("notarized", "stapled", "gatekeeper")
    if release.get("preview") is not True:
        fail("preview manifest must set preview=true")
    if signing.get("status") != "unsigned-preview-not-notarized" or signing.get("unsigned") is not True:
        fail("preview manifest must be explicitly unsigned-preview-not-notarized")
    if signing.get("adHocSigned") is not True or signing.get("developerIdSigned") is not False:
        fail("preview manifest must record the ad-hoc bundle signature and developerIdSigned=false")
    if any(signing.get(key) is not False for key in required_false):
        fail("preview manifest must set notarized/stapled/gatekeeper=false")
    if signing.get("evidence") is not None:
        fail("preview manifest must not carry signing evidence")

    archive_info = manifest.get("archive") or {}
    archive_name = archive_info.get("name", "")
    expected_archive_name = f"proxybot-desktop-{version}-{channel}-macos-arm64.tar.gz"
    if archive_name != expected_archive_name:
        fail(f"archive name {archive_name!r} differs from tag-derived expected {expected_archive_name!r}")
    platforms = manifest.get("platforms") or {}
    macos = platforms.get("macos") or {}
    if (
        macos.get("artifact") != archive_name
        or macos.get("arch") != "arm64"
        or macos.get("preview") is not True
        or macos.get("signing") != "unsigned-preview-not-notarized"
    ):
        fail("manifest macOS platform mapping does not match unsigned arm64 Preview contract")
    windows = platforms.get("windows") or {}
    if (
        windows.get("artifact") is not None
        or windows.get("preview") is not False
        or windows.get("signing") != "unsigned-not-configured"
    ):
        fail("manifest Windows boundary must remain compile-only/unsigned with no artifact")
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

    records = manifest.get("files") or []
    if not isinstance(records, list) or not records:
        fail("manifest files list missing or empty")
    manifest_paths: list[str] = []
    for record in records:
        rel = record.get("path")
        validate_archive_entry_name(rel)
        if not isinstance(record.get("bytes"), int) or record["bytes"] < 0:
            fail(f"manifest file record has invalid bytes: {rel}")
        if not isinstance(record.get("sha256"), str) or not re.fullmatch(r"[0-9a-f]{64}", record["sha256"]):
            fail(f"manifest file record has invalid sha256: {rel}")
        manifest_paths.append(rel)
    if len(manifest_paths) != len(set(manifest_paths)):
        fail("manifest files list contains duplicate paths")
    manifest_path_set = set(manifest_paths)

    root = Path(tempfile.mkdtemp(prefix="desktop-release-verify-"))
    try:
        with tarfile.open(archive, "r:gz") as handle:
            members = handle.getmembers()
            all_names: list[str] = []
            file_names: list[str] = []
            archive_modes: dict[str, int] = {}
            for member in members:
                name = member.name
                validate_archive_entry_name(name)
                all_names.append(name)
                if not member.isreg():
                    fail(f"archive contains non-regular entry: {name} (type {member.type!r})")
                file_names.append(name)
                archive_modes[name] = member.mode
            if len(all_names) != len(set(all_names)):
                fail("archive contains duplicate entries")
            required = set(REQUIRED_TOP_LEVEL + REQUIRED_APP)
            missing = sorted(name for name in required if name not in file_names)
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
                name for name in all_names if any(pattern in name for pattern in forbidden_patterns)
            )
            if forbidden:
                fail(f"archive contains forbidden Lite/profile assets: {', '.join(forbidden[:5])}")
            archive_set = set(file_names)
            extra = sorted(archive_set - manifest_path_set)
            if extra:
                fail(f"archive contains files not listed in manifest: {', '.join(extra[:5])}")
            unlisted = sorted(manifest_path_set - archive_set)
            if unlisted:
                fail(f"manifest files missing from archive: {', '.join(unlisted[:5])}")
            handle.extractall(root, filter="data")

        # Verify every manifest file hash after extraction (Tamper check).
        for record in records:
            path = root / record["path"]
            if not path.is_file():
                fail(f"manifest file missing from archive: {record['path']}")
            if sha256_file(path) != record["sha256"] or path.stat().st_size != record["bytes"]:
                fail(f"manifest file checksum mismatch: {record['path']}")
        # Architecture/format check: reject scripts, x64, fat/malformed binaries.
        validate_macho_arm64(root / f"{APP_NAME}.app/Contents/MacOS/{EXECUTABLE}")
        host_path = root / GATEWAY_HOST_BUNDLE_PATH
        if not host_path.is_file():
            fail("bundled Gateway host sidecar missing from archive")
        host_stat = host_path.stat()
        if not stat.S_ISREG(host_stat.st_mode) or not (host_stat.st_mode & 0o111):
            fail("bundled Gateway host sidecar is not executable after extraction")
        if not (archive_modes.get(GATEWAY_HOST_BUNDLE_PATH, 0) & 0o111):
            fail("archive Gateway host sidecar lost its executable mode")
        if host_stat.st_size != host_bytes or sha256_file(host_path) != host_sha256:
            fail("bundled Gateway host sidecar bytes/hash differs from manifest")
        host_record = next(
            (
                record
                for record in records
                if record.get("path") == GATEWAY_HOST_BUNDLE_PATH
            ),
            None,
        )
        if (
            host_record is None
            or host_record.get("sha256") != host_sha256
            or host_record.get("bytes") != host_bytes
        ):
            fail("manifest file record for bundled Gateway host sidecar is missing or mismatched")
        if host_kind == GATEWAY_HOST_KIND:
            validate_macho_arm64(host_path, "bundled Gateway host sidecar")
        helper_path = root / HELPER_BUNDLE_PATH
        if not helper_path.is_file():
            fail("bundled privileged helper missing from archive")
        helper_stat = helper_path.stat()
        if not stat.S_ISREG(helper_stat.st_mode) or not (helper_stat.st_mode & 0o111):
            fail("bundled privileged helper is not executable after extraction")
        if not (archive_modes.get(HELPER_BUNDLE_PATH, 0) & 0o111):
            fail("archive privileged helper lost its executable mode")
        if helper_stat.st_size != helper_bytes or sha256_file(helper_path) != helper_sha256:
            fail("bundled privileged helper bytes/hash differs from manifest")
        helper_record = next(
            (
                record
                for record in records
                if record.get("path") == HELPER_BUNDLE_PATH
            ),
            None,
        )
        if (
            helper_record is None
            or helper_record.get("sha256") != helper_sha256
            or helper_record.get("bytes") != helper_bytes
        ):
            fail("manifest file record for bundled privileged helper is missing or mismatched")
        if helper_kind == HELPER_KIND:
            validate_macho_arm64(helper_path, "bundled privileged helper")
        helper_plist_path = root / HELPER_PLIST_BUNDLE_PATH
        if not helper_plist_path.is_file():
            fail("bundled helper LaunchDaemon plist missing from archive")
        helper_plist_actual = helper_plist_path.read_bytes()
        if helper_plist_actual != render_helper_plist():
            fail("bundled helper LaunchDaemon plist differs from the fixed helper contract")
        if (
            len(helper_plist_actual) != helper_plist_bytes
            or sha256_bytes(helper_plist_actual) != helper_plist_sha256
        ):
            fail("bundled helper LaunchDaemon plist bytes/hash differs from manifest")
        helper_plist_record = next(
            (
                record
                for record in records
                if record.get("path") == HELPER_PLIST_BUNDLE_PATH
            ),
            None,
        )
        if (
            helper_plist_record is None
            or helper_plist_record.get("sha256") != helper_plist_sha256
            or helper_plist_record.get("bytes") != helper_plist_bytes
        ):
            fail("manifest file record for bundled helper plist is missing or mismatched")
        # Info.plist identity/version checks.
        info_path = root / f"{APP_NAME}.app/Contents/Info.plist"
        info = plistlib.loads(info_path.read_bytes())
        if info.get("CFBundleIdentifier") != EXPECTED_BUNDLE_ID:
            fail(f"wrong bundle id {info.get('CFBundleIdentifier')!r}; expected {EXPECTED_BUNDLE_ID!r}")
        if info.get("CFBundleShortVersionString") != version or info.get("CFBundleVersion") != version:
            fail("bundle version does not match release version")
        if info.get("CFBundleExecutable") != EXECUTABLE:
            fail("bundle executable name mismatch")
        # App icon: Info.plist fields + bundled ICNS + manifest tracking/hash.
        if info.get("CFBundleIconFile") != ICON_RESOURCE_NAME:
            fail(
                f"Info.plist CFBundleIconFile {info.get('CFBundleIconFile')!r} "
                f"differs from expected {ICON_RESOURCE_NAME!r}"
            )
        if info.get("CFBundleIconName") != ICON_NAME:
            fail(
                f"Info.plist CFBundleIconName {info.get('CFBundleIconName')!r} "
                f"differs from expected {ICON_NAME!r}"
            )
        icon_path = root / ICON_BUNDLE_PATH
        if not icon_path.is_file():
            fail(f"bundle app icon missing: {ICON_BUNDLE_PATH}")
        record_by_path = {record["path"]: record for record in records}
        icon_record = record_by_path.get(ICON_BUNDLE_PATH)
        if icon_record is None:
            fail("bundle app icon is not tracked in manifest files")
        icon_bytes = icon_path.read_bytes()
        icon_actual = validate_icns_bytes(icon_bytes, "packaged ProxyBot.icns")
        if (
            icon_meta.get("sha256") != icon_actual["sha256"]
            or icon_meta.get("bytes") != icon_actual["bytes"]
            or icon_record.get("sha256") != icon_actual["sha256"]
            or icon_record.get("bytes") != icon_actual["bytes"]
        ):
            fail("app icon manifest/file hash or bytes mismatch")
        # License/SBOM content checks.
        licenses_meta = manifest.get("licenses") or {}
        # Bundled runtime: manifest, arm64 binaries, licenses and GPL source.
        resources_dir = root / f"{APP_NAME}.app/Contents/Resources"
        fake_mode = os.environ.get("D6H_ALLOW_FAKE_ADHOC") == "1"
        try:
            extracted_runtime = BUNDLED_RUNTIME.verify_bundle_resources(
                resources_dir, runtime_pin, version, fake=fake_mode
            )
        except BUNDLED_RUNTIME.BundledRuntimeError as error:
            fail(f"bundled runtime verification failed: {error}")
        runtime_manifest_path = root / RUNTIME_MANIFEST_BUNDLE_PATH
        if not runtime_manifest_path.is_file():
            fail("bundled runtime manifest is missing from archive")
        if sha256_file(runtime_manifest_path) != runtime_meta["manifestSha256"]:
            fail("bundled runtime manifest checksum differs from release manifest")
        records_by_path = {record["path"]: record for record in records}
        runtime_manifest_record = records_by_path.get(RUNTIME_MANIFEST_BUNDLE_PATH)
        if (
            runtime_manifest_record is None
            or runtime_manifest_record.get("sha256") != runtime_meta["manifestSha256"]
            or runtime_manifest_record.get("bytes") != runtime_manifest_path.stat().st_size
        ):
            fail("manifest file record for bundled runtime manifest is missing or mismatched")
        extracted_components = {
            component["name"]: component for component in extracted_runtime["components"]
        }
        for component in runtime_meta["components"]:
            bundle_path = component["path"]
            component_path = root / bundle_path
            if not component_path.is_file():
                fail(f"manifest bundled runtime component missing from archive: {component['name']}")
            if (
                sha256_file(component_path) != component["sha256"]
                or component_path.stat().st_size != component["bytes"]
            ):
                fail(f"bundled runtime component bytes/hash mismatch: {component['name']}")
            record = records_by_path.get(bundle_path)
            if (
                record is None
                or record.get("sha256") != component["sha256"]
                or record.get("bytes") != component["bytes"]
            ):
                fail(
                    "manifest file record for bundled runtime component is missing or "
                    f"mismatched: {component['name']}"
                )
            extracted = extracted_components.get(component["name"])
            if (
                extracted is None
                or extracted.get("sha256") != component["sha256"]
                or extracted.get("bytes") != component["bytes"]
                or extracted.get("version") != component["version"]
            ):
                fail(
                    "release manifest bundledRuntime component differs from the packaged "
                    f"runtime manifest: {component['name']}"
                )
        source_meta = runtime_meta["sourceArchive"]
        source_path = artifact_dir / source_meta["name"]
        if not source_path.is_file():
            fail(
                "missing bundled sing-box corresponding source archive "
                f"{source_meta['name']}"
            )
        if (
            source_path.stat().st_size != source_meta["bytes"]
            or sha256_file(source_path) != source_meta["sha256"]
        ):
            fail("bundled sing-box corresponding source archive hash/bytes differs from manifest")
        runtime_license_meta = licenses_meta.get("bundledRuntimeLicenseFiles")
        if (
            not isinstance(runtime_license_meta, list)
            or [item.get("path") for item in runtime_license_meta] != RUNTIME_LICENSE_FILES
        ):
            fail("manifest bundledRuntimeLicenseFiles is missing or differs from Desktop contract")
        for item in runtime_license_meta:
            rel = item["path"]
            root_license_path = root / rel
            resources_license_path = resources_dir / rel
            if not root_license_path.is_file() or not resources_license_path.is_file():
                fail(f"bundled runtime license/source material missing: {rel}")
            if (
                sha256_file(root_license_path) != item.get("sha256")
                or sha256_file(resources_license_path) != item.get("sha256")
            ):
                fail(f"bundled runtime license/source material tampered: {rel}")
        for item in licenses_meta.get("licenseFiles", []):
            path = root / item["path"]
            if not path.is_file() or sha256_file(path) != item["sha256"]:
                fail(f"license file missing or tampered: {item['path']}")
        for field, rel_name in (
            ("thirdPartyNoticesSha256", "THIRD_PARTY_NOTICES.md"),
            ("thirdPartyLicensesSha256", "THIRD_PARTY_LICENSES.md"),
        ):
            path = root / rel_name
            if not path.is_file() or licenses_meta.get(field) != sha256_file(path):
                fail(f"generated license/notice bundle missing or tampered: {rel_name}")
        inventory = json.loads((root / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
        sbom = json.loads((root / "THIRD_PARTY_SBOM.cdx.json").read_text(encoding="utf-8"))
        if inventory.get("scope", {}).get("version") != version:
            fail("inventory version mismatch")
        if sbom.get("bomFormat") != "CycloneDX" or sbom.get("metadata", {}).get("component", {}).get("version") != version:
            fail("SBOM version mismatch")
        if licenses_meta.get("inventorySha256") != sha256_file(root / "THIRD_PARTY_INVENTORY.json"):
            fail("inventory checksum mismatch")
        if licenses_meta.get("sbomSha256") != sha256_file(root / "THIRD_PARTY_SBOM.cdx.json"):
            fail("SBOM checksum mismatch")
        try:
            verify_bundle_integrity(root, inventory, strict=False)
        except LicenseError as error:
            fail(f"archive license/notice bundle integrity check failed: {error}")
        summary = inventory.get("summary") or {}
        for manifest_key, summary_key in (
            ("unknownLicensePackages", "unknown_license_packages"),
            ("unknownRegistryPackages", "unknown_registry_packages"),
            ("unknownRunePackages", "unknown_rune_packages"),
            ("noticeRequiredPackages", "notice_required_packages"),
        ):
            if licenses_meta.get(manifest_key) != summary.get(summary_key):
                fail(f"manifest {manifest_key} differs from inventory {summary_key}")
        validate_inventory_against_lock(inventory, sbom)
        status_text = (root / "RELEASE-STATUS.txt").read_text(encoding="utf-8")
        if "UNSIGNED PREVIEW" not in status_text:
            fail("preview archive RELEASE-STATUS.txt must explicitly say UNSIGNED PREVIEW")
        if sys.platform == "darwin" and os.environ.get("D6H_ALLOW_FAKE_ADHOC") != "1":
            codesign = Path("/usr/bin/codesign")
            if not codesign.is_file():
                fail("macOS Preview verification requires /usr/bin/codesign")
            checked = subprocess.run(
                [str(codesign), "--verify", "--deep", "--strict", "--verbose=2",
                 str(root / f"{APP_NAME}.app")],
                capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
            )
            if checked.returncode != 0:
                fail(f"extracted Preview ad-hoc signature verification failed: {(checked.stderr or checked.stdout).strip()[-500:]}")
        return manifest
    finally:
        shutil.rmtree(root, ignore_errors=True)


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
    print("DESKTOP_PREVIEW_VERIFY: PASS")
    return 0


def stable_gate(args: argparse.Namespace) -> int:
    version, channel, _ = parse_tag(args.tag)
    if channel != "stable":
        fail("stable-gate only accepts stable desktop-vX.Y.Z tags")
    if args.version != version:
        fail("stable-gate version/tag mismatch")
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        fail("stable-gate commit must be a full SHA")
    # Deliberately unconditional: no vars/JSON evidence bypass and no PASS
    # path exists until a real signing/notarization/Gatekeeper chain is built.
    fail(
        "STABLE_GATE_BLOCKED: real Developer ID/codesign/hardened-runtime/"
        "notarization/stapler/Gatekeeper signing chain is not implemented; "
        "all-true JSON, other-commit/artifact receipts and any self-attested "
        "evidence are never accepted"
    )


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
    pkg.add_argument(
        "--gateway-host-program",
        help="arm64 minimal CLI sidecar bundled at ProxyBot.app/Contents/Resources/bin/proxybot",
    )
    pkg.add_argument(
        "--singbox-program",
        help="arm64 pinned GPL-3.0 sing-box bundled at ProxyBot.app/Contents/Resources/bin/sing-box",
    )
    pkg.add_argument(
        "--helper-program",
        help="arm64 privileged ProxyBotHelper bundled at ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper",
    )
    pkg.add_argument(
        "--runtime-manifest",
        help="runtime manifest generated by desktop/scripts/check_bundled_runtime.py generate",
    )
    pkg.add_argument(
        "--singbox-source-archive",
        help="complete pinned sing-box corresponding-source tarball published next to the app archive",
    )
    pkg.add_argument("--signing-evidence", help="rejected for preview; stable packaging is unconditionally blocked")
    pkg.set_defaults(func=package)
    ver = sub.add_parser("verify")
    ver.add_argument("--artifact-dir", required=True)
    ver.add_argument("--channel", required=True, choices=["preview", "stable"])
    ver.add_argument("--expected-tag")
    ver.add_argument("--expected-commit")
    ver.add_argument("--signing-evidence", help="rejected for preview; stable verify is unconditionally blocked")
    ver.set_defaults(func=verify)
    gate = sub.add_parser("stable-gate")
    gate.add_argument("--tag", required=True)
    gate.add_argument("--version", required=True)
    gate.add_argument("--commit", required=True)
    gate.add_argument("--evidence", help="ignored: stable gate unconditionally fails closed; no JSON is accepted")
    gate.set_defaults(func=stable_gate)
    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
