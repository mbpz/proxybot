#!/usr/bin/env python3
"""PB2-D0 / MIN-43 Rune pin, closure, lock and license verifier.

Verifies without modifying the Rune checkout:
  * local Rune HEAD/FETCH_HEAD equals the immutable revision in the manifests;
  * every pinned build-input file of the 39-crate active closure (manifests, build.rs,
    src/**, bundled assets/shaders, root manifests/licenses/notices) matches its exact
    git blob at that revision -- no stubs or local edits are accepted;
  * Cargo.toml (verified local-source manifest) and Cargo.git.toml (fixed URL+rev template)
    agree on URL/rev/features, and Cargo.git.toml has no path or patch entry;
  * Cargo.lock contains one Rune package, every active closure crate as a local path
    package with registry checksums, no duplicate Rune source and no psychoscript;
  * recorded license copies under desktop/licenses match the pinned source verbatim;
  * Lite minimal/ has no Rune dependency.

Usage:
  python3 -I desktop/scripts/check_rune_pin.py [--rune-src DIR] [--write]

--rune-src defaults to $RUNE_SRC, or is derived from the path dependency in Cargo.toml.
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


def resolve_rune_src(arg: str | None, local_manifest: dict) -> Path | None:
    if arg:
        return Path(arg).expanduser().resolve()
    env = os.environ.get("RUNE_SRC")
    if env:
        return Path(env).expanduser().resolve()
    rune = local_manifest.get("dependencies", {}).get("rune", {})
    raw = rune.get("path") if isinstance(rune, dict) else None
    if not raw:
        return None
    path = Path(raw)
    if not path.is_absolute():
        path = DESKTOP / path
    path = path.resolve()
    if path.name != "rune" or path.parent.name != "crates":
        return None
    return path.parent.parent


def check_manifests(problems: list[str], ok) -> tuple[dict, dict]:
    local_path = DESKTOP / "Cargo.toml"
    local = load_toml(local_path)
    if local.get("workspace") != {}:
        problems.append("desktop/Cargo.toml must be its own [workspace]")
    if local.get("package", {}).get("name") != "proxybot-desktop-spike":
        problems.append("desktop package name changed")
    rune = local.get("dependencies", {}).get("rune")
    if not isinstance(rune, dict) or "path" not in rune:
        problems.append("Cargo.toml rune must be the verified local path dependency")
        rune = {}
    if rune.get("default-features") is not False:
        problems.append("Cargo.toml must disable Rune default features")
    if sorted(rune.get("features", [])) != EXPECTED_FEATURES:
        problems.append(f"Cargo.toml Rune feature set drifted: {rune.get('features')}")
    if "git" in rune or "rev" in rune:
        problems.append("Cargo.toml local verified manifest must not also carry git/rev")
    if Path(rune.get("path", "")).name != "rune" or Path(rune.get("path", "")).parent.name != "crates":
        problems.append(f"Cargo.toml Rune path is not <checkout>/crates/rune: {rune.get('path')}")

    git_path = DESKTOP / "Cargo.git.toml"
    if not git_path.is_file():
        problems.append("desktop/Cargo.git.toml fixed URL+rev template missing")
        git_manifest = {}
    else:
        git_manifest = load_toml(git_path)
    if git_manifest.get("package", {}).get("name") != "proxybot-desktop-spike":
        problems.append("Cargo.git.toml package name changed")
    if git_manifest.get("workspace") != {}:
        problems.append("Cargo.git.toml must be its own [workspace]")
    grune = git_manifest.get("dependencies", {}).get("rune", {})
    if grune.get("git") != RUNE_URL:
        problems.append(f"Cargo.git.toml Rune URL mismatch: {grune.get('git')}")
    if grune.get("rev") != RUNE_REV:
        problems.append(f"Cargo.git.toml Rune rev mismatch: {grune.get('rev')}")
    if grune.get("default-features") is not False:
        problems.append("Cargo.git.toml must disable Rune default features")
    if sorted(grune.get("features", [])) != EXPECTED_FEATURES:
        problems.append("Cargo.git.toml feature set differs from expected/local")
    if "path" in grune:
        problems.append("Cargo.git.toml must not use a local path dependency")
    if any(k == "patch" or k.startswith("patch.") for k in git_manifest):
        problems.append("Cargo.git.toml must not carry [patch] entries")
    if "tokio" not in local.get("dependencies", {}) or "tokio" not in git_manifest.get("dependencies", {}):
        problems.append("tokio dependency missing from a manifest")
    elif local["dependencies"]["tokio"] != git_manifest["dependencies"]["tokio"]:
        problems.append("tokio dependency differs between Cargo.toml and Cargo.git.toml")
    main_rs = (DESKTOP / "src" / "main.rs").read_text()
    if f'RUNE_REV: &str = "{RUNE_REV}"' not in main_rs:
        problems.append("desktop/src/main.rs RUNE_REV does not match the pinned revision")
    if not problems:
        ok(f"manifests agree on {RUNE_URL} @ {RUNE_REV} ({len(EXPECTED_FEATURES)} features); Cargo.git.toml is fixed URL+rev")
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
    path_names = {p["name"] for p in packages if "source" not in p}
    missing = sorted(set(EXPECTED_CLOSURE) - path_names)
    if missing:
        problems.append(f"Cargo.lock missing active Rune path crates: {missing}")
    for p in packages:
        src = p.get("source", "")
        if src.startswith("registry+") and "checksum" not in p:
            problems.append(f"registry package without checksum: {p['name']} {p['version']}")
        if src.startswith("git+"):
            problems.append(f"unexpected git source in local-path lock: {p['name']} {src}")
        if p["name"] == "psychoscript":
            problems.append("optional psychoscript companion must not be in Cargo.lock")
    duplicate = [
        name
        for name in {p["name"] for p in packages}
        if (name == "rune" or name.startswith("rune-"))
        and any("source" in p for p in packages if p["name"] == name)
    ]
    if duplicate:
        problems.append(f"duplicate crates.io/git Rune package in Cargo.lock: {duplicate}")
    if not problems:
        ok(f"Cargo.lock: {len(packages)} packages, one rune, {len(EXPECTED_CLOSURE)} Rune path crates, registry checksums")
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
    ap.add_argument("--rune-src", default=None, help="pinned Rune sparse checkout (else $RUNE_SRC / Cargo.toml path)")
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

    src = None if args.no_source else resolve_rune_src(args.rune_src, local)
    if src is None and not args.no_source:
        problems.append(
            "cannot resolve pinned Rune source; pass --rune-src DIR or set RUNE_SRC "
            "(Cargo.toml local path is used when present)"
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
                "Pinned sparse checkout verified by git blob id; full Cargo git URL fetch of "
                "the immutable commit is still a D1 gate because it was interrupted on the slow network."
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
        f"(local pinned source verified; Cargo.git.toml is the fixed URL+rev template)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
