#!/usr/bin/env python3
"""D6-J real Preview install/uninstall/LaunchServices validation and evidence gate.

Uses the existing verified unsigned arm64 Preview packager/inventory read-only
to build a real artifact, then exercises desktop/scripts/d6j-preview-install.py
against temporary applications directories and temporary PB2_DATA_DIR profiles:

- verify/install a verified unsigned arm64 ProxyBot.app (no sudo, atomic rename);
- same-version idempotent repair (including repair of a damaged installed bundle);
- LaunchServices `open -n -a` (open -na semantics) launch/exit from the temp
  installed applications directory, verifying real EngineBackend state and
  lease/loopback-port release;
- uninstall removes only <applications-dir>/ProxyBot.app; user profile/CA/capture
  data and sibling applications-dir entries remain byte-for-byte unchanged;
- negative bundle/tag/version/checksum/illegal-overwrite/conflict tests and
  rollback on simulated swap/verification failure;
- cross-version upgrade framework exists behind --allow-upgrade, but only one
  real version (0.0.1) artifact exists: real cross-version upgrade is UNTESTED
  and no fake second version is used to impersonate it.

No signing/notarization/Gatekeeper/external-Mac/release claim is made; the
current license UNKNOWNs remain local-verification-only and publication blocked.
"""
from __future__ import annotations

import fcntl
import hashlib
import importlib.util
import json
import os
import pathlib
import plistlib
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "desktop"
INVENTORY = ROOT / ".github/scripts/desktop_release_inventory.py"
PACKAGE = ROOT / ".github/scripts/desktop_release_package.py"
INSTALLER = DESKTOP / "scripts/d6j-preview-install.py"
VERSION_FILE = DESKTOP / "Cargo.toml"
LOCK = DESKTOP / "Cargo.lock"
BUNDLE_NAME = "ProxyBot.app"
BUNDLE_ID = "com.proxybot.desktop"
EXECUTABLE = "ProxyBot"


class GateError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise GateError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def tree_hash(root: Path) -> str:
    """Deterministic content hash of a directory tree (file paths + bytes + modes ignored)."""
    if not root.is_dir():
        return "missing"
    digest = hashlib.sha256()
    for path in sorted((p for p in root.rglob("*") if p.is_file()), key=lambda p: p.as_posix()):
        rel = path.relative_to(root).as_posix()
        data_hash = sha256_file(path)
        digest.update(f"{rel}\0{path.stat().st_size}\0{data_hash}\n".encode("utf-8"))
    return digest.hexdigest()


def run(cmd: list[str], *, env: dict[str, str] | None = None, timeout: int = 180) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd, cwd=ROOT, env=env, capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=timeout, check=False,
    )


def clean_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        key: value for key, value in os.environ.items()
        if not key.startswith(("PB2_", "PROXYBOT_", "RUNE_"))
    }
    if extra:
        env.update(extra)
    return env


def sanitize(text: str, replacements: dict[str, str]) -> str:
    expanded = dict(replacements)
    for old, new in list(replacements.items()):
        if old.startswith("/var/") or old.startswith("/tmp/"):
            expanded["/private" + old] = new
    result = text
    for old, new in sorted(expanded.items(), key=lambda item: -len(item[0])):
        if old:
            result = result.replace(old, new)
    result = re.sub(r"/private/tmp/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/private/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", result)
    result = re.sub(r"/Users/[A-Za-z0-9._/-]+", "<home>/...", result)
    return result


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def write_json(path: Path, obj: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")


def free_port(used: set[int] | None = None) -> int:
    used = used or set()
    for _ in range(50):
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        finally:
            sock.close()
        if port not in used:
            return port
    raise GateError("cannot reserve loopback port")


def port_bindable(port: int) -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def lock_released(lock_path: Path) -> bool:
    if not lock_path.is_file():
        return False
    fd = os.open(lock_path, os.O_RDWR)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(fd, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            pass
        try:
            fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.lockf(fd, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            return False
    finally:
        os.close(fd)


def hidden_leftovers(applications_dir: Path) -> list[str]:
    if not applications_dir.is_dir():
        return []
    return sorted(
        path.name for path in applications_dir.iterdir()
        if path.name.startswith(".proxybot-install-") or path.name.startswith(".proxybot-backup-")
    )


def file_hashes(root: Path) -> dict[str, dict]:
    result = {}
    if not root.exists():
        return result
    for path in sorted((p for p in root.rglob("*") if p.is_file()), key=lambda p: p.as_posix()):
        result[path.relative_to(root).as_posix()] = {
            "bytes": path.stat().st_size,
            "sha256": sha256_file(path),
        }
    return result


def installer_cmd(args: list[str]) -> list[str]:
    return [sys.executable, str(INSTALLER), *args]


def run_installer(args: list[str], replacements: dict[str, str], *, expect_success: bool,
                  out_log: Path | None = None) -> tuple[int, str, str, dict | None]:
    proc = run(installer_cmd(args), env=clean_env(), timeout=180)
    stdout = sanitize(proc.stdout or "", replacements)
    stderr = sanitize(proc.stderr or "", replacements)
    if out_log is not None:
        display_cmd = sanitize(" ".join(["python3", "desktop/scripts/d6j-preview-install.py", *args]), replacements)
        write_text(out_log, f"$ {display_cmd}\n"
                            f"rc={proc.returncode}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}\n")
    if expect_success:
        require(proc.returncode == 0, f"installer failed: {stderr.strip() or stdout.strip()}")
    else:
        require(proc.returncode != 0, f"installer unexpectedly succeeded: {stdout.strip()}")
    data = None
    if "--json" in args and proc.returncode == 0:
        try:
            data = json.loads(proc.stdout)
        except json.JSONDecodeError as error:
            raise GateError(f"installer --json output invalid: {error}: {proc.stdout[:200]}") from error
    return proc.returncode, stdout, stderr, data


def expect_negative_install(label: str, args: list[str], apps: Path, replacements: dict[str, str],
                            out_dir: Path, needles: list[str]) -> dict:
    proc = run(installer_cmd(args), env=clean_env(), timeout=180)
    stdout = sanitize(proc.stdout or "", replacements)
    stderr = sanitize(proc.stderr or "", replacements)
    require(proc.returncode != 0, f"negative {label} was accepted: {stdout.strip()}")
    require(any(needle in stderr for needle in needles),
            f"negative {label} missing diagnostic {needles!r}: {stderr.strip()}")
    require(not hidden_leftovers(apps), f"negative {label} left staging/backup entries: {hidden_leftovers(apps)}")
    record = {
        "label": label,
        "rejected": True,
        "rc": proc.returncode,
        "diagnostic": stderr.strip(),
        "applicationsDirLeftovers": hidden_leftovers(apps),
    }
    write_json(out_dir / f"{label}.json", record)
    return record


def main() -> int:
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument(
        "--gateway-host-program",
        type=Path,
        default=ROOT / "minimal/target/release/proxybot",
        help="arm64 minimal CLI sidecar bundled at Resources/bin/proxybot",
    )
    parser.add_argument("--build-log", type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--commit")
    parser.add_argument("--tag")
    args = parser.parse_args()

    out_dir = args.output_dir.resolve()
    for forbidden in (ROOT / "minimal", ROOT / "desktop/artifacts", ROOT / "crates"):
        if out_dir == forbidden or forbidden in out_dir.parents:
            raise GateError(f"refusing evidence output under forbidden path {forbidden}")
    out_dir.mkdir(parents=True, exist_ok=True)
    for known in ("artifact", "launch", "negatives", "rollback", "uninstall"):
        shutil.rmtree(out_dir / known, ignore_errors=True)

    version = tomllib.load(VERSION_FILE.open("rb"))["package"]["version"]
    commit = args.commit or run(["git", "rev-parse", "HEAD"]).stdout.strip()
    require(bool(re.fullmatch(r"[0-9a-f]{40}", commit)), "commit must be full 40-char SHA")
    tag = args.tag or f"desktop-v{version}-preview.1"
    binary = args.binary.resolve()
    require(binary.is_file(), f"real arm64 binary missing: {binary}")
    gateway_host = args.gateway_host_program.resolve()
    require(gateway_host.is_file(), f"arm64 Gateway CLI sidecar missing: {gateway_host}")

    work = Path(tempfile.mkdtemp(prefix="proxybot-d6j-"))
    replacements = {
        str(ROOT): "<worktree>",
        str(work): "<tmp-work>",
        str(out_dir): "<evidence-out>",
        str(binary.parent): "<temp-target>/aarch64-apple-darwin/release",
        str(args.binary.parent.parent.parent): "<temp-target>",
        os.path.expanduser("~"): "<home>",
    }
    try:
        # Build a real verified unsigned arm64 Preview artifact with current read-only tools.
        inv_dir = work / "inventory"
        inv_proc = run([sys.executable, str(INVENTORY), "--output-dir", str(inv_dir)], env=clean_env(), timeout=300)
        inv_log = sanitize((inv_proc.stdout or "") + (inv_proc.stderr or ""), replacements)
        write_text(out_dir / "artifact/inventory-generation.log", inv_log)
        require(inv_proc.returncode == 0, f"inventory failed: {inv_log[-800:]}")
        inventory = json.loads((inv_dir / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
        write_json(out_dir / "artifact/inventory-summary.json", {
            "requireClearUsed": False,
            "localVerificationOnly": True,
            "summary": inventory.get("summary"),
            "unknowns": [u.get("id") for u in inventory.get("unknowns") or []],
        })

        binary_bytes = binary.read_bytes()
        require(len(binary_bytes) >= 32, "real arm64 binary too small")
        bmagic, bcputype, _bsub, bfiletype, _bncmds, _bsizeof, _bflags, _bres = struct.unpack(
            "<IiiIIIII", binary_bytes[:32]
        )
        require(bmagic == 0xFEEDFACF and bcputype == 0x0100000C and bfiletype == 2,
                "supplied real binary is not thin arm64 MH_EXECUTE")
        bfile = run(["file", "-b", str(binary)]).stdout.strip()
        require("Mach-O 64-bit executable arm64" in bfile, f"unexpected binary file output: {bfile}")
        write_json(out_dir / "artifact/binary-summary.json", {
            "sha256": sha256_bytes(binary_bytes),
            "bytes": len(binary_bytes),
            "file": sanitize(bfile, replacements),
            "machO": {"magic": "0xfeedfacf", "cputype": "0x0100000c (arm64)", "filetype": "MH_EXECUTE (2)"},
        })
        artifact_dir = work / "artifact"
        pkg_proc = run([
            sys.executable, str(PACKAGE), "package",
            "--binary", str(binary), "--gateway-host-program", str(gateway_host),
            "--tag", tag, "--version", version,
            "--commit", commit, "--channel", "preview",
            "--output-dir", str(artifact_dir), "--inventory-dir", str(inv_dir),
        ], env=clean_env(), timeout=300)
        pkg_log = sanitize((pkg_proc.stdout or "") + (pkg_proc.stderr or ""), replacements)
        write_text(out_dir / "artifact/package.log", pkg_log)
        require(pkg_proc.returncode == 0, f"package failed: {pkg_log[-800:]}")
        verify_proc = run([
            sys.executable, str(PACKAGE), "verify", "--artifact-dir", str(artifact_dir),
            "--channel", "preview", "--expected-tag", tag, "--expected-commit", commit,
        ], env=clean_env(), timeout=300)
        verify_log = sanitize((verify_proc.stdout or "") + (verify_proc.stderr or ""), replacements)
        write_text(out_dir / "artifact/verify.log", verify_log)
        require(verify_proc.returncode == 0, f"packager verify failed: {verify_log[-800:]}")
        manifest = json.loads((artifact_dir / "release-manifest.json").read_text(encoding="utf-8"))
        archive_path = artifact_dir / manifest["archive"]["name"]
        write_text(out_dir / "artifact/archive-sha256.txt",
                   f"{sha256_file(archive_path)}  {manifest['archive']['name']}\n")
        shutil.copyfile(artifact_dir / "release-manifest.json", out_dir / "artifact/release-manifest.json")
        artifact_summary = {
            "tag": tag,
            "version": version,
            "commit": commit,
            "archive": manifest["archive"]["name"],
            "archiveSha256": manifest["archive"]["sha256"],
            "archiveBytes": manifest["archive"]["bytes"],
            "binarySha256": sha256_bytes(binary_bytes),
            "binaryBytes": len(binary_bytes),
            "manifestFileCount": len(manifest["files"]),
            "iconSha256": manifest["icon"]["sha256"],
            "bundleId": manifest["bundle"]["bundleId"],
            "executable": manifest["bundle"]["executable"],
            "signingStatus": manifest["signing"]["status"],
            "unsigned": manifest["signing"]["unsigned"],
            "sourceAppTreeHash": tree_hash(artifact_dir / BUNDLE_NAME),
            "inventoryUnknownPackages": inventory["summary"]["unknown_license_packages"],
            "localVerificationOnly": True,
            "published": False,
        }
        write_json(out_dir / "artifact/artifact-summary.json", artifact_summary)
        if args.build_log and args.build_log.is_file():
            write_text(out_dir / "artifact/cargo-build.log",
                       sanitize(args.build_log.read_text(encoding="utf-8", errors="replace"), replacements))

        installer_source = INSTALLER.read_text(encoding="utf-8")
        require("subprocess" not in installer_source and "os.system" not in installer_source,
                "installer must not invoke subprocess/sudo helpers")
        replace_paths_in_output = replacements

        # 1. Verify artifact CLI.
        _, vout, _, verify_data = run_installer([
            "verify", "--artifact-dir", str(artifact_dir),
            "--expected-tag", tag, "--expected-version", version,
            "--expected-sha256", manifest["archive"]["sha256"], "--json",
        ], replacements, expect_success=True, out_log=out_dir / "tests/verify-artifact.log")
        require(verify_data is not None and verify_data["tag"] == tag and verify_data["unsigned"] is True,
                "verify CLI result mismatch")
        write_json(out_dir / "tests/verify-artifact.json", {
            "passed": True,
            **{k: verify_data[k] for k in ("tag", "version", "commit", "archive", "archiveSha256",
                                           "archiveBytes", "manifestFileCount", "iconSha256",
                                           "bundleId", "executable", "signingStatus", "unsigned")},
        })

        # 2. Fresh install into a temporary user applications directory.
        apps = work / "apps"
        apps.mkdir(parents=True)
        _, _, _, install_data = run_installer([
            "install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps),
            "--expected-tag", tag, "--expected-version", version,
            "--expected-sha256", manifest["archive"]["sha256"], "--json",
        ], replacements, expect_success=True, out_log=out_dir / "tests/install.log")
        target = apps / BUNDLE_NAME
        require(install_data is not None and install_data["action"] == "installed",
                f"fresh install action mismatch: {install_data}")
        require(target.is_dir() and not target.is_symlink(), "installed ProxyBot.app missing")
        installed_hash = tree_hash(target)
        require(installed_hash == artifact_summary["sourceAppTreeHash"],
                "installed app tree differs from verified artifact app tree")
        require(not hidden_leftovers(apps), f"staging/backup leftovers after install: {hidden_leftovers(apps)}")
        write_json(out_dir / "tests/install.json", {
            "passed": True,
            "action": install_data["action"],
            "version": install_data["version"],
            "targetRelative": BUNDLE_NAME,
            "installedTreeHash": installed_hash,
            "sourceTreeHash": artifact_summary["sourceAppTreeHash"],
            "hiddenLeftovers": hidden_leftovers(apps),
            "sudoUsed": False,
            "profileDataTouched": False,
        })
        # Preserve a copy of the valid installed app for conflict/rollback tests.
        valid_app_copy = work / "valid-app-copy"
        shutil.copytree(target, valid_app_copy)

        # 3. Same-version idempotent repair.
        _, _, _, repair_data = run_installer([
            "install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps),
            "--expected-tag", tag, "--expected-version", version, "--json",
        ], replacements, expect_success=True, out_log=out_dir / "tests/repair-idempotent.log")
        require(repair_data is not None and repair_data["action"] == "repaired",
                f"same-version repair action mismatch: {repair_data}")
        require(tree_hash(target) == installed_hash, "idempotent repair changed installed tree")
        require(not hidden_leftovers(apps), "idempotent repair left staging/backup entries")
        write_json(out_dir / "tests/repair-idempotent.json", {
            "passed": True,
            "action": repair_data["action"],
            "sameTreeHashAfterRepair": True,
            "hiddenLeftovers": hidden_leftovers(apps),
        })

        # 4. Corrupted same-version existing bundle is repaired atomically.
        corrupt_icon = target / "Contents/Resources/ProxyBot.icns"
        corrupt_icon.write_bytes(b"corrupted-existing-icon")
        require(tree_hash(target) != installed_hash, "corruption not applied")
        _, _, _, repaired_data = run_installer([
            "install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps),
            "--expected-tag", tag, "--expected-version", version, "--json",
        ], replacements, expect_success=True, out_log=out_dir / "tests/repair-corrupted.log")
        require(repaired_data is not None and repaired_data["action"] == "repaired",
                "corrupted same-version repair did not report repaired")
        require(tree_hash(target) == installed_hash, "corrupted bundle was not repaired to verified tree")
        require(not hidden_leftovers(apps), "corrupted repair left staging/backup entries")
        write_json(out_dir / "tests/repair-corrupted.json", {
            "passed": True,
            "corruption": "ProxyBot.icns overwritten",
            "action": repaired_data["action"],
            "restoredTreeHash": installed_hash,
            "hiddenLeftovers": hidden_leftovers(apps),
        })

        # 5. Real LaunchServices launch of the installed app in the temp applications dir.
        launch_dir = out_dir / "launch"
        launch_dir.mkdir(parents=True, exist_ok=True)
        profile = work / "user-profile-data"
        proxy_port = free_port()
        transparent_port = free_port({proxy_port})
        snap = launch_dir / "launch.png"
        tree_json = launch_dir / "launch-tree.json"
        status_json = launch_dir / "launch-status.json"
        stdout_log = launch_dir / "open-stdout.log"
        stderr_log = launch_dir / "open-stderr.log"
        open_cmd = [
            "/usr/bin/open", "-W", "-n",
            "--stdout", str(stdout_log), "--stderr", str(stderr_log),
            "--env", f"PB2_DATA_DIR={profile}",
            "--env", f"PROXYBOT_DATA_DIR={profile}",
            "--env", "PB2_BIND_LOOPBACK=1",
            "--env", f"PB2_PROXY_PORT={proxy_port}",
            "--env", f"PB2_TRANSPARENT_PORT={transparent_port}",
            "--env", "PB2_WEB_PORT=0", "--env", "PB2_CA_PORT=0",
            "--env", "PB2_SPIKE_HEARTBEAT_MS=0",
            "--env", "PB2_BRIDGE_REFRESH_DELAY_MS=0",
            "--env", "PB2_WORKER_EVENT_REFRESH_MS=10",
            "--env", f"PB2_SPIKE_STATUS_FILE={status_json}",
            "-a", str(target),
            "--args", "--snap", str(snap), "--tree", str(tree_json),
            "--size", "920x720", "--scale", "1", "--theme", "light",
            "--at", "0.8", "--settle",
        ]
        open_proc = run(open_cmd, env=clean_env(), timeout=150)
        open_stdout = sanitize(open_proc.stdout or "", replacements)
        open_stderr = sanitize(open_proc.stderr or "", replacements)
        # -W waits; tolerate a short filesystem flush window.
        for _ in range(40):
            if snap.is_file() and tree_json.is_file() and status_json.is_file():
                break
            if open_proc.returncode != 0:
                break
            import time
            time.sleep(0.25)
        require(open_proc.returncode == 0,
                f"LaunchServices open failed rc={open_proc.returncode}: {open_stderr.strip() or open_stdout.strip()}")
        require(snap.is_file() and snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n",
                "LaunchServices app did not produce valid launch.png")
        require(tree_json.is_file() and status_json.is_file(),
                "LaunchServices app did not produce tree/status output")
        launch_tree = json.loads(tree_json.read_text(encoding="utf-8"))
        launch_status = json.loads(status_json.read_text(encoding="utf-8"))
        require(not launch_tree.get("warnings"), f"LaunchServices tree warnings: {launch_tree.get('warnings')}")
        tree_text = json.dumps(launch_tree, ensure_ascii=False)
        for key in ("app-root", "nav-traffic", "nav-devices", "nav-gateway", "nav-setup", "bridge-status"):
            require(key in tree_text, f"LaunchServices tree missing {key}")
        require("traffic-ready" in tree_text or "traffic-empty" in tree_text,
                "LaunchServices tree missing ready/empty Traffic page")
        require(launch_status.get("backend") == "proxybot-engine",
                f"LaunchServices status backend mismatch: {launch_status.get('backend')!r}")
        require(launch_status.get("backend_error_kind") is None, "LaunchServices backend error kind not null")
        require(launch_status.get("phase") == "stopped", "LaunchServices app phase not stopped")
        require(launch_status.get("bridge_joined") is True and launch_status.get("tasks_stopped") is True
                and launch_status.get("bridge_closed") is True and launch_status.get("quit_cleanup_count") == 1,
                "LaunchServices app bridge cleanup incomplete")
        require(launch_status.get("tasks_started", 0) >= 1, "LaunchServices app bridge never started")
        require(launch_status.get("route") == "traffic", "LaunchServices app not on traffic route")
        profile_files = sorted(p.name for p in profile.iterdir()) if profile.is_dir() else []
        lock_path = profile / "profile.lock"
        require(lock_path.is_file(), "LaunchServices app did not create temp profile.lock")
        lock_ok = lock_released(lock_path)
        require(lock_ok, "profile lease lock was not released after LaunchServices app exit")
        ports_released = {str(proxy_port): port_bindable(proxy_port),
                          str(transparent_port): port_bindable(transparent_port)}
        require(all(ports_released.values()), f"loopback ports not released after LaunchServices exit: {ports_released}")
        write_text(stdout_log, open_stdout)
        write_text(stderr_log, open_stderr)
        # Sanitize app-produced artifacts (they contain no host paths, but assert/legacy-copy).
        launch_tree_text = sanitize(tree_json.read_text(encoding="utf-8"), replacements)
        launch_status_text = sanitize(status_json.read_text(encoding="utf-8"), replacements)
        write_text(tree_json, launch_tree_text)
        write_text(status_json, launch_status_text)
        launch_record = {
            "passed": True,
            "launchMethod": "LaunchServices /usr/bin/open -W -n -a <installed ProxyBot.app> --env ... --args ...",
            "openNaSemantics": True,
            "installedAppPath": str(target).replace(str(work), "<tmp-work>"),
            "openReturnCode": open_proc.returncode,
            "openStdout": open_stdout,
            "openStderr": open_stderr,
            "appsDirHiddenLeftovers": hidden_leftovers(apps),
            "treeWarnings": launch_tree.get("warnings") or [],
            "status": {k: launch_status.get(k) for k in (
                "backend", "backend_error_kind", "phase", "route", "bridge_joined",
                "tasks_stopped", "bridge_closed", "quit_cleanup_count", "tasks_started",
                "setup_ms", "first_poll_ms", "window_width", "window_height",
            )},
            "profileTemp": True,
            "profileFileNames": profile_files,
            "profileDiscoveryPublished": "profile.json" in profile_files,
            "profileLockReleased": lock_ok,
            "ports": {"proxy": proxy_port, "transparent": transparent_port},
            "portsReleased": ports_released,
            "installedTreeUnchangedAfterLaunch": tree_hash(target) == installed_hash,
            "signingClaim": "none; unsigned Preview ad-hoc binary only",
        }
        write_json(launch_dir / "launch-services.json", launch_record)

        # 6. Uninstall removes only ProxyBot.app; profile/CA/capture data and sibling entries stay intact.
        # Add non-secret capture/profile sentinels alongside the real app-created profile/CA files.
        (profile / "captures").mkdir(parents=True, exist_ok=True)
        (profile / "captures/body.bin").write_bytes(b"capture-data-sentinel")
        (profile / "rules").mkdir(parents=True, exist_ok=True)
        (profile / "rules/custom.json").write_text('{"rule":"preserve"}\n', encoding="utf-8")
        (profile / "user-note.txt").write_text("profile data must survive uninstall\n", encoding="utf-8")
        sibling_file = apps / "unrelated.txt"
        sibling_file.write_text("sibling file must remain\n", encoding="utf-8")
        other_app = apps / "Other.app/Contents"
        other_app.mkdir(parents=True, exist_ok=True)
        (other_app / "keep.txt").write_text("other app must remain\n", encoding="utf-8")
        profile_before = file_hashes(profile)
        sibling_before = {
            "unrelated.txt": sha256_file(sibling_file),
            "Other.app/Contents/keep.txt": sha256_file(other_app / "keep.txt"),
        }
        _, _, _, uninstall_data = run_installer([
            "uninstall", "--applications-dir", str(apps), "--json",
        ], replacements, expect_success=True, out_log=out_dir / "uninstall/uninstall.log")
        require(uninstall_data is not None and uninstall_data["removed"] is True
                and uninstall_data["action"] == "removed",
                f"uninstall result mismatch: {uninstall_data}")
        require(not os.path.lexists(target), "uninstall did not remove ProxyBot.app")
        require(sibling_file.is_file() and sha256_file(sibling_file) == sibling_before["unrelated.txt"],
                "uninstall modified sibling file")
        require((other_app / "keep.txt").is_file()
                and sha256_file(other_app / "keep.txt") == sibling_before["Other.app/Contents/keep.txt"],
                "uninstall modified sibling app")
        profile_after = file_hashes(profile)
        require(profile_after == profile_before, "uninstall modified user profile/CA/capture data")
        require(not hidden_leftovers(apps), "uninstall left hidden staging/backup entries")
        _, _, _, uninstall_again = run_installer([
            "uninstall", "--applications-dir", str(apps), "--json",
        ], replacements, expect_success=True, out_log=out_dir / "uninstall/uninstall-again.log")
        require(uninstall_again is not None and uninstall_again["action"] == "already-absent",
                "second uninstall was not idempotent already-absent")
        write_json(out_dir / "uninstall/uninstall.json", {
            "passed": True,
            "removedOnlyInstalledApp": True,
            "removedApp": True,
            "idempotentSecondUninstall": True,
            "profileDataTouched": False,
            "profileFilesBefore": profile_before,
            "profileFilesAfter": profile_after,
            "profileFilesUnchanged": profile_after == profile_before,
            "siblingFilesUnchanged": True,
            "siblings": sibling_before,
            "hiddenLeftovers": hidden_leftovers(apps),
        })

        # 7. Negative artifact/bundle/tag/version/checksum and illegal overwrite tests.
        neg_dir = out_dir / "negatives"
        # Start each case with a valid installed app so we can prove rejection leaves it unchanged.
        def make_installed_apps(name: str) -> tuple[Path, str]:
            case_apps = work / f"apps-{name}"
            case_apps.mkdir(parents=True)
            case_apps_target = case_apps / BUNDLE_NAME
            shutil.copytree(valid_app_copy, case_apps_target)
            return case_apps, tree_hash(case_apps_target)

        # checksum: corrupt archive byte in artifact copy
        bad_checksum_dir = work / "artifact-bad-checksum"
        shutil.copytree(artifact_dir, bad_checksum_dir)
        bad_archive = bad_checksum_dir / manifest["archive"]["name"]
        bad_archive.write_bytes(bad_archive.read_bytes() + b"x")
        apps_checksum, hash_checksum = make_installed_apps("checksum")
        expect_negative_install(
            "checksum-archive-corrupt",
            ["install", "--artifact-dir", str(bad_checksum_dir), "--applications-dir", str(apps_checksum)],
            apps_checksum, replace_paths_in_output, neg_dir, ["checksum mismatch"],
        )
        require(tree_hash(apps_checksum / BUNDLE_NAME) == hash_checksum, "checksum failure modified existing app")
        # checksum: expected sha mismatch on valid artifact
        apps_expected_sha, hash_expected_sha = make_installed_apps("expected-sha")
        expect_negative_install(
            "checksum-expected-mismatch",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_expected_sha),
             "--expected-sha256", "0" * 64],
            apps_expected_sha, replace_paths_in_output, neg_dir, ["archive checksum mismatch"],
        )
        require(tree_hash(apps_expected_sha / BUNDLE_NAME) == hash_expected_sha,
                "expected checksum failure modified existing app")

        # tag expected mismatch
        apps_tag, hash_tag = make_installed_apps("tag")
        expect_negative_install(
            "tag-expected-mismatch",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_tag),
             "--expected-tag", "desktop-v0.0.1-preview.99"],
            apps_tag, replace_paths_in_output, neg_dir, ["tag mismatch"],
        )
        require(tree_hash(apps_tag / BUNDLE_NAME) == hash_tag, "tag failure modified existing app")

        # version expected mismatch
        apps_version, hash_version = make_installed_apps("version")
        expect_negative_install(
            "version-expected-mismatch",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_version),
             "--expected-version", "9.9.9"],
            apps_version, replace_paths_in_output, neg_dir, ["version mismatch"],
        )
        require(tree_hash(apps_version / BUNDLE_NAME) == hash_version, "version failure modified existing app")

        # wrong bundle identity in manifest
        bad_bundle_dir = work / "artifact-bad-bundle"
        shutil.copytree(artifact_dir, bad_bundle_dir)
        bmanifest = json.loads((bad_bundle_dir / "release-manifest.json").read_text(encoding="utf-8"))
        bmanifest["bundle"]["bundleId"] = "com.example.wrong"
        (bad_bundle_dir / "release-manifest.json").write_text(
            json.dumps(bmanifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        apps_bundle, hash_bundle = make_installed_apps("bundle")
        expect_negative_install(
            "bundle-identity-wrong",
            ["install", "--artifact-dir", str(bad_bundle_dir), "--applications-dir", str(apps_bundle)],
            apps_bundle, replace_paths_in_output, neg_dir, ["bundle identity"],
        )
        require(tree_hash(apps_bundle / BUNDLE_NAME) == hash_bundle, "bundle failure modified existing app")

        # bad/internal version mismatch in manifest
        bad_ver_dir = work / "artifact-bad-version"
        shutil.copytree(artifact_dir, bad_ver_dir)
        vmanifest = json.loads((bad_ver_dir / "release-manifest.json").read_text(encoding="utf-8"))
        vmanifest["release"]["version"] = "9.9.9"
        (bad_ver_dir / "release-manifest.json").write_text(
            json.dumps(vmanifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        apps_badver, hash_badver = make_installed_apps("badver")
        expect_negative_install(
            "version-manifest-inconsistent",
            ["install", "--artifact-dir", str(bad_ver_dir), "--applications-dir", str(apps_badver)],
            apps_badver, replace_paths_in_output, neg_dir, ["tag version"],
        )
        require(tree_hash(apps_badver / BUNDLE_NAME) == hash_badver,
                "manifest version failure modified existing app")

        # illegal overwrite: target symlink
        apps_symlink = work / "apps-symlink"
        apps_symlink.mkdir(parents=True)
        symlink_other = work / "symlink-other-dir"
        symlink_other.mkdir()
        (symlink_other / "keep.txt").write_text("do not overwrite\n", encoding="utf-8")
        (apps_symlink / BUNDLE_NAME).symlink_to(symlink_other, target_is_directory=True)
        expect_negative_install(
            "illegal-overwrite-symlink",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_symlink)],
            apps_symlink, replace_paths_in_output, neg_dir, ["symlink"],
        )
        require((apps_symlink / BUNDLE_NAME).is_symlink(), "symlink target was replaced")
        require((symlink_other / "keep.txt").read_text() == "do not overwrite\n",
                "symlink target content modified")

        # illegal overwrite: non-ProxyBot directory
        apps_nondir = work / "apps-nonproxy"
        apps_nondir.mkdir(parents=True)
        (apps_nondir / BUNDLE_NAME).mkdir()
        (apps_nondir / BUNDLE_NAME / "keep.txt").write_text("not a bundle\n", encoding="utf-8")
        expect_negative_install(
            "illegal-overwrite-nonbundle",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_nondir)],
            apps_nondir, replace_paths_in_output, neg_dir, ["Info.plist"],
        )
        require((apps_nondir / BUNDLE_NAME / "keep.txt").read_text() == "not a bundle\n",
                "non-bundle target was modified")

        # illegal overwrite: wrong bundle id existing app
        apps_wrong_id = work / "apps-wrong-id"
        apps_wrong_id.mkdir(parents=True)
        shutil.copytree(valid_app_copy, apps_wrong_id / BUNDLE_NAME)
        wrong_info_path = apps_wrong_id / BUNDLE_NAME / "Contents/Info.plist"
        wrong_info = plistlib.loads(wrong_info_path.read_bytes())
        wrong_info["CFBundleIdentifier"] = "com.example.other"
        wrong_info_path.write_bytes(plistlib.dumps(wrong_info, fmt=plistlib.FMT_XML, sort_keys=True))
        wrong_hash = tree_hash(apps_wrong_id / BUNDLE_NAME)
        expect_negative_install(
            "illegal-overwrite-wrong-bundle",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_wrong_id)],
            apps_wrong_id, replace_paths_in_output, neg_dir, ["not com.proxybot.desktop"],
        )
        require(tree_hash(apps_wrong_id / BUNDLE_NAME) == wrong_hash, "wrong-bundle target was modified")

        # conflict protection: existing different version ProxyBot.app (synthetic target fixture,
        # used only to prove default refusal; NOT a second-version artifact and NOT an upgrade test).
        apps_diff = work / "apps-diff-version"
        apps_diff.mkdir(parents=True)
        shutil.copytree(valid_app_copy, apps_diff / BUNDLE_NAME)
        diff_info_path = apps_diff / BUNDLE_NAME / "Contents/Info.plist"
        diff_info = plistlib.loads(diff_info_path.read_bytes())
        diff_info["CFBundleShortVersionString"] = "9.9.9"
        diff_info["CFBundleVersion"] = "9.9.9"
        diff_info_path.write_bytes(plistlib.dumps(diff_info, fmt=plistlib.FMT_XML, sort_keys=True))
        diff_hash = tree_hash(apps_diff / BUNDLE_NAME)
        expect_negative_install(
            "conflict-version-mismatch",
            ["install", "--artifact-dir", str(artifact_dir), "--applications-dir", str(apps_diff)],
            apps_diff, replace_paths_in_output, neg_dir, ["version 9.9.9 differs from incoming"],
        )
        require(tree_hash(apps_diff / BUNDLE_NAME) == diff_hash,
                "different-version existing app was modified")

        # uninstall protection: symlink and non-ProxyBot bundle are refused.
        symlink_uninstall = work / "apps-uninstall-symlink"
        symlink_uninstall.mkdir(parents=True)
        (symlink_uninstall / BUNDLE_NAME).symlink_to(symlink_other, target_is_directory=True)
        _, _, stderr, _ = run_installer(
            ["uninstall", "--applications-dir", str(symlink_uninstall)],
            replace_paths_in_output, expect_success=False, out_log=neg_dir / "uninstall-symlink.log")
        require("symlink" in stderr, "uninstall symlink diagnostic missing")
        require((symlink_uninstall / BUNDLE_NAME).is_symlink(), "uninstall removed symlink")
        write_json(neg_dir / "uninstall-symlink.json", {"rejected": True, "diagnostic": stderr.strip()})
        _, _, stderr, _ = run_installer(
            ["uninstall", "--applications-dir", str(apps_wrong_id)],
            replace_paths_in_output, expect_success=False, out_log=neg_dir / "uninstall-wrong-bundle.log")
        require("not the installed ProxyBot.app" in stderr, "uninstall wrong-bundle diagnostic missing")
        require(tree_hash(apps_wrong_id / BUNDLE_NAME) == wrong_hash, "uninstall removed wrong-bundle target")
        write_json(neg_dir / "uninstall-wrong-bundle.json", {"rejected": True, "diagnostic": stderr.strip()})

        # 8. Rollback tests via imported installer + simulated failures on real files.
        spec = importlib.util.spec_from_file_location("d6j_preview_install", INSTALLER)
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
        rollback_dir = out_dir / "rollback"
        rollback_results = {}

        # 8a. Failure on swap rename (second atomic_rename) restores previous bundle.
        rb_apps = work / "apps-rollback-rename"
        rb_apps.mkdir(parents=True)
        shutil.copytree(valid_app_copy, rb_apps / BUNDLE_NAME)
        original_tree = tree_hash(rb_apps / BUNDLE_NAME)
        original_rename = module.atomic_rename
        calls = {"n": 0}

        def failing_rename(src, dst):
            calls["n"] += 1
            if calls["n"] == 2:
                raise OSError("simulated atomic swap failure")
            return original_rename(src, dst)

        module.atomic_rename = failing_rename
        try:
            try:
                module.install_bundle(artifact_dir, rb_apps, expected_tag=tag, expected_version=version)
            except Exception as error:
                rename_error = str(error)
            else:
                raise GateError("rollback rename-failure case unexpectedly succeeded")
        finally:
            module.atomic_rename = original_rename
        require(tree_hash(rb_apps / BUNDLE_NAME) == original_tree,
                "rollback did not restore previous bundle after swap rename failure")
        require(not hidden_leftovers(rb_apps), "rollback rename failure left staging/backup entries")
        rollback_results["renameFailure"] = {
            "passed": True,
            "simulatedFailure": rename_error,
            "previousBundleRestored": True,
            "restoredTreeHash": original_tree,
            "hiddenLeftovers": hidden_leftovers(rb_apps),
        }

        # 8b. Failure during post-swap verification restores previous bundle.
        rb_apps2 = work / "apps-rollback-verify"
        rb_apps2.mkdir(parents=True)
        shutil.copytree(valid_app_copy, rb_apps2 / BUNDLE_NAME)
        original_tree2 = tree_hash(rb_apps2 / BUNDLE_NAME)
        original_verify_tree = module.verify_installed_tree
        verify_calls = {"n": 0}

        def failing_verify(target_dir, manifest_map):
            verify_calls["n"] += 1
            if verify_calls["n"] == 1:
                raise module.InstallError("simulated post-swap verification failure")
            return original_verify_tree(target_dir, manifest_map)

        module.verify_installed_tree = failing_verify
        try:
            try:
                module.install_bundle(artifact_dir, rb_apps2, expected_tag=tag, expected_version=version)
            except Exception as error:
                verify_error = str(error)
            else:
                raise GateError("rollback verification-failure case unexpectedly succeeded")
        finally:
            module.verify_installed_tree = original_verify_tree
        require(tree_hash(rb_apps2 / BUNDLE_NAME) == original_tree2,
                "rollback did not restore previous bundle after verification failure")
        require(not hidden_leftovers(rb_apps2), "rollback verification failure left staging/backup entries")
        rollback_results["verificationFailure"] = {
            "passed": True,
            "simulatedFailure": verify_error,
            "previousBundleRestored": True,
            "restoredTreeHash": original_tree2,
            "hiddenLeftovers": hidden_leftovers(rb_apps2),
        }
        write_json(rollback_dir / "rollback.json", rollback_results)

        # Documentation/evidence metadata and blockers.
        write_text(out_dir / "environment.txt", "\n".join([
            "issue=MIN-38 / PB2-D6-J Preview install/uninstall/LaunchServices verification",
            f"date={__import__('datetime').date.today().isoformat()}",
            f"host_os={__import__('platform').platform()}",
            f"host_machine={__import__('platform').machine()}",
            f"rustc={run(['rustc', '--version']).stdout.strip()}",
            f"cargo={run(['cargo', '--version']).stdout.strip()}",
            f"branch={run(['git', 'branch', '--show-current']).stdout.strip()}",
            f"source_commit_recorded={commit}",
            f"desktop_package=proxybot-desktop-spike {version}",
            f"desktop_lock_sha256={sha256_file(LOCK)}",
            "temporary_applications_dir=true",
            "temporary_cargo_target_dir=true",
            "installer_uses_sudo=false",
            "installer_invokes_subprocess=false",
            "installer_never_touches_profile_or_ca_by_default=true",
            "local_verification_only=true",
            "release_published=false",
            "signing_notarization_gatekeeper_claimed=false",
            "clean_external_mac_install=false (BLOCKED/not claimed)",
        ]) + "\n")
        write_text(out_dir / "scope.txt", "\n".join([
            "issue=MIN-38 / PB2-D6-J Preview install/uninstall/LaunchServices gate",
            "base_main=abd2c5197562303ab98c55ffba0d41aefd37db02",
            f"branch={run(['git', 'branch', '--show-current']).stdout.strip()}",
            "worktree=.agents/worktrees/claude-pb2-d6j-preview-install",
            "owned_changes=desktop/scripts/d6j-preview-install.py desktop/scripts/d6j-preview-install-gate.py docs/status/2026-12-27-min38-d6j-preview-install.md docs/status/evidence/min38/d6j docs/status/evidence/min38/MANIFEST.sha256",
            "not_modified=.github/scripts/desktop_release_inventory.py or provenance/license evidence; desktop_release_package.py; desktop/assets/**; desktop/src/**; desktop/tests/**; minimal/; D4/D5 source/evidence; main/push/Linear/tag/Release",
            "read_only_used=current inventory/packager read-only in temp dirs; macOS open/LaunchServices, launchctl-less temp-app launch",
            "evidence_policy=temp applications/profile dirs cleaned; no profile/CA/capture contents copied; no binary/archive/signing receipt committed; no host absolute paths; synthetic local tag only",
            "real_upgrade_untested=true (only one real 0.0.1 artifact exists; no fabricated second version used)",
            "status=phase implementation/evidence complete pending supervisor review",
        ]) + "\n")
        write_text(out_dir / "blockers.txt", "\n".join([
            "MIN-38 D6-J BLOCKED / NOT CLAIMED",
            "- Real cross-version upgrade: UNTESTED (upgrade path framework exists behind --allow-upgrade; only one real version 0.0.1 artifact exists and no fake second version was used)",
            "- Developer ID signing, hardened runtime, notarization, stapling, Gatekeeper: BLOCKED / not claimed",
            "- Clean external Mac install/launch/upgrade/uninstall: BLOCKED (temp applications dir + LaunchServices local launch only)",
            "- Windows runtime/Preview artifact/signing: BLOCKED (compile-boundary only)",
            "- Physical iPhone/Android/desktop WireGuard onboarding/handshake: BLOCKED (MIN-24)",
            "- Real privileged root/TUN/pf/launchd/WireGuard Gateway start/stop: NOT RUN",
            "- License closure: local package/verify only; UNKNOWN packages remain and --require-clear/Preview publication stay blocked",
            "- Release tag/Release/GA/publication: NOT DONE; synthetic local tag only",
            "- Profile/CA/capture data: preserved by uninstall test; no deletion option or default data deletion exists",
        ]) + "\n")

        # Host-path scan, then deterministic evidence MANIFEST.
        host_hits = []
        for path in sorted(out_dir.rglob("*")):
            if not path.is_file() or path.name == "MANIFEST.sha256" or path.suffix == ".png":
                continue
            try:
                content = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            for needle in ("/Users/", "/private/", "/var/folders", "min38-d6j-target", "proxybot-d6j-"):
                if needle in content:
                    host_hits.append((path.relative_to(out_dir).as_posix(), needle))
        require(not host_hits, f"host path leaked into evidence: {host_hits[:5]}")
        manifest_lines = []
        for path in sorted(p for p in out_dir.rglob("*") if p.is_file() and p.name != "MANIFEST.sha256"):
            rel = path.relative_to(out_dir).as_posix()
            manifest_lines.append(f"{sha256_file(path)}  ./{rel}")
        write_text(out_dir / "MANIFEST.sha256", "\n".join(manifest_lines) + "\n")
        print(
            "D6J_PREVIEW_INSTALL_VERIFY: PASS "
            f"version={version} tag={tag} commit={commit} archive_sha256={artifact_summary['archiveSha256']} "
            f"installed_tree_hash={installed_hash[:16]} launch_services=true "
            f"uninstall_preserved_profile=true rollback=true negatives=passed "
            f"unknown_local_only={inventory['summary']['unknown_license_packages']} evidence={out_dir}"
        )
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except GateError as error:
        print(f"D6J_GATE_BLOCKED: {error}", file=sys.stderr)
        raise SystemExit(1)
