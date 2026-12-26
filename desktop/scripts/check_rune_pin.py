#!/usr/bin/env python3
"""Reproducible MIN-32 Rune pin check for the isolated desktop spike.

Verifies:
  * the fetched local Rune source HEAD/FETCH_HEAD matches the pinned commit;
  * every pinned key file matches desktop/rune-pin.json and the pinned git blob;
  * both Cargo.toml (verified local-source manifest) and Cargo.git.toml (commit-ready
    upstream git template) select the same feature set, and Cargo.git.toml carries the
    exact upstream URL and immutable rev;
  * Cargo.lock is present and resolves the active Rune closure as local path packages
    with no duplicate crates.io/git copy of Rune;
  * minimal/ remains free of Rune dependencies.

Run from anywhere:
  python3 -I desktop/scripts/check_rune_pin.py [--rune-src /tmp/rune-research]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
import tomllib

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
DESKTOP = REPO_ROOT / "desktop"


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--rune-src", type=pathlib.Path, default=pathlib.Path("/tmp/rune-research"))
    parser.add_argument("--pin", type=pathlib.Path, default=DESKTOP / "rune-pin.json")
    parser.add_argument("--local-manifest", type=pathlib.Path, default=DESKTOP / "Cargo.toml")
    parser.add_argument("--git-manifest", type=pathlib.Path, default=DESKTOP / "Cargo.git.toml")
    parser.add_argument("--lock", type=pathlib.Path, default=DESKTOP / "Cargo.lock")
    parser.add_argument("--main-rs", type=pathlib.Path, default=DESKTOP / "src" / "main.rs")
    parser.add_argument("--skip-git-objects", action="store_true")
    args = parser.parse_args()

    errors: list[str] = []
    checks: list[str] = []

    def check(cond: bool, message: str) -> None:
        if cond:
            checks.append(message)
        else:
            errors.append(message)

    pin = json.loads(args.pin.read_text())
    rev = pin["rune_rev"]
    repo = pin["rune_repo"]
    features = list(pin["selected_features"])
    active = list(pin["active_crates"])

    # 1. Local pinned source FETCH_HEAD and commit date.
    if args.rune_src.is_dir():
        proc = subprocess.run(
            ["git", "-C", str(args.rune_src), "rev-parse", "FETCH_HEAD"],
            capture_output=True,
            text=True,
        )
        check(
            proc.returncode == 0 and proc.stdout.strip() == rev,
            f"local Rune FETCH_HEAD is pinned rev {rev}",
        )
        if proc.returncode == 0 and proc.stdout.strip() != rev:
            errors.append(f"FETCH_HEAD={proc.stdout.strip()} expected={rev}")
        date = subprocess.run(
            ["git", "-C", str(args.rune_src), "show", "-s", "--format=%cI", rev],
            capture_output=True,
            text=True,
        )
        if date.returncode == 0:
            check(
                date.stdout.strip() == pin["rune_commit_date"],
                f"pinned commit date {pin['rune_commit_date']}",
            )
    else:
        errors.append(f"local Rune source missing: {args.rune_src}")

    # 2. Key file hashes (disk and, when git objects are available, pinned commit blobs).
    files = pin["key_file_sha256"]
    for rel, expected in files.items():
        path = args.rune_src / rel
        if not path.is_file():
            errors.append(f"missing key Rune file: {rel}")
            continue
        actual = sha256(path.read_bytes())
        if actual != expected:
            errors.append(f"key Rune file hash mismatch: {rel}")
        if not args.skip_git_objects and args.rune_src.is_dir():
            blob = subprocess.run(
                ["git", "-C", str(args.rune_src), "show", f"{rev}:{rel}"],
                capture_output=True,
            )
            if blob.returncode != 0:
                errors.append(f"pinned git blob unavailable: {rel}")
            elif sha256(blob.stdout) != expected:
                errors.append(f"pinned git blob differs from recorded hash: {rel}")
    check(True, f"checked {len(files)} key Rune file hashes")

    # 3. Active closure manifests and targets exist and are pinned.
    for crate in active:
        base = args.rune_src / "crates" / crate
        check((base / "Cargo.toml").is_file(), f"active crate manifest present: {crate}")
        check(
            (base / "src" / "lib.rs").is_file() or (base / "src" / "main.rs").is_file(),
            f"active crate source target present: {crate}",
        )

    # 4. Feature agreement and exact git pin in the commit-ready template.
    local = tomllib.loads(args.local_manifest.read_text())
    git = tomllib.loads(args.git_manifest.read_text())
    local_rune = local["dependencies"]["rune"]
    git_rune = git["dependencies"]["rune"]
    local_features = sorted(local_rune.get("features", []))
    git_features = sorted(git_rune.get("features", []))
    check(local_features == sorted(features), "Cargo.toml features match rune-pin.json")
    check(git_features == sorted(features), "Cargo.git.toml features match rune-pin.json")
    check(local_rune.get("default-features") is False, "Cargo.toml disables Rune defaults")
    check(git_rune.get("default-features") is False, "Cargo.git.toml disables Rune defaults")
    check(git_rune.get("git") == repo, f"Cargo.git.toml git URL is {repo}")
    check(git_rune.get("rev") == rev, f"Cargo.git.toml rev is {rev}")
    check("path" not in git_rune, "Cargo.git.toml does not use a local path dependency")
    local_path = pathlib.Path(local_rune.get("path", ""))
    if not local_path.is_absolute():
        local_path = args.local_manifest.parent / local_path
    local_path = local_path.resolve()
    check(
        local_path == (args.rune_src / "crates" / "rune").resolve(),
        f"Cargo.toml local path resolves to pinned source ({local_path})",
    )
    main_rs = args.main_rs.read_text()
    check(f'RUNE_REV: &str = "{rev}"' in main_rs, "desktop/src/main.rs RUNE_REV matches pin")
    local_rev = pin["rune_optional_companion"]["rev"]
    check(
        pin["rune_optional_companion"]["activated_by_selected_features"] is False,
        f"companion psychoscript@{local_rev} is documented as inactive for these features",
    )

    # 5. Cargo.lock and isolation from minimal/.
    lock = tomllib.loads(args.lock.read_text())
    packages = lock.get("package", [])
    by_name: dict[str, list[dict]] = {}
    for pkg in packages:
        by_name.setdefault(pkg["name"], []).append(pkg)
    check("proxybot-desktop-spike" in by_name, "Cargo.lock contains the spike package")
    for crate in active:
        entries = by_name.get(crate, [])
        check(bool(entries), f"Cargo.lock contains active Rune crate: {crate}")
        for entry in entries:
            check("source" not in entry, f"Cargo.lock resolves {crate} as local path source")
    check(
        "psychoscript" not in by_name,
        "optional psychoscript companion is not in Cargo.lock",
    )
    check("tokio" in by_name, "Cargo.lock contains Tokio")
    duplicate_rune = [
        name
        for name, entries in by_name.items()
        if (name == "rune" or name.startswith("rune-")) and any("source" in e for e in entries)
    ]
    check(not duplicate_rune, f"no duplicate crates.io/git Rune copies in Cargo.lock ({duplicate_rune})")
    check(
        (DESKTOP / "Cargo.git.toml").is_file(),
        "commit-ready Cargo.git.toml template is present alongside the verified local manifest",
    )
    minimal_manifest = REPO_ROOT / "minimal" / "Cargo.toml"
    if minimal_manifest.is_file():
        minimal_text = minimal_manifest.read_text()
        minimal = tomllib.loads(minimal_text)
        deps = {}
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            deps.update(minimal.get(table, {}))
        bad = [name for name in deps if name == "rune" or name.startswith("rune-")]
        check(not bad and repo not in minimal_text, f"minimal/ has no Rune dependency ({bad})")
        for child in (REPO_ROOT / "minimal").rglob("Cargo.toml"):
            text = child.read_text()
            if repo in text or "\nrune" in text or "\nrune =" in text:
                errors.append(f"Rune reference found in minimal manifest subset: {child}")
    else:
        errors.append("minimal/Cargo.toml missing")

    for line in checks:
        print(f"ok   {line}")
    if errors:
        for line in errors:
            print(f"FAIL {line}", file=sys.stderr)
        print(f"rune pin check FAILED: {len(errors)} problem(s)", file=sys.stderr)
        return 1
    print(
        f"rune pin check ok: rev={rev} active_crates={len(active)} key_files={len(files)} "
        f"features={len(features)} (local pin source verified; Cargo.git.toml is the upstream fetch template)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
