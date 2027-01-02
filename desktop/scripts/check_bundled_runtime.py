#!/usr/bin/env python3
"""MIN-96 bundled Desktop runtime pin, manifest and integrity checker.

The packaged Desktop app carries its own runtime components inside
`ProxyBot.app/Contents/Resources`:

  bin/proxybot                            Lite CLI gateway host sidecar
  bin/sing-box                            pinned GPL-3.0 capture runtime
  runtime/bundled-runtime.manifest.json   hashes/versions/arch/licenses
  licenses/SING-BOX-*                     GPL-3.0 text, notices, source offer

This script is the single source of truth for that manifest. It never builds,
downloads or packages anything itself; it validates already-built arm64
binaries (version probe, Mach-O header, executable bit, SHA-256) and writes or
verifies the runtime manifest. `.github/scripts/desktop_release_package.py`
imports these helpers so packaging/verify fail closed when any component,
license or source material is missing.

Usage:
  python3 desktop/scripts/check_bundled_runtime.py pin
  python3 desktop/scripts/check_bundled_runtime.py generate \
      --gateway-host-program PATH --singbox-program PATH --output PATH \
      [--desktop-version X.Y.Z] [--pin PATH] [--fake]
  python3 desktop/scripts/check_bundled_runtime.py verify \
      --resources-dir PATH [--desktop-version X.Y.Z] [--pin PATH] [--fake]

`--fake` is only for contract tests with synthetic fixtures; production
packaging/verification must never pass it.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "desktop"
PIN_PATH = DESKTOP / "runtime" / "bundled-runtime.pin.json"
LICENSES_DIR = DESKTOP / "licenses"

REQUIRED_COMPONENTS = {
    "proxybot-gateway-host": "gateway-host-sidecar",
    "sing-box": "capture-runtime",
}
HOST_COMPONENT = "proxybot-gateway-host"
SINGBOX_COMPONENT = "sing-box"
HOST_VERSION_SOURCE = "minimal-package"
REQUIRED_SINGBOX_TAGS = ("with_gvisor", "with_quic")
EXPECTED_PLATFORM = "macos"
EXPECTED_ARCH = "arm64"
PATHS_RELATIVE_TO = "Contents/Resources"
RUNTIME_MANIFEST_RESOURCE_PATH = "runtime/bundled-runtime.manifest.json"
GATEWAY_HOST_RESOURCE_PATH = "bin/proxybot"
SINGBOX_RESOURCE_PATH = "bin/sing-box"
GPL_LICENSE_ID = "GPL-3.0-only"
MAX_PROBE_SECONDS = 30


class BundledRuntimeError(Exception):
    """Raised when bundled runtime inputs/manifest/resources are invalid."""


def fail(message: str) -> None:
    raise BundledRuntimeError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def minimal_package_version() -> str:
    """Version reported by the bundled Lite CLI sidecar (`proxybot --version`)."""
    import tomllib

    path = ROOT / "minimal" / "Cargo.toml"
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as error:
        fail(f"cannot read minimal/Cargo.toml for gateway host version: {error}")
    version = (data.get("package") or {}).get("version")
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        fail("minimal/Cargo.toml package.version is missing or not X.Y.Z")
    return version


def is_safe_relative(value: str) -> bool:
    return (
        isinstance(value, str)
        and bool(value)
        and not value.startswith("/")
        and "\\" not in value
        and ":" not in value
        and "\x00" not in value
        and all(part not in ("", ".", "..") for part in value.split("/"))
    )


def desktop_package_version() -> str:
    import tomllib

    with (DESKTOP / "Cargo.toml").open("rb") as handle:
        data = tomllib.load(handle)
    version = (data.get("package") or {}).get("version")
    if not isinstance(version, str) or not version:
        fail("desktop/Cargo.toml package.version is missing")
    return version


# --- pin ---------------------------------------------------------------------


def load_pin(path: Path | None = None) -> dict:
    pin_path = Path(path) if path is not None else PIN_PATH
    if not pin_path.is_file():
        fail(f"bundled runtime pin is missing: {pin_path}")
    try:
        pin = json.loads(pin_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        fail(f"bundled runtime pin is not valid JSON: {error}")
    if not isinstance(pin, dict):
        fail("bundled runtime pin must be a JSON object")
    validate_pin(pin)
    return pin


def pin_components(pin: dict) -> dict[str, dict]:
    return {component["name"]: component for component in pin["components"]}


def _require_file(rel: str, label: str) -> Path:
    if not is_safe_relative(rel):
        fail(f"{label} path is not a safe relative path: {rel!r}")
    # `LICENSE` is the repository-root ProxyBot MIT license copied into
    # `Contents/Resources/LICENSE`; all other referenced material lives under
    # `desktop/` (e.g. `desktop/licenses/...`).
    path = ROOT / rel if rel == "LICENSE" else DESKTOP / rel
    if not path.is_file() or path.stat().st_size <= 0:
        fail(f"required bundled runtime material is missing or empty: {rel}")
    return path


def validate_pin(pin: dict) -> None:
    if pin.get("schemaVersion") != 1:
        fail("bundled runtime pin schemaVersion must be 1")
    if pin.get("platform") != EXPECTED_PLATFORM:
        fail(f"bundled runtime pin platform must be {EXPECTED_PLATFORM}")
    if pin.get("arch") != EXPECTED_ARCH:
        fail(f"bundled runtime pin arch must be {EXPECTED_ARCH}")
    if pin.get("pathsRelativeTo") != PATHS_RELATIVE_TO:
        fail(f"bundled runtime pin pathsRelativeTo must be {PATHS_RELATIVE_TO}")
    if pin.get("runtimeManifestPath") != RUNTIME_MANIFEST_RESOURCE_PATH:
        fail(f"bundled runtime pin runtimeManifestPath must be {RUNTIME_MANIFEST_RESOURCE_PATH}")
    components = pin.get("components")
    if not isinstance(components, list) or not components:
        fail("bundled runtime pin components are missing")
    by_name: dict[str, dict] = {}
    for component in components:
        if not isinstance(component, dict):
            fail("bundled runtime pin component must be an object")
        name = component.get("name")
        if not isinstance(name, str) or not name or name in by_name:
            fail(f"bundled runtime pin component name is missing/duplicate: {name!r}")
        by_name[name] = component
    if set(by_name) != set(REQUIRED_COMPONENTS):
        fail(
            "bundled runtime pin must declare exactly "
            f"{sorted(REQUIRED_COMPONENTS)} (got {sorted(by_name)})"
        )
    for name, kind in REQUIRED_COMPONENTS.items():
        component = by_name[name]
        if component.get("kind") != kind:
            fail(f"bundled runtime pin component {name} kind must be {kind}")
        if component.get("arch") != EXPECTED_ARCH:
            fail(f"bundled runtime pin component {name} arch must be {EXPECTED_ARCH}")
        if component.get("executable") is not True:
            fail(f"bundled runtime pin component {name} must require executable mode")
        if component.get("path") != (
            GATEWAY_HOST_RESOURCE_PATH if name == HOST_COMPONENT else SINGBOX_RESOURCE_PATH
        ):
            fail(f"bundled runtime pin component {name} path is not the fixed bundle path")
        license_info = component.get("license")
        if not isinstance(license_info, dict):
            fail(f"bundled runtime pin component {name} license is missing")
        if not is_safe_relative(license_info.get("text", "")):
            fail(f"bundled runtime pin component {name} license text path is invalid")
        if license_info.get("text") != "LICENSE" and name == HOST_COMPONENT:
            fail("gateway host sidecar license text must be the bundled LICENSE")
        if name == HOST_COMPONENT:
            if component.get("versionSource") != HOST_VERSION_SOURCE:
                fail("gateway host sidecar versionSource must be minimal-package")
            version = component.get("version")
            if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
                fail("gateway host sidecar pin version must be X.Y.Z")
            if version != minimal_package_version():
                fail(
                    "gateway host sidecar pin version "
                    f"{version} differs from minimal/Cargo.toml {minimal_package_version()}"
                )
            if license_info.get("id") != "MIT":
                fail("gateway host sidecar license must be MIT")
        else:
            version = component.get("version")
            if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
                fail("sing-box pin version must be X.Y.Z")
            revision = component.get("revision")
            if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision):
                fail("sing-box pin revision must be a full 40-character lowercase SHA")
            if component.get("tag") != f"v{version}":
                fail("sing-box pin tag must be v<version>")
            if not isinstance(component.get("upstream"), str) or not component["upstream"].startswith(
                "https://"
            ):
                fail("sing-box pin upstream must be an https URL")
            if (
                not isinstance(component.get("goVersion"), str)
                or not component["goVersion"]
            ):
                fail("sing-box pin goVersion is missing")
            build_tags = component.get("buildTags")
            if not isinstance(build_tags, list) or not build_tags:
                fail("sing-box pin buildTags are missing")
            for tag in REQUIRED_SINGBOX_TAGS:
                if tag not in build_tags:
                    fail(f"sing-box pin buildTags must include {tag}")
            if license_info.get("id") != GPL_LICENSE_ID:
                fail(f"sing-box pin license must be {GPL_LICENSE_ID}")
            if not is_safe_relative(license_info.get("sourceOffer", "")):
                fail("sing-box pin sourceOffer path is missing or invalid")
            if not is_safe_relative(license_info.get("notices", "")):
                fail("sing-box pin notices path is missing or invalid")
            _require_file(license_info["text"], "sing-box GPL-3.0 license text")
            _require_file(license_info["sourceOffer"], "sing-box source offer")
            _require_file(license_info["notices"], "sing-box notices")
            gpl_text = (DESKTOP / license_info["text"]).read_text(encoding="utf-8", errors="replace")
            if "GNU GENERAL PUBLIC LICENSE" not in gpl_text or "Version 3" not in gpl_text:
                fail("bundled sing-box license text is not the GNU GPL version 3 text")
    source = pin.get("sourceArchive")
    singbox = by_name[SINGBOX_COMPONENT]
    if not isinstance(source, dict):
        fail("bundled runtime pin sourceArchive is missing")
    if source.get("name") != f"sing-box-{singbox['version']}-source.tar.gz":
        fail("bundled runtime pin sourceArchive name must match the pinned sing-box version")
    if source.get("revision") != singbox["revision"]:
        fail("bundled runtime pin sourceArchive revision differs from the sing-box revision")
    if source.get("upstream") != singbox["upstream"]:
        fail("bundled runtime pin sourceArchive upstream differs from the sing-box upstream")
    _require_file(by_name[HOST_COMPONENT]["license"]["text"], "gateway host license text")


# --- binaries -----------------------------------------------------------------


def require_regular_executable(path: Path, label: str) -> None:
    if not path.is_file():
        fail(f"{label} is missing: {path}")
    metadata = path.stat()
    if not stat.S_ISREG(metadata.st_mode):
        fail(f"{label} is not a regular file: {path}")
    if not (metadata.st_mode & 0o111):
        fail(f"{label} must have an executable mode bit: {path}")


def validate_macho_arm64_bytes(data: bytes, label: str) -> None:
    if len(data) < 32:
        fail(f"{label} is too small to be a 64-bit Mach-O executable")
    magic = struct.unpack_from("<I", data, 0)[0]
    if magic != 0xFEEDFACF:
        fail(f"{label} is not a 64-bit little-endian Mach-O executable")
    cputype, _cpusubtype = struct.unpack_from("<II", data, 4)
    filetype = struct.unpack_from("<I", data, 12)[0]
    if cputype != 0x0100000C:
        fail(f"{label} is not arm64 (Mach-O cputype 0x{cputype:08x}; expected 0x0100000c)")
    if filetype != 2:
        fail(f"{label} is not a Mach-O executable (filetype {filetype}; expected 2 MH_EXECUTE)")


def validate_macho_arm64(path: Path, label: str) -> None:
    if not path.is_file():
        fail(f"{label} is missing: {path}")
    validate_macho_arm64_bytes(path.read_bytes()[:32], label)


def _version_tokens(output: str) -> list[str]:
    return [token.rstrip(",") for token in output.split()]


def _probe(path: Path, args: list[str], label: str) -> str:
    try:
        process = subprocess.run(
            [str(path), *args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=MAX_PROBE_SECONDS,
            check=False,
        )
    except OSError as error:
        fail(f"{label} version probe could not be executed: {error}")
    except subprocess.TimeoutExpired:
        fail(f"{label} version probe timed out after {MAX_PROBE_SECONDS}s")
    output = (process.stdout or "") + "\n" + (process.stderr or "")
    if process.returncode != 0:
        fail(f"{label} version probe exited with {process.returncode}: {output.strip()[:240]}")
    return output


def verify_gateway_host_version_output(output: str, expected_version: str) -> None:
    if expected_version not in _version_tokens(output):
        fail(
            "gateway host sidecar version probe does not report expected version "
            f"{expected_version}: {output.strip()[:240]}"
        )


def verify_singbox_version_output(output: str, component: dict) -> None:
    version = component["version"]
    if version not in _version_tokens(output):
        fail(f"sing-box version probe does not report expected version {version}")
    revision = component["revision"]
    if revision not in output:
        fail(f"sing-box version probe does not report expected revision {revision}")
    tags_line = next(
        (line for line in output.splitlines() if line.lstrip().startswith("Tags:")),
        None,
    )
    if tags_line is None:
        fail("sing-box version probe does not report build tags (Tags:)")
    reported = [
        tag
        for tag in re.split(r"[,\s]+", tags_line.split(":", 1)[1])
        if tag
    ]
    for required in component["buildTags"]:
        if required not in reported:
            fail(f"sing-box binary is missing required build tag {required}")


def probe_gateway_host_version(path: Path, expected_version: str) -> None:
    verify_gateway_host_version_output(_probe(path, ["--version"], "gateway host sidecar"), expected_version)


def probe_singbox_version(path: Path, component: dict) -> None:
    verify_singbox_version_output(_probe(path, ["version"], "sing-box runtime"), component)


# --- manifest generation ------------------------------------------------------


def _component_manifest_entry(
    pin: dict,
    component: dict,
    desktop_version: str,
    path: Path,
    *,
    fake: bool,
) -> dict:
    name = component["name"]
    kind = component["kind"]
    if component.get("versionSource") == HOST_VERSION_SOURCE:
        # The sidecar is the Lite CLI binary; its version tracks minimal/Cargo.toml
        # (validated equal to the pin), not the Desktop package version.
        version = component["version"]
    else:
        version = component["version"]
    require_regular_executable(path, f"bundled runtime component {name}")
    if not fake:
        validate_macho_arm64(path, f"bundled runtime component {name}")
        if name == HOST_COMPONENT:
            probe_gateway_host_version(path, version)
        else:
            probe_singbox_version(path, component)
    data = path.read_bytes()
    entry: dict = {
        "name": name,
        "kind": kind,
        "version": version,
        "arch": pin["arch"],
        "sha256": sha256_bytes(data),
        "bytes": len(data),
        "path": component["path"],
        "executable": True,
        "license": {k: v for k, v in component["license"].items() if k in ("id", "text", "sourceOffer", "notices")},
    }
    if "revision" in component:
        entry["revision"] = component["revision"]
    if "buildTags" in component:
        entry["buildTags"] = list(component["buildTags"])
    if "provides" in component:
        entry["provides"] = list(component["provides"])
    return entry


def generate_runtime_manifest(
    pin: dict,
    desktop_version: str,
    gateway_host_path: Path,
    singbox_path: Path,
    *,
    fake: bool = False,
) -> dict:
    validate_pin(pin)
    by_name = pin_components(pin)
    components = [
        _component_manifest_entry(
            pin, by_name[HOST_COMPONENT], desktop_version, Path(gateway_host_path), fake=fake
        ),
        _component_manifest_entry(
            pin, by_name[SINGBOX_COMPONENT], desktop_version, Path(singbox_path), fake=fake
        ),
    ]
    return {
        "schemaVersion": 1,
        "platform": pin["platform"],
        "arch": pin["arch"],
        "pathsRelativeTo": pin["pathsRelativeTo"],
        "components": components,
    }


def write_runtime_manifest(manifest: dict, output: Path) -> None:
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    output.chmod(0o644)


# --- manifest / bundle verification ------------------------------------------


def _expected_version(component: dict, desktop_version: str) -> str:
    # The gateway host sidecar reports the Lite CLI version (minimal/Cargo.toml),
    # not the Desktop package version; the pin records the expected value and
    # validate_pin keeps it equal to minimal/Cargo.toml.
    return component["version"]


def validate_runtime_manifest(
    manifest: dict,
    pin: dict,
    desktop_version: str,
) -> None:
    if not isinstance(manifest, dict):
        fail("bundled runtime manifest must be a JSON object")
    if manifest.get("schemaVersion") != 1:
        fail("bundled runtime manifest schemaVersion must be 1")
    for key in ("platform", "arch", "pathsRelativeTo"):
        if manifest.get(key) != pin[key]:
            fail(f"bundled runtime manifest {key} differs from the pinned runtime")
    raw_components = manifest.get("components")
    if not isinstance(raw_components, list):
        fail("bundled runtime manifest components are missing")
    by_pin = pin_components(pin)
    by_name: dict[str, dict] = {}
    for component in raw_components:
        if not isinstance(component, dict):
            fail("bundled runtime manifest component must be an object")
        name = component.get("name")
        if not isinstance(name, str) or not name or name in by_name:
            fail(f"bundled runtime manifest component name is missing/duplicate: {name!r}")
        by_name[name] = component
    if set(by_name) != set(by_pin):
        fail(
            "bundled runtime manifest components differ from the pinned set: "
            f"{sorted(by_name)} != {sorted(by_pin)}"
        )
    for name, pinned in by_pin.items():
        entry = by_name[name]
        if entry.get("kind") != pinned["kind"]:
            fail(f"bundled runtime manifest component {name} kind differs from the pin")
        if entry.get("path") != pinned["path"]:
            fail(f"bundled runtime manifest component {name} path differs from the pin")
        if entry.get("arch") != pin["arch"]:
            fail(f"bundled runtime manifest component {name} arch differs from the pin")
        if entry.get("version") != _expected_version(pinned, desktop_version):
            fail(f"bundled runtime manifest component {name} version differs from the pin")
        if entry.get("executable") is not True:
            fail(f"bundled runtime manifest component {name} must record executable=true")
        if entry.get("license") != {
            k: v for k, v in pinned["license"].items() if k in ("id", "text", "sourceOffer", "notices")
        }:
            fail(f"bundled runtime manifest component {name} license differs from the pin")
        sha = entry.get("sha256")
        if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{64}", sha):
            fail(f"bundled runtime manifest component {name} sha256 is missing or invalid")
        if not isinstance(entry.get("bytes"), int) or entry["bytes"] <= 0:
            fail(f"bundled runtime manifest component {name} bytes is missing or invalid")
        if name == SINGBOX_COMPONENT:
            if entry.get("revision") != pinned["revision"]:
                fail("bundled runtime manifest sing-box revision differs from the pin")
            if entry.get("buildTags") != list(pinned["buildTags"]):
                fail("bundled runtime manifest sing-box buildTags differ from the pin")
            if entry["license"].get("id") != GPL_LICENSE_ID:
                fail("bundled runtime manifest sing-box license must be GPL-3.0-only")
        if entry.get("license", {}).get("text") != pinned["license"]["text"]:
            fail(f"bundled runtime manifest component {name} license text path differs from the pin")


def verify_runtime_resources(
    resources_dir: Path,
    manifest: dict,
    pin: dict,
    desktop_version: str,
    *,
    fake: bool = False,
) -> None:
    resources = Path(resources_dir)
    by_pin = pin_components(pin)
    by_name = {component["name"]: component for component in manifest["components"]}
    for name, pinned in by_pin.items():
        entry = by_name[name]
        if not is_safe_relative(entry["path"]):
            fail(f"bundled runtime manifest component {name} path is unsafe")
        path = resources / entry["path"]
        require_regular_executable(path, f"bundled runtime component {name}")
        data = path.read_bytes()
        if len(data) != entry["bytes"]:
            fail(f"bundled runtime component {name} size differs from the manifest")
        if sha256_bytes(data) != entry["sha256"]:
            fail(f"bundled runtime component {name} sha256 differs from the manifest")
        if not fake:
            validate_macho_arm64_bytes(data[:32], f"bundled runtime component {name}")
            if name == HOST_COMPONENT:
                probe_gateway_host_version(path, entry["version"])
            else:
                probe_singbox_version(path, pinned)
        license_info = pinned["license"]
        for key in ("text", "sourceOffer", "notices"):
            rel = license_info.get(key)
            if rel is None:
                continue
            if not is_safe_relative(rel):
                fail(f"bundled runtime license path for {name} is unsafe: {rel!r}")
            material = resources / rel
            if not material.is_file() or material.stat().st_size <= 0:
                fail(f"bundled runtime license material is missing or empty: {rel}")
        if name == SINGBOX_COMPONENT:
            gpl_text = (resources / license_info["text"]).read_text(
                encoding="utf-8", errors="replace"
            )
            if "GNU GENERAL PUBLIC LICENSE" not in gpl_text or "Version 3" not in gpl_text:
                fail("bundled runtime GPL text is not the GNU GPL version 3 text")


def verify_bundle_resources(
    resources_dir: Path,
    pin: dict,
    desktop_version: str,
    *,
    fake: bool = False,
) -> dict:
    resources = Path(resources_dir)
    manifest_path = resources / RUNTIME_MANIFEST_RESOURCE_PATH
    if not manifest_path.is_file():
        fail(f"bundled runtime manifest is missing: {RUNTIME_MANIFEST_RESOURCE_PATH}")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        fail(f"bundled runtime manifest is not valid JSON: {error}")
    validate_runtime_manifest(manifest, pin, desktop_version)
    verify_runtime_resources(resources, manifest, pin, desktop_version, fake=fake)
    return manifest


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    pin_parser = sub.add_parser("pin", help="validate the pinned runtime definition")
    pin_parser.add_argument("--pin", type=Path, default=PIN_PATH)

    gen = sub.add_parser("generate", help="generate the runtime manifest from built binaries")
    gen.add_argument("--gateway-host-program", required=True, type=Path)
    gen.add_argument("--singbox-program", required=True, type=Path)
    gen.add_argument("--output", required=True, type=Path)
    gen.add_argument("--desktop-version")
    gen.add_argument("--pin", type=Path, default=PIN_PATH)
    gen.add_argument("--fake", action="store_true", help="contract-test fixtures only")

    ver = sub.add_parser("verify", help="verify a packaged Resources runtime directory")
    ver.add_argument("--resources-dir", required=True, type=Path)
    ver.add_argument("--desktop-version")
    ver.add_argument("--pin", type=Path, default=PIN_PATH)
    ver.add_argument("--fake", action="store_true", help="contract-test fixtures only")

    args = parser.parse_args()
    try:
        pin = load_pin(args.pin)
        version = getattr(args, "desktop_version", None) or desktop_package_version()
        if args.command == "pin":
            singbox = pin_components(pin)[SINGBOX_COMPONENT]
            print(
                "BUNDLED_RUNTIME_PIN_OK: "
                f"sing-box={singbox['version']} revision={singbox['revision']} "
                f"tags={','.join(singbox['buildTags'])} arch={pin['arch']} "
                f"components={len(pin['components'])}"
            )
            return 0
        if args.command == "generate":
            manifest = generate_runtime_manifest(
                pin,
                version,
                args.gateway_host_program,
                args.singbox_program,
                fake=args.fake,
            )
            validate_runtime_manifest(manifest, pin, version)
            write_runtime_manifest(manifest, args.output)
            print(
                "BUNDLED_RUNTIME_MANIFEST_OK: "
                f"components={len(manifest['components'])} output={args.output}"
            )
            return 0
        manifest = verify_bundle_resources(args.resources_dir, pin, version, fake=args.fake)
        print(
            "BUNDLED_RUNTIME_VERIFY_OK: "
            f"components={len(manifest['components'])} arch={manifest['arch']}"
        )
        return 0
    except BundledRuntimeError as error:
        print(f"BUNDLED_RUNTIME_BLOCKED: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
