#!/usr/bin/env python3
"""Deterministic Desktop release dependency inventory, SBOM and license/notice bundle.

D6-E license/notice closure (read-only reuse of the MIN-23 approach):
- reads desktop/Cargo.toml, Cargo.git.toml, Cargo.lock, rune-pin.json,
  minimal/Cargo.toml/lock (no-Rune guard), and `cargo metadata --locked --offline`;
- parses each locked package's declared license expression (SPDX; Cargo legacy
  `A/B` slash forms are normalized to `A OR B` and recorded as raw), source,
  checksum, repository, direct dependency flag and release-graph reachability;
- collects LICENSE/COPYING/NOTICE/UNLICENSE/OFL texts from the local fetched
  registry `.crate` archives (or extracted registry source as fallback) and from
  the pinned Rune git checkout via read-only git object reads; LF-normalizes,
  sorts and SHA-256 hashes every text;
- verifies the six recorded Rune/Inter/Plex/A11y/SVG license copies against the
  pinned Rune checkout and desktop/rune-pin.json;
- emits deterministic THIRD_PARTY_INVENTORY.json, THIRD_PARTY_SBOM.cdx.json,
  THIRD_PARTY_LICENSES.md, THIRD_PARTY_NOTICES.md and a licenses/ bundle
  (pinned copies plus deduplicated normalized texts);
- preserves Rune obligations: rune-svg MIT AND BSD-3-Clause, rune-text-fonts MIT
  AND OFL-1.1 with Inter/IBM Plex, root Rune notices; rune-a11y remains UNKNOWN
  until its AccessKit/Chromium/kurbo notice composition is reviewed;
- registry crates with no license/notice text, or with malformed SPDX, remain
  UNKNOWN with explicit reasons (never silently cleared).

`--require-clear` passes only when every package is traceable (valid SPDX or
explicit workspace MIT, collected/hashes license text, verified notices, and
zero UNKNOWN entries). It is an engineering gate, not legal advice.

Usage:
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR [--require-clear]
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR --verify-output
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tomllib
from dataclasses import dataclass
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DESKTOP = REPO / "desktop"
PIN = DESKTOP / "rune-pin.json"
MANIFEST = DESKTOP / "Cargo.toml"
GIT_MANIFEST = DESKTOP / "Cargo.git.toml"
LOCK = DESKTOP / "Cargo.lock"
THIRD_PARTY = DESKTOP / "THIRD_PARTY_NOTICES.md"
LICENSES_DIR = DESKTOP / "licenses"
ROOT_LICENSE = REPO / "LICENSE"
MINIMAL_MANIFEST = REPO / "minimal/Cargo.toml"
RUNE_URL = "https://github.com/anomalyco/rune"

REQUIRED_LICENSE_FILES = {
    "desktop/licenses/RUNE-LICENSE.txt",
    "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
    "desktop/licenses/Inter-LICENSE.txt",
    "desktop/licenses/IBMPlexMono-LICENSE.txt",
    "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
    "desktop/licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
}

LICENSE_FILE_RE = re.compile(
    r"(?i)(^|[-_.])(licen[cs]es?|copying|notices?|unlicense|ofl)([-_.].*)?$"
)

# Explicit audited Rune MIT workspace crate names. Unknown/new Rune crates stay UNKNOWN.
RUNE_KNOWN_MIT_NAMES = {
    "procwatch",
    "rune",
    "rune-alloc",
    "rune-codecs",
    "rune-core",
    "rune-cpu-boot",
    "rune-dbus",
    "rune-deflate",
    "rune-devtools",
    "rune-edit",
    "rune-el",
    "rune-font",
    "rune-gpu",
    "rune-host",
    "rune-image",
    "rune-json",
    "rune-justify",
    "rune-layout",
    "rune-media-av",
    "rune-media-surface",
    "rune-motion",
    "rune-objc",
    "rune-paint",
    "rune-present",
    "rune-preview",
    "rune-render-core",
    "rune-render-fx",
    "rune-runtime",
    "rune-runtime-a11y",
    "rune-runtime-paint",
    "rune-shape",
    "rune-shell",
    "rune-staging",
    "rune-text",
    "rune-text-raster",
    "rune-text-types",
    "rune-time",
    "rune-transfer",
    "rune-unicode",
    "rune-unix",
    "rune-vector",
    "rune-vk-ffi",
    "rune-wayland",
    "rune-win-com",
    "rune-win32",
    "rune-window",
    "rune-xkb",
}

RUNE_LICENSE_EXCEPTIONS = {
    "rune-svg": {
        "license": "MIT AND BSD-3-Clause",
        "licenseStatus": "traceable",
        "licenseSource": (
            "Rune workspace LICENSE MIT plus pinned rune-svg "
            "LICENSE-BSD-3-CLAUSE (Cargo.toml declares MIT AND BSD-3-Clause)"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
            "desktop/licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt",
        ],
        "requiredRunePaths": [
            "LICENSE",
            "THIRD_PARTY_NOTICES.md",
            "crates/rune-svg/LICENSE-BSD-3-CLAUSE",
        ],
        "reason": "",
    },
    "rune-text-fonts": {
        "license": "MIT AND OFL-1.1",
        "licenseStatus": "traceable",
        "licenseSource": (
            "Rune workspace LICENSE MIT plus bundled Inter and IBM Plex Mono "
            "OFL-1.1 texts (Cargo.toml declares MIT AND OFL-1.1)"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md",
            "desktop/licenses/Inter-LICENSE.txt",
            "desktop/licenses/IBMPlexMono-LICENSE.txt",
        ],
        "requiredRunePaths": [
            "LICENSE",
            "THIRD_PARTY_NOTICES.md",
            "crates/rune-text-fonts/assets/Inter-LICENSE.txt",
            "crates/rune-text-fonts/assets/IBMPlexMono-LICENSE.txt",
        ],
        "reason": "",
    },
    "rune-a11y": {
        "license": "UNKNOWN",
        "licenseStatus": "unknown",
        "licenseSource": (
            "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md: AccessKit "
            "(Apache-2.0 OR MIT), Chromium BSD-style and kurbo "
            "(Apache-2.0 OR MIT) portions require a reviewed notice/license "
            "composition; not reduced to a cleared SPDX expression here"
        ),
        "noticeFiles": [
            "desktop/licenses/RUNE-LICENSE.txt",
            "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md",
        ],
        "requiredRunePaths": [
            "LICENSE",
            "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
        ],
        "reason": (
            "rune-a11y third-party notices (AccessKit Apache-2.0 OR MIT, "
            "Chromium BSD-style, kurbo Apache-2.0 OR MIT) require notice "
            "review; SPDX composition is not cleared"
        ),
    },
}

RUNE_SHARED_NOTICE = "desktop/licenses/RUNE-THIRD_PARTY_NOTICES.md"
RUNE_LICENSE_TEXT = "desktop/licenses/RUNE-LICENSE.txt"
THIRD_PARTY_NOTICES = "desktop/THIRD_PARTY_NOTICES.md"

# SPDX identifiers present in the locked Desktop graph plus common SPDX IDs.
SPDX_IDS = {
    "0BSD",
    "AGPL-3.0-only",
    "AGPL-3.0-or-later",
    "Apache-1.1",
    "Apache-2.0",
    "Artistic-2.0",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-4-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "CDLA-Permissive-2.0",
    "EPL-2.0",
    "EUPL-1.2",
    "GPL-2.0-only",
    "GPL-2.0-or-later",
    "GPL-3.0-only",
    "GPL-3.0-or-later",
    "ISC",
    "LGPL-2.1-only",
    "LGPL-2.1-or-later",
    "LGPL-3.0-only",
    "LGPL-3.0-or-later",
    "MIT",
    "MIT-0",
    "MPL-2.0",
    "OFL-1.1",
    "OpenSSL",
    "PostgreSQL",
    "Python-2.0",
    "Ruby",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Unlicense",
    "Vim",
    "WTFPL",
    "X11",
    "ZPL-2.1",
    "Zlib",
}
SPDX_EXCEPTIONS = {
    "Classpath-exception-2.0",
    "LLVM-exception",
    "GCC-exception-3.1",
    "OpenSSL-exception",
}
LEGACY_SLASH_OR = {
    "MIT/Apache-2.0": "MIT OR Apache-2.0",
    "BSD-3-Clause/MIT": "BSD-3-Clause OR MIT",
}


class LicenseError(Exception):
    """Engineering gate failure (never legal advice)."""


def fail(message: str) -> None:
    print(f"DESKTOP_RELEASE_INPUTS_BLOCKED: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def sha256_text(text: str) -> str:
    return sha256_bytes(text.encode("utf-8"))


def load_toml(path: Path) -> dict:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def normalize_license_text(data: bytes | str) -> str:
    text = data.decode("utf-8", errors="replace") if isinstance(data, bytes) else data
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    # LF normalization plus deterministic trailing-whitespace trim per line.
    text = "\n".join(line.rstrip() for line in text.split("\n"))
    return text.rstrip() + "\n"


def is_license_notice_name(name: str) -> bool:
    return bool(LICENSE_FILE_RE.search(name))


def parse_spdx_expression(raw: str) -> tuple[str | None, str | None]:
    """Validate/normalize a Cargo license expression.

    Legacy Cargo slash forms (`MIT/Apache-2.0`, `BSD-3-Clause/MIT`) are
    normalized to SPDX OR and flagged only by a separate note; all other
    malformed syntax or unknown identifiers are rejected (no silent pass).
    """
    text = (raw or "").strip()
    if not text:
        return None, "empty or missing license expression"
    legacy = False
    if text in LEGACY_SLASH_OR:
        text = LEGACY_SLASH_OR[text]
        legacy = True
    elif "/" in text:
        return None, f"unsupported legacy slash expression {raw!r}"
    tokens = re.findall(r"\(|\)|[^\s()]+", text)
    if not tokens:
        return None, "empty SPDX expression"
    pos = 0

    def peek() -> str | None:
        return tokens[pos] if pos < len(tokens) else None

    def parse_primary() -> str | None:
        nonlocal pos
        token = peek()
        if token is None:
            return None
        if token == "(":
            pos += 1
            value = parse_or()
            if value is None or peek() != ")":
                return None
            pos += 1
            return "(" + value + ")"
        if token in ("AND", "OR", "WITH", ")"):
            return None
        if token not in SPDX_IDS:
            return None
        pos += 1
        return token

    def parse_with() -> str | None:
        nonlocal pos
        left = parse_primary()
        if left is None:
            return None
        if peek() == "WITH":
            pos += 1
            exception = peek()
            if exception not in SPDX_EXCEPTIONS:
                return None
            pos += 1
            return f"{left} WITH {exception}"
        return left

    def parse_and() -> str | None:
        nonlocal pos
        left = parse_with()
        if left is None:
            return None
        while peek() == "AND":
            pos += 1
            right = parse_with()
            if right is None:
                return None
            left = f"{left} AND {right}"
        return left

    def parse_or() -> str | None:
        nonlocal pos
        left = parse_and()
        if left is None:
            return None
        while peek() == "OR":
            pos += 1
            right = parse_and()
            if right is None:
                return None
            left = f"{left} OR {right}"
        return left

    normalized = parse_or()
    if normalized is None or pos != len(tokens):
        return None, f"invalid SPDX license expression {raw!r}"
    # Keep a marker for legacy slash normalization in the caller via raw string.
    return normalized, "legacy-slash-normalized" if legacy else None


def resolve_registry_license(
    declared: str | None, license_text_files: list["LicenseFile"]
) -> tuple[str, str, str]:
    """Return (license, status, reason) for a registry package."""
    normalized, spdx_error = parse_spdx_expression(declared or "")
    if normalized is None:
        return (
            "UNKNOWN",
            "unknown",
            f"invalid or missing SPDX license metadata: {spdx_error}",
        )
    if not license_text_files:
        return (
            normalized,
            "unknown",
            "registry crate ships no LICENSE/COPYING/NOTICE/UNLICENSE text; license text UNKNOWN",
        )
    return normalized, "traceable", ""


def verify_required_files(required: set[str], present: set[str], label: str) -> None:
    missing = sorted(required - present)
    if missing:
        raise LicenseError(f"{label}: missing required files: {', '.join(missing)}")


def verify_hash(path: Path, expected_sha256: str, label: str) -> None:
    if not path.is_file():
        raise LicenseError(f"{label}: missing file {path}")
    actual = sha256(path)
    if actual != expected_sha256:
        raise LicenseError(f"{label}: SHA-256 mismatch for {path}")


@dataclass(frozen=True)
class LicenseFile:
    file: str
    text: str
    sha256: str
    bytes: int
    source: str


def _relative_member_path(name: str, top: str | None) -> str:
    path = Path(name)
    if top and path.parts and path.parts[0] == top:
        path = Path(*path.parts[1:])
    return path.as_posix()


def scan_crate_license_texts(path: Path, package_key: str) -> tuple[list[LicenseFile], list[str]]:
    """Read license/notice texts from a fetched `.crate` archive."""
    files: list[LicenseFile] = []
    errors: list[str] = []
    try:
        with tarfile.open(path, "r:gz") as archive:
            members = sorted(archive.getmembers(), key=lambda item: item.name)
            top = None
            if members:
                first_parts = Path(members[0].name).parts
                if first_parts:
                    top = first_parts[0]
            for member in members:
                if not member.isfile():
                    continue
                base = Path(member.name).name
                if not is_license_notice_name(base):
                    continue
                handle = archive.extractfile(member)
                if handle is None:
                    errors.append(f"cannot read {member.name}")
                    continue
                data = handle.read()
                text = normalize_license_text(data)
                rel = _relative_member_path(member.name, top)
                files.append(
                    LicenseFile(
                        file=rel,
                        text=text,
                        sha256=sha256_text(text),
                        bytes=len(text.encode("utf-8")),
                        source=f"registry-crate:{package_key}",
                    )
                )
    except (tarfile.TarError, OSError) as error:
        errors.append(f"cannot read registry crate archive: {error}")
    files.sort(key=lambda item: item.file)
    return files, errors


def scan_directory_license_texts(directory: Path, package_key: str) -> tuple[list[LicenseFile], list[str]]:
    files: list[LicenseFile] = []
    errors: list[str] = []
    try:
        for path in sorted(directory.rglob("*"), key=lambda item: item.as_posix()):
            if not path.is_file() or not is_license_notice_name(path.name):
                continue
            try:
                text = normalize_license_text(path.read_bytes())
            except OSError as error:
                errors.append(f"cannot read {path.name}: {error}")
                continue
            files.append(
                LicenseFile(
                    file=path.relative_to(directory).as_posix(),
                    text=text,
                    sha256=sha256_text(text),
                    bytes=len(text.encode("utf-8")),
                    source=f"registry-src:{package_key}",
                )
            )
    except OSError as error:
        errors.append(f"cannot scan registry source directory: {error}")
    return files, errors


def crate_cache_path(name: str, version: str) -> Path | None:
    home = Path(os.path.expanduser("~/.cargo/registry/cache"))
    if home.is_dir():
        matches = sorted(home.glob(f"*/{name}-{version}.crate"))
        if matches:
            return matches[0]
    return None


def registry_license_texts(name: str, version: str) -> tuple[list[LicenseFile], list[str]]:
    key = f"{name}@{version}"
    crate = crate_cache_path(name, version)
    if crate is not None:
        files, errors = scan_crate_license_texts(crate, key)
        if files or errors:
            return files, errors
    home = Path(os.path.expanduser("~/.cargo/registry/src"))
    if home.is_dir():
        dirs = sorted(home.glob(f"*/{name}-{version}"))
        if dirs:
            return scan_directory_license_texts(dirs[0], key)
    return [], ["registry crate archive/source not found in local cargo cache (run cargo fetch --locked)"]


def find_rune_src(rev: str) -> Path | None:
    env = os.environ.get("RUNE_SRC")
    candidates: list[Path] = []
    if env:
        candidates.append(Path(env).expanduser())
    homes = []
    if os.environ.get("CARGO_HOME"):
        homes.append(Path(os.environ["CARGO_HOME"]))
    homes.append(Path.home() / ".cargo")
    for home in homes:
        checkouts = home / "git" / "checkouts"
        if checkouts.is_dir():
            candidates.extend(sorted(checkouts.glob("rune-*/*")))
    for candidate in candidates:
        if not (candidate / ".git").exists():
            continue
        result = subprocess.run(
            ["git", "-C", str(candidate), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode == 0 and result.stdout.strip() == rev:
            return candidate.resolve()
    return None


def git_run(src: Path, *args: str) -> bytes:
    result = subprocess.run(
        ["git", "-C", str(src), *args],
        capture_output=True,
        check=False,
    )
    if result.returncode != 0:
        raise LicenseError(
            f"git {' '.join(args)} failed in pinned Rune checkout: "
            f"{result.stderr.decode('utf-8', errors='replace').strip()}"
        )
    return result.stdout


def collect_rune_checkout_texts(src: Path, rev: str, pin: dict) -> dict[str, LicenseFile]:
    head = git_run(src, "rev-parse", "HEAD").decode().strip()
    if head != rev:
        raise LicenseError(f"pinned Rune checkout HEAD {head} != {rev}")
    paths_raw = git_run(src, "ls-tree", "-r", "--name-only", rev).decode("utf-8")
    wanted: list[str] = []
    for path in paths_raw.splitlines():
        base = Path(path).name
        if path in {"LICENSE", "THIRD_PARTY_NOTICES.md"} or (
            path.startswith("crates/") and is_license_notice_name(base)
        ):
            wanted.append(path)
    wanted = sorted(set(wanted))
    texts: dict[str, LicenseFile] = {}
    for path in wanted:
        data = git_run(src, "show", f"{rev}:{path}")
        raw_sha = sha256_bytes(data)
        text = normalize_license_text(data)
        texts[path] = LicenseFile(
            file=path,
            text=text,
            sha256=sha256_text(text),
            bytes=len(text.encode("utf-8")),
            source=f"rune-git@{rev}:{path}",
        )
    # Verify every recorded pinned Rune license source matches the checkout
    # blob (Rune notices cannot be silently missing or modified).
    for entry in pin.get("licenses") or []:
        source_path = entry.get("source_path")
        raw_expected = entry.get("sha256")
        if source_path not in texts:
            raise LicenseError(
                f"pinned Rune checkout missing required notice file {source_path}"
            )
        data = git_run(src, "show", f"{rev}:{source_path}")
        if sha256_bytes(data) != raw_expected:
            raise LicenseError(
                f"pinned Rune notice hash mismatch for {source_path}"
            )
    return texts


def rune_package_texts(
    name: str, rune_texts: dict[str, LicenseFile]
) -> tuple[list[LicenseFile], list[str]]:
    selected: list[LicenseFile] = []
    for path in ("LICENSE", "THIRD_PARTY_NOTICES.md"):
        if path in rune_texts:
            selected.append(rune_texts[path])
    prefix = f"crates/{name}/"
    for path, item in sorted(rune_texts.items()):
        if path.startswith(prefix):
            selected.append(item)
    return selected, sorted({item.file for item in selected})


def rune_required_paths(name: str) -> list[str]:
    if name in RUNE_LICENSE_EXCEPTIONS:
        return list(RUNE_LICENSE_EXCEPTIONS[name].get("requiredRunePaths", []))
    if name in RUNE_KNOWN_MIT_NAMES:
        return ["LICENSE", "THIRD_PARTY_NOTICES.md"]
    return []


def resolve_rune_policy(
    name: str, rune_texts: dict[str, LicenseFile] | None
) -> tuple[str, str, str, list[str]]:
    """Return (license, status, reason, noticeFiles) preserving Rune obligations."""
    if name not in RUNE_KNOWN_MIT_NAMES and name not in RUNE_LICENSE_EXCEPTIONS:
        return (
            "UNKNOWN",
            "unknown",
            "unrecognized Rune package license policy; review before shipping",
            sorted([RUNE_LICENSE_TEXT, RUNE_SHARED_NOTICE]),
        )
    required = rune_required_paths(name)
    available = set((rune_texts or {}).keys())
    missing = [path for path in required if path not in available]
    if missing:
        raise LicenseError(
            f"Rune notice missing for {name}: required pinned source files absent: {', '.join(missing)}"
        )
    if name in RUNE_LICENSE_EXCEPTIONS:
        policy = RUNE_LICENSE_EXCEPTIONS[name]
        return (
            policy["license"],
            policy["licenseStatus"],
            policy["reason"],
            sorted(policy["noticeFiles"]),
        )
    return (
        "MIT",
        "traceable",
        "",
        sorted([RUNE_LICENSE_TEXT, RUNE_SHARED_NOTICE]),
    )


def read_inputs() -> dict:
    for path in (
        PIN,
        MANIFEST,
        GIT_MANIFEST,
        LOCK,
        THIRD_PARTY,
        LICENSES_DIR,
        ROOT_LICENSE,
        MINIMAL_MANIFEST,
    ):
        if not path.exists():
            fail(f"missing release input {path.relative_to(REPO)}")

    pin = json.loads(PIN.read_text(encoding="utf-8"))
    rev = pin.get("rune_rev")
    if not isinstance(rev, str) or len(rev) != 40 or any(c not in "0123456789abcdef" for c in rev):
        fail("desktop/rune-pin.json rune_rev is not a full 40-character SHA")
    if pin.get("rune_git") != RUNE_URL:
        fail("desktop/rune-pin.json rune_git is not the pinned Rune URL")
    lock_hash = sha256(LOCK)
    if pin.get("cargo_lock_sha256") != lock_hash:
        fail(
            "desktop/rune-pin.json cargo_lock_sha256 does not match desktop/Cargo.lock; "
            "regenerate pin/lock input through MIN-47"
        )

    manifest = load_toml(MANIFEST)
    git_manifest = load_toml(GIT_MANIFEST)
    package = manifest.get("package") or {}
    package_name = package.get("name")
    version = package.get("version")
    if not package_name or not version:
        fail("desktop/Cargo.toml missing package.name/version")
    local_packages = {}
    for dep_name, dep in (manifest.get("dependencies") or {}).items():
        if isinstance(dep, dict) and "path" in dep:
            target = (DESKTOP / str(dep["path"])).resolve()
            if target != REPO and REPO not in target.parents:
                fail(f"desktop/Cargo.toml local path dependency {dep_name} escapes the repository")
            crate_manifest = target / "Cargo.toml"
            if not crate_manifest.is_file():
                fail(f"desktop local path dependency {dep_name} has no Cargo.toml")
            crate_package = load_toml(crate_manifest).get("package") or {}
            if crate_package.get("name") != dep_name:
                fail(f"desktop local path dependency {dep_name} package.name mismatch")
            local_packages[dep_name] = {
                "path": str(dep["path"]),
                "license": crate_package.get("license") or "UNKNOWN",
                "manifest": str(crate_manifest.relative_to(REPO)),
            }
    git_local = {
        dep_name: dep.get("path")
        for dep_name, dep in (git_manifest.get("dependencies") or {}).items()
        if isinstance(dep, dict) and "path" in dep
    }
    if git_local != {name: info["path"] for name, info in local_packages.items()}:
        fail("Cargo.toml and Cargo.git.toml local path dependencies differ")
    for label, data in (("Cargo.toml", manifest), ("Cargo.git.toml", git_manifest)):
        if data.get("patch") or data.get("replace"):
            fail(f"desktop/{label} contains patch/replace entries")
        rune = (data.get("dependencies") or {}).get("rune")
        if not isinstance(rune, dict):
            fail(f"desktop/{label} has no rune dependency")
        if rune.get("git") != RUNE_URL or rune.get("rev") != rev:
            fail(f"desktop/{label} rune git/rev does not match desktop/rune-pin.json")
        if "path" in rune:
            fail(f"desktop/{label} rune dependency is a path dependency")
        features = set(rune.get("features") or [])
        if features != set(pin.get("selected_features") or []):
            fail(f"desktop/{label} rune features differ from desktop/rune-pin.json")
    lock = load_toml(LOCK)
    packages = lock.get("package") or []
    by_name = {}
    for pkg in packages:
        by_name.setdefault(pkg.get("name"), []).append(pkg)
    if len(by_name.get(package_name, [])) != 1:
        fail(f"desktop/Cargo.lock must contain exactly one {package_name} package")
    if by_name[package_name][0].get("version") != version:
        fail("desktop/Cargo.lock package version differs from desktop/Cargo.toml")
    expected_source = f"git+{RUNE_URL}?rev={rev}#{rev}"
    git_packages = [p for p in packages if str(p.get("source", "")).startswith("git+")]
    rune_packages = [
        p
        for p in packages
        if p.get("name") == "rune"
        or str(p.get("name", "")).startswith("rune-")
        or p.get("name") == "procwatch"
    ]
    git_names = {p.get("name") for p in git_packages}
    rune_names = {p.get("name") for p in rune_packages}
    if not git_packages or git_names != rune_names:
        fail(
            "desktop/Cargo.lock must source the Rune package set exclusively "
            f"from pinned git (git={sorted(git_names)} rune={sorted(rune_names)})"
        )
    if any(p.get("source") != expected_source for p in rune_packages):
        fail("a Rune git package in desktop/Cargo.lock is not at the pinned URL+rev")
    active_crates = set(pin.get("active_crates") or [])
    if not active_crates or not active_crates <= rune_names:
        fail("desktop/rune-pin.json active_crates are not all present as Rune packages in Cargo.lock")
    if any(p.get("name") == "psychoscript" for p in packages):
        fail("optional psychoscript must not be activated in the desktop lock")
    if any("path" in str(p.get("source", "")) for p in packages):
        fail("desktop/Cargo.lock contains a path source")
    if any("sing-box" in str(p.get("name", "")).lower() for p in packages):
        fail("desktop/Cargo.lock contains a sing-box package")
    local_lock = [p for p in packages if not p.get("source")]
    expected_local = {package_name} | set(local_packages)
    if {p.get("name") for p in local_lock} != expected_local:
        fail(
            "desktop/Cargo.lock local path package set differs from the root "
            f"and desktop path dependencies: lock={sorted(p.get('name') for p in local_lock)} "
            f"expected={sorted(expected_local)}"
        )
    registry = [p for p in packages if str(p.get("source", "")).startswith("registry+")]
    if any(not p.get("checksum") for p in registry):
        fail("desktop/Cargo.lock has a registry package without checksum")
    minimal_deps = load_toml(MINIMAL_MANIFEST).get("dependencies") or {}
    if any("rune" in str(name).lower() for name in minimal_deps):
        fail("minimal/Cargo.toml must not depend on Rune")
    if any(p.get("name") == "rune" for p in (load_toml(REPO / "minimal/Cargo.lock").get("package") or [])):
        fail("minimal/Cargo.lock must not contain Rune")

    licenses = []
    for entry in pin.get("licenses") or []:
        rel = entry.get("file")
        if not rel or not str(rel).startswith("desktop/licenses/"):
            fail("rune-pin.json contains an invalid license file path")
        path = REPO / rel
        if not path.is_file():
            fail(f"missing recorded license file {rel}")
        actual = sha256(path)
        if actual != entry.get("sha256"):
            fail(f"license hash mismatch for {rel}")
        licenses.append(
            {
                "file": rel,
                "sourcePath": entry.get("source_path"),
                "sha256": actual,
            }
        )
    try:
        verify_required_files(
            REQUIRED_LICENSE_FILES,
            {item["file"] for item in licenses},
            "desktop/licenses",
        )
    except LicenseError as error:
        fail(str(error))
    if not THIRD_PARTY.is_file() or not (DESKTOP / "licenses").is_dir():
        fail("desktop THIRD_PARTY_NOTICES.md/licenses missing")

    # Cargo metadata supplies declared SPDX/repository and resolve graph flags.
    try:
        metadata_text = subprocess.run(
            [
                "cargo",
                "metadata",
                "--locked",
                "--offline",
                "--format-version",
                "1",
                "--manifest-path",
                str(MANIFEST),
            ],
            cwd=REPO,
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
        ).stdout
    except subprocess.CalledProcessError as error:
        fail(f"cargo metadata failed: {error.stderr.strip()[:500]}")
    metadata = json.loads(metadata_text)
    metadata_packages = {(p["name"], p["version"]): p for p in metadata.get("packages", [])}
    lock_keys = {(p["name"], p["version"]) for p in packages}
    if set(metadata_packages) != lock_keys:
        fail("cargo metadata package set differs from desktop/Cargo.lock")
    resolve_nodes = {n["id"]: n for n in metadata.get("resolve", {}).get("nodes", [])}
    id_to_key = {p["id"]: (p["name"], p["version"]) for p in metadata.get("packages", [])}
    root_id = metadata.get("resolve", {}).get("root")
    if root_id not in resolve_nodes:
        fail("cargo metadata resolve root missing")
    direct_keys: set[tuple[str, str]] = set()
    for dep in resolve_nodes[root_id].get("deps", []):
        kinds = dep.get("dep_kinds", [])
        if not kinds or any(k.get("kind") in (None, "normal") for k in kinds):
            direct_keys.add(id_to_key[dep["pkg"]])
    release_keys: set[tuple[str, str]] = set()
    stack = [root_id]
    while stack:
        current = stack.pop()
        if current in release_keys:
            continue
        release_keys.add(id_to_key[current])
        for dep in resolve_nodes[current].get("deps", []):
            kinds = dep.get("dep_kinds", [])
            if any(k.get("kind") != "dev" for k in kinds) or not kinds:
                stack.append(dep["pkg"])

    # Pinned Rune checkout texts must exist and match recorded copies.
    rune_src = find_rune_src(rev)
    if rune_src is None:
        fail("pinned Rune checkout not found (set RUNE_SRC or run cargo fetch --locked)")
    try:
        rune_texts = collect_rune_checkout_texts(rune_src, rev, pin)
    except LicenseError as error:
        fail(str(error))

    return {
        "pin": pin,
        "manifest": manifest,
        "package_name": package_name,
        "version": version,
        "lock": lock,
        "lock_hash": lock_hash,
        "packages": packages,
        "rune_packages": rune_packages,
        "registry": registry,
        "local_packages": local_packages,
        "licenses": licenses,
        "third_party_sha256": sha256(THIRD_PARTY),
        "root_license_sha256": sha256(ROOT_LICENSE),
        "root_license_bytes": ROOT_LICENSE.read_bytes(),
        "metadata_packages": metadata_packages,
        "direct_keys": direct_keys,
        "release_keys": release_keys,
        "rune_texts": rune_texts,
        "rune_rev": rev,
    }


def _markdown_fence(text: str) -> str:
    # License texts are plain text; use a text fence and guard an embedded ```.
    fence = "```"
    while fence in text:
        fence += "`"
    return f"{fence}text\n{text.rstrip()}\n{fence}"


def build_outputs(inputs: dict) -> tuple[dict, dict, dict[str, bytes]]:
    pin = inputs["pin"]
    package_name = inputs["package_name"]
    version = inputs["version"]
    rune_names = {p["name"] for p in inputs["rune_packages"]}
    local_packages = inputs.get("local_packages") or {}
    metadata_packages = inputs["metadata_packages"]
    direct_keys = inputs["direct_keys"]
    release_keys = inputs["release_keys"]
    rune_texts = inputs["rune_texts"]
    rune_rev = inputs["rune_rev"]
    available_pinned = {item["file"]: item for item in inputs["licenses"]}

    packages_sorted = sorted(
        inputs["packages"], key=lambda p: (p.get("name", ""), p.get("version", ""))
    )
    entries: list[dict] = []
    unknowns: list[dict] = []
    unique_texts: dict[str, dict] = {}
    bundle_license_files: dict[str, bytes] = {}
    total_text_occurrences = 0

    def register_text(item: LicenseFile, package_key: str) -> str:
        nonlocal total_text_occurrences
        total_text_occurrences += 1
        bundle_path = f"licenses/texts/{item.sha256}.txt"
        if item.sha256 not in unique_texts:
            unique_texts[item.sha256] = {
                "sha256": item.sha256,
                "bytes": item.bytes,
                "normalized": True,
                "bundlePath": bundle_path,
                "text": item.text,
                "usedBy": [],
                "sourceFiles": [],
            }
            bundle_license_files[bundle_path] = item.text.encode("utf-8")
        record = unique_texts[item.sha256]
        record["usedBy"].append(package_key)
        if item.file not in record["sourceFiles"]:
            record["sourceFiles"].append(item.file)
        return bundle_path

    # Pinned recorded license copies are copied raw (byte-for-byte verified).
    for rel, item in sorted(available_pinned.items()):
        name = Path(rel).name
        bundle_license_files[f"licenses/{name}"] = (REPO / rel).read_bytes()

    def make_license_record(item: LicenseFile, package_key: str) -> dict:
        bundle_path = register_text(item, package_key)
        return {
            "file": item.file,
            "source": item.source,
            "sha256": item.sha256,
            "bytes": item.bytes,
            "normalized": True,
            "bundlePath": bundle_path,
        }

    def check_pinned_notice_files(files: list[str], owner: str) -> None:
        for rel in files:
            if rel.startswith("desktop/licenses/") and rel not in available_pinned:
                raise LicenseError(f"{owner} references an unrecorded pinned license file {rel}")
            if not (REPO / rel).is_file() and rel not in {"THIRD_PARTY_NOTICES.md", "LICENSE"}:
                raise LicenseError(f"{owner} references missing notice file {rel}")

    for pkg in packages_sorted:
        name = pkg.get("name", "")
        version_out = pkg.get("version", "")
        source = pkg.get("source")
        package_key = f"{name}@{version_out}"
        meta = metadata_packages[(name, version_out)]
        repo = meta.get("repository")
        declared_raw = meta.get("license")
        direct = (name, version_out) in direct_keys
        in_release = (name, version_out) in release_keys
        license_files: list[dict] = []
        notice_files: list[str] = []
        notice_required = False
        reason = ""
        if name in rune_names:
            kind = "rune-git"
            repo = repo or RUNE_URL
            texts, _ = rune_package_texts(name, rune_texts)
            try:
                license_expr, license_status, reason, notice_files = resolve_rune_policy(
                    name, rune_texts
                )
            except LicenseError as error:
                raise LicenseError(str(error)) from error
            check_pinned_notice_files(notice_files, name)
            for item in texts:
                license_files.append(make_license_record(item, package_key))
            notice_required = bool(notice_files) or bool(texts)
            license_source = (
                f"pinned Rune source {RUNE_URL}@{rune_rev} + recorded desktop/licenses/*"
            )
            if license_status == "unknown":
                unknowns.append(
                    {
                        "id": f"license:{package_key}",
                        "kind": "rune",
                        "status": "UNKNOWN",
                        "reason": reason or "license policy requires review",
                        "declaredLicense": declared_raw,
                        "repository": repo,
                    }
                )
        elif name == package_name or name in local_packages:
            kind = "workspace"
            if name == package_name:
                license_expr = "MIT"
                license_source = "LICENSE (ProxyBot MIT), root notice bundle"
                license_status = "traceable"
            else:
                local = local_packages[name]
                raw_license = local["license"]
                normalized, spdx_error = parse_spdx_expression(raw_license)
                if normalized == "MIT" and spdx_error is None:
                    license_expr = normalized
                    license_source = f"{local['manifest']} license = {raw_license} + root LICENSE"
                    license_status = "traceable"
                else:
                    license_expr = normalized or "UNKNOWN"
                    license_source = f"{local['manifest']} license = {raw_license}"
                    license_status = "unknown"
                    reason = (
                        f"local workspace package license {raw_license!r} is not cleared as MIT"
                        if spdx_error is None
                        else f"invalid local SPDX license: {spdx_error}"
                    )
            notice_files = sorted(["LICENSE", "THIRD_PARTY_NOTICES.md"])
            notice_required = True
            check_pinned_notice_files(notice_files, name)
            root_text = normalize_license_text(inputs["root_license_bytes"])
            root_item = LicenseFile(
                file="LICENSE",
                text=root_text,
                sha256=sha256_text(root_text),
                bytes=len(root_text.encode("utf-8")),
                source="repo:LICENSE",
            )
            license_files.append(make_license_record(root_item, package_key))
            if license_status == "unknown":
                unknowns.append(
                    {
                        "id": f"license:{package_key}",
                        "kind": "workspace",
                        "status": "UNKNOWN",
                        "reason": reason,
                        "declaredLicense": declared_raw or local_packages.get(name, {}).get("license"),
                        "repository": repo,
                    }
                )
        elif str(source or "").startswith("registry+"):
            kind = "registry"
            texts, scan_errors = registry_license_texts(name, version_out)
            license_expr, license_status, reason = resolve_registry_license(declared_raw, texts)
            if scan_errors and license_status == "unknown":
                reason = "; ".join(scan_errors + ([reason] if reason else []))
            check_pinned_notice_files([], name)
            for item in texts:
                license_files.append(make_license_record(item, package_key))
            bundle_paths = sorted({item["bundlePath"] for item in license_files})
            notice_files = bundle_paths
            notice_required = bool(license_files)
            license_source = (
                "Cargo metadata SPDX/license expression + bundled crate license/notice texts "
                "(normalized, SHA-256 hashed)"
                if license_status == "traceable"
                else "Cargo metadata SPDX/license expression + local crate text scan (incomplete/UNKNOWN)"
            )
            if license_status == "unknown":
                unknowns.append(
                    {
                        "id": f"license:{package_key}",
                        "kind": "registry",
                        "status": "UNKNOWN",
                        "reason": reason,
                        "declaredLicense": declared_raw,
                        "repository": repo,
                    }
                )
        else:
            kind = "workspace"
            license_expr = "UNKNOWN"
            license_status = "unknown"
            reason = "package without recognized source/kind or license policy"
            license_source = "UNKNOWN"
            unknowns.append(
                {
                    "id": f"license:{package_key}",
                    "kind": kind,
                    "status": "UNKNOWN",
                    "reason": reason,
                    "declaredLicense": declared_raw,
                    "repository": repo,
                }
            )
        entries.append(
            {
                "name": name,
                "version": version_out,
                "kind": kind,
                "source": source,
                "checksum": pkg.get("checksum"),
                "repository": repo,
                "direct": direct,
                "releaseGraph": in_release,
                "license": license_expr,
                "declaredLicenseRaw": declared_raw,
                "licenseStatus": license_status,
                "licenseSource": license_source,
                "noticeRequired": notice_required,
                "noticeFiles": sorted(set(notice_files)),
                "licenseFiles": license_files,
            }
        )

    both_parties = sorted(
        unique_texts.values(), key=lambda item: (item["sha256"], item["bundlePath"])
    )
    for item in both_parties:
        item["usedBy"] = sorted(set(item["usedBy"]))
        item["sourceFiles"] = sorted(set(item["sourceFiles"]))

    # Deterministic generated NOTICES (notice/attribution index + remaining UNKNOWN).
    unknown_lines = [
        "# ProxyBot Desktop third-party notices and license bundle (generated)",
        "",
        "Generated deterministically by `.github/scripts/desktop_release_inventory.py`",
        "from desktop/Cargo.lock, cargo metadata, local fetched registry `.crate`",
        "texts and the pinned Rune checkout. Do not edit generated files by hand;",
        "rerun the generator. This is an engineering inventory/notice bundle, not",
        "legal advice and not legal clearance.",
        "",
        f"- Locked packages: {len(entries)} (Rune git={len(inputs['rune_packages'])}, "
        f"registry={len(inputs['registry'])}, workspace={sum(1 for p in entries if p['kind'] == 'workspace')})",
        f"- License status: traceable={sum(1 for e in entries if e['licenseStatus'] == 'traceable')}, "
        f"UNKNOWN={len(unknowns)}",
        f"- Collected license/notice text files: {total_text_occurrences} occurrences, "
        f"{len(both_parties)} unique normalized texts",
        f"- Lockfile SHA-256: `{inputs['lock_hash']}`",
        f"- Pinned Rune: `{pin.get('rune_git')}` @ `{rune_rev}`",
        f"- Legal advice: false; remaining UNKNOWN blocks `--require-clear`.",
        "",
        "## Pinned Rune obligations (preserved)",
        "",
        "- Root Rune workspace MIT license (`RUNE-LICENSE.txt`) and root",
        "  `THIRD_PARTY_NOTICES.md` are verified against the pinned checkout.",
        "- `rune-svg`: `MIT AND BSD-3-Clause` with `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt`.",
        "- `rune-text-fonts`: `MIT AND OFL-1.1` with `Inter-LICENSE.txt` and",
        "  `IBMPlexMono-LICENSE.txt`.",
        "- `rune-a11y`: **UNKNOWN** — AccessKit (Apache-2.0 OR MIT), Chromium",
        "  BSD-style and kurbo (Apache-2.0 OR MIT) notices remain in",
        "  `RUNE-A11Y-THIRD_PARTY_NOTICES.md` and are not reduced to cleared SPDX.",
        "",
        "## Remaining UNKNOWN / unresolved license packages",
        "",
    ]
    if unknowns:
        for item in sorted(unknowns, key=lambda x: x["id"]):
            unknown_lines.append(
                f"- `{item['id']}` ({item['kind']}): {item['reason']} "
                f"[declared={item.get('declaredLicense')!r} repo={item.get('repository')!r}]"
            )
    else:
        unknown_lines.append("- None (all packages traceable in this inventory).")
    unknown_lines += [
        "",
        "## Per-package notice index",
        "",
        "Full license/notice texts are in `THIRD_PARTY_LICENSES.md` and the",
        "`licenses/texts/<sha256>.txt` files; pinned Rune copies are under",
        "`licenses/` with their original names.",
        "",
    ]
    for entry in entries:
        unknown_lines.append(
            f"- `{entry['name']}@{entry['version']}` [{entry['kind']}] "
            f"license={entry['license']} status={entry['licenseStatus']} "
            f"direct={str(entry['direct']).lower()} releaseGraph={str(entry['releaseGraph']).lower()} "
            f"texts={len(entry['licenseFiles'])}"
        )
    unknown_lines += [
        "",
        "## Normalized license/notice texts",
        "",
        "Each unique LF-normalized text is stored once under its SHA-256;",
        "`THIRD_PARTY_LICENSES.md` carries the full readable bundle text.",
        "",
    ]
    for item in both_parties:
        unknown_lines.append(
            f"- `{item['bundlePath']}` sha256=`{item['sha256']}` bytes={item['bytes']} "
            f"usedBy={len(item['usedBy'])}"
        )
    notices_text = "\n".join(unknown_lines).rstrip() + "\n"

    license_lines = [
        "# ProxyBot Desktop third-party license and notice texts (generated)",
        "",
        "Generated by `.github/scripts/desktop_release_inventory.py`. Every text",
        "below was read from local fetched registry `.crate` archives or the",
        "pinned Rune git checkout, LF-normalized, sorted and SHA-256 hashed.",
        "This is an engineering notice bundle, not legal advice.",
        "",
        f"Lockfile SHA-256: `{inputs['lock_hash']}`; Rune rev `{rune_rev}`.",
        f"Packages: {len(entries)}; UNKNOWN: {len(unknowns)}; unique texts: {len(both_parties)}.",
        "",
        "## Unique license and notice texts",
        "",
    ]
    for item in both_parties:
        license_lines += [
            f"### SHA-256 `{item['sha256']}`",
            "",
            f"- Bundle file: `{item['bundlePath']}`",
            f"- Used by: {', '.join(item['usedBy'])}",
            f"- Source filenames: {', '.join(item['sourceFiles'])}",
            "",
            _markdown_fence(item["text"]),
            "",
        ]
    licenses_text = "\n".join(license_lines).rstrip() + "\n"

    bundle_files: dict[str, bytes] = dict(bundle_license_files)
    bundle_files["LICENSE"] = inputs["root_license_bytes"]
    bundle_files["THIRD_PARTY_NOTICES.md"] = notices_text.encode("utf-8")
    bundle_files["THIRD_PARTY_LICENSES.md"] = licenses_text.encode("utf-8")
    bundle_records = [
        {"path": path, "sha256": sha256_bytes(data), "bytes": len(data)}
        for path, data in sorted(bundle_files.items())
    ]

    summary = {
        "lock_packages": len(entries),
        "rune_git_packages": len(inputs["rune_packages"]),
        "registry_packages": len(inputs["registry"]),
        "workspace_packages": sum(1 for p in inputs["packages"] if not p.get("source")),
        "recorded_license_files": len(inputs["licenses"]),
        "license_files_verified": True,
        "traceable_packages": sum(1 for e in entries if e["licenseStatus"] == "traceable"),
        "unknown_license_packages": len(unknowns),
        "unknown_registry_packages": sum(1 for u in unknowns if u["kind"] == "registry"),
        "unknown_rune_packages": sum(1 for u in unknowns if u["kind"] == "rune"),
        "unknown_workspace_packages": sum(1 for u in unknowns if u["kind"] == "workspace"),
        "notice_required_packages": sum(1 for e in entries if e["noticeRequired"]),
        "direct_packages": sum(1 for e in entries if e["direct"]),
        "release_graph_packages": sum(1 for e in entries if e["releaseGraph"]),
        "license_text_files_collected": total_text_occurrences,
        "unique_license_texts": len(both_parties),
        "license_text_bytes": sum(item["bytes"] for item in both_parties),
        "bundle_license_files": len(bundle_records),
        "clear_for_release": len(unknowns) == 0
        and all(e["licenseStatus"] == "traceable" for e in entries),
        "unknown_packages": sorted(u["id"] for u in unknowns),
    }

    inventory = {
        "schemaVersion": 2,
        "generator": ".github/scripts/desktop_release_inventory.py",
        "scope": {
            "product": "proxybot-desktop",
            "package": package_name,
            "version": version,
            "lockfile": "desktop/Cargo.lock",
            "lockfile_sha256": inputs["lock_hash"],
            "rune_pin": "desktop/rune-pin.json",
            "rune_url": pin.get("rune_git"),
            "rune_rev": rune_rev,
            "rune_selected_features": pin.get("selected_features"),
            "rune_active_crates": len(pin.get("active_crates") or []),
            "rune_verified_blob_count": pin.get("verified_blob_count"),
            "third_party_notices_input": "desktop/THIRD_PARTY_NOTICES.md",
            "third_party_notices_input_sha256": inputs["third_party_sha256"],
            "root_license_sha256": inputs["root_license_sha256"],
            "release_graph_definition": (
                "cargo metadata resolve from root across normal/build edges "
                "(including target-specific dependencies; dev edges excluded)"
            ),
            "license_text_normalization": "UTF-8 decode, CRLF/CR to LF, per-line trailing whitespace trimmed, trailing LF",
            "legal_advice": False,
        },
        "summary": summary,
        "licensePolicy": {
            "unknownBlocksStable": True,
            "clearanceCondition": (
                "traceable = valid normalized SPDX expression + collected/HASHED license "
                "text(s); Rune policy notices matched to pinned checkout; UNKNOWN packages "
                "or missing Rune notices block --require-clear (engineering gate, not legal advice)"
            ),
            "runeDefault": (
                "MIT only for RUNE_KNOWN_MIT_NAMES plus verified pinned Rune workspace LICENSE "
                "and root THIRD_PARTY_NOTICES; package-specific exceptions below; unrecognized "
                "Rune packages are UNKNOWN"
            ),
            "runeKnownMitPackages": sorted(RUNE_KNOWN_MIT_NAMES),
            "runeExceptions": {
                name: {
                    "license": policy["license"],
                    "licenseStatus": policy["licenseStatus"],
                    "noticeFiles": sorted(policy["noticeFiles"]),
                    "requiredRunePaths": policy.get("requiredRunePaths", []),
                    "reason": policy["reason"],
                }
                for name, policy in sorted(RUNE_LICENSE_EXCEPTIONS.items())
            },
            "localWorkspacePackages": {
                name: {"license": info["license"], "manifest": info["manifest"]}
                for name, info in sorted(local_packages.items())
            },
            "registryPolicy": (
                "declared license parsed as SPDX (legacy A/B slash forms normalized to A OR B); "
                "crate license/notice text files collected from local fetched .crate; missing "
                "text or malformed SPDX remains UNKNOWN"
            ),
        },
        "licenses": inputs["licenses"],
        "licenseTexts": [
            {
                "sha256": item["sha256"],
                "bytes": item["bytes"],
                "normalized": True,
                "bundlePath": item["bundlePath"],
                "usedBy": item["usedBy"],
                "sourceFiles": item["sourceFiles"],
            }
            for item in both_parties
        ],
        "bundle": {
            "thirdPartyNotices": "THIRD_PARTY_NOTICES.md",
            "thirdPartyNoticesSha256": sha256_text(notices_text),
            "thirdPartyLicenses": "THIRD_PARTY_LICENSES.md",
            "thirdPartyLicensesSha256": sha256_text(licenses_text),
            "files": bundle_records,
        },
        "packages": entries,
        "unknowns": sorted(unknowns, key=lambda item: item["id"]),
    }

    components = []
    for entry in entries:
        if entry["name"] == package_name:
            continue
        name = entry["name"]
        ver = entry["version"]
        rune = entry["kind"] == "rune-git"
        ref = f"{'rune' if rune else 'cargo'}:{name}@{ver}"
        if entry["licenseStatus"] == "unknown":
            if entry["license"] == "UNKNOWN":
                license_choice = [{"name": f"UNKNOWN — {name} license/notice requires review"}]
            else:
                license_choice = [
                    {"name": f"UNKNOWN — declared {entry['license']} has incomplete license text/notice"}
                ]
        elif " AND " in entry["license"] or " OR " in entry["license"]:
            license_choice = [{"expression": entry["license"]}]
        else:
            license_choice = [{"license": {"id": entry["license"]}}]
        properties = [
            {"name": "proxybot:source", "value": str(entry["source"] or "workspace")},
            {"name": "proxybot:license_status", "value": entry["licenseStatus"]},
            {"name": "proxybot:license_declared_raw", "value": str(entry["declaredLicenseRaw"])},
            {"name": "proxybot:direct", "value": "true" if entry["direct"] else "false"},
            {"name": "proxybot:release_graph", "value": "true" if entry["releaseGraph"] else "false"},
            {"name": "proxybot:notice_required", "value": "true" if entry["noticeRequired"] else "false"},
        ]
        if entry["repository"]:
            properties.append({"name": "proxybot:repository", "value": entry["repository"]})
        if entry["noticeFiles"]:
            properties.append({"name": "proxybot:notice_files", "value": ",".join(entry["noticeFiles"])})
        if entry["licenseFiles"]:
            properties.append(
                {
                    "name": "proxybot:license_text_sha256",
                    "value": ",".join(sorted({f["sha256"] for f in entry["licenseFiles"]})),
                }
            )
        if entry.get("checksum"):
            properties.append({"name": "proxybot:cargo_checksum", "value": entry["checksum"]})
        component = {
            "type": "library",
            "bom-ref": ref,
            "name": name,
            "version": ver,
            "purl": f"pkg:cargo/{name}@{ver}",
            "licenses": license_choice,
            "properties": properties,
        }
        if rune:
            component["externalReferences"] = [{"type": "vcs", "url": RUNE_URL}]
            properties.append({"name": "proxybot:rune_rev", "value": rune_rev})
        components.append(component)
    components.sort(key=lambda item: item["bom-ref"])
    summary["sbom_components"] = len(components)
    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "proxybot-desktop-release-inventory",
                        "version": "2",
                    }
                ]
            },
            "component": {
                "type": "application",
                "bom-ref": f"workspace:{package_name}@{version}",
                "name": package_name,
                "version": version,
                "licenses": [{"license": {"id": "MIT"}}],
            },
            "properties": [
                {"name": "proxybot:lockfile_sha256", "value": inputs["lock_hash"]},
                {"name": "proxybot:rune_rev", "value": rune_rev},
                {"name": "proxybot:inventory_schema", "value": "2"},
            ],
        },
        "components": components,
    }
    files = {
        "THIRD_PARTY_INVENTORY.json": (json.dumps(inventory, indent=2, sort_keys=True) + "\n").encode("utf-8"),
        "THIRD_PARTY_SBOM.cdx.json": (json.dumps(sbom, indent=2, sort_keys=True) + "\n").encode("utf-8"),
        **bundle_files,
    }
    return inventory, sbom, files


def verify_bundle_integrity(output_dir: Path, inventory: dict, strict: bool = True) -> None:
    """Verify every generated bundle file against inventory.bundle.files and
    ensure no unlisted files exist (inventory/SBOM themselves are separate)."""
    if not output_dir.is_dir():
        raise LicenseError(f"bundle output directory missing: {output_dir}")
    records = (inventory.get("bundle") or {}).get("files") or []
    expected_paths = set()
    for record in records:
        rel = record.get("path")
        if not isinstance(rel, str) or not rel or rel.startswith("/") or ".." in Path(rel).parts:
            raise LicenseError(f"invalid bundle file path: {rel!r}")
        expected_paths.add(rel)
        path = output_dir / rel
        if not path.is_file():
            raise LicenseError(f"bundle file missing: {rel}")
        if sha256(path) != record.get("sha256") or path.stat().st_size != record.get("bytes"):
            raise LicenseError(f"bundle file hash/bytes mismatch: {rel}")
    if strict:
        actual = {
            path.relative_to(output_dir).as_posix()
            for path in output_dir.rglob("*")
            if path.is_file()
            and path.name not in {"THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json"}
        }
        if actual != expected_paths:
            raise LicenseError(
                f"bundle file set differs from inventory: extra={sorted(actual - expected_paths)[:5]} "
                f"missing={sorted(expected_paths - actual)[:5]}"
            )
    notices = (inventory.get("bundle") or {}).get("thirdPartyNoticesSha256")
    licenses = (inventory.get("bundle") or {}).get("thirdPartyLicensesSha256")
    if notices != sha256(output_dir / "THIRD_PARTY_NOTICES.md"):
        raise LicenseError("THIRD_PARTY_NOTICES.md hash differs from inventory")
    if licenses != sha256(output_dir / "THIRD_PARTY_LICENSES.md"):
        raise LicenseError("THIRD_PARTY_LICENSES.md hash differs from inventory")


def require_clear_failures(inventory: dict) -> list[str]:
    summary = inventory.get("summary") or {}
    failures: list[str] = []
    if summary.get("unknown_license_packages", 0) != 0:
        failures.append(
            f"{summary.get('unknown_license_packages')} UNKNOWN license packages block stable and release"
        )
    if summary.get("clear_for_release") is not True:
        failures.append("inventory summary clear_for_release is not true")
    for entry in inventory.get("packages") or []:
        if entry.get("licenseStatus") != "traceable":
            failures.append(
                f"package {entry.get('name')}@{entry.get('version')} is not traceable"
            )
        if not isinstance(entry.get("license"), str) or entry["license"] in ("", "UNKNOWN"):
            failures.append(f"package {entry.get('name')}@{entry.get('version')} has no valid license")
        if entry.get("noticeRequired") and not entry.get("noticeFiles"):
            failures.append(f"package {entry.get('name')}@{entry.get('version')} missing notice files")
        for item in entry.get("licenseFiles") or []:
            if not item.get("sha256") or not item.get("bundlePath"):
                failures.append(
                    f"package {entry.get('name')}@{entry.get('version')} has incomplete license text record"
                )
    if inventory.get("summary", {}).get("license_files_verified") is not True:
        failures.append("recorded pinned license files were not verified")
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--verify-inputs", action="store_true")
    parser.add_argument(
        "--require-clear",
        action="store_true",
        help="fail closed unless every package license/notice is traceable; Preview/stable gate",
    )
    parser.add_argument(
        "--verify-output",
        action="store_true",
        help="after generation, verify generated bundle hashes/files against inventory",
    )
    args = parser.parse_args()
    try:
        inputs = read_inputs()
        inventory, sbom, files = build_outputs(inputs)
        if args.require_clear:
            failures = require_clear_failures(inventory)
            if failures:
                fail(
                    "; ".join(failures[:12])
                    + (f"; ... {len(failures) - 12} more" if len(failures) > 12 else "")
                )
        args.output_dir.mkdir(parents=True, exist_ok=True)
        for rel, data in files.items():
            path = args.output_dir / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        try:
            verify_bundle_integrity(args.output_dir, inventory)
        except LicenseError as error:
            fail(str(error))
        if args.verify_output:
            # Full deterministic self-check: reload from disk and verify hashes.
            reloaded = json.loads((args.output_dir / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
            try:
                verify_bundle_integrity(args.output_dir, reloaded)
            except LicenseError as error:
                fail(str(error))
    except LicenseError as error:
        fail(str(error))
    summary = inventory["summary"]
    print(
        "DESKTOP_RELEASE_INPUTS: OK "
        f"packages={len(inputs['packages'])} rune_git={len(inputs['rune_packages'])} "
        f"registry={len(inputs['registry'])} licenses={len(inputs['licenses'])} "
        f"traceable={summary['traceable_packages']} "
        f"unknown_licenses={summary['unknown_license_packages']} "
        f"unknown_registry={summary['unknown_registry_packages']} "
        f"unknown_rune={summary['unknown_rune_packages']} "
        f"notice_required={summary['notice_required_packages']} "
        f"unique_texts={summary['unique_license_texts']} "
        f"bundle_files={summary['bundle_license_files']} "
        f"sbom_components={summary['sbom_components']} "
        f"lock_sha256={inputs['lock_hash']}"
    )
    for rel in sorted(files):
        path = args.output_dir / rel
        print(f"wrote {path} ({path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
