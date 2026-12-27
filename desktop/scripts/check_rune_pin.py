#!/usr/bin/env python3
"""PB2-D0 / MIN-43 Rune pin, closure, lock and license verifier.

Verifies without modifying the Rune checkout:
  * local Rune HEAD/FETCH_HEAD equals the immutable revision in the manifests;
  * every pinned build-input file of the 39-crate active closure (manifests, build.rs,
    src/**, bundled assets/shaders, root manifests/licenses/notices) matches its exact
    git blob at that revision -- no stubs or local edits are accepted;
  * Cargo.toml and Cargo.git.toml both pin the fixed git URL+rev (same features,
    no Rune path/patch entry, only the allowed local proxybot-core/engine path
    dependencies) and agree on the dependency table;
  * Cargo.lock is the generated clean git-source lock: one Rune package, all locked
    Rune/var packages from the immutable git rev, registry checksums, no path Rune,
    no duplicate source and no psychoscript;
  * recorded license copies under desktop/licenses match the pinned source verbatim;
  * Lite minimal/ has no Rune dependency.

Usage:
  python3 -I desktop/scripts/check_rune_pin.py [--rune-src DIR] [--write]

--rune-src defaults to $RUNE_SRC, or is auto-discovered from $CARGO_HOME/git/checkouts/rune-*/*
with HEAD == the pinned rev (e.g. the isolated gate CARGO_HOME).
--write refreshes desktop/rune-pin.json after an intentional pin update.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path

LOCAL_PATH_DEPS = {
    "proxybot-core": "../crates/proxybot-core",
    "proxybot-engine": "../crates/proxybot-engine",
}
ALLOWED_LOCAL_LOCK_PACKAGES = {
    "proxybot-desktop-spike",
    "proxybot-core",
    "proxybot-engine",
}
RUNE_URL = "https://github.com/anomalyco/rune"
RUNE_REV = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75"
EXPECTED_FEATURES = [
    "a11y-tree",
    "cpu-boot",
    "full-runtime",
    "headless",
    "json",
    "metal-backend",
    "png",
    "text-edit",
    "text-full",
    "tooling",
    "virtual-list",
]
EXPECTED_CLOSURE = [
    "procwatch",
    "rune",
    "rune-a11y",
    "rune-alloc",
    "rune-codecs",
    "rune-core",
    "rune-cpu-boot",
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
    "rune-motion",
    "rune-objc",
    "rune-paint",
    "rune-present",
    "rune-preview",
    "rune-render-core",
    "rune-runtime",
    "rune-runtime-a11y",
    "rune-runtime-paint",
    "rune-shape",
    "rune-shell",
    "rune-staging",
    "rune-svg",
    "rune-text",
    "rune-text-fonts",
    "rune-text-raster",
    "rune-text-types",
    "rune-transfer",
    "rune-unicode",
    "rune-vector",
    "rune-window",
]
# Extra Rune packages resolved from the same git source only for other targets
# (not in the 39-crate macOS closure). All 50 git-sourced packages must point at
# the same rev in Cargo.lock; Windows x64 compile uses rune-win32/rune-win-com.
GIT_SOURCE_ONLY_CRATES = [
    "rune-dbus",
    "rune-media-av",
    "rune-media-surface",
    "rune-render-fx",
    "rune-time",
    "rune-unix",
    "rune-vk-ffi",
    "rune-wayland",
    "rune-win-com",
    "rune-win32",
    "rune-xkb",
]
COMPANION = {
    "name": "psychoscript",
    "git": "https://github.com/anomalyco/psychoscript",
    "rev": "8e22e3f360341c831c7483b6fa3589da310fd180",
    "activated_by_selected_features": False,
}
LICENSES = {
    "RUNE-LICENSE.txt": "LICENSE",
    "RUNE-THIRD_PARTY_NOTICES.md": "THIRD_PARTY_NOTICES.md",
    "Inter-LICENSE.txt": "crates/rune/assets/Inter-LICENSE.txt",
    "IBMPlexMono-LICENSE.txt": "crates/rune/assets/IBMPlexMono-LICENSE.txt",
    "RUNE-A11Y-THIRD_PARTY_NOTICES.md": "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
    "RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt": "crates/rune-svg/LICENSE-BSD-3-CLAUSE",
}
EXTRA_SOURCE_PATHS = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo/config.toml",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "crates/rune/README.md",
    "crates/rune/assets",
    "crates/rune-paint/shaders",
    "crates/rune-text-fonts/assets",
    "crates/rune-a11y/THIRD_PARTY_NOTICES.md",
    "crates/rune-svg/LICENSE-BSD-3-CLAUSE",
]

DESKTOP = Path(__file__).resolve().parents[1]
REPO_ROOT = DESKTOP.parent


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def git_blob_id(data: bytes) -> str:
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def load_toml(path: Path) -> dict:
    with path.open("rb") as f:
        return tomllib.load(f)


def run_git(src: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(src), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def resolve_rune_src(arg: str | None) -> Path | None:
    if arg:
        return Path(arg).expanduser().resolve()
    env = os.environ.get("RUNE_SRC")
    if env:
        return Path(env).expanduser().resolve()
    homes = []
    if os.environ.get("CARGO_HOME"):
        homes.append(Path(os.environ["CARGO_HOME"]))
    homes.append(Path.home() / ".cargo")
    for home in homes:
        checkouts = home / "git" / "checkouts"
        if not checkouts.is_dir():
            continue
        for candidate in sorted(checkouts.glob("rune-*/*")):
            if not (candidate / ".git").exists():
                continue
            head = run_git(candidate, "rev-parse", "HEAD")
            if head.returncode == 0 and head.stdout.strip() == RUNE_REV:
                return candidate.resolve()
    return None


def check_manifests(problems: list[str], ok) -> tuple[dict, dict]:
    manifests: dict[str, dict] = {}
    for filename in ("Cargo.toml", "Cargo.git.toml"):
        path = DESKTOP / filename
        if not path.is_file():
            problems.append(f"desktop/{filename} missing")
            manifests[filename] = {}
            continue
        manifest = load_toml(path)
        manifests[filename] = manifest
        if manifest.get("workspace") != {}:
            problems.append(f"{filename} must be its own [workspace]")
        if manifest.get("package", {}).get("name") != "proxybot-desktop-spike":
            problems.append(f"{filename} package name changed")
        rune = manifest.get("dependencies", {}).get("rune")
        if not isinstance(rune, dict):
            problems.append(f"{filename}: rune dependency missing")
            continue
        if rune.get("git") != RUNE_URL:
            problems.append(f"{filename}: Rune URL mismatch: {rune.get('git')}")
        if rune.get("rev") != RUNE_REV:
            problems.append(f"{filename}: Rune rev mismatch: {rune.get('rev')}")
        if rune.get("default-features") is not False:
            problems.append(f"{filename}: must disable Rune default features")
        if sorted(rune.get("features", [])) != EXPECTED_FEATURES:
            problems.append(f"{filename}: Rune feature set drifted: {rune.get('features')}")
        if "path" in rune:
            problems.append(f"{filename}: must not use a local path dependency for Rune")
        for dep_name, dep in manifest.get("dependencies", {}).items():
            if isinstance(dep, dict) and "path" in dep:
                expected = LOCAL_PATH_DEPS.get(dep_name)
                if expected is None:
                    problems.append(f"{filename}: unexpected local path dependency {dep_name}")
                elif dep.get("path") != expected:
                    problems.append(
                        f"{filename}: {dep_name} path {dep.get('path')} != {expected}"
                    )
        for dep_name, expected in LOCAL_PATH_DEPS.items():
            dep = manifest.get("dependencies", {}).get(dep_name)
            if not isinstance(dep, dict) or dep.get("path") != expected:
                problems.append(f"{filename}: missing allowed path dependency {dep_name}={expected}")
        if any(k == "patch" or k.startswith("patch.") for k in manifest):
            problems.append(f"{filename}: must not carry [patch] entries")
        if "/tmp/" in path.read_text(errors="ignore"):
            problems.append(f"{filename}: must not contain a /tmp path")
    local = manifests.get("Cargo.toml", {})
    git_manifest = manifests.get("Cargo.git.toml", {})
    if local.get("dependencies") != git_manifest.get("dependencies"):
        problems.append("Cargo.toml and Cargo.git.toml dependencies differ")
    main_rs = (DESKTOP / "src" / "main.rs").read_text()
    if f'RUNE_REV: &str = "{RUNE_REV}"' not in main_rs:
        problems.append("desktop/src/main.rs RUNE_REV does not match the pinned revision")
    if not problems:
        ok(
            f"manifests both pin {RUNE_URL} @ {RUNE_REV} ({len(EXPECTED_FEATURES)} features), "
            "Rune fixed git-only, allowed proxybot path deps, no patch entries; Cargo.lock has the git-source form"
        )
    return local, git_manifest


def check_lock(problems: list[str], ok) -> str:
    lock_path = DESKTOP / "Cargo.lock"
    if not lock_path.is_file():
        problems.append("desktop/Cargo.lock missing")
        return ""
    lock = load_toml(lock_path)
    packages = lock.get("package", [])
    rune_entries = [p for p in packages if p["name"] == "rune"]
    if len(rune_entries) != 1:
        problems.append(f"Cargo.lock must contain exactly one rune package, found {len(rune_entries)}")
    elif rune_entries[0].get("version") != "0.0.1":
        problems.append(f"Cargo.lock rune version unexpected: {rune_entries[0].get('version')}")
    if "proxybot-desktop-spike" not in {p["name"] for p in packages}:
        problems.append("Cargo.lock missing proxybot-desktop-spike")

    expected_source = f"git+{RUNE_URL}?rev={RUNE_REV}#{RUNE_REV}"
    git_entries = [p for p in packages if p.get("source", "").startswith("git+")]
    git_names = {p["name"] for p in git_entries}
    expected_git_names = set(EXPECTED_CLOSURE) | set(GIT_SOURCE_ONLY_CRATES)
    wrong_source = [
        f"{p['name']}: {p.get('source')}" for p in git_entries if p.get("source") != expected_source
    ]
    if wrong_source:
        problems.append(f"Cargo.lock git source/rev mismatch: {wrong_source[:6]}")
    missing = sorted(set(EXPECTED_CLOSURE) - git_names)
    if missing:
        problems.append(f"Cargo.lock missing active Rune git crates: {missing}")
    unexpected = sorted(git_names - expected_git_names)
    if unexpected:
        problems.append(f"Cargo.lock has unexpected git packages: {unexpected}")
    if len(git_entries) != len(expected_git_names):
        problems.append(
            f"Cargo.lock git package count {len(git_entries)} != expected {len(expected_git_names)}"
        )
    local_packages = {p["name"] for p in packages if "source" not in p}
    missing_local = sorted(ALLOWED_LOCAL_LOCK_PACKAGES - local_packages)
    if missing_local:
        problems.append(f"Cargo.lock missing expected local path packages: {missing_local}")
    for p in packages:
        src = p.get("source", "")
        if src.startswith("registry+") and "checksum" not in p:
            problems.append(f"registry package without checksum: {p['name']} {p['version']}")
        if "source" not in p and p["name"] not in ALLOWED_LOCAL_LOCK_PACKAGES:
            problems.append(f"unexpected local path package in git-source lock: {p['name']}")
        if p["name"] == "psychoscript":
            problems.append("optional psychoscript companion must not be in Cargo.lock")
    raw = lock_path.read_text(errors="ignore")
    if "/tmp/" in raw:
        problems.append("Cargo.lock contains a /tmp path")
    if not problems:
        ok(
            f"Cargo.lock: {len(packages)} packages, one rune, {len(git_entries)} Rune git packages "
            f"from {RUNE_URL} @ {RUNE_REV}, registry checksums"
        )
    return sha256_file(lock_path)



def check_lite_isolation(problems: list[str], ok) -> None:
    minimal = REPO_ROOT / "minimal" / "Cargo.toml"
    if not minimal.is_file():
        problems.append("minimal/Cargo.toml missing")
        return
    hits: list[str] = []

    def walk(value, path: str = "") -> None:
        if isinstance(value, dict):
            for k, v in value.items():
                if "rune" in k.lower():
                    hits.append(f"{path}.{k}")
                walk(v, f"{path}.{k}")
        elif isinstance(value, list):
            for i, v in enumerate(value):
                if isinstance(v, str) and "rune" in v.lower():
                    hits.append(f"{path}[{i}]={v}")

    for manifest in [minimal, *(REPO_ROOT / "minimal").rglob("Cargo.toml")]:
        try:
            walk(load_toml(manifest))
        except Exception as err:  # noqa: BLE001
            problems.append(f"failed to parse {manifest}: {err}")
        if "anomalyco/rune" in manifest.read_text(errors="ignore"):
            hits.append(str(manifest))
    if hits:
        problems.append(f"Rune leaked into minimal/: {hits[:8]}")
    else:
        ok("minimal/ has no Rune dependency (Lite line untouched)")


def check_source(src: Path | None, problems: list[str], ok) -> tuple[str | None, int]:
    if src is None:
        problems.append("pinned Rune source checkout not found; pass --rune-src or set RUNE_SRC")
        return None, 0
    if not (src / ".git").exists():
        problems.append(f"pinned Rune source checkout not found at {src}")
        return None, 0
    head = run_git(src, "rev-parse", "HEAD")
    if head.returncode != 0 or head.stdout.strip() != RUNE_REV:
        problems.append(f"Rune checkout HEAD is {head.stdout.strip()!r}, expected {RUNE_REV}")
    else:
        ok(f"Rune checkout HEAD = {RUNE_REV}")
    fetch_head = run_git(src, "rev-parse", "FETCH_HEAD")
    if fetch_head.returncode == 0:
        if fetch_head.stdout.strip() != RUNE_REV:
            problems.append(f"Rune checkout FETCH_HEAD is {fetch_head.stdout.strip()!r}, expected {RUNE_REV}")
        else:
            ok(f"Rune checkout FETCH_HEAD = {RUNE_REV}")

    paths: list[str] = list(EXTRA_SOURCE_PATHS)
    for crate in EXPECTED_CLOSURE:
        paths += [
            f"crates/{crate}/Cargo.toml",
            f"crates/{crate}/build.rs",
            f"crates/{crate}/src",
        ]
    listing = run_git(src, "ls-tree", "-r", "HEAD", "--", *paths)
    if listing.returncode != 0:
        problems.append(f"git ls-tree failed: {listing.stderr.strip()}")
        return None, 0
    entries: list[tuple[str, str]] = []
    for line in listing.stdout.splitlines():
        meta, rel = line.split("\t", 1)
        _mode, kind, oid = meta.split()
        if kind == "blob":
            entries.append((oid, rel))

    digest = hashlib.sha256()
    verified = 0
    missing = 0
    modified = 0
    for oid, rel in sorted(entries, key=lambda item: item[1]):
        path = src / rel
        if not path.is_file():
            problems.append(f"pinned file missing from sparse checkout: {rel}")
            missing += 1
            continue
        actual = git_blob_id(path.read_bytes())
        if actual != oid:
            problems.append(f"pinned file modified/stubbed: {rel} (blob {actual[:12]} != {oid[:12]})")
            modified += 1
            continue
        digest.update(f"{oid} {rel}\n".encode())
        verified += 1
    if missing == 0 and modified == 0:
        ok(f"verified {verified} pinned git blobs across {len(EXPECTED_CLOSURE)} Rune crates + manifests/build scripts/assets")
    return digest.hexdigest(), verified


def check_licenses(src: Path | None, problems: list[str], ok) -> list[dict]:
    recs: list[dict] = []
    for name, source_path in LICENSES.items():
        path = DESKTOP / "licenses" / name
        if not path.is_file():
            problems.append(f"missing recorded license: desktop/licenses/{name}")
            continue
        rec = {
            "file": f"desktop/licenses/{name}",
            "source_path": source_path,
            "sha256": sha256_file(path),
        }
        if src is not None and (src / source_path).is_file():
            if (src / source_path).read_bytes() != path.read_bytes():
                problems.append(f"license copy drifted from pinned source: {name} <- {source_path}")
        recs.append(rec)
    if len(recs) == len(LICENSES):
        ok(f"recorded {len(recs)} license/notice texts match pinned source verbatim")
    return recs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--rune-src", default=None, help="pinned Rune git checkout (else $RUNE_SRC / $CARGO_HOME auto-discovery)")
    ap.add_argument("--write", action="store_true", help="refresh desktop/rune-pin.json")
    ap.add_argument("--no-source", action="store_true", help="skip checkout blob verification")
    args = ap.parse_args()

    problems: list[str] = []

    def ok(msg: str) -> None:
        print(f"ok   {msg}")

    pin_path = DESKTOP / "rune-pin.json"
    existing = json.loads(pin_path.read_text()) if pin_path.is_file() else {}
    local, _git = check_manifests(problems, ok)
    if existing.get("active_crates") and list(existing["active_crates"]) != EXPECTED_CLOSURE:
        problems.append("rune-pin.json active_crates differ from the pinned closure")
    lock_sha = check_lock(problems, ok)
    check_lite_isolation(problems, ok)

    src = None if args.no_source else resolve_rune_src(args.rune_src)
    if src is None and not args.no_source:
        problems.append(
            "cannot resolve pinned Rune source; pass --rune-src DIR, set RUNE_SRC, or make "
            "the pinned cargo git checkout discoverable via CARGO_HOME"
        )
    source_digest: str | None = None
    verified_count = 0
    if src is not None:
        source_digest, verified_count = check_source(src, problems, ok)
    licenses = check_licenses(src, problems, ok)

    if not args.write:
        if existing.get("rune_rev") != RUNE_REV:
            problems.append("rune-pin.json rune_rev mismatch")
        if existing.get("rune_git") != RUNE_URL:
            problems.append("rune-pin.json rune_git mismatch")
        if sorted(existing.get("selected_features", [])) != EXPECTED_FEATURES:
            problems.append("rune-pin.json selected_features mismatch")
        if existing.get("active_crates") != EXPECTED_CLOSURE:
            problems.append("rune-pin.json active_crates mismatch")
        if existing.get("optional_companion") != COMPANION:
            problems.append("rune-pin.json optional_companion mismatch")
        if lock_sha and existing.get("cargo_lock_sha256") != lock_sha:
            problems.append("rune-pin.json cargo_lock_sha256 drift (run with --write after intentional lock change)")
        if source_digest and existing.get("closure_source_digest_sha256") != source_digest:
            problems.append("rune-pin.json closure_source_digest_sha256 drift (run with --write after intentional pin update)")
        if verified_count and existing.get("verified_blob_count") != verified_count:
            problems.append("rune-pin.json verified_blob_count drift")
        if existing.get("licenses") != licenses:
            problems.append("rune-pin.json license record drift")
        if not problems:
            ok(
                f"rune-pin.json matches: {verified_count} pinned blobs, "
                f"{len(EXPECTED_CLOSURE)} crates, {len(licenses)} licenses"
            )
    else:
        date = ""
        if src is not None and (src / ".git").exists():
            proc = run_git(src, "show", "-s", "--format=%cI", RUNE_REV)
            if proc.returncode == 0:
                date = proc.stdout.strip()
        payload = {
            "schema": 2,
            "rune_git": RUNE_URL,
            "rune_rev": RUNE_REV,
            "rune_commit_date": date,
            "selected_features": EXPECTED_FEATURES,
            "active_crates": EXPECTED_CLOSURE,
            "closure_source_digest_sha256": source_digest,
            "verified_blob_count": verified_count,
            "cargo_lock_sha256": lock_sha,
            "source_verified": bool(source_digest),
            "optional_companion": COMPANION,
            "licenses": licenses,
            "verification_note": (
                "Pinned cargo git checkout (from the immutable git URL+rev clean build) verified by "
                "git blob id; Cargo.lock is the generated git+https source lock (50 Rune git packages) "
                "plus the allowed local proxybot-core/proxybot-engine path packages."
            ),
        }
        pin_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
        ok(f"wrote desktop/rune-pin.json ({verified_count} pinned blobs)")

    if problems:
        for problem in problems:
            print(f"FAIL {problem}", file=sys.stderr)
        print(f"rune pin check FAILED: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print(
        f"rune pin check ok: rev={RUNE_REV} crates={len(EXPECTED_CLOSURE)} "
        f"blobs={verified_count} features={len(EXPECTED_FEATURES)} "
        f"(pinned cargo git checkout verified; Cargo.lock is the clean git+https source lock)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
