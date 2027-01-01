#!/usr/bin/env python3
"""MIN-55 / MIN-59 real arm64 packaged App WireGuard profile isolation gate.

Uses the real Preview packager/verifier/community policy with already-built
arm64 binaries, then launches the packaged App through LaunchServices with
temporary isolated profiles. The key matrix:

- only PB2_DATA_DIR=A (PROXYBOT_DATA_DIR absent): real WireGuard start must
  write state/log/handoff only in A; UI converges to WireGuard/running with the
  real endpoint, peer and instance; default profile and B get no daemon state.
- while A's daemon runs: B query sees only B's stopped state; B stop is
  idempotent and does not signal/remove A; B start returns the real host-wide
  lease conflict and never starts a second daemon.
- A stop: real stopped, daemon/state/handoff removed, UDP bindable, UI
  converges stopped; repeated stop is idempotent.
- PB2_DATA_DIR=A plus PROXYBOT_DATA_DIR=B: Desktop priority stays PB2=A and
  the daemon/handoff stay A, not B.
- default profile is snapshotted by metadata only (never contents) and must
  remain unchanged. Real default-profile start/stop is deliberately NOT run
  and is recorded as UNKNOWN rather than using a fake HOME.

No root/TUN/pf, SingBox, physical-device, signing/notarization or release
claim is made. The temporary profiles (private peer/handoff material) are
never copied to evidence and are removed; no main/push/Linear/tag/Release
change is made.
"""
from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import os
import re
import shutil
import signal
import socket
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INVENTORY = ROOT / ".github/scripts/desktop_release_inventory.py"
PACKAGE = ROOT / ".github/scripts/desktop_release_package.py"
COMMUNITY_POLICY = ROOT / ".github/scripts/desktop_community_release_policy.py"
POLICY = ROOT / ".github/scripts/desktop_community_release_policy.json"
SIDECAR_REL = "ProxyBot.app/Contents/Resources/bin/proxybot"
APP_REL = "ProxyBot.app"
SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))
from desktop_gate_artifact import (  # noqa: E402
    ReadOnlyArtifactError,
    add_artifact_args,
    prepare_readonly_artifact,
    resolve_gate_mode,
)
DEFAULT_PROFILE = Path.home() / "Library/Application Support/ProxyBot"
WIREGUARD_PATHS = (
    "wireguard-daemon",
    "wireguard-daemon/state.json",
    "wireguard-daemon/daemon.log",
    "gateway-handoff.json",
    "wireguard/peers.json",
)


class GateError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise GateError(message)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def clean_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("PB2_", "PROXYBOT_", "RUNE_", "D6H_"))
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
    path.write_text(
        json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )


def run(
    cmd: list[str],
    *,
    env: dict[str, str] | None = None,
    timeout: int = 180,
    cwd: Path | None = None,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=str(cwd or ROOT),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        check=False,
    )


def output(proc: subprocess.CompletedProcess[str]) -> str:
    return (proc.stdout or "") + (proc.stderr or "")


def check_macho(path: Path, label: str) -> dict:
    require(path.is_file(), f"{label} missing")
    require(bool(path.stat().st_mode & 0o111), f"{label} is not executable")
    data = path.read_bytes()[:32]
    require(len(data) >= 32, f"{label} too small for Mach-O")
    import struct

    magic = struct.unpack_from("<I", data, 0)[0]
    cputype = struct.unpack_from("<II", data, 4)[0]
    filetype = struct.unpack_from("<I", data, 12)[0]
    require(magic == 0xFEEDFACF and cputype == 0x0100000C and filetype == 2, f"{label} is not arm64 Mach-O executable")
    return {
        "magic": hex(magic),
        "cputype": hex(cputype),
        "filetype": filetype,
        "bytes": path.stat().st_size,
        "sha256": sha256_file(path),
    }


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def tcp_bindable(port: int) -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def udp_bindable(port: int) -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.bind(("0.0.0.0", port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def udp_listener_pids(port: int) -> list[int]:
    lsof = shutil.which("lsof") or "/usr/sbin/lsof"
    if not Path(lsof).is_file():
        return []
    proc = run([lsof, "-nP", f"-iUDP:{port}", "-t"], timeout=20)
    return sorted(int(value) for value in output(proc).split() if value.isdigit())


def profile_lock_released(profile: Path) -> bool:
    path = profile / "profile.lock"
    if not path.is_file():
        return False
    with path.open("a+") as handle:
        try:
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        finally:
            try:
                fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
            except OSError:
                pass
    return True


def pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def process_command(pid: int) -> str:
    return (run(["/bin/ps", "-p", str(pid), "-o", "command="], timeout=20).stdout or "").strip()


def read_state(profile: Path) -> dict | None:
    path = profile / "wireguard-daemon" / "state.json"
    if not path.is_file():
        return None
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        return None


def daemon_summary(profile: Path, replacements: dict[str, str]) -> dict:
    state = read_state(profile)
    if state is None:
        return {"statePresent": False}
    pid = state.get("pid")
    return {
        "statePresent": True,
        "pid": pid,
        "pidAlive": isinstance(pid, int) and pid_alive(pid),
        "instanceId": state.get("instance_id"),
        "transport": state.get("transport"),
        "health": state.get("health"),
        "listenAddr": state.get("listen_addr"),
        "peers": len(state.get("peers") or []),
        "lastError": sanitize(str(state.get("last_error")), replacements)
        if state.get("last_error")
        else None,
    }


def meta(path: Path) -> dict:
    if not path.exists():
        return {"exists": False}
    info = path.lstat()
    if path.is_dir():
        entries = []
        for child in sorted(path.iterdir(), key=lambda item: item.name):
            child_info = child.lstat()
            entries.append(
                {
                    "name": child.name,
                    "type": "dir" if child.is_dir() else "symlink" if child.is_symlink() else "file",
                    "size": child_info.st_size,
                    "mtime_ns": child_info.st_mtime_ns,
                    "mode": oct(stat.S_IMODE(child_info.st_mode)),
                }
            )
        return {
            "exists": True,
            "type": "dir",
            "mode": oct(stat.S_IMODE(info.st_mode)),
            "entries": entries,
        }
    return {
        "exists": True,
        "type": "file" if stat.S_ISREG(info.st_mode) else "other",
        "size": info.st_size,
        "mtime_ns": info.st_mtime_ns,
        "mode": oct(stat.S_IMODE(info.st_mode)),
    }


def wireguard_meta(profile: Path) -> dict:
    return {rel: meta(profile / rel) for rel in WIREGUARD_PATHS}


def default_profile_meta() -> dict:
    # Metadata only: never read default-profile file contents (keys/secrets).
    return {
        "root": "<home>/Library/Application Support/ProxyBot",
        "paths": wireguard_meta(DEFAULT_PROFILE),
    }


def element_text(tree: dict, key: str) -> str:
    values = [
        str(element.get("text") or element.get("label") or "")
        for element in tree.get("elements") or []
        if element.get("key") == key
    ]
    return " ".join(value for value in values if value)


def gateway_error_text(tree: dict) -> str:
    direct = element_text(tree, "d5-gateway-error")
    if direct:
        return direct
    texts: list[str] = []
    for element in tree.get("elements") or []:
        path = str(element.get("path") or "")
        text = str(element.get("text") or "")
        if path.startswith("app-root/toast-stack/") and text.startswith("Gateway 控制失败："):
            if text not in texts:
                texts.append(text)
    return " ".join(texts)


def status_summary(status: dict) -> dict:
    keys = (
        "backend", "backend_error_kind", "phase", "route", "bridge_joined",
        "tasks_stopped", "bridge_closed", "quit_cleanup_count", "tasks_started",
        "setup_ms", "first_poll_ms", "window_width", "window_height",
    )
    return {key: status.get(key) for key in keys}


def stop_daemon_best_effort(sidecar: Path, profile: Path) -> None:
    state = read_state(profile)
    pid = state.get("pid") if isinstance(state, dict) else None
    env = clean_env({"PROXYBOT_DATA_DIR": str(profile)})
    run([str(sidecar), "gateway", "stop"], env=env, timeout=40)
    if isinstance(pid, int):
        deadline = time.time() + 8
        while time.time() < deadline and pid_alive(pid):
            time.sleep(0.2)
        if pid_alive(pid):
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass


def wait_for(predicate, timeout: float = 10.0) -> bool:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if predicate():
            return True
        time.sleep(0.15)
    return bool(predicate())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--desktop-binary", type=Path)
    parser.add_argument("--gateway-host-program", type=Path)
    parser.add_argument("--singbox-program", type=Path, help="arm64 pinned GPL-3.0 sing-box runtime")
    parser.add_argument("--singbox-source-archive", type=Path, help="pinned sing-box corresponding-source tarball")
    parser.add_argument("--base-commit", required=True)
    parser.add_argument("--tested-commit", required=True)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--tag", default="desktop-v0.0.1-preview.5")
    parser.add_argument("--version", default="0.0.1")
    add_artifact_args(parser)
    args = parser.parse_args()
    mode = resolve_gate_mode(parser, args)

    require(re.fullmatch(r"[0-9a-f]{40}", args.base_commit) is not None, "base commit must be 40-char SHA")
    require(re.fullmatch(r"[0-9a-f]{40}", args.tested_commit) is not None, "tested commit must be 40-char SHA")

    out_dir = args.output_dir.resolve()
    require(not out_dir.exists() or not any(out_dir.iterdir()), "evidence output dir must be new/empty")
    out_dir.mkdir(parents=True, exist_ok=True)

    default_before = default_profile_meta()
    work = Path(tempfile.mkdtemp(prefix="min55-wg-profile-"))
    profile_a = work / "profile-a"
    profile_b = work / "profile-b"
    profile_a.mkdir(mode=0o700)
    profile_b.mkdir(mode=0o700)
    apps = work / "Applications"
    apps.mkdir()
    replacements: dict[str, str] = {}

    try:
        clean_env_base = clean_env()
        require("PROXYBOT_GATEWAY_HOST_PROGRAM" not in clean_env_base, "harness env has host override")
        require("D6H_ALLOW_FAKE_ADHOC" not in clean_env_base, "harness env has fake adhoc mode")

        if mode == "readonly":
            try:
                readonly = prepare_readonly_artifact(
                    artifact_dir=args.artifact_dir,
                    artifact_tar=args.artifact_tar,
                    expected_tag=args.tag,
                    expected_commit=args.tested_commit,
                    expected_version=args.version,
                    out_dir=out_dir,
                    work_dir=work,
                )
            except ReadOnlyArtifactError as error:
                raise GateError(str(error)) from error
            artifact = readonly.artifact_dir
            manifest = readonly.manifest
            archive_name = readonly.archive_path.name
            archive_path = readonly.archive_path
            host_meta = manifest["bundle"]["gatewayHostProgram"]
            require(host_meta["kind"] == "bundled-lite-cli-sidecar", "external sidecar kind missing")
            extracted = readonly.extracted
            host_member_mode = readonly.host_member_mode
            desktop_info = readonly.desktop_info
            sidecar_info = readonly.sidecar_info
            packaged_info = readonly.sidecar_info
            policy_proc = run(
                [
                    sys.executable, str(COMMUNITY_POLICY), "verify-artifact",
                    "--artifact-dir", str(artifact), "--policy", str(POLICY),
                ],
                env=clean_env_base,
            )
            require(policy_proc.returncode == 0, f"community policy failed: {output(policy_proc)}")
            require("COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy_proc), "community policy marker missing")
        else:
            desktop_binary = args.desktop_binary.resolve()
            sidecar_source = args.gateway_host_program.resolve()
            desktop_info = check_macho(desktop_binary, "desktop arm64 binary")
            sidecar_info = check_macho(sidecar_source, "minimal CLI arm64 binary")
            require(desktop_info["sha256"] != sidecar_info["sha256"], "desktop/sidecar binaries must differ")
            artifact = work / "artifact"
            inventory = work / "inventory"
            inv_proc = run(
                [
                    sys.executable, str(INVENTORY), "--output-dir", str(inventory),
                    "--require-clear", "--community-release-policy", str(POLICY),
                ],
                env=clean_env_base,
            )
            require(inv_proc.returncode == 0, f"inventory failed: {output(inv_proc)}")
            require("COMMUNITY_RELEASE_POLICY: PASS" in output(inv_proc), "community policy marker missing")

            require(
                args.singbox_program is not None and args.singbox_source_archive is not None,
                "local packaging requires --singbox-program and --singbox-source-archive for the bundled runtime",
            )
            singbox_source = args.singbox_program.resolve()
            source_archive = args.singbox_source_archive.resolve()
            runtime_manifest = work / "bundled-runtime.manifest.json"
            gen_proc = run(
                [
                    sys.executable,
                    str(ROOT / "desktop/scripts/check_bundled_runtime.py"),
                    "generate",
                    "--gateway-host-program",
                    str(sidecar_source),
                    "--singbox-program",
                    str(singbox_source),
                    "--output",
                    str(runtime_manifest),
                    "--desktop-version",
                    args.version,
                ],
                env=clean_env_base,
            )
            require(
                gen_proc.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in output(gen_proc),
                f"bundled runtime manifest generation failed: {output(gen_proc)}",
            )
            pkg_proc = run(
                [
                    sys.executable, str(PACKAGE), "package",
                    "--binary", str(desktop_binary),
                    "--gateway-host-program", str(sidecar_source),
                    "--singbox-program", str(singbox_source),
                    "--runtime-manifest", str(runtime_manifest),
                    "--singbox-source-archive", str(source_archive),
                    "--tag", args.tag,
                    "--version", args.version,
                    "--commit", args.tested_commit,
                    "--channel", "preview",
                    "--output-dir", str(artifact),
                    "--inventory-dir", str(inventory),
                ],
                env=clean_env_base,
            )
            require(pkg_proc.returncode == 0, f"real package failed: {output(pkg_proc)}")
            require("DESKTOP_PACKAGE_OK" in output(pkg_proc), "package marker missing")
            verify_proc = run(
                [
                    sys.executable, str(PACKAGE), "verify", "--artifact-dir", str(artifact),
                    "--channel", "preview", "--expected-tag", args.tag,
                    "--expected-commit", args.tested_commit,
                ],
                env=clean_env_base,
            )
            require(verify_proc.returncode == 0, f"real verify failed: {output(verify_proc)}")
            require("DESKTOP_PREVIEW_VERIFY: PASS" in output(verify_proc), "verify marker missing")
            policy_proc = run(
                [
                    sys.executable, str(COMMUNITY_POLICY), "verify-artifact",
                    "--artifact-dir", str(artifact), "--policy", str(POLICY),
                ],
                env=clean_env_base,
            )
            require(policy_proc.returncode == 0, f"community policy failed: {output(policy_proc)}")
            require("COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy_proc), "community policy marker missing")

            manifest = json.loads((artifact / "release-manifest.json").read_text(encoding="utf-8"))
            archive_name = manifest["archive"]["name"]
            archive_path = artifact / archive_name
            host_meta = manifest["bundle"]["gatewayHostProgram"]
            require(host_meta["kind"] == "bundled-lite-cli-sidecar", "real sidecar kind missing")

            extracted = work / "extracted"
            extracted.mkdir()
            with tarfile.open(archive_path, "r:gz") as handle:
                members = {member.name: member for member in handle.getmembers()}
                host_member = members[SIDECAR_REL]
                sidecar_bytes = handle.extractfile(host_member).read()
                handle.extractall(extracted, filter="data")
            require(host_member.mode & 0o111, "tar sidecar not executable")
            require(hashlib.sha256(sidecar_bytes).hexdigest() == host_meta["sha256"], "sidecar hash mismatch")
            require(len(sidecar_bytes) == host_meta["bytes"], "sidecar bytes mismatch")
            host_member_mode = host_member.mode
            packaged_sidecar = extracted / SIDECAR_REL
            packaged_info = check_macho(packaged_sidecar, "packaged CLI sidecar")
        source_app = extracted / APP_REL
        apps_app = apps / APP_REL
        shutil.copytree(source_app, apps_app, symlinks=False)
        replacements.update(
            {
                str(apps_app): "<installed-app>/ProxyBot.app",
                str(apps_app / "Contents/Resources/bin/proxybot"): "<bundled-sidecar>",
                str(source_app): "<extracted-app>/ProxyBot.app",
                str(artifact): "<artifact-dir>",
                str(work): "<tmp-work>",
                str(profile_a): "<profile-a>",
                str(profile_b): "<profile-b>",
                str(DEFAULT_PROFILE): "<home>/Library/Application Support/ProxyBot",
                str(ROOT): "<worktree>",
                str(Path.home()): "<home>",
            }
        )
        if mode == "readonly":
            replacements[str(readonly.archive_path)] = "<artifact-tar>"
        bundle_sidecar = apps_app / "Contents/Resources/bin/proxybot"

        codesign_verify = run(
            ["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", str(apps_app)],
            env=clean_env_base,
        )
        require(codesign_verify.returncode == 0, f"codesign verify failed: {output(codesign_verify)}")
        codesign_inspect = run(["/usr/bin/codesign", "-d", "--verbose=4", str(apps_app)], env=clean_env_base)
        inspect_text = output(codesign_inspect)
        require(codesign_inspect.returncode == 0, f"codesign inspect failed: {inspect_text}")
        for marker in ("Identifier=com.proxybot.desktop", "Signature=adhoc", "TeamIdentifier=not set"):
            require(marker in inspect_text, f"codesign inspect missing {marker}")

        def init_peer(profile: Path, name: str, endpoint_host: str) -> None:
            env = clean_env({"PROXYBOT_DATA_DIR": str(profile)})
            proc = subprocess.run(
                [
                    str(bundle_sidecar), "gateway", "peer", "add", name,
                    "--qr", "none", "--endpoint-host", endpoint_host,
                ],
                cwd=str(work), env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                text=True, encoding="utf-8", errors="replace", timeout=40, check=False,
            )
            require(proc.returncode == 0, f"bundled sidecar failed to initialize peer in target profile")
            require((profile / "wireguard" / "peers.json").is_file(), "peer state missing after bundled CLI init")

        # Peer init uses the CLI env explicitly; all App launches below use only
        # PB2_DATA_DIR for A/B (except the documented dual-env scenario).
        init_peer(profile_a, "MIN-55 A Peer", "192.0.2.10")
        init_peer(profile_b, "MIN-55 B Peer", "192.0.2.11")

        port_proxy = free_port()
        port_transparent = 8089 if tcp_bindable(8089) else free_port()
        while port_proxy == port_transparent:
            port_proxy = free_port()

        def launch(
            name: str,
            profile: Path,
            events: list[dict],
            at: str = "7.0",
            *,
            extra_env: dict[str, str] | None = None,
        ) -> dict:
            case_dir = out_dir / name
            case_dir.mkdir(parents=True, exist_ok=True)
            script_path = case_dir / "rune-script.json"
            script_path.write_text(json.dumps(events, indent=2) + "\n", encoding="utf-8")
            snap = case_dir / "launch.png"
            tree_path = case_dir / "launch-tree.json"
            status_path = case_dir / "launch-status.json"
            stdout_path = case_dir / "open-stdout.log"
            stderr_path = case_dir / "open-stderr.log"
            env_extra = {
                "PB2_DATA_DIR": str(profile),
                "PB2_BIND_LOOPBACK": "1",
                "PB2_PROXY_PORT": str(port_proxy),
                "PB2_TRANSPARENT_PORT": str(port_transparent),
                "PB2_WEB_PORT": "0",
                "PB2_CA_PORT": "0",
                "PB2_SPIKE_HEARTBEAT_MS": "0",
                "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
                "PB2_WORKER_EVENT_REFRESH_MS": "10",
                "PB2_INITIAL_ROUTE": "gateway",
                "PB2_SPIKE_STATUS_FILE": str(status_path),
            }
            if extra_env:
                env_extra.update(extra_env)
            require("PROXYBOT_GATEWAY_HOST_PROGRAM" not in env_extra, "host override leaked into App env")
            open_cmd = [
                "/usr/bin/open", "-W", "-n",
                "--stdout", str(stdout_path), "--stderr", str(stderr_path),
                *[item for key, value in env_extra.items() for item in ("--env", f"{key}={value}")],
                "-a", str(apps_app),
                "--args", "--script", str(script_path),
                "--tree", str(tree_path), "--snap", str(snap),
                "--size", "920x720", "--scale", "1", "--theme", "light",
                "--at", at, "--settle",
            ]
            proc = run(open_cmd, env=clean_env_base, timeout=120, cwd=work)
            for _ in range(40):
                if snap.is_file() and tree_path.is_file() and status_path.is_file():
                    break
                if proc.returncode != 0:
                    break
                time.sleep(0.25)
            require(proc.returncode == 0, f"{name}: LaunchServices open failed rc={proc.returncode}: {sanitize(output(proc), replacements)}")
            require(snap.is_file() and snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{name}: invalid launch.png")
            require(tree_path.is_file() and status_path.is_file(), f"{name}: missing tree/status")
            tree = json.loads(tree_path.read_text(encoding="utf-8"))
            status = json.loads(status_path.read_text(encoding="utf-8"))
            require(status.get("backend") == "proxybot-engine", f"{name}: backend mismatch")
            require(status.get("backend_error_kind") is None, f"{name}: backend error kind")
            require(status.get("phase") == "stopped", f"{name}: phase not stopped")
            require(
                status.get("bridge_joined") is True
                and status.get("tasks_stopped") is True
                and status.get("bridge_closed") is True
                and status.get("quit_cleanup_count") == 1,
                f"{name}: App quit cleanup incomplete",
            )
            require(status.get("route") == "gateway", f"{name}: route not gateway")
            tree_text = sanitize(tree_path.read_text(encoding="utf-8"), replacements)
            status_text = sanitize(status_path.read_text(encoding="utf-8"), replacements)
            write_text(tree_path, tree_text)
            write_text(status_path, status_text)
            stdout_text = sanitize(stdout_path.read_text(encoding="utf-8"), replacements) if stdout_path.is_file() else ""
            stderr_text = sanitize(stderr_path.read_text(encoding="utf-8"), replacements) if stderr_path.is_file() else ""
            write_text(stdout_path, stdout_text)
            write_text(stderr_path, stderr_text)
            keys = {
                "d5-gateway-summary", "d5-gateway-controls", "d5-gateway-last-outcome",
                "d5-gateway-error", "d5-gateway-counters", "d5-gateway-recovery",
                "d5-gateway-start-wireguard", "d5-gateway-stop-wireguard",
                "confirm-confirm", "confirm-cancel",
            }
            elements = []
            for element in tree.get("elements") or []:
                key = str(element.get("key") or "")
                if key in keys or key.startswith(("d5-gateway-peer-", "d5-gateway-timeline-", "d5-gateway-recovery-error-")):
                    elements.append(
                        {
                            "key": key,
                            "path": element.get("path"),
                            "role": element.get("role"),
                            "label": element.get("label"),
                            "text": element.get("text"),
                        }
                    )
            elements = json.loads(sanitize(json.dumps(elements), replacements))
            write_json(case_dir / "gateway-elements.json", elements)
            peer_texts = [str(el.get("text") or "") for el in elements if str(el.get("key") or "").startswith("d5-gateway-peer-")]
            timeline_texts = [str(el.get("text") or "") for el in elements if str(el.get("key") or "").startswith("d5-gateway-timeline-")]
            record = {
                "passed": True,
                "launchMethod": "LaunchServices /usr/bin/open -W -n -a <temp installed ProxyBot.app> --env ... --args --script ...",
                "openReturnCode": proc.returncode,
                "treeWarnings": tree.get("warnings") or [],
                "status": status_summary(status),
                "gatewaySummary": element_text(tree, "d5-gateway-summary"),
                "gatewayPeers": peer_texts,
                "gatewayTimeline": timeline_texts,
                "gatewayElements": elements,
                "outcome": element_text(tree, "d5-gateway-last-outcome"),
                "error": gateway_error_text(tree),
                "profileTemp": True,
                "profileFileNames": sorted(
                    p.relative_to(profile).as_posix() for p in profile.rglob("*") if p.is_file()
                ),
                "profileLockReleased": profile_lock_released(profile),
                "ports": {
                    "proxy": port_proxy,
                    "transparent": port_transparent,
                    "proxyBindableAfterExit": tcp_bindable(port_proxy),
                    "transparentBindableAfterExit": tcp_bindable(port_transparent),
                },
                "appEnv": {
                    "PB2_DATA_DIR": "<profile>",
                    "PROXYBOT_DATA_DIR": "<dual-env-b>" if extra_env and "PROXYBOT_DATA_DIR" in extra_env else "ABSENT",
                    "PROXYBOT_GATEWAY_HOST_PROGRAM": "ABSENT",
                    "PROXYBOT_SINGBOX_PROGRAM": "ABSENT",
                    "D6H_ALLOW_FAKE_ADHOC": "ABSENT",
                },
            }
            write_json(case_dir / "launch-services.json", record)
            return {
                "tree": tree,
                "status": status,
                "record": record,
                "summary": record["gatewaySummary"],
                "peers": peer_texts,
                "timeline": timeline_texts,
                "outcome": record["outcome"],
                "error": record["error"],
            }

        def tap(key: str, t: float) -> dict:
            return {"t": t, "type": "tap", "key": key}

        def await_mark(key: str, t: float, wait_s: int = 40) -> dict:
            return {"t": t, "type": "mark", "name": key, "key": key, "wait_s": wait_s}

        def reveal_gateway_results(t: float, dy: int = -620) -> dict:
            return {"t": t, "type": "wheel", "key": "gateway-scroll", "dy": dy}

        def start_events(wait_running: bool = True) -> list[dict]:
            events = [
                tap("nav-gateway", 0.8),
                reveal_gateway_results(1.0, -5000),
                reveal_gateway_results(1.12, -5000),
                tap("d5-gateway-start-wireguard", 1.35),
                tap("confirm-confirm", 1.55),
                *[reveal_gateway_results(t, -300) for t in (1.8, 2.2, 2.6, 3.0)],
                await_mark("d5-gateway-last-outcome", 3.4),
            ]
            if wait_running:
                events.append({"t": 3.5, "type": "mark", "name": "await-peer-row", "key": "d5-gateway-peer-0", "wait_s": 40})
            return events

        def stop_events() -> list[dict]:
            return [
                tap("nav-gateway", 0.8),
                reveal_gateway_results(1.0, -5000),
                reveal_gateway_results(1.12, -5000),
                tap("d5-gateway-stop-wireguard", 1.35),
                tap("confirm-confirm", 1.55),
                *[reveal_gateway_results(t, -300) for t in (1.8, 2.2, 2.6, 3.0)],
                await_mark("d5-gateway-last-outcome", 3.4),
            ]

        results: dict[str, dict] = {}
        snapshots: dict[str, object] = {"defaultBefore": default_before}
        b_before = wireguard_meta(profile_b)
        default_after_start = None

        # 1. A only PB2_DATA_DIR (PROXYBOT_DATA_DIR absent): start and wait for
        # the real Gateway page to converge to WireGuard/running.
        a_start = launch("a-start-running", profile_a, start_events())
        require("started:" in a_start["outcome"], f"A start outcome: {a_start['outcome']!r}")
        require(not a_start["error"], f"A start returned error: {a_start['error']}")
        require("health=running" in a_start["summary"], f"A UI summary not running: {a_start['summary']!r}")
        require("source=wireguard_daemon" in a_start["summary"], f"A UI source: {a_start['summary']!r}")
        require("WireGuard" in a_start["summary"], f"A UI transport: {a_start['summary']!r}")
        require(a_start["peers"], "A UI did not render peer row while running")
        require(any("MIN-55 A Peer" in text for text in a_start["peers"]), f"A peer row missing name: {a_start['peers']}")
        state_a = read_state(profile_a)
        require(isinstance(state_a, dict), "A daemon state missing after started+running")
        daemon_pid = state_a.get("pid")
        daemon_instance = state_a.get("instance_id")
        require(isinstance(daemon_pid, int) and pid_alive(daemon_pid), "A daemon pid not alive")
        require(state_a.get("health") == "running", f"A daemon health: {state_a.get('health')}")
        require(state_a.get("transport") == "wireguard", "A daemon transport mismatch")
        listen_addr = str(state_a.get("listen_addr") or "")
        require(listen_addr in a_start["summary"], f"A summary endpoint does not match state {listen_addr}: {a_start['summary']!r}")
        require(any(str(daemon_instance) in text for text in a_start["timeline"]), f"A instance id not visible in UI timeline: {a_start['timeline']}")
        command = process_command(daemon_pid)
        require("Contents/Resources/bin/proxybot" in command and "gateway wireguard-daemon" in command, "A daemon command not bundled sidecar")
        require(str(profile_a / "wireguard" / "peers.json") in command, "A daemon command does not use A peer state")
        state_port = int(listen_addr.rsplit(":", 1)[1]) if ":" in listen_addr else 51820
        require(daemon_pid in udp_listener_pids(state_port), f"UDP {state_port} not owned by A pid")
        meta_a_running = wireguard_meta(profile_a)
        require(meta_a_running["wireguard-daemon/state.json"]["exists"], "A state missing")
        require(meta_a_running["wireguard-daemon/state.json"]["mode"] == "0o600", "A state mode not 0600")
        require(meta_a_running["wireguard-daemon"]["mode"] == "0o700", "A state dir mode not 0700")
        require(meta_a_running["wireguard-daemon/daemon.log"]["exists"], "A daemon log missing")
        require(meta_a_running["wireguard-daemon/daemon.log"]["mode"] == "0o600", "A daemon log mode not 0600")
        require(meta_a_running["gateway-handoff.json"]["exists"], "A handoff missing")
        require(meta_a_running["gateway-handoff.json"]["mode"] == "0o600", "A handoff mode not 0600")
        b_after_start = wireguard_meta(profile_b)
        require(b_after_start["wireguard-daemon"]["exists"] is False, "A start polluted B wireguard-daemon")
        require(b_after_start["gateway-handoff.json"]["exists"] is False, "A start polluted B handoff")
        default_after_start = default_profile_meta()
        snapshots["defaultAfterAStart"] = default_after_start
        require(default_after_start == default_before, "A start changed default profile WireGuard metadata")
        require(all(b_after_start[rel] == b_before[rel] for rel in ("wireguard-daemon", "gateway-handoff.json")), "A start changed B WireGuard metadata")
        results["aStartRunning"] = {
            **a_start["record"],
            "daemon": daemon_summary(profile_a, replacements),
            "daemonCommand": sanitize(command, replacements),
            "daemonInstanceVisibleInUi": True,
            "daemonEndpointVisibleInUi": True,
            "daemonUdpOwned": True,
            "profileAMetaAfterStart": meta_a_running,
            "profileBMetaAfterAStart": {rel: b_after_start[rel] for rel in ("wireguard-daemon", "gateway-handoff.json")},
            "defaultProfileUnchangedAfterAStart": default_after_start == default_before,
        }

        # 2. B query while A runs: must see only B's own stopped state.
        b_observe = launch("b-observe-stopped-while-a-running", profile_b, [], at="0.8")
        require("health=stopped" in b_observe["summary"], f"B UI not stopped: {b_observe['summary']!r}")
        require("source=none" in b_observe["summary"], f"B UI source not none: {b_observe['summary']!r}")
        require(not b_observe["peers"], "B UI showed A's peer rows")
        require(pid_alive(daemon_pid), "A daemon died during B query")
        require(read_state(profile_a) is not None, "A state disappeared during B query")
        results["bObserveStoppedWhileARunning"] = {
            **b_observe["record"],
            "aDaemonPidAlive": pid_alive(daemon_pid),
            "aStatePresent": read_state(profile_a) is not None,
            "bStateAbsent": read_state(profile_b) is None,
        }

        # 3. B stop while A runs: idempotent, must not signal/remove A.
        b_stop = launch("b-stop-while-a-running", profile_b, stop_events())
        require("stopped:" in b_stop["outcome"], f"B stop outcome: {b_stop['outcome']!r}")
        require("already_stopped=true" in b_stop["outcome"], f"B stop was not idempotent: {b_stop['outcome']!r}")
        require(not b_stop["error"], f"B stop returned error: {b_stop['error']}")
        require(pid_alive(daemon_pid), "B stop killed A daemon")
        require(daemon_pid in udp_listener_pids(state_port), "B stop removed A UDP listener")
        require(read_state(profile_a) is not None and (profile_a / "gateway-handoff.json").is_file(), "B stop removed A state/handoff")
        require(read_state(profile_b) is None and not (profile_b / "gateway-handoff.json").exists(), "B stop created B state/handoff")
        results["bStopWhileARunning"] = {
            **b_stop["record"],
            "aDaemonPidAlive": pid_alive(daemon_pid),
            "aUdpStillOwnedByA": daemon_pid in udp_listener_pids(state_port),
            "aStatePresent": read_state(profile_a) is not None,
            "aHandoffPresent": (profile_a / "gateway-handoff.json").is_file(),
            "bStateAbsent": read_state(profile_b) is None,
            "bHandoffAbsent": not (profile_b / "gateway-handoff.json").exists(),
        }

        # 4. B start while A runs: real host-wide lease conflict, no second
        # daemon, no fabricated outcome, A untouched.
        b_start = launch(
            "b-start-lease-conflict",
            profile_b,
            [
                tap("nav-gateway", 0.8),
                reveal_gateway_results(0.95, -5000),
                reveal_gateway_results(1.08, -5000),
                tap("d5-gateway-start-wireguard", 1.3),
                tap("confirm-confirm", 1.5),
                await_mark("toast-1", 1.7, 30),
            ],
            at="2.2",
        )
        require(not b_start["outcome"], f"B lease conflict fabricated outcome: {b_start['outcome']!r}")
        require("lease is held by" in b_start["error"], f"B start error not lease conflict: {b_start['error']!r}")
        require("WireGuard" in b_start["error"], f"B lease conflict lacks WireGuard: {b_start['error']!r}")
        require("gateway host program is not configured" not in b_start["error"], "B start misreported host configuration")
        require(pid_alive(daemon_pid), "B start killed A daemon")
        require(daemon_pid in udp_listener_pids(state_port), "B start removed A UDP listener")
        require(read_state(profile_a) is not None, "B start removed A state")
        require(read_state(profile_b) is None and not (profile_b / "gateway-handoff.json").exists(), "B start polluted B state/handoff")
        results["bStartLeaseConflict"] = {
            **b_start["record"],
            "noFabricatedOutcome": True,
            "aDaemonPidAlive": pid_alive(daemon_pid),
            "aUdpStillOwnedByA": daemon_pid in udp_listener_pids(state_port),
            "aStatePresent": read_state(profile_a) is not None,
            "bStateAbsent": read_state(profile_b) is None,
            "bHandoffAbsent": not (profile_b / "gateway-handoff.json").exists(),
        }

        # 5. Stop A only PB2_DATA_DIR=A -> real stop/cleanup.
        a_stop = launch("a-stop", profile_a, stop_events())
        require("stopped:" in a_stop["outcome"], f"A stop outcome: {a_stop['outcome']!r}")
        require("already_stopped=false" in a_stop["outcome"], f"A stop was not real: {a_stop['outcome']!r}")
        require(not a_stop["error"], f"A stop error: {a_stop['error']}")
        require(wait_for(lambda: not pid_alive(daemon_pid), 10.0), "A daemon still alive after stop")
        require(wait_for(lambda: read_state(profile_a) is None, 10.0), "A state remained after stop")
        require(wait_for(lambda: not (profile_a / "gateway-handoff.json").exists(), 10.0), "A handoff remained after stop")
        require(wait_for(lambda: daemon_pid not in udp_listener_pids(state_port), 10.0), "A UDP listener remained after stop")
        require(udp_bindable(state_port), f"UDP {state_port} not bindable after A stop")
        meta_a_stopped = wireguard_meta(profile_a)
        require(meta_a_stopped["wireguard-daemon/state.json"]["exists"] is False, "A state file present after stop")
        require(meta_a_stopped["gateway-handoff.json"]["exists"] is False, "A handoff file present after stop")
        results["aStop"] = {
            **a_stop["record"],
            "stoppedDaemonPid": daemon_pid,
            "daemonPidAliveAfterStop": pid_alive(daemon_pid),
            "daemonStatePresentAfterStop": read_state(profile_a) is not None,
            "handoffKeyFileRemovedAfterStop": not (profile_a / "gateway-handoff.json").exists(),
            "listenPort": state_port,
            "listenPortBindableAfterStop": udp_bindable(state_port),
            "daemonLogMetadataAfterStop": meta_a_stopped["wireguard-daemon/daemon.log"],
        }

        # 6. UI stopped convergence after stop (fresh App, only PB2=A).
        a_observe = launch("a-observe-stopped", profile_a, [], at="0.8")
        require("health=stopped" in a_observe["summary"], f"A stopped UI summary: {a_observe['summary']!r}")
        require("source=none" in a_observe["summary"], f"A stopped UI source: {a_observe['summary']!r}")
        require(not a_observe["peers"], "A stopped UI still shows peers")
        require(not pid_alive(daemon_pid), "A daemon reappeared after stop")
        require(read_state(profile_a) is None, "A state reappeared after stop")
        results["aObserveStopped"] = {**a_observe["record"], "daemonPidAlive": pid_alive(daemon_pid), "statePresent": read_state(profile_a) is not None}

        # 7. Repeated stop is idempotent.
        a_stop_again = launch("a-stop-idempotent", profile_a, stop_events())
        require("stopped:" in a_stop_again["outcome"], f"A second stop outcome: {a_stop_again['outcome']!r}")
        require("already_stopped=true" in a_stop_again["outcome"], f"A second stop not idempotent: {a_stop_again['outcome']!r}")
        require(not a_stop_again["error"], f"A second stop error: {a_stop_again['error']}")
        require(read_state(profile_a) is None and not (profile_a / "gateway-handoff.json").exists(), "A second stop left state/handoff")
        results["aStopIdempotent"] = {**a_stop_again["record"], "noStateOrHandoff": read_state(profile_a) is None}

        # 8. Dual env: PB2_DATA_DIR=A (higher priority) and PROXYBOT_DATA_DIR=B.
        b_before_dual = wireguard_meta(profile_b)
        default_before_dual = default_profile_meta()
        dual_start = launch("dual-env-priority-start", profile_a, start_events(), extra_env={"PROXYBOT_DATA_DIR": str(profile_b)})
        require("started:" in dual_start["outcome"], f"dual-env start outcome: {dual_start['outcome']!r}")
        require(not dual_start["error"], f"dual-env start error: {dual_start['error']}")
        require("health=running" in dual_start["summary"] and "source=wireguard_daemon" in dual_start["summary"], f"dual-env UI not running: {dual_start['summary']!r}")
        require(dual_start["peers"], "dual-env UI missing peer row")
        state_dual = read_state(profile_a)
        require(isinstance(state_dual, dict), "dual-env daemon state not in PB2 profile A")
        dual_pid = state_dual.get("pid")
        require(isinstance(dual_pid, int) and pid_alive(dual_pid), "dual-env daemon pid not alive")
        dual_command = process_command(dual_pid)
        require(str(profile_a / "wireguard" / "peers.json") in dual_command, "dual-env daemon did not use PB2=A peer state")
        require(str(profile_b / "wireguard" / "peers.json") not in dual_command, "dual-env daemon used PROXYBOT=B peer state")
        require(read_state(profile_b) is None, "dual-env daemon state leaked to B")
        require(not (profile_b / "gateway-handoff.json").exists(), "dual-env handoff leaked to B")
        b_after_dual = wireguard_meta(profile_b)
        require(all(b_after_dual[rel] == b_before_dual[rel] for rel in ("wireguard-daemon", "gateway-handoff.json")), "dual-env start changed B WireGuard metadata")
        require(default_profile_meta() == default_before_dual, "dual-env start changed default profile metadata")
        require(dual_pid in udp_listener_pids(state_port), "dual-env UDP not owned by daemon")
        results["dualEnvPriorityStart"] = {
            **dual_start["record"],
            "daemon": daemon_summary(profile_a, replacements),
            "daemonCommand": sanitize(dual_command, replacements),
            "daemonStateInPb2Profile": read_state(profile_a) is not None,
            "daemonStateInProxybotProfileB": read_state(profile_b) is not None,
            "handoffInPb2Profile": (profile_a / "gateway-handoff.json").is_file(),
            "handoffInProxybotProfileB": (profile_b / "gateway-handoff.json").exists(),
            "bWireguardMetadataUnchanged": True,
            "defaultWireguardMetadataUnchanged": True,
        }
        dual_stop = launch("dual-env-priority-stop", profile_a, stop_events(), extra_env={"PROXYBOT_DATA_DIR": str(profile_b)})
        require("stopped:" in dual_stop["outcome"], f"dual-env stop outcome: {dual_stop['outcome']!r}")
        require("already_stopped=false" in dual_stop["outcome"], f"dual-env stop not real: {dual_stop['outcome']!r}")
        require(not dual_stop["error"], f"dual-env stop error: {dual_stop['error']}")
        require(wait_for(lambda: not pid_alive(dual_pid), 10.0), "dual-env daemon still alive after stop")
        require(wait_for(lambda: read_state(profile_a) is None, 10.0), "dual-env A state remained")
        require(wait_for(lambda: not (profile_a / "gateway-handoff.json").exists(), 10.0), "dual-env A handoff remained")
        require(read_state(profile_b) is None and not (profile_b / "gateway-handoff.json").exists(), "dual-env stop left B state/handoff")
        results["dualEnvPriorityStop"] = {
            **dual_stop["record"],
            "stoppedDaemonPid": dual_pid,
            "daemonPidAliveAfterStop": pid_alive(dual_pid),
            "aStateAbsent": read_state(profile_a) is None,
            "aHandoffAbsent": not (profile_a / "gateway-handoff.json").exists(),
            "bStateAbsent": read_state(profile_b) is None,
            "bHandoffAbsent": not (profile_b / "gateway-handoff.json").exists(),
        }

        default_after = default_profile_meta()
        snapshots["defaultAfter"] = default_after
        require(default_after == default_before, "default profile WireGuard metadata changed during MIN-59 matrix")
        require(wireguard_meta(profile_a)["wireguard-daemon/state.json"]["exists"] is False, "A state remains at end")
        require(not (profile_a / "gateway-handoff.json").exists(), "A handoff remains at end")

        record = {
            "schemaVersion": 1,
            "task": "MIN-55 / MIN-59",
            "artifactMode": "readonly-external" if mode == "readonly" else "local-package",
            "baseCommit": args.base_commit,
            "testedCommit": args.tested_commit,
            "worktree": "<repo>/.agents/worktrees/dsh-min55-wg-profile",
            "tagString": args.tag,
            "tagOrReleaseCreated": False,
            "version": args.version,
            "artifact": {
                "archiveName": archive_name,
                "archiveBytes": archive_path.stat().st_size,
                "archiveSha256": sha256_file(archive_path),
                "manifestFileCount": len(manifest["files"]),
                "bundleGatewayHostProgram": host_meta,
            },
            "binaries": {
                "desktop": desktop_info,
                "sidecarSource": sidecar_info,
                "packagedSidecar": packaged_info,
                "packagedSidecarTarMode": oct(host_member_mode & 0o777),
            },
            "signing": {
                "unsigned": True,
                "developerIdSigned": False,
                "adHocSigned": True,
                "notarized": False,
                "stapled": False,
                "gatekeeper": False,
                "codesignVerifyReturnCode": codesign_verify.returncode,
                "claim": "ad-hoc credential-free bundle integrity only; not Developer ID/notarized/Gatekeeper",
            },
            "packaging": (
                {
                    "mode": "readonly-external",
                    "inventoryCommunityPolicy": "NOT CALLED",
                    "package": "NOT CALLED (read-only published artifact mode)",
                    "packagerVerify": "NOT CALLED (independent read-only verification in desktop_gate_artifact.py)",
                    "communityPolicyVerify": "PASS (read-only verify-artifact)",
                    "fakeAdhocMode": False,
                }
                if mode == "readonly"
                else {
                    "inventoryCommunityPolicy": "PASS",
                    "packagerVerify": "PASS",
                    "communityPolicyVerify": "PASS",
                    "fakeAdhocMode": False,
                }
            ),
            "environment": {
                "hostArch": os.uname().machine,
                "os": os.uname().sysname + " " + os.uname().release,
                "effectiveUid": os.geteuid(),
                "root": os.geteuid() == 0,
                "externalSingboxInstalled": bool(shutil.which("sing-box")),
                "temporaryProfiles": True,
                "defaultProfile": "<home>/Library/Application Support/ProxyBot",
                "defaultProfileContentsRead": False,
                "defaultProfileSnapshotMethod": "metadata only: names/size/mtime/mode of WireGuard state/handoff/peers paths",
                "defaultProfileUnchanged": default_after == default_before,
                "defaultProfileStartStop": "UNKNOWN (deliberately not executed against the real default profile; no fake HOME used)",
            },
            "snapshots": snapshots,
            "scenarios": results,
            "uncovered": [
                "Real default-profile start/stop regression: UNKNOWN (not executed to avoid modifying/reading user default profile; default metadata snapshot unchanged; legacy default APIs unchanged and unit-tested).",
                "No root TUN/pf/SingBox start/stop, no physical-device or external-Mac acceptance.",
                "No release publication: preview.5 tag string is evidence-only and no tag/Release exists.",
            ],
        }
        write_json(out_dir / "real-package-evidence.json", record)
        summary = [
            "MIN-55 / MIN-59 WireGuard profile isolation real arm64 packaged App evidence",
            f"base commit: {args.base_commit}",
            f"tested code commit: {args.tested_commit}",
            f"tag string (NOT created/published): {args.tag}",
            f"archive: {archive_name}",
            f"archive sha256: {record['artifact']['archiveSha256']}",
            f"archive bytes: {record['artifact']['archiveBytes']}",
            f"sidecar sha256: {host_meta['sha256']}",
            (
                "read-only external published artifact mode (no package.py/inventory call); "
                "community policy verify PASS; no fake ad-hoc mode; codesign deep verify PASS"
                if mode == "readonly"
                else "packager verify/community policy PASS; no fake ad-hoc mode; codesign deep verify PASS"
            ),
            "A only PB2_DATA_DIR: UI health=running, source=wireguard_daemon, peer row present; daemon state/handoff/log in A only; default and B metadata unchanged",
            "B while A running: B query stopped/source none, B stop already_stopped=true and A alive/UDP/state/handoff untouched, B start real lease conflict and no second daemon",
            "A stop: already_stopped=false; daemon/state/handoff removed; UDP bindable; UI stopped; second stop already_stopped=true",
            "dual env PB2_DATA_DIR=A + PROXYBOT_DATA_DIR=B: daemon state/handoff/peer state in A, not B; stop cleans A and B metadata unchanged",
            "default profile snapshot (metadata only) unchanged before/after; real default-profile start/stop = UNKNOWN (not executed)",
            "no root/external sing-box/physical/signing/release claim; no main/push/Linear/tag/Release change",
        ]
        write_text(out_dir / "summary.txt", "\n".join(summary) + "\n")
        print(
            "MIN55_WG_PROFILE_GATE: PASS "
            f"archive_sha256={record['artifact']['archiveSha256']} "
            f"sidecar_sha256={host_meta['sha256']} "
            f"pb2_only=true ui_running=true cross_profile_no_misstop=true "
            f"dual_env_priority=true default_profile_unchanged=true no_fake_adhoc=true"
        )
        return 0
    finally:
        for profile in (profile_a, profile_b):
            try:
                stop_daemon_best_effort(bundle_sidecar if "bundle_sidecar" in locals() else apps / APP_REL / "Contents/Resources/bin/proxybot", profile)
            except Exception:
                pass
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
