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
- reads the pinned `.github/scripts/desktop_license_provenance.json` manifest
  and its raw texts for registry packages whose published `.crate` carries no
  license file. It verifies the package version, Cargo.lock source/checksum,
  the published `.crate` archive checksum and `.cargo_vcs_info.json` commit,
  the official GitHub repository, the exact commit/tag, raw and LF-normalized
  text hashes, the explicit SPDX expression/options and the file scope. An
  absent, wrong, stale or unverifiable provenance entry leaves the package
  UNKNOWN with an explicit reason (never silently cleared);
- preserves Rune obligations: rune-svg MIT AND BSD-3-Clause, rune-text-fonts MIT
  AND OFL-1.1 with Inter/IBM Plex, root Rune notices; rune-a11y remains UNKNOWN:
  AccessKit commits f3026222/6d0a5fe and their license texts plus kurbo 0.8.3
  license texts are pinned and hash-verified in
  .github/scripts/desktop_rune_a11y_provenance.json, but Chromium's exact
  upstream revision and the complete Chromium-derived file-level boundary are
  not verifiable, so no combined SPDX composition/legal conclusion is invented;
- registry crates with no license/notice text, or with malformed SPDX, remain
  UNKNOWN with explicit reasons (never silently cleared).

Strict `--require-clear` passes only when every package is traceable (valid SPDX
or explicit workspace MIT, collected/hashes license text, verified notices, and
zero UNKNOWN entries). The open-source-community Preview must additionally pass
the explicit, owner-approved, hash-pinned `--community-release-policy` (only
the pinned rune-a11y UNKNOWN is allowed, with AccessKit/kurbo/Chromium texts,
RUNE-A11Y notice, registry notices and SBOM verified); strict invocation
without that policy and stable/commercial mode remain fail-closed. This is an
engineering gate, not legal advice.

Usage:
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR [--require-clear]
  python3 .github/scripts/desktop_release_inventory.py --output-dir DIR \
    --require-clear --community-release-policy PATH [--verify-output]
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
from pathlib import Path, PurePosixPath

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

PROVENANCE_REL = ".github/scripts/desktop_license_provenance.json"
PROVENANCE_MANIFEST = REPO / PROVENANCE_REL
PROVENANCE_DIR = PROVENANCE_MANIFEST.parent / "desktop_license_provenance"
PROVENANCE_SCHEMA_VERSION = 1
RUNE_A11Y_PROVENANCE_REL = ".github/scripts/desktop_rune_a11y_provenance.json"
RUNE_A11Y_PROVENANCE = REPO / RUNE_A11Y_PROVENANCE_REL
RUNE_A11Y_NOTICE_PATH = "crates/rune-a11y/THIRD_PARTY_NOTICES.md"
RUNE_A11Y_NOTICE_SHA256 = "9d913071222ef70d1c88f162256ff5b0e487eca5cfa70672f06ade2931828966"
RUNE_A11Y_ACCESSKIT_COMMITS = (
    "f3026222559c7f5f46d8f25cb7404de68eb149f0",
    "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8",
)
RUNE_A11Y_ACCESSKIT_CRATES = {
    "f3026222559c7f5f46d8f25cb7404de68eb149f0": {
        "accesskit": ("0.25.2", "accesskit"),
        "accesskit_macos": ("0.27.2", "adapters/macos"),
        "accesskit_atspi_common": ("0.21.1", "adapters/atspi-common"),
        "accesskit_unix": ("0.24.1", "adapters/unix"),
        "accesskit_windows": ("0.35.2", "adapters/windows"),
    },
    "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8": {
        "accesskit_consumer": ("0.39.3", "accesskit_consumer"),
        "accesskit_android": ("0.10.0", "adapters/android"),
    },
}
RUNE_A11Y_ACCESSKIT_LICENSE_HASHES = {
    "LICENSE-MIT": (
        "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3",
        "MIT",
    ),
    "LICENSE-APACHE": (
        "62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a",
        "Apache-2.0",
    ),
    "LICENSE.chromium": (
        "845022e0c1db1abb41a6ba4cd3c4b674ec290f3359d9d3c78ae558d4c0ed9308",
        None,
    ),
}
RUNE_A11Y_KURBO_VERSION = "0.8.3"
RUNE_A11Y_KURBO_COMMIT = "1ca29449bb4e654baa45ee7f9b901d642c1efc1d"
RUNE_A11Y_KURBO_CHECKSUM = "7a53776d271cfb873b17c618af0298445c88afc52837f3e948fa3fafd131f449"
RUNE_A11Y_KURBO_LICENSE_HASHES = {
    "LICENSE-MIT": (
        "23c23145f6eac25c28cdcc03d38506a5712a9a8cffb5bd5301457f6173ea696e",
        "MIT",
    ),
    "LICENSE-APACHE": (
        "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
        "Apache-2.0",
    ),
}
RUNE_A11Y_ACCESSKIT_COMMIT_META = {
    "f3026222559c7f5f46d8f25cb7404de68eb149f0": {
        "date": "2026-10-25T21:59:33+01:00",
        "subject": "chore: release main (#814)",
        "tags": [
            "accesskit-v0.25.2",
            "accesskit_macos-v0.27.2",
            "accesskit_atspi_common-v0.21.1",
            "accesskit_unix-v0.24.1",
            "accesskit_windows-v0.35.2",
        ],
        "evidenceMinItems": 3,
        "evidenceRequired": ["f3026222", "0.25.2", "0.39.3"],
    },
    "6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8": {
        "date": "2026-12-06T19:06:16+01:00",
        "subject": "chore: release main (#850)",
        "tags": ["accesskit_consumer-v0.39.3", "accesskit_android-v0.10.0"],
        "evidenceMinItems": 2,
        "evidenceRequired": ["6d0a5fef", "0.39.3", "0.10.0"],
    },
}
RUNE_A11Y_ACCESSKIT_BOUNDARY_EVIDENCE_REQUIRED = [
    "5dca124e0",
    "05577baf4",
    "5cf19e485",
    "62f3cd957",
    "a26c0568d",
    "8bdbb3717",
    "not byte-identical",
]
RUNE_A11Y_KURBO_EVIDENCE_REQUIRED = [
    "4811152",
    "0.8.3",
    "7a53776d271cfb873b17c618af0298445c88afc52837f3e948fa3fafd131f449",
    "e1ff4ea0a717b29bc677fdce09d3973f2ef67ec1309a67ef37b73407decdb648",
    "2f2c37da6a856f1463c593bd2c01d07f237951556c3f72594cb05a2561afa7ed",
    "8345a63f1e725b89f2857505e32c7268d46be09bb8f1e8ba1e45f43630d8f696",
    "adapted/trimmed",
]
RUNE_A11Y_KURBO_BOUNDARY = {
    "runePath": "crates/rune-a11y/src/geometry.rs",
    "runeSha256": "e1ff4ea0a717b29bc677fdce09d3973f2ef67ec1309a67ef37b73407decdb648",
    "accesskitPath": "accesskit/src/geometry.rs",
    "accesskitCommit": "f3026222559c7f5f46d8f25cb7404de68eb149f0",
    "accesskitSha256": "2f2c37da6a856f1463c593bd2c01d07f237951556c3f72594cb05a2561afa7ed",
    "accesskitSourceCommit": "48111521439b76c1a8687418a4b20f9b705eac6d",
    "accesskit4811152Sha256": "8345a63f1e725b89f2857505e32c7268d46be09bb8f1e8ba1e45f43630d8f696",
    "note": "Rune geometry is adapted/trimmed from AccessKit geometry.rs, which bundles a subset of kurbo 0.8.3.",
}
RUNE_A11Y_CHROMIUM_HEADER_FILES = [
    "accesskit/src/lib.rs",
    "accesskit_consumer/src/iterators.rs",
    "accesskit_consumer/src/node.rs",
    "adapters/android/src/adapter.rs",
    "adapters/android/src/event.rs",
    "adapters/android/src/node.rs",
    "adapters/atspi-common/src/adapter.rs",
    "adapters/atspi-common/src/node.rs",
    "adapters/macos/src/node.rs",
    "adapters/windows/src/node.rs",
]
RUNE_A11Y_CHROMIUM_EVIDENCE_REQUIRED = [
    "AccessKit README",
    "Add the Chromium license",
    "BSD-style",
    "not established",
]
RUNE_A11Y_CHROMIUM_MISSING_REQUIRED = [
    "Chromium upstream commit/version",
    "file/line-level Chromium-derived boundary",
    "BSD-style",
    "no Chromium revision",
]
RUNE_A11Y_TOP_MISSING_REQUIRED = [
    "Chromium upstream commit/version",
    "no combined SPDX expression",
]
RUNE_A11Y_CHROMIUM_NOTICE = (
    "Chromium (accessibility role/attribute abstractions derived via AccessKit) — "
    "Copyright 2018 The Chromium Authors. Licensed under the BSD-style license."
)
COMMUNITY_POLICY_REL = ".github/scripts/desktop_community_release_policy.json"
COMMUNITY_POLICY_PATH = REPO / COMMUNITY_POLICY_REL
COMMUNITY_POLICY_SHA256 = "05d23ecba577417d492dcaf6e22653d1cbf4103ca4973ca1097b925f93405f2a"
COMMUNITY_ALLOWED_UNKNOWNS = [
    {
        "id": "license:rune-a11y@0.0.1",
        "name": "rune-a11y",
        "version": "0.0.1",
        "kind": "rune",
        "license": "UNKNOWN",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:winapi-i686-pc-windows-gnu@0.4.0",
        "name": "winapi-i686-pc-windows-gnu",
        "version": "0.4.0",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:winapi-x86_64-pc-windows-gnu@0.4.0",
        "name": "winapi-x86_64-pc-windows-gnu",
        "version": "0.4.0",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:windows_aarch64_msvc@0.36.1",
        "name": "windows_aarch64_msvc",
        "version": "0.36.1",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:windows_i686_gnu@0.36.1",
        "name": "windows_i686_gnu",
        "version": "0.36.1",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:windows_i686_msvc@0.36.1",
        "name": "windows_i686_msvc",
        "version": "0.36.1",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:windows_x86_64_gnu@0.36.1",
        "name": "windows_x86_64_gnu",
        "version": "0.36.1",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
    {
        "id": "license:windows_x86_64_msvc@0.36.1",
        "name": "windows_x86_64_msvc",
        "version": "0.36.1",
        "kind": "registry",
        "license": "MIT OR Apache-2.0",
        "licenseStatus": "unknown",
    },
]
COMMUNITY_PINNED = {
    "lockfileSha256": "d927c131fd762e48061eb9eb1475fa50e7d2e9d4494c0fd958a0743b0b942e2f",
    "runeRev": "fe9b5cfd5409a32d66958d3ecad4645197ae2c75",
    "desktopVersion": "0.0.3",
}
COMMUNITY_REQUIRED_TEXTS = {
    "accesskit-LICENSE-MIT": "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3",
    "accesskit-LICENSE-APACHE": "62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a",
    "accesskit-LICENSE.chromium": "845022e0c1db1abb41a6ba4cd3c4b674ec290f3359d9d3c78ae558d4c0ed9308",
    "kurbo-LICENSE-MIT": "23c23145f6eac25c28cdcc03d38506a5712a9a8cffb5bd5301457f6173ea696e",
    "kurbo-LICENSE-APACHE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}
COMMUNITY_REQUIRED_RAW_BUNDLE_FILES = {
    "LICENSE": "673a0ac1849d4ac950b010ff20a49c043dd887474ff448ca2b8d4830a070f69c",
    "licenses/RUNE-LICENSE.txt": "b1fe69afe2f6fe0884efc8936dab69bbdf3a319b3828a965ee1304fbd6a60021",
    "licenses/RUNE-THIRD_PARTY_NOTICES.md": "69d456bfbaa658332aa83a20f9a3916782a937bbd19c121b5f72931e145b3e3e",
    "licenses/Inter-LICENSE.txt": "262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a",
    "licenses/IBMPlexMono-LICENSE.txt": "7e6b2818edbd8f6a01ae80641cc8f16a51080d08fb4e532be3a0b6f74adb07da",
    "licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md": "9d913071222ef70d1c88f162256ff5b0e487eca5cfa70672f06ade2931828966",
    "licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt": "5fb1e4a535731721f4ce7d0518479f928a154abb12147a958e372055bd1639d9",
}
COMMUNITY_REQUIRED_RELEASE_FILES = [
    "LICENSE",
    "THIRD_PARTY_INVENTORY.json",
    "THIRD_PARTY_SBOM.cdx.json",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
]
COMMUNITY_RELEASE_CONSTRAINTS = {
    "unsigned": True,
    "signed": False,
    "notarized": False,
    "stapled": False,
    "gatekeeper": False,
    "appleTrustClaim": False,
    "appStore": False,
    "stableAllowed": False,
    "appleCredentialsRequired": False,
}
COMMUNITY_OWNER_APPROVAL = {
    "approved": True,
    "authority": "project-owner",
    "decision": "open-source-community-edition",
    "scope": "unsigned open-source community Preview distribution; not App Store; no Apple signing/notarization/Gatekeeper/trust claim",
    "record": "Project-owner decision recorded for MIN-38 D6-L (Linear): community edition is open source and distributed as unsigned Preview; strict commercial mode retains --require-clear and D6-K; no Apple trust/signing claim. The project owner authorized completion of all remaining issues on 2026-12-31; this pins the resulting pcap lock closure while retaining the seven Windows-only import libraries as UNKNOWN and excluded from the macOS arm64 artifact; strict/commercial mode remains unchanged and blocked.",
}
COMMUNITY_UNKNOWN_POLICY = (
    "notice-preserved: keep rune-a11y UNKNOWN and do not reclassify or invent "
    "SPDX; keep the seven Windows-only import-library crates introduced by "
    "the pcap lock closure UNKNOWN; they are target-specific to Windows and "
    "are neither compiled nor shipped in the macOS arm64 Desktop Preview; "
    "strict clear_for_release remains false and strict/commercial mode "
    "remains blocked"
)

# Files reviewed for the pinned rune-a11y notice/derivation mapping. The review
# is evidence for an UNKNOWN decision, not a legal clearance.
RUNE_A11Y_REVIEW_FILES = (
    "Cargo.toml",
    "crates/rune-a11y/Cargo.toml",
    "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
    "crates/rune-a11y/src/geometry.rs",
    "crates/rune-a11y/src/lib.rs",
    "crates/rune-a11y/src/macos/mod.rs",
    "crates/rune-a11y/src/windows/mod.rs",
    "crates/rune-a11y/src/linux/mod.rs",
    "crates/rune-a11y/src/android/mod.rs",
)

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
            "pinned rune-a11y Cargo.toml (license.workspace = true; workspace "
            "MIT) + crates/rune-a11y/THIRD_PARTY_NOTICES.md: AccessKit "
            "commits f3026222/6d0a5fe license texts and kurbo 0.8.3 "
            "license texts verified in .github/scripts/desktop_rune_a11y_provenance.json; "
            "Chromium upstream revision and complete file-level boundary remain unverified"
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
            "rune-a11y remains UNKNOWN: AccessKit commits f3026222/6d0a5fe "
            "and kurbo 0.8.3 license texts are pinned/hash-verified, but "
            "Chromium upstream revision and complete Chromium-derived "
            "file-level boundary are not verifiable; no combined SPDX "
            "expression or legal conclusion is invented"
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


def _is_sha256_hex(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def _is_commit_hex(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 40
        and all(character in "0123456789abcdef" for character in value)
    )


def _normalize_repository(value: object) -> str:
    if not isinstance(value, str):
        return ""
    text = value.strip().rstrip("/")
    if text.endswith(".git"):
        text = text[: -len(".git")]
    return text


def _github_repo_path(repository: object) -> str | None:
    normalized = _normalize_repository(repository)
    match = re.fullmatch(
        r"https://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)", normalized
    )
    if not match:
        return None
    return f"{match.group(1)}/{match.group(2)}"


def spdx_options(expression: object) -> list[str] | None:
    """Return explicit top-level OR options for a simple SPDX expression.

    The provenance manifest records packages whose Cargo metadata is a single
    license or an OR expression. AND/WITH/parenthesized compositions are not
    reduced here; they require an explicit reviewed mapping and stay rejected.
    """
    if not isinstance(expression, str):
        return None
    normalized, _ = parse_spdx_expression(expression)
    if normalized is None:
        return None
    if any(token in normalized for token in (" AND ", " WITH ", "(", ")")):
        return None
    return normalized.split(" OR ")


def _safe_relative_posix(value: object) -> bool:
    if not isinstance(value, str) or not value or "\\" in value:
        return False
    path = PurePosixPath(value)
    if path.is_absolute():
        return False
    return all(part not in ("", ".", "..") for part in path.parts)


def crate_vcs_info(crate_path: Path) -> tuple[dict | None, str]:
    """Read the exact published commit from a registry .crate archive."""
    try:
        with tarfile.open(crate_path, "r:gz") as archive:
            members = [
                member
                for member in archive.getmembers()
                if member.isfile() and Path(member.name).name == ".cargo_vcs_info.json"
            ]
            if len(members) != 1:
                return None, "crate archive has no unique .cargo_vcs_info.json"
            handle = archive.extractfile(members[0])
            if handle is None:
                return None, "cannot read .cargo_vcs_info.json from crate archive"
            info = json.loads(handle.read().decode("utf-8"))
    except (tarfile.TarError, OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        return None, f"cannot read crate .cargo_vcs_info.json: {error}"
    git = info.get("git") if isinstance(info, dict) else None
    sha1 = git.get("sha1") if isinstance(git, dict) else None
    path_in_vcs = info.get("path_in_vcs") if isinstance(info, dict) else None
    if not _is_commit_hex(sha1) or not isinstance(path_in_vcs, str):
        return None, "crate .cargo_vcs_info.json has an invalid git sha1/path_in_vcs"
    return {"sha1": sha1, "pathInVcs": path_in_vcs}, ""


def validate_provenance_entry(entry: object, provenance_dir: Path) -> tuple[list["LicenseFile"], dict, list[str]]:
    """Validate one manifest entry's schema, official URL and stored text hashes."""
    if not isinstance(entry, dict):
        return [], {}, ["provenance entry must be an object"]
    errors: list[str] = []
    name = entry.get("name")
    version = entry.get("version")
    if not isinstance(name, str) or not name or not isinstance(version, str) or not version:
        return [], {}, ["provenance entry name/version must be non-empty strings"]
    if entry.get("kind") != "registry":
        errors.append("provenance entry kind must be registry")
    repository = entry.get("repository")
    repo_path = _github_repo_path(repository)
    if repo_path is None:
        errors.append("repository must be an official https://github.com/<owner>/<repo> URL")
    crate = entry.get("crate")
    upstream = entry.get("upstream")
    if not isinstance(crate, dict):
        crate = {}
        errors.append("crate object missing")
    if not isinstance(upstream, dict):
        upstream = {}
        errors.append("upstream object missing")
    source = crate.get("source")
    checksum = crate.get("checksum")
    vcs_commit = crate.get("vcsCommit")
    path_in_vcs = crate.get("pathInVcs")
    if not isinstance(source, str) or not source.startswith("registry+"):
        errors.append("crate.source must be a registry+ source")
    if not _is_sha256_hex(checksum):
        errors.append("crate.checksum must be a 64-character SHA-256")
    if not _is_commit_hex(vcs_commit):
        errors.append("crate.vcsCommit must be a 40-character SHA-1")
    if not isinstance(path_in_vcs, str):
        errors.append("crate.pathInVcs must be a string")
    commit = upstream.get("commit")
    if not _is_commit_hex(commit):
        errors.append("upstream.commit must be a 40-character SHA-1")
    elif _is_commit_hex(vcs_commit) and commit != vcs_commit:
        errors.append("upstream.commit differs from crate.vcsCommit")
    tag = upstream.get("tag")
    tag_commit = upstream.get("tagCommit")
    if tag is not None:
        if (
            not isinstance(tag, str)
            or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._/-]*", tag)
            or ".." in tag
        ):
            errors.append("upstream.tag is not a safe tag name")
        if not _is_commit_hex(tag_commit):
            errors.append("upstream.tagCommit must be a 40-character SHA-1 when tag is present")
    elif tag_commit is not None:
        errors.append("upstream.tagCommit present without upstream.tag")
    note = upstream.get("note")
    if note is not None and (not isinstance(note, str) or not note.strip()):
        errors.append("upstream.note must be a non-empty string when present")
    declared_raw = entry.get("declaredLicenseRaw")
    expression = entry.get("spdxExpression")
    declared_normalized, declared_error = parse_spdx_expression(declared_raw or "")
    if declared_normalized is None:
        errors.append(f"declaredLicenseRaw is not valid SPDX: {declared_error}")
    if not isinstance(expression, str) or (
        declared_normalized is not None and expression != declared_normalized
    ):
        errors.append("spdxExpression must equal the normalized declared license")
    expected_options = spdx_options(expression)
    options = entry.get("spdxOptions")
    if expected_options is None:
        errors.append("spdxExpression must be a simple SPDX license or OR expression")
    elif not isinstance(options, list) or options != expected_options:
        errors.append(
            f"spdxOptions must explicitly equal {expected_options!r} for the OR/single expression"
        )
    scope = entry.get("scope")
    if not isinstance(scope, str) or not scope.strip():
        errors.append("scope must be a non-empty string")
    license_texts = entry.get("licenseTexts")
    if not isinstance(license_texts, list) or not license_texts:
        errors.append("licenseTexts must be a non-empty list")
        license_texts = []
    texts: list[LicenseFile] = []
    file_records: list[dict] = []
    for index, item in enumerate(license_texts):
        if not isinstance(item, dict):
            errors.append(f"licenseTexts[{index}] must be an object")
            continue
        path = item.get("path")
        url = item.get("url")
        stored = item.get("storedText")
        raw_sha = item.get("rawSha256")
        lf_sha = item.get("lfSha256")
        raw_bytes = item.get("rawBytes")
        lf_bytes = item.get("lfBytes")
        item_spdx = item.get("spdx")
        applies_to = item.get("appliesTo")
        if not _safe_relative_posix(path):
            errors.append(f"licenseTexts[{index}].path is not a safe relative path")
            continue
        expected_stored = f"texts/{name}@{version}/{path}"
        if stored != expected_stored:
            errors.append(f"{path}: storedText must equal {expected_stored!r}")
        if repo_path is not None and _is_commit_hex(commit):
            expected_url = f"https://raw.githubusercontent.com/{repo_path}/{commit}/{path}"
            if url != expected_url:
                errors.append(f"{path}: URL does not match the pinned official raw URL")
        else:
            errors.append(f"{path}: URL cannot be verified without a valid official repo/commit")
        if not _is_sha256_hex(raw_sha) or not _is_sha256_hex(lf_sha):
            errors.append(f"{path}: rawSha256/lfSha256 must be 64-character hashes")
        if (
            not isinstance(raw_bytes, int)
            or raw_bytes < 0
            or not isinstance(lf_bytes, int)
            or lf_bytes < 0
        ):
            errors.append(f"{path}: rawBytes/lfBytes must be non-negative integers")
        item_normalized, item_error = parse_spdx_expression(item_spdx if isinstance(item_spdx, str) else "")
        if item_normalized is None:
            errors.append(f"{path}: spdx is not valid: {item_error}")
        elif expected_options is not None and (
            item_normalized not in expected_options and item_normalized != expression
        ):
            errors.append(f"{path}: spdx is not one of the declared options or full expression")
        if not isinstance(applies_to, str) or not applies_to.strip():
            errors.append(f"{path}: appliesTo must be non-empty")
        if not isinstance(stored, str) or not _safe_relative_posix(stored):
            continue
        stored_path = provenance_dir / stored
        if not stored_path.is_file():
            errors.append(f"{path}: stored provenance text missing at {stored}")
            continue
        raw = stored_path.read_bytes()
        lf_text = normalize_license_text(raw)
        lf_data = lf_text.encode("utf-8")
        actual_raw = sha256_bytes(raw)
        actual_lf = sha256_text(lf_text)
        if actual_raw != raw_sha:
            errors.append(f"{path}: raw SHA-256 mismatch")
        if actual_lf != lf_sha:
            errors.append(f"{path}: LF-normalized SHA-256 mismatch")
        if len(raw) != raw_bytes:
            errors.append(f"{path}: raw byte length mismatch")
        if len(lf_data) != lf_bytes:
            errors.append(f"{path}: LF-normalized byte length mismatch")
        texts.append(
            LicenseFile(
                file=path,
                text=lf_text,
                sha256=actual_lf,
                bytes=len(lf_data),
                source=f"license-provenance:{name}@{version}:{commit}:{path}",
            )
        )
        file_records.append(
            {
                "path": path,
                "url": url,
                "storedText": stored,
                "rawSha256": actual_raw,
                "lfSha256": actual_lf,
                "rawBytes": len(raw),
                "lfBytes": len(lf_data),
                "spdx": item_spdx,
                "appliesTo": applies_to,
            }
        )
    if not file_records and not errors:
        errors.append("no license provenance text could be verified")
    record = {
        "upstreamRepository": _normalize_repository(repository),
        "upstreamCommit": commit,
        "upstreamTag": tag,
        "upstreamTagCommit": tag_commit,
        "crateSource": source,
        "crateChecksum": checksum,
        "crateVcsCommit": vcs_commit,
        "pathInVcs": path_in_vcs,
        "declaredLicenseRaw": declared_raw,
        "spdxExpression": expression,
        "spdxOptions": options,
        "scope": scope,
        "files": file_records,
    }
    if note is not None:
        record["upstreamNote"] = note
    return texts, record, errors


def load_provenance_state(
    manifest_path: Path | None = None, provenance_dir: Path | None = None
) -> dict:
    """Load the pinned manifest and verify every stored text hash.

    Errors are returned as data so the generator can keep affected packages
    UNKNOWN and report them, rather than silently clearing or dropping them.
    """
    manifest_path = PROVENANCE_MANIFEST if manifest_path is None else Path(manifest_path)
    provenance_dir = PROVENANCE_DIR if provenance_dir is None else Path(provenance_dir)
    state: dict = {
        "manifestPath": PROVENANCE_REL,
        "manifestSha256": None,
        "byKey": {},
        "keys": [],
        "entries": 0,
        "errors": [],
        "provenanceDir": provenance_dir,
    }
    if not manifest_path.is_file():
        state["errors"].append("pinned license provenance manifest missing")
        return state
    data = manifest_path.read_bytes()
    state["manifestSha256"] = sha256_bytes(data)
    try:
        manifest = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        state["errors"].append(f"pinned license provenance manifest is not valid JSON: {error}")
        return state
    if not isinstance(manifest, dict):
        state["errors"].append("pinned license provenance manifest root must be an object")
        return state
    if manifest.get("schemaVersion") != PROVENANCE_SCHEMA_VERSION:
        state["errors"].append(
            f"pinned license provenance manifest schemaVersion must be {PROVENANCE_SCHEMA_VERSION}"
        )
    if manifest.get("legalAdvice") is not False:
        state["errors"].append("pinned license provenance manifest must state legalAdvice=false")
    packages = manifest.get("packages")
    if not isinstance(packages, list):
        state["errors"].append("pinned license provenance manifest packages must be a list")
        return state
    state["entries"] = len(packages)
    seen: set[tuple[str, str]] = set()
    for index, entry in enumerate(packages):
        if not isinstance(entry, dict):
            state["errors"].append(f"provenance packages[{index}] is not an object")
            continue
        name = entry.get("name")
        version = entry.get("version")
        if not isinstance(name, str) or not name or not isinstance(version, str) or not version:
            state["errors"].append(f"provenance packages[{index}] has no name/version")
            continue
        key = (name, version)
        state["keys"].append(key)
        if key in seen:
            state["errors"].append(f"{name}@{version}: duplicate provenance entry")
            continue
        seen.add(key)
        texts, record, entry_errors = validate_provenance_entry(entry, provenance_dir)
        if entry_errors:
            state["errors"].extend(f"{name}@{version}: {error}" for error in entry_errors)
            continue
        record["manifestPath"] = PROVENANCE_REL
        record["manifestSha256"] = state["manifestSha256"]
        record["package"] = f"{name}@{version}"
        state["byKey"][key] = {"entry": entry, "texts": texts, "record": record}
    return state


def provenance_stale_entries(provenance_state: dict, packages: list[dict]) -> list[str]:
    locked = {(package.get("name"), package.get("version")) for package in packages}
    return sorted(
        f"{name}@{version}"
        for (name, version) in set(provenance_state.get("keys") or [])
        if (name, version) not in locked
    )


def verify_provenance_entry(
    verified: dict | None,
    package: dict,
    metadata_package: dict,
    provenance_dir: Path | None = None,
    crate_path: Path | None = None,
) -> tuple[list["LicenseFile"], dict | None, list[str]]:
    """Verify a loaded provenance entry against Cargo metadata/lock and .crate."""
    if verified is None:
        return (
            [],
            None,
            [f"missing pinned license provenance entry for {package.get('name')}@{package.get('version')}"],
        )
    entry = verified["entry"]
    texts = verified["texts"]
    record = dict(verified["record"])
    errors: list[str] = []
    name = package.get("name")
    version = package.get("version")
    if entry.get("name") != name or entry.get("version") != version:
        errors.append("provenance entry name/version does not match the locked package")
    lock_source = package.get("source")
    lock_checksum = package.get("checksum")
    if entry.get("crate", {}).get("source") != lock_source:
        errors.append("provenance crate.source differs from Cargo.lock source")
    if entry.get("crate", {}).get("checksum") != lock_checksum:
        errors.append("provenance crate.checksum differs from Cargo.lock checksum")
    metadata_repo = metadata_package.get("repository")
    if not _normalize_repository(metadata_repo):
        errors.append("Cargo metadata repository missing; cannot verify official source")
    elif _normalize_repository(entry.get("repository")) != _normalize_repository(metadata_repo):
        errors.append("provenance repository differs from Cargo metadata official repository")
    metadata_license = metadata_package.get("license")
    if entry.get("declaredLicenseRaw") != metadata_license:
        errors.append("provenance declaredLicenseRaw differs from Cargo metadata license")
    normalized_declared, _ = parse_spdx_expression(metadata_license or "")
    if normalized_declared is None or entry.get("spdxExpression") != normalized_declared:
        errors.append("provenance spdxExpression differs from normalized Cargo metadata license")
    crate = crate_cache_path(name or "", version or "") if crate_path is None else Path(crate_path)
    if crate is None or not crate.is_file():
        errors.append("published .crate archive not found in local cargo cache; cannot verify version/commit")
    else:
        try:
            archive_bytes = crate.read_bytes()
        except OSError as error:
            errors.append(f"cannot read published .crate archive: {error}")
        else:
            archive_sha = sha256_bytes(archive_bytes)
            if archive_sha != lock_checksum:
                errors.append("published .crate archive SHA-256 differs from Cargo.lock checksum")
            info, info_error = crate_vcs_info(crate)
            if info is None:
                errors.append(info_error)
            else:
                if info["sha1"] != entry.get("crate", {}).get("vcsCommit"):
                    errors.append("published .crate .cargo_vcs_info.json sha1 differs from manifest vcsCommit")
                if info["sha1"] != entry.get("upstream", {}).get("commit"):
                    errors.append("published .crate .cargo_vcs_info.json sha1 differs from upstream commit")
                if info["pathInVcs"] != entry.get("crate", {}).get("pathInVcs"):
                    errors.append("published .crate .cargo_vcs_info.json path_in_vcs differs from manifest pathInVcs")
            record["crateArchiveSha256"] = archive_sha
    if errors:
        record["status"] = "rejected"
        record["errors"] = errors
        return [], record, errors
    record["status"] = "verified"
    return texts, record, []


def load_rune_a11y_provenance(
    rev: str,
    expected_notice_sha256: str,
    manifest_path: Path | None = None,
    provenance_dir: Path | None = None,
) -> dict:
    """Verify pinned rune-a11y component evidence while keeping it UNKNOWN.

    AccessKit and kurbo 0.8.3 versions/license texts are verifiable from Rune
    history and upstream release metadata. Chromium's exact upstream revision
    and the complete Chromium-derived final file boundary are not verifiable;
    any attempt to mark rune-a11y cleared or pin a Chromium revision is rejected.
    """
    manifest_path = RUNE_A11Y_PROVENANCE if manifest_path is None else Path(manifest_path)
    provenance_dir = PROVENANCE_DIR if provenance_dir is None else Path(provenance_dir)
    result: dict = {
        "manifestPath": RUNE_A11Y_PROVENANCE_REL,
        "manifestSha256": None,
        "errors": [],
        "state": None,
    }
    if not manifest_path.is_file():
        result["errors"].append("pinned rune-a11y provenance manifest missing")
        return result
    data = manifest_path.read_bytes()
    result["manifestSha256"] = sha256_bytes(data)
    try:
        manifest = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        result["errors"].append(f"pinned rune-a11y provenance manifest is not valid JSON: {error}")
        return result
    result["state"] = manifest
    if not isinstance(manifest, dict):
        result["errors"].append("pinned rune-a11y provenance manifest root must be an object")
        return result
    if manifest.get("schemaVersion") != 1:
        result["errors"].append("pinned rune-a11y provenance manifest schemaVersion must be 1")
    if manifest.get("legalAdvice") is not False or manifest.get("legalConclusion") is not False:
        result["errors"].append("pinned rune-a11y provenance must not assert legal advice/conclusion")
    if manifest.get("pinnedRuneRev") != rev:
        result["errors"].append(
            f"pinned rune-a11y provenance Rune rev differs from pinned checkout {rev}"
        )
    if manifest.get("runeNoticePath") != RUNE_A11Y_NOTICE_PATH:
        result["errors"].append("pinned rune-a11y notice path differs from the reviewed path")
    notice_sha = manifest.get("runeNoticeSha256")
    if notice_sha != RUNE_A11Y_NOTICE_SHA256 or expected_notice_sha256 != RUNE_A11Y_NOTICE_SHA256:
        result["errors"].append("pinned rune-a11y notice hash mismatch")
    if manifest.get("status") != "UNKNOWN":
        result["errors"].append(
            "rune-a11y status must remain UNKNOWN until Chromium upstream revision and "
            "complete file boundary are verifiable"
        )
    def verify_text(
        item: object,
        label: str,
        stored_prefix: str,
        expected_path: str,
        expected_url: str,
        expected_raw: str,
        expected_spdx: str | None,
        expected_commits: list[str] | None = None,
        expected_version: str | None = None,
        expected_checksum: str | None = None,
        require_license_name: bool = False,
    ) -> None:
        if not isinstance(item, dict):
            result["errors"].append(f"{label}: license text record must be an object")
            return
        if item.get("path") != expected_path:
            result["errors"].append(f"{label}: license text path differs from {expected_path}")
        stored_rel = f"{stored_prefix}/{expected_path}"
        if item.get("storedText") != stored_rel:
            result["errors"].append(f"{label}: storedText must equal {stored_rel}")
        if item.get("url") != expected_url:
            result["errors"].append(f"{label}: URL does not match the pinned official raw URL")
        if item.get("spdx") != expected_spdx:
            result["errors"].append(f"{label}: SPDX option must be {expected_spdx!r}")
        if expected_commits is not None and item.get("commits") != expected_commits:
            result["errors"].append(f"{label}: commits must equal both pinned AccessKit commits")
        if expected_version is not None and item.get("version") != expected_version:
            result["errors"].append(f"{label}: version must be {expected_version}")
        if expected_checksum is not None and item.get("crateChecksum") != expected_checksum:
            result["errors"].append(f"{label}: crateChecksum differs")
        if require_license_name and "BSD-style" not in str(item.get("licenseName", "")):
            result["errors"].append(f"{label}: Chromium license must be recorded as BSD-style, not SPDX")
        if not isinstance(item.get("appliesTo"), str) or not item["appliesTo"].strip():
            result["errors"].append(f"{label}: appliesTo must be non-empty")
        text_path = provenance_dir / stored_rel
        if not text_path.is_file():
            result["errors"].append(f"{label}: stored text missing at {stored_rel}")
            return
        raw = text_path.read_bytes()
        lf_text = normalize_license_text(raw)
        lf = lf_text.encode("utf-8")
        if sha256_bytes(raw) != expected_raw:
            result["errors"].append(f"{label}: raw SHA-256 differs from pinned upstream hash")
        if item.get("rawSha256") != sha256_bytes(raw) or item.get("rawBytes") != len(raw):
            result["errors"].append(f"{label}: raw hash/bytes differ from stored text")
        if item.get("lfSha256") != sha256_text(lf_text) or item.get("lfBytes") != len(lf):
            result["errors"].append(f"{label}: LF hash/bytes differ from stored text")

    def require_claim_list(
        value: object,
        label: str,
        min_items: int,
        required_substrings: list[str],
    ) -> None:
        if (
            not isinstance(value, list)
            or len(value) < min_items
            or any(not isinstance(item, str) or not item.strip() for item in value)
        ):
            result["errors"].append(
                f"{label}: must be a list of at least {min_items} non-empty strings"
            )
            return
        joined = " ".join(value)
        for needle in required_substrings:
            if needle not in joined:
                result["errors"].append(f"{label}: missing required claim {needle!r}")

    accesskit = manifest.get("accesskit")
    if not isinstance(accesskit, dict):
        result["errors"].append("accesskit provenance object missing")
    else:
        if _normalize_repository(accesskit.get("repository")) != "https://github.com/AccessKit/accesskit":
            result["errors"].append("accesskit repository must be the official AccessKit repo")
        if accesskit.get("declaredLicense") != "MIT OR Apache-2.0":
            result["errors"].append("accesskit declaredLicense must remain MIT OR Apache-2.0")
        commits = accesskit.get("commits")
        if not isinstance(commits, list):
            result["errors"].append("accesskit commits must be a list")
            commits = []
        observed_commit_order = []
        for commit in commits:
            if not isinstance(commit, dict) or not _is_commit_hex(commit.get("commit")):
                result["errors"].append("accesskit commit must carry a full 40-character SHA")
                continue
            sha = commit["commit"]
            observed_commit_order.append(sha)
            expected = RUNE_A11Y_ACCESSKIT_CRATES.get(sha)
            if expected is None:
                result["errors"].append(f"accesskit commit {sha} is not an audited upstream commit")
                continue
            meta = RUNE_A11Y_ACCESSKIT_COMMIT_META[sha]
            for field in ("date", "subject", "tags"):
                if commit.get(field) != meta[field]:
                    result["errors"].append(
                        f"accesskit commit {sha} {field} differs from the audited metadata"
                    )
            require_claim_list(
                commit.get("evidence"),
                f"accesskit commit {sha} evidence",
                meta["evidenceMinItems"],
                meta["evidenceRequired"],
            )
            crates = commit.get("crates")
            if not isinstance(crates, list):
                result["errors"].append(f"accesskit commit {sha} crates must be a list")
                continue
            observed = {}
            for crate in crates:
                if isinstance(crate, dict) and isinstance(crate.get("name"), str):
                    observed[crate["name"]] = (crate.get("version"), crate.get("pathInVcs"))
            if observed != expected:
                result["errors"].append(
                    f"accesskit commit {sha} crate versions/vcs paths differ from the audited set"
                )
        if observed_commit_order != list(RUNE_A11Y_ACCESSKIT_COMMITS):
            result["errors"].append(
                "accesskit provenance must pin both audited upstream commits in order"
            )
        texts = accesskit.get("licenseTexts")
        if not isinstance(texts, list):
            result["errors"].append("accesskit licenseTexts must be a list")
            texts = []
        by_path = {item.get("path"): item for item in texts if isinstance(item, dict)}
        if set(by_path) != set(RUNE_A11Y_ACCESSKIT_LICENSE_HASHES):
            result["errors"].append("accesskit licenseTexts must list exactly the audited license files")
        for path, (expected_hash, expected_spdx) in RUNE_A11Y_ACCESSKIT_LICENSE_HASHES.items():
            item = by_path.get(path)
            if item is None:
                result["errors"].append(f"accesskit missing license text {path}")
                continue
            verify_text(
                item,
                f"accesskit {path}",
                "texts/rune-a11y/accesskit",
                path,
                f"https://raw.githubusercontent.com/AccessKit/accesskit/{RUNE_A11Y_ACCESSKIT_COMMITS[0]}/{path}",
                expected_hash,
                expected_spdx,
                expected_commits=list(RUNE_A11Y_ACCESSKIT_COMMITS),
                require_license_name=path == "LICENSE.chromium",
            )
        require_claim_list(
            accesskit.get("boundaryEvidence"),
            "accesskit boundaryEvidence",
            2,
            RUNE_A11Y_ACCESSKIT_BOUNDARY_EVIDENCE_REQUIRED,
        )

    kurbo = manifest.get("kurbo")
    if not isinstance(kurbo, dict):
        result["errors"].append("kurbo provenance object missing")
    else:
        if _normalize_repository(kurbo.get("repository")) != "https://github.com/linebender/kurbo":
            result["errors"].append("kurbo repository must be the official linebender/kurbo repo")
        if kurbo.get("version") != RUNE_A11Y_KURBO_VERSION:
            result["errors"].append("kurbo version must be the audited 0.8.3")
        if kurbo.get("vcsCommit") != RUNE_A11Y_KURBO_COMMIT:
            result["errors"].append("kurbo vcsCommit differs from the audited crate commit")
        if kurbo.get("crateChecksum") != RUNE_A11Y_KURBO_CHECKSUM:
            result["errors"].append("kurbo crateChecksum differs from the audited published crate")
        if kurbo.get("declaredLicenseRaw") != "MIT/Apache-2.0":
            result["errors"].append("kurbo declaredLicenseRaw must remain MIT/Apache-2.0")
        if kurbo.get("spdxExpression") != "MIT OR Apache-2.0" or kurbo.get("spdxOptions") != ["MIT", "Apache-2.0"]:
            result["errors"].append("kurbo SPDX expression/options differ from audited MIT OR Apache-2.0")
        if kurbo.get("fileBoundary") != [RUNE_A11Y_KURBO_BOUNDARY]:
            result["errors"].append(
                "kurbo fileBoundary differs from the audited geometry hash/source/note mapping"
            )
        require_claim_list(
            kurbo.get("evidence"),
            "kurbo evidence",
            4,
            RUNE_A11Y_KURBO_EVIDENCE_REQUIRED,
        )
        texts = kurbo.get("licenseTexts")
        if not isinstance(texts, list):
            result["errors"].append("kurbo licenseTexts must be a list")
            texts = []
        by_path = {item.get("path"): item for item in texts if isinstance(item, dict)}
        if set(by_path) != set(RUNE_A11Y_KURBO_LICENSE_HASHES):
            result["errors"].append("kurbo licenseTexts must list exactly LICENSE-MIT/LICENSE-APACHE")
        for path, (expected_hash, expected_spdx) in RUNE_A11Y_KURBO_LICENSE_HASHES.items():
            item = by_path.get(path)
            if item is None:
                result["errors"].append(f"kurbo missing license text {path}")
                continue
            verify_text(
                item,
                f"kurbo {path}",
                "texts/rune-a11y/kurbo",
                path,
                f"https://raw.githubusercontent.com/linebender/kurbo/{RUNE_A11Y_KURBO_COMMIT}/{path}",
                expected_hash,
                expected_spdx,
                expected_version=RUNE_A11Y_KURBO_VERSION,
                expected_checksum=RUNE_A11Y_KURBO_CHECKSUM,
            )

    chromium = manifest.get("chromium")
    if not isinstance(chromium, dict):
        result["errors"].append("chromium provenance object missing")
    else:
        if _normalize_repository(chromium.get("repository")) != "https://chromium.googlesource.com/chromium/src":
            result["errors"].append("chromium repository must remain the official Chromium repo")
        if chromium.get("upstreamCommitPinned") is not False or chromium.get("upstreamCommit") is not None:
            result["errors"].append(
                "Chromium upstream revision must remain explicitly unverified/null"
            )
        if chromium.get("status") != "UNVERIFIED":
            result["errors"].append("Chromium provenance status must remain UNVERIFIED")
        if chromium.get("noticeInPinnedRune") != RUNE_A11Y_CHROMIUM_NOTICE:
            result["errors"].append(
                "Chromium pinned Rune notice text differs from the audited notice"
            )
        attribution = chromium.get("attribution")
        if not isinstance(attribution, dict):
            result["errors"].append("Chromium attribution object missing")
        else:
            if (
                _normalize_repository(attribution.get("sourceRepository"))
                != "https://github.com/AccessKit/accesskit"
                or attribution.get("sourceCommit") != RUNE_A11Y_ACCESSKIT_COMMITS[0]
                or attribution.get("alsoAtCommit") != RUNE_A11Y_ACCESSKIT_COMMITS[1]
                or attribution.get("sourcePath") != "LICENSE.chromium"
            ):
                result["errors"].append("Chromium attribution must reference AccessKit's bundled LICENSE.chromium")
            verify_text(
                {
                    **attribution,
                    "path": attribution.get("sourcePath"),
                    "storedText": attribution.get("storedText"),
                    "commits": list(RUNE_A11Y_ACCESSKIT_COMMITS),
                    "appliesTo": "Chromium-derived portions through AccessKit; exact Chromium revision unverified",
                },
                "chromium attribution",
                "texts/rune-a11y/accesskit",
                "LICENSE.chromium",
                f"https://raw.githubusercontent.com/AccessKit/accesskit/{RUNE_A11Y_ACCESSKIT_COMMITS[0]}/LICENSE.chromium",
                RUNE_A11Y_ACCESSKIT_LICENSE_HASHES["LICENSE.chromium"][0],
                None,
                expected_commits=list(RUNE_A11Y_ACCESSKIT_COMMITS),
                require_license_name=True,
            )
            if attribution.get("licenseName") != "Chromium BSD-style license (LICENSE.chromium)":
                result["errors"].append(
                    "Chromium attribution licenseName differs from the audited BSD-style label"
                )
        if chromium.get("chromiumHeaderFilesAtAccessKit") != RUNE_A11Y_CHROMIUM_HEADER_FILES:
            result["errors"].append(
                "Chromium header file list differs from the audited AccessKit source list"
            )
        require_claim_list(
            chromium.get("evidence"),
            "Chromium provenance evidence",
            4,
            RUNE_A11Y_CHROMIUM_EVIDENCE_REQUIRED,
        )
        require_claim_list(
            chromium.get("missingEvidence"),
            "Chromium provenance missingEvidence",
            3,
            RUNE_A11Y_CHROMIUM_MISSING_REQUIRED,
        )
    require_claim_list(
        manifest.get("missingEvidence"),
        "pinned rune-a11y provenance missingEvidence",
        2,
        RUNE_A11Y_TOP_MISSING_REQUIRED,
    )
    return result


def collect_rune_a11y_review(src: Path, rev: str) -> dict:
    """Build an auditable UNKNOWN review for pinned rune-a11y (never legal advice)."""
    files: list[dict] = []
    raw_files: dict[str, bytes] = {}
    for path in RUNE_A11Y_REVIEW_FILES:
        data = git_run(src, "show", f"{rev}:{path}")
        raw_files[path] = data
        files.append({"path": path, "sha256": sha256_bytes(data), "bytes": len(data)})
    workspace = tomllib.loads(raw_files["Cargo.toml"].decode("utf-8"))
    a11y_manifest = tomllib.loads(raw_files["crates/rune-a11y/Cargo.toml"].decode("utf-8"))
    workspace_license = (workspace.get("workspace", {}).get("package", {}) or {}).get("license")
    package_license = (a11y_manifest.get("package", {}) or {}).get("license")
    actual_notice_sha = sha256_bytes(raw_files[RUNE_A11Y_NOTICE_PATH])
    provenance = load_rune_a11y_provenance(rev, actual_notice_sha)
    provenance_state = provenance.get("state")
    if not isinstance(provenance_state, dict):
        provenance_state = {}
    provenance_errors = list(provenance.get("errors") or [])
    missing_evidence = provenance_state.get("missingEvidence")
    if not isinstance(missing_evidence, list) or not missing_evidence:
        missing_evidence = [
            "exact Chromium upstream commit/version used via AccessKit is not recorded",
            "complete Chromium-derived file/line-level boundary in Rune final sources is not established",
            "the Rune notice calls Chromium 'BSD-style' without an SPDX identifier; Chromium provenance remains unverified",
        ]
    return {
        "status": "UNKNOWN",
        "legalConclusion": False,
        "legalAdvice": False,
        "pinnedRev": rev,
        "packageManifest": "crates/rune-a11y/Cargo.toml",
        "workspaceCargoToml": "Cargo.toml",
        "workspaceDeclaredLicense": workspace_license,
        "packageLicenseField": package_license,
        "thirdPartyNotice": "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
        "reviewFiles": files,
        "provenanceManifest": {
            "manifestPath": provenance.get("manifestPath"),
            "manifestSha256": provenance.get("manifestSha256"),
            "errors": provenance_errors,
        },
        "provenanceErrors": provenance_errors,
        "accesskit": provenance_state.get("accesskit"),
        "kurbo": provenance_state.get("kurbo"),
        "chromium": provenance_state.get("chromium"),
        "identifiedDerivedPortions": [
            {
                "project": "AccessKit",
                "upstream": "https://github.com/AccessKit/accesskit",
                "declaredOption": "Apache-2.0 OR MIT",
                "scopePerNotice": "macOS, Windows, Linux and Android bridges; accessibility tree/text semantics",
                "evidence": "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
                "upstreamCommits": list(RUNE_A11Y_ACCESSKIT_COMMITS),
                "status": "VERSION_AND_LICENSE_TEXT_VERIFIED",
            },
            {
                "project": "Chromium",
                "upstream": "https://chromium.googlesource.com/chromium/src",
                "declaredOption": "BSD-style (SPDX identifier not stated in the pinned rune-a11y notice)",
                "scopePerNotice": "accessibility role/attribute abstractions derived via AccessKit",
                "evidence": "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
                "upstreamCommit": None,
                "status": "UNVERIFIED",
            },
            {
                "project": "kurbo",
                "upstream": "https://github.com/linebender/kurbo",
                "declaredOption": "Apache-2.0 OR MIT",
                "scopePerNotice": "2D geometry primitives Point, Vec2, Size, Rect and Affine in src/geometry.rs",
                "evidence": "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
                "version": RUNE_A11Y_KURBO_VERSION,
                "upstreamCommit": RUNE_A11Y_KURBO_COMMIT,
                "status": "VERSION_AND_LICENSE_TEXT_VERIFIED",
            },
        ],
        "candidateCombinedSpdxExpression": None,
        "missingEvidence": missing_evidence,
        "reason": (
            "rune-a11y remains UNKNOWN: AccessKit commits and kurbo 0.8.3 "
            "license texts are pinned and hash-verified, but Chromium upstream "
            "revision and complete Chromium-derived file-level boundary are not "
            "verifiable; no combined SPDX expression or legal conclusion"
        ),
    }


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
    provenance = load_provenance_state()
    provenance["stale"] = provenance_stale_entries(provenance, packages)
    try:
        rune_a11y_review = collect_rune_a11y_review(rune_src, rev)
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
        "provenance": provenance,
        "rune_a11y_review": rune_a11y_review,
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
    provenance = inputs.get("provenance") or {
        "byKey": {},
        "keys": [],
        "errors": ["pinned license provenance manifest missing"],
        "stale": [],
        "entries": 0,
        "manifestPath": PROVENANCE_REL,
        "manifestSha256": None,
    }
    provenance_by_key = provenance.get("byKey") or {}
    provenance_keys = set(provenance.get("keys") or [])
    provenance_errors = list(provenance.get("errors") or [])
    provenance_rejections: list[str] = []
    provenance_verified_packages: list[str] = []
    rune_a11y_review = inputs.get("rune_a11y_review")
    if not isinstance(rune_a11y_review, dict):
        rune_a11y_review = {}
    rune_a11y_manifest = rune_a11y_review.get("provenanceManifest") or {}
    rune_a11y_provenance_errors = len(rune_a11y_review.get("provenanceErrors") or [])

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
        license_source = ""
        license_provenance: dict | None = None
        if name in rune_names:
            kind = "rune-git"
            repo = repo or RUNE_URL
            texts, _ = rune_package_texts(name, rune_texts)
            if name == "rune-a11y":
                texts = list(texts) + rune_a11y_provenance_license_files(rune_a11y_review)
            try:
                license_expr, license_status, reason, notice_files = resolve_rune_policy(
                    name, rune_texts
                )
            except LicenseError as error:
                raise LicenseError(str(error)) from error
            check_pinned_notice_files(notice_files, name)
            for item in texts:
                license_files.append(make_license_record(item, package_key))
            if name == "rune-a11y":
                notice_files = sorted(
                    set(notice_files) | {item["bundlePath"] for item in license_files}
                )
            notice_required = bool(notice_files) or bool(texts)
            license_source = (
                f"pinned Rune source {RUNE_URL}@{rune_rev} + recorded desktop/licenses/*"
            )
            if name == "rune-a11y":
                license_source += (
                    " + verified AccessKit/kurbo/Chromium texts from "
                    f"{RUNE_A11Y_PROVENANCE_REL}"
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
            key = (name, version_out)
            if key in provenance_by_key:
                texts, license_provenance, prov_errors = verify_provenance_entry(
                    provenance_by_key[key],
                    pkg,
                    meta,
                    provenance.get("provenanceDir"),
                )
                if prov_errors:
                    normalized_declared, _ = parse_spdx_expression(declared_raw or "")
                    texts = []
                    license_expr = normalized_declared or "UNKNOWN"
                    license_status = "unknown"
                    reason = (
                        "pinned license provenance rejected: " + "; ".join(prov_errors)
                    )
                    license_source = (
                        "pinned license provenance rejected; package remains UNKNOWN"
                    )
                    provenance_rejections.extend(
                        f"{package_key}: {error}" for error in prov_errors
                    )
                else:
                    license_expr = license_provenance["spdxExpression"]
                    license_status = "traceable"
                    reason = ""
                    license_source = (
                        f"pinned license provenance {provenance.get('manifestPath')} "
                        f"@ {license_provenance['upstreamCommit']} "
                        "(published .crate checksum+vcs, official raw URL/files and "
                        "raw/LF-normalized hashes verified)"
                    )
                    provenance_verified_packages.append(package_key)
            elif key in provenance_keys:
                normalized_declared, _ = parse_spdx_expression(declared_raw or "")
                texts = []
                license_expr = normalized_declared or "UNKNOWN"
                license_status = "unknown"
                reason = (
                    "pinned license provenance entry invalid/rejected; "
                    "see licenseProvenance errors"
                )
                license_source = "pinned license provenance rejected; package remains UNKNOWN"
            else:
                texts, scan_errors = registry_license_texts(name, version_out)
                license_expr, license_status, reason = resolve_registry_license(
                    declared_raw, texts
                )
                if scan_errors and license_status == "unknown":
                    reason = "; ".join(scan_errors + ([reason] if reason else []))
                if license_status == "unknown":
                    reason = (
                        (reason + "; " if reason else "")
                        + "no verified pinned license provenance entry"
                    )
            check_pinned_notice_files([], name)
            for item in texts:
                license_files.append(make_license_record(item, package_key))
            bundle_paths = sorted({item["bundlePath"] for item in license_files})
            notice_files = bundle_paths
            notice_required = bool(license_files)
            if license_source == "UNKNOWN" or not license_source:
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
                **({"licenseProvenance": license_provenance} if license_provenance else {}),
            }
        )

    both_parties = sorted(
        unique_texts.values(), key=lambda item: (item["sha256"], item["bundlePath"])
    )
    for item in both_parties:
        item["usedBy"] = sorted(set(item["usedBy"]))
        item["sourceFiles"] = sorted(set(item["sourceFiles"]))
    provenance_stale = sorted(provenance.get("stale") or [])
    provenance_issue_lines = (
        provenance_errors
        + provenance_rejections
        + [f"stale provenance entry {item} is not present in Cargo.lock" for item in provenance_stale]
    )
    provenance_issue_count = len(provenance_issue_lines)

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
        f"- Pinned registry license provenance: `{provenance.get('manifestPath')}` "
        f"sha256=`{provenance.get('manifestSha256')}`; "
        f"verified={len(provenance_verified_packages)}; issueCount={provenance_issue_count}",
        f"- Pinned rune-a11y upstream evidence: `{RUNE_A11Y_PROVENANCE_REL}` "
        f"sha256=`{rune_a11y_manifest.get('manifestSha256')}`; "
        f"errors={rune_a11y_provenance_errors}",
        f"- Legal advice: false; remaining UNKNOWN blocks `--require-clear`.",
        "",
        "## Pinned Rune obligations (preserved)",
        "",
        "- Root Rune workspace MIT license (`RUNE-LICENSE.txt`) and root",
        "  `THIRD_PARTY_NOTICES.md` are verified against the pinned checkout.",
        "- `rune-svg`: `MIT AND BSD-3-Clause` with `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt`.",
        "- `rune-text-fonts`: `MIT AND OFL-1.1` with `Inter-LICENSE.txt` and",
        "  `IBMPlexMono-LICENSE.txt`.",
        "- `rune-a11y`: **UNKNOWN** — AccessKit commits f3026222/6d0a5fe and",
        "  their license texts, plus kurbo 0.8.3 license texts, are pinned and",
        "  hash-verified; Chromium upstream revision and the complete",
        "  Chromium-derived file-level boundary are not verifiable, so no SPDX",
        "  composition or legal conclusion is invented. See `runeA11yReview` in",
        "  `THIRD_PARTY_INVENTORY.json`.",
        "",
        "## Registry license provenance (engineering evidence, not legal advice)",
        "",
        f"- Manifest: `{provenance.get('manifestPath')}` (schema 1), "
        f"sha256=`{provenance.get('manifestSha256')}`, entries={provenance.get('entries')}.",
        "- Verified against Cargo.lock source/checksum, published `.crate` archive",
        "  checksum and `.cargo_vcs_info.json`, Cargo metadata repository/license,",
        "  exact official raw GitHub URLs and stored raw/LF-normalized hashes.",
        f"- Verified packages: {', '.join(f'`{item}`' for item in sorted(provenance_verified_packages)) or 'none'}.",
        "- OR expressions/options are preserved explicitly; no license option is",
        "  elected and no legal conclusion is drawn by this inventory.",
        "- Provenance issues (missing/wrong/stale/rejected/tampered) leave packages",
        "  UNKNOWN and/or block `--require-clear`: "
        + (
            "; ".join(f"`{line}`" for line in provenance_issue_lines)
            if provenance_issue_lines
            else "none"
        ),
        "",
        "## rune-a11y review mapping (UNKNOWN, no legal conclusion)",
        "",
        "- Workspace `Cargo.toml` declares MIT; `crates/rune-a11y/Cargo.toml` sets",
        "  `license.workspace = true` (Rune-authored code).",
        "- Pinned AccessKit evidence: commits f3026222559c7f5f46d8f25cb7404de68eb149f0",
        "  (accesskit 0.25.2; accesskit_macos 0.27.2; accesskit_atspi_common 0.21.1;",
        "  accesskit_unix 0.24.1; accesskit_windows 0.35.2) and",
        "  6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8 (accesskit_consumer 0.39.3;",
        "  accesskit_android 0.10.0); LICENSE-MIT/LICENSE-APACHE/LICENSE.chromium",
        "  raw+LF hashes verified in `desktop_rune_a11y_provenance.json`.",
        "- Pinned kurbo evidence: version 0.8.3; vcs commit",
        "  1ca29449bb4e654baa45ee7f9b901d642c1efc1d; LICENSE-MIT/LICENSE-APACHE",
        "  hashes verified; AccessKit commit 4811152 records bundling the kurbo",
        "  0.8.3 subset into geometry.rs. Rune src/geometry.rs is adapted/trimmed,",
        "  not byte-identical.",
        "- Chromium: AccessKit-bundled LICENSE.chromium (BSD-style) hash verified,",
        "  but the exact Chromium upstream commit/version and the complete",
        "  Chromium-derived final file-level boundary are not verifiable; the",
        "  pinned Rune notice calls it BSD-style without an SPDX identifier.",
        "- Effective combined SPDX expression: UNKNOWN; no legal conclusion.",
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
        provenance_note = ""
        if entry.get("licenseProvenance"):
            provenance_note = (
                f" provenanceCommit={entry['licenseProvenance'].get('upstreamCommit')}"
            )
        unknown_lines.append(
            f"- `{entry['name']}@{entry['version']}` [{entry['kind']}] "
            f"license={entry['license']} status={entry['licenseStatus']} "
            f"direct={str(entry['direct']).lower()} releaseGraph={str(entry['releaseGraph']).lower()} "
            f"texts={len(entry['licenseFiles'])}{provenance_note}"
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
        "below was read from local fetched registry `.crate` archives, the",
        "pinned registry license provenance manifest (stored raw upstream bytes,",
        "raw and LF-normalized SHA-256 verified) or the pinned Rune git checkout,",
        "LF-normalized, sorted and SHA-256 hashed.",
        "This is an engineering notice bundle, not legal advice.",
        "",
        f"Lockfile SHA-256: `{inputs['lock_hash']}`; Rune rev `{rune_rev}`.",
        f"Registry license provenance manifest: `{provenance.get('manifestPath')}` "
        f"sha256=`{provenance.get('manifestSha256')}`.",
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
        "provenance_manifest_entries": provenance.get("entries", 0),
        "provenance_verified_packages": len(provenance_verified_packages),
        "provenance_manifest_errors": provenance_issue_count,
        "stale_provenance_entries": len(provenance_stale),
        "rune_a11y_provenance_errors": rune_a11y_provenance_errors,
        "clear_for_release": len(unknowns) == 0
        and all(e["licenseStatus"] == "traceable" for e in entries)
        and provenance_issue_count == 0
        and rune_a11y_provenance_errors == 0,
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
            "license_provenance_manifest": PROVENANCE_REL,
            "license_provenance_manifest_sha256": provenance.get("manifestSha256"),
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
        "licenseProvenance": {
            "manifestPath": provenance.get("manifestPath"),
            "manifestSha256": provenance.get("manifestSha256"),
            "schemaVersion": PROVENANCE_SCHEMA_VERSION,
            "entries": provenance.get("entries", 0),
            "verifiedPackages": sorted(provenance_verified_packages),
            "staleEntries": provenance_stale,
            "issues": provenance_issue_lines,
            "legalAdvice": False,
        },
        "runeA11yProvenance": {
            "manifestPath": RUNE_A11Y_PROVENANCE_REL,
            "manifestSha256": rune_a11y_manifest.get("manifestSha256"),
            "status": "UNKNOWN",
            "errors": rune_a11y_review.get("provenanceErrors") or [],
            "accesskitCommits": list(RUNE_A11Y_ACCESSKIT_COMMITS),
            "kurboVersion": RUNE_A11Y_KURBO_VERSION,
            "kurboCommit": RUNE_A11Y_KURBO_COMMIT,
            "chromiumUpstreamCommitPinned": False,
        },
        "runeA11yReview": rune_a11y_review,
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
                "text or malformed SPDX remains UNKNOWN; a pinned provenance manifest entry "
                "is verified against Cargo.lock checksum/source, the published .crate "
                "archive/.cargo_vcs_info.json, Cargo metadata repository/license, official "
                "raw GitHub URL, explicit SPDX options and raw/LF text hashes; invalid, "
                "missing or stale provenance leaves the package UNKNOWN"
            ),
            "licenseProvenance": {
                "manifestPath": PROVENANCE_REL,
                "manifestSha256": provenance.get("manifestSha256"),
                "entries": provenance.get("entries", 0),
                "verifiedPackages": sorted(provenance_verified_packages),
                "sources": (
                    "official upstream GitHub raw LICENSE/COPYING/NOTICE-equivalent "
                    "files at the exact commit recorded by the published crate "
                    ".cargo_vcs_info.json; raw bytes and LF-normalized hashes are "
                    "stored in the pinned manifest directory"
                ),
            },
            "runeA11yReview": (
                "pinned fe9b5cf Cargo.toml/THIRD_PARTY_NOTICES reviewed; "
                "AccessKit commits f3026222/6d0a5fe and their license texts plus "
                "kurbo 0.8.3 license texts are pinned/verified; Chromium exact "
                "upstream revision and complete Chromium-derived file-level "
                "boundary remain unverified; effective SPDX stays UNKNOWN, no "
                "legal conclusion"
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
        if entry.get("licenseProvenance"):
            provenance_record = entry["licenseProvenance"]
            provenance_files = provenance_record.get("files") or []
            properties.extend(
                [
                    {
                        "name": "proxybot:license_provenance_manifest",
                        "value": str(provenance_record.get("manifestPath")),
                    },
                    {
                        "name": "proxybot:license_provenance_commit",
                        "value": str(provenance_record.get("upstreamCommit")),
                    },
                    {
                        "name": "proxybot:license_provenance_raw_sha256",
                        "value": ",".join(
                            sorted({str(f.get("rawSha256")) for f in provenance_files})
                        ),
                    },
                    {
                        "name": "proxybot:license_provenance_lf_sha256",
                        "value": ",".join(
                            sorted({str(f.get("lfSha256")) for f in provenance_files})
                        ),
                    },
                    {
                        "name": "proxybot:spdx_options",
                        "value": ",".join(provenance_record.get("spdxOptions") or []),
                    },
                ]
            )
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
    if summary.get("provenance_manifest_errors", 0):
        failures.append(
            f"{summary.get('provenance_manifest_errors')} license provenance issues block stable and release"
        )
    if summary.get("rune_a11y_provenance_errors", 0):
        failures.append(
            f"{summary.get('rune_a11y_provenance_errors')} rune-a11y provenance issues block stable and release"
        )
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


def rune_a11y_provenance_license_files(
    review: dict | None, provenance_dir: Path | None = None
) -> list["LicenseFile"]:
    """Return verified AccessKit/kurbo/Chromium texts for the community bundle."""
    if not isinstance(review, dict) or review.get("provenanceErrors"):
        return []
    provenance_dir = PROVENANCE_DIR if provenance_dir is None else provenance_dir
    files: list[LicenseFile] = []
    for component in ("accesskit", "kurbo"):
        data = review.get(component)
        if not isinstance(data, dict):
            continue
        for item in data.get("licenseTexts") or []:
            if not isinstance(item, dict):
                continue
            stored = item.get("storedText")
            expected = item.get("lfSha256")
            if not isinstance(stored, str) or not isinstance(expected, str):
                raise LicenseError("rune-a11y provenance text record is incomplete")
            path = provenance_dir / stored
            if not path.is_file():
                raise LicenseError(f"rune-a11y provenance text missing: {stored}")
            raw = path.read_bytes()
            text = normalize_license_text(raw)
            if sha256_text(text) != expected:
                raise LicenseError(f"rune-a11y provenance text hash mismatch: {stored}")
            files.append(
                LicenseFile(
                    file=f"{component}/{item.get('path')}",
                    text=text,
                    sha256=expected,
                    bytes=len(text.encode("utf-8")),
                    source=f"rune-a11y-provenance:{stored}",
                )
            )
    return files


def load_community_release_policy(policy_path: Path | None = None) -> dict:
    """Load and pin the owner-approved open-source community release policy."""
    path = COMMUNITY_POLICY_PATH if policy_path is None else Path(policy_path)
    result: dict = {
        "policyPath": COMMUNITY_POLICY_REL,
        "policySha256": None,
        "errors": [],
        "policy": None,
    }
    if not path.is_file():
        result["errors"].append("owner-approved open-source community release policy missing")
        return result
    data = path.read_bytes()
    result["policySha256"] = sha256_bytes(data)
    if result["policySha256"] != COMMUNITY_POLICY_SHA256:
        result["errors"].append(
            "owner-approved open-source community release policy SHA-256 mismatch"
        )
    try:
        policy = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        result["errors"].append(f"community release policy is not valid JSON: {error}")
        return result
    if not isinstance(policy, dict):
        result["errors"].append("community release policy root must be an object")
        return result
    result["policy"] = policy
    expected = {
        "schemaVersion": 1,
        "policyId": "proxybot-desktop-open-source-community-preview",
        "policyVersion": "1",
        "mode": "open-source-community",
        "channel": "preview",
        "status": "approved",
        "legalAdvice": False,
        "strictRequireClearUnchanged": True,
        "unknownPolicy": COMMUNITY_UNKNOWN_POLICY,
        "allowedUnknowns": COMMUNITY_ALLOWED_UNKNOWNS,
        "pinned": COMMUNITY_PINNED,
        "requiredTexts": COMMUNITY_REQUIRED_TEXTS,
        "requiredRawBundleFiles": COMMUNITY_REQUIRED_RAW_BUNDLE_FILES,
        "requiredReleaseFiles": COMMUNITY_REQUIRED_RELEASE_FILES,
        "releaseConstraints": COMMUNITY_RELEASE_CONSTRAINTS,
        "ownerApproval": COMMUNITY_OWNER_APPROVAL,
    }
    for key, value in expected.items():
        if policy.get(key) != value:
            result["errors"].append(
                f"community release policy field {key!r} differs from the owner-approved value"
            )
    lock_hash = sha256(LOCK) if LOCK.is_file() else None
    if lock_hash != COMMUNITY_PINNED["lockfileSha256"]:
        result["errors"].append(
            "community release policy lockfile hash does not match current desktop/Cargo.lock"
        )
    try:
        rune_pin = json.loads(PIN.read_text(encoding="utf-8"))
        package = (load_toml(MANIFEST).get("package") or {})
    except (OSError, json.JSONDecodeError, tomllib.TOMLDecodeError) as error:
        result["errors"].append(f"community release policy inputs unreadable: {error}")
    else:
        if rune_pin.get("rune_rev") != COMMUNITY_PINNED["runeRev"]:
            result["errors"].append(
                "community release policy Rune rev does not match desktop/rune-pin.json"
            )
        if package.get("version") != COMMUNITY_PINNED["desktopVersion"]:
            result["errors"].append(
                "community release policy desktop version does not match desktop/Cargo.toml"
            )
    return result


def community_policy_failures(
    inventory: dict, sbom: dict, files: dict[str, bytes], policy_path: Path | None = None
) -> list[str]:
    """Policy-aware gate for the explicitly approved open-source Preview.

    This is not a relaxation of --require-clear: strict invocation without an
    owner-approved policy still uses require_clear_failures and fails closed.
    It allows the pinned UNKNOWN set only when all required notice texts,
    registry notices and SBOM are present and hash-verified. Besides
    rune-a11y, the policy records seven Windows-only import-library crates
    from the pcap lock closure; they stay UNKNOWN and are neither compiled nor
    shipped in the macOS arm64 Desktop Preview.
    """
    policy_state = load_community_release_policy(policy_path)
    failures = [f"community policy: {error}" for error in policy_state["errors"]]
    if failures:
        return failures
    policy = policy_state["policy"]
    summary = inventory.get("summary") or {}
    allowed_entries = policy["allowedUnknowns"]
    allowed_ids = {entry["id"] for entry in allowed_entries}
    allowed_registry = sum(1 for entry in allowed_entries if entry.get("kind") == "registry")
    allowed_rune = sum(1 for entry in allowed_entries if entry.get("kind") == "rune")
    if summary.get("unknown_license_packages") != len(allowed_entries):
        failures.append("community policy: expected exactly "
                        f"{len(allowed_entries)} policy-allowed UNKNOWN packages, got "
                        f"{summary.get('unknown_license_packages')}")
    if set(summary.get("unknown_packages") or []) != allowed_ids:
        failures.append("community policy: UNKNOWN set must exactly match pinned allowedUnknowns")
    if summary.get("unknown_registry_packages") != allowed_registry or summary.get("unknown_workspace_packages") != 0:
        failures.append("community policy: registry/workspace UNKNOWN counts differ from pinned target-only allowlist")
    if summary.get("unknown_rune_packages") != allowed_rune:
        failures.append("community policy: Rune UNKNOWN count differs from pinned allowlist")
    if summary.get("clear_for_release") is not False:
        failures.append("community policy: strict clear_for_release must remain false")
    for key in ("provenance_manifest_errors", "rune_a11y_provenance_errors", "stale_provenance_entries"):
        if summary.get(key, 0) != 0:
            failures.append(f"community policy: {summary.get(key)} {key} block community release")
    if summary.get("license_files_verified") is not True:
        failures.append("community policy: pinned license files were not verified")
    packages = inventory.get("packages") or []
    if summary.get("traceable_packages") != len(packages) - len(allowed_entries):
        failures.append("community policy: all non-allowed packages must remain traceable")
    allowed = next(entry for entry in allowed_entries if entry.get("kind") == "rune")
    allowed_pkg = next(
        (p for p in packages if p.get("name") == allowed["name"] and p.get("version") == allowed["version"]),
        None,
    )
    if allowed_pkg is None:
        failures.append("community policy: allowed rune-a11y package missing from inventory")
    else:
        if allowed_pkg.get("license") != "UNKNOWN" or allowed_pkg.get("licenseStatus") != "unknown":
            failures.append("community policy: rune-a11y must stay license UNKNOWN/unknown")
        if allowed_pkg.get("kind") != "rune-git":
            failures.append("community policy: rune-a11y kind must remain rune-git")
        if not allowed_pkg.get("licenseFiles") or not allowed_pkg.get("noticeFiles"):
            failures.append("community policy: rune-a11y notice/license files must be included")
        license_hashes = {item.get("sha256") for item in allowed_pkg.get("licenseFiles") or []}
        for label, expected_hash in COMMUNITY_REQUIRED_TEXTS.items():
            if expected_hash not in license_hashes:
                failures.append(
                    f"community policy: rune-a11y missing required notice text {label} ({expected_hash})"
                )
        notice_paths = set(allowed_pkg.get("noticeFiles") or [])
        if "desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md" not in notice_paths:
            failures.append("community policy: rune-a11y pinned notice missing from noticeFiles")
    unknown_entries = inventory.get("unknowns") or []
    for allowed_entry in allowed_entries:
        if not any(
            u.get("id") == allowed_entry["id"] and u.get("status") == "UNKNOWN"
            for u in unknown_entries
        ):
            failures.append(
                f"community policy: allowed UNKNOWN entry {allowed_entry['id']} must be retained"
            )
    allowed_packages = {
        (entry["name"], entry["version"]): entry for entry in allowed_entries
    }
    for entry in packages:
        key = (entry.get("name"), entry.get("version"))
        allowed_entry = allowed_packages.get(key)
        if allowed_entry is None:
            continue
        expected_kind = "rune-git" if allowed_entry.get("kind") == "rune" else "registry"
        if (
            entry.get("license") != allowed_entry.get("license")
            or entry.get("licenseStatus") != "unknown"
        ):
            failures.append(
                f"community policy: {allowed_entry['id']} must keep pinned license expression with unknown text status"
            )
        if entry.get("kind") != expected_kind:
            failures.append(
                f"community policy: {allowed_entry['id']} kind must remain {expected_kind}"
            )
    for entry in packages:
        if (entry.get("name"), entry.get("version")) in allowed_packages:
            continue
        pkg_id = f"{entry.get('name')}@{entry.get('version')}"
        if entry.get("licenseStatus") != "traceable":
            failures.append(f"community policy: package {pkg_id} is not traceable")
        if not isinstance(entry.get("license"), str) or entry["license"] in ("", "UNKNOWN"):
            failures.append(f"community policy: package {pkg_id} has no valid license")
        if entry.get("noticeRequired") and not entry.get("noticeFiles"):
            failures.append(f"community policy: package {pkg_id} missing notice files")
        for item in entry.get("licenseFiles") or []:
            if not item.get("sha256") or not item.get("bundlePath"):
                failures.append(f"community policy: package {pkg_id} has incomplete license record")
    for path in COMMUNITY_REQUIRED_RELEASE_FILES:
        if not isinstance(files.get(path), bytes):
            failures.append(f"community policy: required release file missing: {path}")
    for label, expected_hash in COMMUNITY_REQUIRED_TEXTS.items():
        bundle_path = f"licenses/texts/{expected_hash}.txt"
        data = files.get(bundle_path)
        if not isinstance(data, bytes):
            failures.append(f"community policy: required license text missing: {label} ({bundle_path})")
        elif sha256_bytes(data) != expected_hash:
            failures.append(f"community policy: required license text hash mismatch: {label}")
    for path, expected_hash in COMMUNITY_REQUIRED_RAW_BUNDLE_FILES.items():
        data = files.get(path)
        if not isinstance(data, bytes):
            failures.append(f"community policy: required notice/bundle file missing: {path}")
        elif sha256_bytes(data) != expected_hash:
            failures.append(f"community policy: required notice/bundle file hash mismatch: {path}")
    notices = files.get("THIRD_PARTY_NOTICES.md")
    licenses_md = files.get("THIRD_PARTY_LICENSES.md")
    notices_text = notices.decode("utf-8", errors="replace") if isinstance(notices, bytes) else ""
    licenses_text = licenses_md.decode("utf-8", errors="replace") if isinstance(licenses_md, bytes) else ""
    if "rune-a11y" not in notices_text or "AccessKit" not in notices_text:
        failures.append("community policy: THIRD_PARTY_NOTICES.md lacks rune-a11y notice attribution")
    for expected_hash in COMMUNITY_REQUIRED_TEXTS.values():
        if f"### SHA-256 `{expected_hash}`" not in licenses_text:
            failures.append(
                f"community policy: THIRD_PARTY_LICENSES.md lacks required full text {expected_hash}"
            )
    for entry in packages:
        for item in entry.get("licenseFiles") or []:
            bundle_path = item.get("bundlePath")
            expected_hash = item.get("sha256")
            if not isinstance(bundle_path, str) or not isinstance(expected_hash, str):
                continue
            data = files.get(bundle_path)
            if not isinstance(data, bytes):
                failures.append(
                    f"community policy: bundled license text missing: {entry.get('name')} {bundle_path}"
                )
            elif sha256_bytes(data) != expected_hash:
                failures.append(
                    f"community policy: bundled license text hash mismatch: {entry.get('name')} {bundle_path}"
                )
    if sbom.get("bomFormat") != "CycloneDX" or sbom.get("specVersion") != "1.5":
        failures.append("community policy: SBOM must remain CycloneDX 1.5")
    components = sbom.get("components") or []
    root_name = (inventory.get("scope") or {}).get("package")
    expected_names = {p.get("name") for p in packages if p.get("name") != root_name}
    sbom_names = {c.get("name") for c in components}
    if sbom_names != expected_names:
        failures.append("community policy: SBOM component names differ from inventory packages")
    if len(components) != len(packages) - 1:
        failures.append("community policy: SBOM component count differs from inventory packages")
    rune_a11y_component = next((c for c in components if c.get("name") == "rune-a11y"), None)
    if rune_a11y_component is None or not any(
        str(item.get("name", "")).startswith("UNKNOWN")
        for item in rune_a11y_component.get("licenses") or []
    ):
        failures.append("community policy: SBOM must retain rune-a11y UNKNOWN license state")
    sbom_file = files.get("THIRD_PARTY_SBOM.cdx.json")
    if not isinstance(sbom_file, bytes):
        failures.append("community policy: THIRD_PARTY_SBOM.cdx.json is not generated")
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--verify-inputs", action="store_true")
    parser.add_argument(
        "--require-clear",
        action="store_true",
        help="fail closed unless every package license/notice is traceable (strict/commercial gate)",
    )
    parser.add_argument(
        "--community-release-policy",
        type=Path,
        help=(
            "explicit owner-approved open-source-community notice-preserved policy; "
            "requires --require-clear; strict invocation without this policy is unchanged"
        ),
    )
    parser.add_argument(
        "--verify-output",
        action="store_true",
        help="after generation, verify generated bundle hashes/files against inventory",
    )
    args = parser.parse_args()
    if args.community_release_policy is not None and not args.require_clear:
        fail("--community-release-policy requires --require-clear")
    try:
        inputs = read_inputs()
        inventory, sbom, files = build_outputs(inputs)
        if args.require_clear:
            if args.community_release_policy is not None:
                failures = community_policy_failures(
                    inventory, sbom, files, args.community_release_policy
                )
            else:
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
    if args.community_release_policy is not None:
        print(
            "COMMUNITY_RELEASE_POLICY: PASS mode=open-source-community "
            "channel=preview unsigned=true notarized=false appleTrustClaim=false "
            "allowed_unknown=license:rune-a11y@0.0.1 "
            "strict_require_clear_default=preserved"
        )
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
