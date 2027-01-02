#!/usr/bin/env python3
"""MIN-53 real arm64 packaged App Gateway sidecar and control evidence gate.

Builds a real unsigned Preview artifact from already-built arm64 binaries,
verifies the bundled Lite CLI sidecar (tar mode, manifest hash/bytes/kind,
arm64 Mach-O, ad-hoc bundle signature and community policy), then launches the
packaged App through LaunchServices with its temporary profile environment and
explicitly NO PROXYBOT_GATEWAY_HOST_PROGRAM. The App's own Rune script clicks
the Gateway buttons and waits for typed outcomes/errors.

Positive/negative App scenarios:
- WireGuard RC opt-in start via bundled sidecar -> real Started outcome, real
  detached daemon owned by the bundled App sidecar path;
- WireGuard stop -> real Stopped outcome, daemon pid/state/UDP port/handoff key
  cleaned; App quit releases profile lease and loopback ports;
- SingBox Beta start as non-root without external sing-box -> accurate
  root/external-sing-box guidance, not "host not configured";
- WireGuard start without peer state -> real peer-state error with Setup hint.

No root/TUN/pf/real-device/signing/external-Mac claim is made. No tag, Release,
push, Linear or main change is made; App temp profiles (including WireGuard
private state and handoff key) are never copied into evidence and are removed.
"""
from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import os
import pathlib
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
VERSION_FILE = ROOT / "desktop/Cargo.toml"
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


class GateError(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise GateError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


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


def desktop_version() -> str:
    import tomllib

    with VERSION_FILE.open("rb") as handle:
        data = tomllib.load(handle)
    version = (data.get("package") or {}).get("version")
    require(isinstance(version, str) and bool(version), "desktop/Cargo.toml package.version missing")
    return version


def check_macho(path: Path, label: str) -> dict:
    require(path.is_file(), f"{label} missing: {path}")
    mode = path.stat().st_mode
    require(stat.S_ISREG(mode) and bool(mode & 0o111), f"{label} is not an executable regular file")
    data = path.read_bytes()[:32]
    require(len(data) >= 32, f"{label} too small for Mach-O")
    import struct

    magic = struct.unpack_from("<I", data, 0)[0]
    cputype = struct.unpack_from("<II", data, 4)[0]
    filetype = struct.unpack_from("<I", data, 12)[0]
    require(magic == 0xFEEDFACF, f"{label} is not thin 64-bit little-endian Mach-O")
    require(cputype == 0x0100000C, f"{label} is not arm64")
    require(filetype == 2, f"{label} is not MH_EXECUTE")
    return {
        "magic": hex(magic),
        "cputype": hex(cputype),
        "filetype": filetype,
        "executable": True,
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


def external_singbox_installed() -> bool:
    return bool(
        shutil.which("sing-box")
        or any(
            Path(candidate).is_file()
            for candidate in (
                "/tmp/singbox-src/sing-box",
                "/opt/homebrew/bin/sing-box",
                "/usr/local/bin/sing-box",
            )
        )
    )


def udp_bindable(port: int) -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.bind(("0.0.0.0", port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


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
    proc = run(["/bin/ps", "-p", str(pid), "-o", "command="], timeout=20)
    return (proc.stdout or "").strip()


def find_elements(tree: dict, keys: set[str]) -> list[dict]:
    found = []
    for element in tree.get("elements") or []:
        key = element.get("key")
        if key in keys:
            found.append(
                {
                    "key": key,
                    "path": element.get("path"),
                    "role": element.get("role"),
                    "label": element.get("label"),
                    "text": element.get("text"),
                }
            )
    return found


def element_text(tree: dict, key: str) -> str:
    values = [
        str(element.get("text") or "")
        for element in tree.get("elements") or []
        if element.get("key") == key
    ]
    return " ".join(value for value in values if value)


def gateway_error_text(tree: dict) -> str:
    direct = element_text(tree, "d5-gateway-error")
    if direct:
        return direct
    toast_texts: list[str] = []
    for element in tree.get("elements") or []:
        path = str(element.get("path") or "")
        text = str(element.get("text") or "")
        if path.startswith("app-root/toast-stack/") and text.startswith("Gateway 控制失败："):
            if text not in toast_texts:
                toast_texts.append(text)
    return " ".join(toast_texts)


def status_summary(status: dict) -> dict:
    keys = (
        "backend",
        "backend_error_kind",
        "phase",
        "route",
        "bridge_joined",
        "tasks_stopped",
        "bridge_closed",
        "quit_cleanup_count",
        "tasks_started",
        "setup_ms",
        "first_poll_ms",
        "window_width",
        "window_height",
    )
    return {key: status.get(key) for key in keys}


def read_daemon_state(profile: Path) -> dict | None:
    path = profile / "wireguard-daemon" / "state.json"
    if not path.is_file():
        return None
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        return None


def daemon_summary(profile: Path, replacements: dict[str, str]) -> dict:
    state = read_daemon_state(profile)
    if state is None:
        return {"statePresent": False}
    return {
        "statePresent": True,
        "pid": state.get("pid"),
        "transport": state.get("transport"),
        "health": state.get("health"),
        "listenAddr": state.get("listen_addr"),
        "peers": len(state.get("peers") or []),
        "tcpActive": state.get("tcp_active"),
        "lastError": sanitize(str(state.get("last_error")), replacements)
        if state.get("last_error")
        else None,
    }


def stop_daemon_best_effort(sidecar: Path, profile: Path) -> None:
    state = read_daemon_state(profile)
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--desktop-binary", type=Path)
    parser.add_argument("--gateway-host-program", type=Path)
    parser.add_argument("--singbox-program", type=Path, help="arm64 pinned GPL-3.0 sing-box runtime")
    parser.add_argument("--singbox-source-archive", type=Path, help="pinned sing-box corresponding-source tarball")
    parser.add_argument("--base-commit", required=True)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--tag", default="desktop-v0.0.1-preview.4")
    parser.add_argument("--version", default="")
    add_artifact_args(parser)
    args = parser.parse_args()
    mode = resolve_gate_mode(parser, args)

    version = args.version or desktop_version()
    require(
        re.fullmatch(r"[0-9a-f]{40}", args.base_commit) is not None,
        "base commit must be a full 40-char SHA",
    )

    out_dir = args.output_dir.resolve()
    require(not out_dir.exists() or not any(out_dir.iterdir()), "evidence output directory must be new/empty")
    out_dir.mkdir(parents=True, exist_ok=True)

    work = Path(tempfile.mkdtemp(prefix="min53-gateway-"))
    apps = work / "Applications"
    apps.mkdir(parents=True)
    profile = work / "profile"
    profile.mkdir(mode=0o700)
    replacements: dict[str, str] = {}

    try:
        clean_env_base = clean_env()
        require(
            "PROXYBOT_GATEWAY_HOST_PROGRAM" not in clean_env_base,
            "gate harness must not start with PROXYBOT_GATEWAY_HOST_PROGRAM",
        )
        require(
            "D6H_ALLOW_FAKE_ADHOC" not in clean_env_base,
            "real packaging must not run in contract-test fake mode",
        )

        if mode == "readonly":
            try:
                readonly = prepare_readonly_artifact(
                    artifact_dir=args.artifact_dir,
                    artifact_tar=args.artifact_tar,
                    expected_tag=args.tag,
                    expected_commit=args.base_commit,
                    expected_version=version,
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
            require(host_meta["kind"] == "bundled-lite-cli-sidecar", "external artifact did not use bundled CLI kind")
            require(host_meta["path"] == SIDECAR_REL, "manifest sidecar path mismatch")
            extracted = readonly.extracted
            host_member_mode = readonly.host_member_mode
            desktop_info = readonly.desktop_info
            sidecar_info = readonly.sidecar_info
            sidecar_info_packaged = readonly.sidecar_info
            policy_proc = run(
                [
                    sys.executable,
                    str(COMMUNITY_POLICY),
                    "verify-artifact",
                    "--artifact-dir",
                    str(artifact),
                    "--policy",
                    str(POLICY),
                ],
                env=clean_env_base,
            )
            require(policy_proc.returncode == 0, f"community artifact policy failed: {output(policy_proc)}")
            require("COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy_proc), "community artifact marker missing")
        else:
            desktop_binary = args.desktop_binary.resolve()
            sidecar_source = args.gateway_host_program.resolve()
            desktop_info = check_macho(desktop_binary, "desktop arm64 binary")
            sidecar_info = check_macho(sidecar_source, "bundled sidecar source")
            require(desktop_binary != sidecar_source, "desktop binary and Gateway sidecar must be distinct")
            require(desktop_info["sha256"] != sidecar_info["sha256"], "desktop/sidecar binaries must be distinct")
            artifact = work / "artifact"
            inventory = work / "inventory"
            inv_proc = run(
                [
                    sys.executable,
                    str(INVENTORY),
                    "--output-dir",
                    str(inventory),
                    "--require-clear",
                    "--community-release-policy",
                    str(POLICY),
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
                    version,
                ],
                env=clean_env_base,
            )
            require(
                gen_proc.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in output(gen_proc),
                f"bundled runtime manifest generation failed: {output(gen_proc)}",
            )
            pkg_proc = run(
                [
                    sys.executable,
                    str(PACKAGE),
                    "package",
                    "--binary",
                    str(desktop_binary),
                    "--gateway-host-program",
                    str(sidecar_source),
                    "--singbox-program",
                    str(singbox_source),
                    "--runtime-manifest",
                    str(runtime_manifest),
                    "--singbox-source-archive",
                    str(source_archive),
                    "--tag",
                    args.tag,
                    "--version",
                    version,
                    "--commit",
                    args.base_commit,
                    "--channel",
                    "preview",
                    "--output-dir",
                    str(artifact),
                    "--inventory-dir",
                    str(inventory),
                ],
                env=clean_env_base,
            )
            require(pkg_proc.returncode == 0, f"real package failed: {output(pkg_proc)}")
            require("DESKTOP_PACKAGE_OK" in output(pkg_proc), "package success marker missing")

            verify_proc = run(
                [
                    sys.executable,
                    str(PACKAGE),
                    "verify",
                    "--artifact-dir",
                    str(artifact),
                    "--channel",
                    "preview",
                    "--expected-tag",
                    args.tag,
                    "--expected-commit",
                    args.base_commit,
                ],
                env=clean_env_base,
            )
            require(verify_proc.returncode == 0, f"real verify failed: {output(verify_proc)}")
            require("DESKTOP_PREVIEW_VERIFY: PASS" in output(verify_proc), "preview verify marker missing")

            policy_proc = run(
                [
                    sys.executable,
                    str(COMMUNITY_POLICY),
                    "verify-artifact",
                    "--artifact-dir",
                    str(artifact),
                    "--policy",
                    str(POLICY),
                ],
                env=clean_env_base,
            )
            require(policy_proc.returncode == 0, f"community artifact policy failed: {output(policy_proc)}")
            require("COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy_proc), "community artifact marker missing")

            manifest = json.loads((artifact / "release-manifest.json").read_text(encoding="utf-8"))
            archive_name = manifest["archive"]["name"]
            archive_path = artifact / archive_name
            host_meta = manifest["bundle"]["gatewayHostProgram"]
            require(host_meta["kind"] == "bundled-lite-cli-sidecar", "real package did not use bundled CLI kind")
            require(host_meta["path"] == SIDECAR_REL, "manifest sidecar path mismatch")

            extracted = work / "extracted"
            extracted.mkdir()
            with tarfile.open(archive_path, "r:gz") as handle:
                members = {member.name: member for member in handle.getmembers()}
                host_member = members[SIDECAR_REL]
                sidecar_bytes = handle.extractfile(host_member).read()
                handle.extractall(extracted, filter="data")
            require(host_member.mode & 0o111, "tar sidecar mode lost executable bit")
            require(sha256_bytes(sidecar_bytes) == host_meta["sha256"], "packaged sidecar sha mismatch")
            require(len(sidecar_bytes) == host_meta["bytes"], "packaged sidecar bytes mismatch")
            host_member_mode = host_member.mode
            extracted_sidecar = extracted / SIDECAR_REL
            sidecar_info_packaged = check_macho(extracted_sidecar, "packaged bundled sidecar")
            require(sidecar_info_packaged["sha256"] == host_meta["sha256"], "packaged sidecar Mach-O hash mismatch")

        source_app = extracted / APP_REL
        apps_app = apps / APP_REL
        shutil.copytree(source_app, apps_app, symlinks=False)
        replacements.update(
            {
                str(apps_app): "<installed-app>/ProxyBot.app",
                str(apps_app / "Contents/Resources/bin/proxybot"): "<bundled-sidecar>",
                str(source_app): "<extracted-app>/ProxyBot.app",
                str(work / "artifact"): "<artifact-dir>",
                str(artifact): "<artifact-dir>",
                str(work): "<tmp-work>",
                str(ROOT): "<worktree>",
                str(Path.home()): "<home>",
            }
        )
        if mode == "readonly":
            replacements[str(readonly.archive_path)] = "<artifact-tar>"

        codesign_verify = run(
            ["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", str(apps_app)],
            env=clean_env_base,
        )
        require(codesign_verify.returncode == 0, f"ad-hoc bundle codesign verify failed: {output(codesign_verify)}")
        codesign_inspect = run(
            ["/usr/bin/codesign", "-d", "--verbose=4", str(apps_app)],
            env=clean_env_base,
        )
        inspect_text = output(codesign_inspect)
        require(codesign_inspect.returncode == 0, f"codesign inspect failed: {inspect_text}")
        for marker in (
            "Identifier=com.proxybot.desktop",
            "Signature=adhoc",
            "TeamIdentifier=not set",
        ):
            require(marker in inspect_text, f"codesign inspect missing {marker}")

        tampered_apps = work / "tampered-apps"
        tampered_apps.mkdir()
        tampered_app = tampered_apps / APP_REL
        shutil.copytree(apps_app, tampered_app, symlinks=False)
        tampered_sidecar = tampered_app / "Contents/Resources/bin/proxybot"
        tampered_bytes = bytearray(tampered_sidecar.read_bytes())
        tampered_bytes[-1] ^= 0xFF
        tampered_sidecar.write_bytes(bytes(tampered_bytes))
        tampered_verify = run(
            ["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", str(tampered_app)],
            env=clean_env_base,
        )
        require(tampered_verify.returncode != 0, "codesign accepted a tampered sidecar")

        bundle_sidecar = apps_app / "Contents/Resources/bin/proxybot"
        file_desktop = run(["/usr/bin/file", str(apps_app / "Contents/MacOS/ProxyBot")], env=clean_env_base)
        file_sidecar = run(["/usr/bin/file", str(bundle_sidecar)], env=clean_env_base)
        require("arm64" in output(file_desktop), "packaged Desktop file output is not arm64")
        require("arm64" in output(file_sidecar), "packaged sidecar file output is not arm64")

        # Initialize a temporary profile through the bundled sidecar itself.
        # Its stdout carries one-time private device delivery: discard, never persist.
        peer_env = clean_env({"PROXYBOT_DATA_DIR": str(profile)})
        peer_proc = subprocess.run(
            [
                str(bundle_sidecar),
                "gateway",
                "peer",
                "add",
                "MIN-53 Gate Test",
                "--qr",
                "none",
                "--endpoint-host",
                "192.0.2.10",
            ],
            cwd=str(work),
            env=peer_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=40,
            check=False,
        )
        require(peer_proc.returncode == 0, "bundled sidecar failed to initialize a WireGuard peer state")
        peers_path = profile / "wireguard" / "peers.json"
        require(peers_path.is_file(), "bundled sidecar did not create temporary WireGuard peer state")
        peer_state_mode = stat.S_IMODE(peers_path.stat().st_mode)

        port_proxy = free_port()
        port_transparent = free_port()
        while port_transparent == port_proxy:
            port_transparent = free_port()
        # WireGuard provider handoff targets the Desktop transparent listener at 8089.
        # Use the production transparent listener port when available for this local App.
        if tcp_bindable(8089):
            port_transparent = 8089
        while port_proxy in (port_transparent, 8089):
            port_proxy = free_port()

        launch_env_extra = {
            "PB2_DATA_DIR": str(profile),
            "PROXYBOT_DATA_DIR": str(profile),
            "PB2_BIND_LOOPBACK": "1",
            "PB2_PROXY_PORT": str(port_proxy),
            "PB2_TRANSPARENT_PORT": str(port_transparent),
            "PB2_WEB_PORT": "0",
            "PB2_CA_PORT": "0",
            "PB2_SPIKE_HEARTBEAT_MS": "0",
            "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
            "PB2_WORKER_EVENT_REFRESH_MS": "10",
            "PB2_INITIAL_ROUTE": "gateway",
        }
        require("PROXYBOT_GATEWAY_HOST_PROGRAM" not in launch_env_extra, "host override leaked into App env")
        require("PROXYBOT_SINGBOX_PROGRAM" not in launch_env_extra, "sing-box override leaked into App env")

        def launch_once(
            name: str,
            events: list[dict],
            at: str = "9.0",
            profile_dir: Path | None = None,
        ) -> dict:
            active_profile = profile_dir or profile
            case_dir = out_dir / name
            case_dir.mkdir(parents=True, exist_ok=True)
            script = case_dir / "rune-script.json"
            script.write_text(json.dumps(events, indent=2) + "\n", encoding="utf-8")
            snap = case_dir / "launch.png"
            tree_path = case_dir / "launch-tree.json"
            status_path = case_dir / "launch-status.json"
            stdout_path = case_dir / "open-stdout.log"
            stderr_path = case_dir / "open-stderr.log"
            env_extra = dict(launch_env_extra)
            env_extra["PB2_DATA_DIR"] = str(active_profile)
            env_extra["PROXYBOT_DATA_DIR"] = str(active_profile)
            env_extra["PB2_SPIKE_STATUS_FILE"] = str(status_path)
            open_cmd = [
                "/usr/bin/open",
                "-W",
                "-n",
                "--stdout",
                str(stdout_path),
                "--stderr",
                str(stderr_path),
                *[item for key, value in env_extra.items() for item in ("--env", f"{key}={value}")],
                "-a",
                str(apps_app),
                "--args",
                "--script",
                str(script),
                "--tree",
                str(tree_path),
                "--snap",
                str(snap),
                "--size",
                "920x720",
                "--scale",
                "1",
                "--theme",
                "light",
                "--at",
                at,
                "--settle",
            ]
            proc = run(open_cmd, env=clean_env_base, timeout=120, cwd=work)
            for _ in range(40):
                if snap.is_file() and tree_path.is_file() and status_path.is_file():
                    break
                if proc.returncode != 0:
                    break
                time.sleep(0.25)
            require(
                proc.returncode == 0,
                f"{name}: LaunchServices open failed rc={proc.returncode}: {sanitize(output(proc), replacements)}",
            )
            require(snap.is_file() and snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{name}: invalid launch.png")
            require(tree_path.is_file() and status_path.is_file(), f"{name}: missing tree/status output")
            tree = json.loads(tree_path.read_text(encoding="utf-8"))
            status = json.loads(status_path.read_text(encoding="utf-8"))
            require(not tree.get("warnings"), f"{name}: tree warnings: {tree.get('warnings')}")
            require(status.get("backend") == "proxybot-engine", f"{name}: backend mismatch")
            require(status.get("backend_error_kind") is None, f"{name}: backend error kind")
            require(status.get("phase") == "stopped", f"{name}: app phase not stopped")
            require(
                status.get("bridge_joined") is True
                and status.get("tasks_stopped") is True
                and status.get("bridge_closed") is True
                and status.get("quit_cleanup_count") == 1,
                f"{name}: bridge/quit cleanup incomplete",
            )
            require(status.get("tasks_started", 0) >= 1, f"{name}: bridge never started")
            require(status.get("route") == "gateway", f"{name}: app not on Gateway route")

            # Persist only sanitized text; the temp profile itself is never copied.
            tree_text = sanitize(tree_path.read_text(encoding="utf-8"), replacements)
            status_text = sanitize(status_path.read_text(encoding="utf-8"), replacements)
            write_text(tree_path, tree_text)
            write_text(status_path, status_text)
            stdout_text = sanitize(stdout_path.read_text(encoding="utf-8"), replacements) if stdout_path.is_file() else ""
            stderr_text = sanitize(stderr_path.read_text(encoding="utf-8"), replacements) if stderr_path.is_file() else ""
            write_text(stdout_path, stdout_text)
            write_text(stderr_path, stderr_text)

            keys = {
                "d5-gateway-controls",
                "d5-gateway-start-wireguard",
                "d5-gateway-stop-wireguard",
                "d5-gateway-start-singbox",
                "d5-gateway-stop-singbox",
                "d5-gateway-last-outcome",
                "d5-gateway-error",
                "d5-gateway-summary",
                "confirm-confirm",
                "confirm-cancel",
            }
            gateways = find_elements(tree, keys)
            gateways = json.loads(sanitize(json.dumps(gateways), replacements))
            write_json(case_dir / "gateway-elements.json", gateways)
            profile_files = sorted(
                path.relative_to(active_profile).as_posix()
                for path in active_profile.rglob("*")
                if path.is_file()
            )
            record = {
                "passed": True,
                "launchMethod": "LaunchServices /usr/bin/open -W -n -a <temp installed ProxyBot.app> --env ... --args --script ...",
                "openReturnCode": proc.returncode,
                "openStdout": stdout_text,
                "openStderr": stderr_text,
                "treeWarnings": tree.get("warnings") or [],
                "status": status_summary(status),
                "gatewayElements": gateways,
                "profileTemp": True,
                "profileFileNames": profile_files,
                "profileLockReleased": profile_lock_released(active_profile),
                "ports": {
                    "proxy": port_proxy,
                    "transparent": port_transparent,
                    "proxyBindableAfterExit": tcp_bindable(port_proxy),
                    "transparentBindableAfterExit": tcp_bindable(port_transparent),
                },
                "launchEnv": {
                    "PROXYBOT_GATEWAY_HOST_PROGRAM": "ABSENT",
                    "PROXYBOT_SINGBOX_PROGRAM": "ABSENT",
                    "D6H_ALLOW_FAKE_ADHOC": "ABSENT",
                    "PB2_DATA_DIR": "<tmp-profile>",
                    "PROXYBOT_DATA_DIR": "<tmp-profile>",
                },
            }
            return {
                "tree": tree,
                "status": status,
                "record": record,
                "outcome": element_text(tree, "d5-gateway-last-outcome"),
                "error": gateway_error_text(tree),
                "script": script,
            }

        def launch(
            name: str,
            events: list[dict],
            at: str = "9.0",
            profile_dir: Path | None = None,
        ) -> dict:
            """Run one LaunchServices case, retrying only an RPC startup race.

            On busy CI hosts `open -W -n` can launch Rune before its bridge has
            connected. The script then has commands_submitted=0 and reports
            that the confirm action could not open because the connection is
            still pending. No Gateway command was issued and no backend side
            effect occurred, so it is safe to archive that attempt and retry.
            Assertion/content failures are never retried or weakened.
            """
            case_dir = out_dir / name
            for attempt in range(1, 4):
                try:
                    result = launch_once(name, events, at, profile_dir)
                    result["record"]["launchAttempts"] = attempt
                    if attempt > 1:
                        result["record"]["recoveredFromStartupRace"] = True
                    return result
                except GateError as error:
                    status_path = case_dir / "launch-status.json"
                    stderr_path = case_dir / "open-stderr.log"
                    status = {}
                    try:
                        status = json.loads(status_path.read_text(encoding="utf-8"))
                    except (OSError, ValueError):
                        pass
                    stderr = ""
                    try:
                        stderr = stderr_path.read_text(encoding="utf-8")
                    except OSError:
                        pass
                    startup_race = (
                        status.get("commands_submitted", 0) == 0
                        and (
                            "no element with key \"confirm-confirm\"" in stderr
                            or "当前未连接（连接中），无法打开确认" in str(status.get("last_error") or "")
                        )
                    )
                    if not startup_race or attempt == 3:
                        if startup_race:
                            raise GateError(
                                f"{name}: LaunchServices bridge startup race persisted after 3 attempts: {error}"
                            ) from error
                        raise
                    failed_dir = out_dir / f"{name}-failed-attempt-{attempt}"
                    if failed_dir.exists():
                        shutil.rmtree(failed_dir)
                    if case_dir.exists():
                        case_dir.rename(failed_dir)
                        for failed_file in failed_dir.rglob("*"):
                            if failed_file.is_file() and failed_file.suffix in {".json", ".log"}:
                                try:
                                    raw = failed_file.read_text(encoding="utf-8")
                                    failed_file.write_text(sanitize(raw, replacements), encoding="utf-8")
                                except UnicodeDecodeError:
                                    pass
                    time.sleep(1.5)
            raise GateError(f"{name}: launch retry loop exhausted")

        def nav_click(key: str, t: float) -> dict:
            return {"t": t, "type": "tap", "key": key}

        def await_mark(name: str, key: str, t: float, wait_s: int = 40) -> dict:
            return {"t": t, "type": "mark", "name": name, "key": key, "wait_s": wait_s}

        def reveal_gateway_results(t: float, dy: int = -620) -> dict:
            return {"t": t, "type": "wheel", "key": "gateway-scroll", "dy": dy}

        # 1) WireGuard RC opt-in start through the real packaged App (no host env).
        start_run = launch(
            "wireguard-start",
            [
                # Keep the later startup slack (LaunchServices race) while
                # scrolling past the full-height Wi-Fi/doctor card to reach
                # the advanced WireGuard controls below it.
                nav_click("nav-gateway", 1.2),
                reveal_gateway_results(1.7, -5000),
                reveal_gateway_results(2.2, -5000),
                nav_click("d5-gateway-start-wireguard", 2.3),
                nav_click("confirm-confirm", 2.9),
                *[reveal_gateway_results(t, -300) for t in (3.4, 4.0, 4.6, 5.2)],
                # The full-height doctor cards pushed the WireGuard controls
                # to the bottom of the page; the typed outcome renders above
                # them, so scroll back up before marking it visible.
                reveal_gateway_results(5.4, 5000),
                await_mark("wireguard-started", "d5-gateway-last-outcome", 5.6, 40),
            ],
        )
        start_text = start_run["outcome"]
        require("started:" in start_text, f"WireGuard start did not return Started: {start_text!r}")
        require(not start_run["error"], f"WireGuard start returned an error: {start_run['error']}")
        require(
            "gateway host program is not configured" not in start_text,
            "WireGuard start still reports missing host",
        )
        state = read_daemon_state(profile)
        require(isinstance(state, dict), "WireGuard daemon state.json missing after Started")
        daemon_pid = state.get("pid")
        require(isinstance(daemon_pid, int) and pid_alive(daemon_pid), "WireGuard daemon pid is not alive")
        command = process_command(daemon_pid)
        require(
            "ProxyBot.app/Contents/Resources/bin/proxybot" in command
            and "gateway wireguard-daemon" in command,
            "WireGuard daemon was not launched through the bundled App sidecar",
        )
        start_record = {
            **start_run["record"],
            "outcome": start_text,
            "daemon": daemon_summary(profile, replacements),
            "daemonCommand": sanitize(command, replacements),
            "daemonViaBundledAppSidecar": True,
            "daemonPidAliveAfterStartAppExit": pid_alive(daemon_pid),
        }
        write_json(out_dir / "wireguard-start" / "launch-services.json", start_record)

        # 2) WireGuard stop through the real packaged App; the detached daemon is
        # owned by the previous App sidecar and must stop/clean up here.
        stop_run = launch(
            "wireguard-stop",
            [
                nav_click("nav-gateway", 1.2),
                reveal_gateway_results(1.7, -5000),
                reveal_gateway_results(2.2, -5000),
                nav_click("d5-gateway-stop-wireguard", 2.3),
                nav_click("confirm-confirm", 2.9),
                *[reveal_gateway_results(t, -300) for t in (3.4, 4.0, 4.6, 5.2)],
                reveal_gateway_results(5.4, 5000),
                await_mark("wireguard-stopped", "d5-gateway-last-outcome", 5.6, 40),
            ],
        )
        stop_text = stop_run["outcome"]
        require("stopped:" in stop_text, f"WireGuard stop did not return Stopped: {stop_text!r}")
        require(not stop_run["error"], f"WireGuard stop returned an error: {stop_run['error']}")
        require("already_stopped=false" in stop_text, f"WireGuard stop was not a real stop: {stop_text!r}")
        require("gateway host program is not configured" not in stop_text, "WireGuard stop still reports missing host")
        deadline = time.time() + 8
        while time.time() < deadline and pid_alive(daemon_pid):
            time.sleep(0.2)
        require(not pid_alive(daemon_pid), "WireGuard daemon pid remained alive after Stop")
        state_after_stop = read_daemon_state(profile)
        require(state_after_stop is None, "WireGuard daemon state.json remained after Stop")
        handoff_file = profile / "gateway-handoff.json"
        require(not handoff_file.exists(), "WireGuard handoff key file remained after Stop")
        listen_port = 51820
        if isinstance(state, dict):
            raw_listen = str(state.get("listen_addr") or "")
            if ":" in raw_listen:
                listen_port = int(raw_listen.rsplit(":", 1)[1])
        deadline = time.time() + 8
        while time.time() < deadline and not udp_bindable(listen_port):
            time.sleep(0.2)
        udp_released = udp_bindable(listen_port)
        require(udp_released, f"WireGuard UDP port {listen_port} remained bound after Stop")
        stop_record = {
            **stop_run["record"],
            "outcome": stop_text,
            "stoppedDaemonPid": daemon_pid,
            "daemonPidAliveAfterStop": pid_alive(daemon_pid),
            "daemonStatePresentAfterStop": state_after_stop is not None,
            "handoffKeyFileRemovedAfterStop": not handoff_file.exists(),
            "listenPort": listen_port,
            "listenPortBindableAfterStop": udp_released,
        }
        write_json(out_dir / "wireguard-stop" / "launch-services.json", stop_record)

        # 3) SingBox Beta as non-root without external sing-box.
        singbox_run = launch(
            "singbox-start-error",
            [
                nav_click("nav-gateway", 1.2),
                reveal_gateway_results(1.7, -180),
                nav_click("d5-gateway-start-singbox", 2.3),
                nav_click("confirm-confirm", 2.9),
                await_mark("singbox-error", "toast-dismiss-1", 3.3, 30),
            ],
        )
        singbox_error = singbox_run["error"]
        require("SingBox root + sing-box" in singbox_error, singbox_error)
        require("set PROXYBOT_SINGBOX_PROGRAM" in singbox_error, singbox_error)
        require("sudo run bundled CLI gateway start" in singbox_error, singbox_error)
        require("gateway host program is not configured" not in singbox_error, singbox_error)
        require("unsupported by core" not in singbox_error, singbox_error)
        require(not singbox_run["outcome"], "SingBox non-root failure fabricated a control outcome")
        require(not pid_alive(daemon_pid), "WireGuard daemon appeared during SingBox error scenario")
        require(not Path("/tmp/proxybot-gateway/state.json").exists(), "SingBox supervisor state unexpectedly exists")
        singbox_record = {
            **singbox_run["record"],
            "error": sanitize(singbox_error, replacements),
            "noFabricatedOutcome": True,
            "singboxSupervisorStarted": False,
            "externalSingboxInstalled": external_singbox_installed(),
            "effectiveUid": os.geteuid(),
            "root": os.geteuid() == 0,
        }
        write_json(out_dir / "singbox-start-error" / "launch-services.json", singbox_record)

        # 4) WireGuard real error when the temporary profile has no peer state.
        no_peer_profile = work / "profile-no-peer"
        no_peer_profile.mkdir(mode=0o700)
        no_peer_run = launch(
            "wireguard-no-peer-error",
            [
                nav_click("nav-gateway", 1.2),
                reveal_gateway_results(1.7, -5000),
                reveal_gateway_results(2.2, -5000),
                nav_click("d5-gateway-start-wireguard", 2.3),
                nav_click("confirm-confirm", 2.9),
                await_mark("wireguard-peer-error", "toast-dismiss-1", 3.3, 30),
            ],
            profile_dir=no_peer_profile,
        )
        no_peer_error = no_peer_run["error"]
        require("WireGuard peer state not initialized" in no_peer_error, no_peer_error)
        require("add a peer in Setup" in no_peer_error, no_peer_error)
        require("bundled CLI gateway peer add" in no_peer_error, no_peer_error)
        require("gateway host program is not configured" not in no_peer_error, no_peer_error)
        require("unsupported by core" not in no_peer_error, no_peer_error)
        require(not no_peer_run["outcome"], "WireGuard no-peer failure fabricated a control outcome")
        no_peer_record = {
            **no_peer_run["record"],
            "error": sanitize(no_peer_error, replacements),
            "noFabricatedOutcome": True,
        }
        write_json(out_dir / "wireguard-no-peer-error" / "launch-services.json", no_peer_record)

        record = {
            "schemaVersion": 1,
            "task": "MIN-53",
            "artifactMode": "readonly-external" if mode == "readonly" else "local-package",
            "baseCommit": args.base_commit,
            "worktree": "<repo>/.agents/worktrees/dsh-min53-gateway-host",
            "tagString": args.tag,
            "tagOrReleaseCreated": False,
            "version": version,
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
                "packagedSidecar": sidecar_info_packaged,
                "packagedSidecarTarMode": oct(host_member_mode & 0o777),
                "desktopFile": sanitize(output(file_desktop), replacements).strip(),
                "sidecarFile": sanitize(output(file_sidecar), replacements).strip(),
            },
            "signing": {
                "unsigned": True,
                "developerIdSigned": False,
                "adHocSigned": True,
                "notarized": False,
                "stapled": False,
                "gatekeeper": False,
                "codesignVerifyReturnCode": codesign_verify.returncode,
                "codesignVerifyOutput": sanitize(output(codesign_verify), replacements).strip(),
                "codesignInspect": sanitize(inspect_text, replacements).strip(),
                "tamperedSidecarCodesignReturnCode": tampered_verify.returncode,
                "tamperedSidecarCodesignOutput": sanitize(
                    output(tampered_verify), replacements
                ).strip(),
                "claim": "ad-hoc credential-free bundle integrity only; not Developer ID/notarized/Gatekeeper",
            },
            "packagingCommands": (
                {
                    "mode": "readonly-external",
                    "inventory": "NOT CALLED",
                    "package": "NOT CALLED (read-only published artifact mode)",
                    "packageVerify": "NOT CALLED (independent read-only verification in desktop_gate_artifact.py)",
                    "communityPolicy": "desktop_community_release_policy.py verify-artifact ... PASS (read-only)",
                    "fakeMode": False,
                }
                if mode == "readonly"
                else {
                    "inventory": "desktop_release_inventory.py --require-clear --community-release-policy <policy> (community mode PASS)",
                    "packageVerify": "desktop_release_package.py verify --channel preview ... PASS",
                    "communityPolicy": "desktop_community_release_policy.py verify-artifact ... PASS",
                    "fakeMode": False,
                }
            ),
            "environment": {
                "hostArch": os.uname().machine,
                "os": os.uname().sysname + " " + os.uname().release,
                "effectiveUid": os.geteuid(),
                "root": os.geteuid() == 0,
                "externalSingboxInstalled": external_singbox_installed(),
                "temporaryProfile": True,
                "wireguardPeerStateMode": oct(peer_state_mode & 0o777),
                "profileDirMode": oct(stat.S_IMODE(profile.stat().st_mode)),
                "note": "No root, no external sing-box, no physical device; no host-profile data used.",
            },
            "appScenarios": {
                "wireguardStart": start_record,
                "wireguardStop": stop_record,
                "singboxStartError": singbox_record,
                "wireguardNoPeerError": no_peer_record,
            },
        }
        write_json(out_dir / "real-package-evidence.json", record)

        summary = [
            "MIN-53 real arm64 packaged App Gateway sidecar evidence",
            f"base commit: {args.base_commit}",
            f"tag string (not created/published): {args.tag}",
            f"archive: {archive_name}",
            f"archive sha256: {record['artifact']['archiveSha256']}",
            f"archive bytes: {record['artifact']['archiveBytes']}",
            f"sidecar manifest kind: {host_meta['kind']}",
            f"sidecar manifest sha256: {host_meta['sha256']}",
            f"sidecar manifest bytes: {host_meta['bytes']}",
            f"sidecar tar mode: {oct(host_member_mode & 0o777)}",
            (
                "read-only external published artifact mode (no package.py/inventory call); "
                "community policy verify-artifact: PASS; no fake ad-hoc mode"
                if mode == "readonly"
                else "packager verify: PASS; community policy verify-artifact: PASS; no fake ad-hoc mode"
            ),
            f"codesign --verify --deep --strict: PASS rc={codesign_verify.returncode}",
            f"codesign tampered sidecar reject: rc={tampered_verify.returncode}",
            "App launch env: PROXYBOT_GATEWAY_HOST_PROGRAM ABSENT (no host env); LaunchServices used",
            f"WireGuard Start: {sanitize(start_text, replacements)} (daemon via bundled App sidecar; error absent)",
            f"WireGuard Stop: {sanitize(stop_text, replacements)}; daemon pid alive={pid_alive(daemon_pid)}; UDP bindable={udp_released}",
            f"SingBox start (non-root, no external sing-box): {sanitize(singbox_error, replacements)}",
            f"WireGuard no-peer real error: {sanitize(no_peer_error, replacements)}",
            f"root={os.geteuid() == 0}; external sing-box={external_singbox_installed()}; no root/device claim",
        ]
        write_text(out_dir / "summary.txt", "\n".join(summary) + "\n")

        # Generate the evidence MANIFEST from the final files (exclude itself).
        files = sorted(
            path for path in out_dir.rglob("*") if path.is_file() and path.name != "MANIFEST.sha256"
        )
        lines = []
        for path in files:
            rel = path.relative_to(out_dir).as_posix()
            lines.append(f"{sha256_file(path)}  ./{rel}")
        write_text(out_dir / "MANIFEST.sha256", "\n".join(lines) + "\n")
        print(
            "MIN53_GATEWAY_SIDECAR_GATE: PASS "
            f"archive_sha256={record['artifact']['archiveSha256']} "
            f"sidecar_sha256={host_meta['sha256']} "
            f"wireguard_start=true wireguard_stop=true singbox_root_hint=true "
            f"no_env=true no_fake_adhoc=true manifest_entries={len(lines)}"
        )
        return 0
    finally:
        try:
            stop_daemon_best_effort(apps / APP_REL / "Contents/Resources/bin/proxybot", profile)
        except Exception:
            pass
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
