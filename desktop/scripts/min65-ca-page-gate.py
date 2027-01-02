#!/usr/bin/env python3
"""MIN-65 real packaged arm64 App public CA HTTP gate.

Builds the real unsigned Preview package from already-built arm64 binaries
(no fake ad-hoc mode), launches the real App with LaunchServices and checks:

- ordinary launch with NO PB2_CA_PORT binds the safe default 8090 on the
  reachable LAN IPv4; GET / and GET /ca.crt work; Setup reports the same real
  canonical URL; only the public CA is served and secret paths are 404; the
  listener port is released on App exit;
- PB2_CA_PORT override binds the overridden port and Setup reports it;
- with 8090 occupied by the gate, the App stays alive but reports CA not
  listening / no URL (honest unavailable state);
- ca.key / WireGuard / handoff paths are never served and their text is not
  present in evidence.

Temporary profiles (including ca.key) are never copied to evidence and are
removed; no root/admin/CA trust/publish/main/push/Linear/tag/Release change.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INVENTORY = ROOT / ".github/scripts/desktop_release_inventory.py"
PACKAGE = ROOT / ".github/scripts/desktop_release_package.py"
COMMUNITY_POLICY = ROOT / ".github/scripts/desktop_community_release_policy.py"
POLICY = ROOT / ".github/scripts/desktop_community_release_policy.json"
DEFAULT_CA_PORT = 8090
SIDECAR_REL = "ProxyBot.app/Contents/Resources/bin/proxybot"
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


def clean_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith(("PB2_", "PROXYBOT_", "RUNE_", "D6H_"))}
    if extra:
        env.update(extra)
    return env


def sanitize(text: str, replacements: dict[str, str]) -> str:
    for old, new in sorted(replacements.items(), key=lambda item: -len(item[0])):
        if old:
            text = text.replace(old, new)
    text = re.sub(r"/private/tmp/[A-Za-z0-9._/-]+", "<tmp>/...", text)
    text = re.sub(r"/private/var/folders/[A-Za-z0-9._/-]+", "<tmp>/...", text)
    text = re.sub(r"/Users/[A-Za-z0-9._/-]+", "<home>/...", text)
    return text


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def write_json(path: Path, obj: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")


def run(cmd: list[str], *, env: dict[str, str] | None = None, timeout: int = 180, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=str(cwd or ROOT), env=env, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout, check=False)


def output(proc: subprocess.CompletedProcess[str]) -> str:
    return (proc.stdout or "") + (proc.stderr or "")


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def reachable_lan_ip() -> str:
    proc = subprocess.run(["/sbin/ifconfig"], capture_output=True, text=True, check=False)
    require(proc.returncode == 0, "ifconfig failed while selecting reachable LAN IPv4")
    candidates: list[tuple[int, str, str]] = []
    interface = ""
    for line in proc.stdout.splitlines():
        match = re.match(r"^([A-Za-z0-9_.-]+):", line)
        if match:
            interface = match.group(1)
            continue
        inet = re.search(r"\binet\s+(\d+\.\d+\.\d+\.\d+)", line)
        if not inet or not interface:
            continue
        ip = inet.group(1)
        raw = ip.split(".")
        if raw[0] not in ("10", "172", "192"):
            continue
        if raw[0] == "172" and not (16 <= int(raw[1]) <= 31):
            continue
        if interface.startswith(("lo", "utun", "awdl", "llw", "bridge", "gif", "stf", "anpi", "ap", "tun", "tap", "tailscale", "zt")):
            continue
        preference = 0 if interface.startswith(("en", "eth", "wlan")) else 1
        candidates.append((preference, interface, ip))
    require(candidates, "no reachable physical private LAN IPv4 found")
    candidates.sort()
    return candidates[0][2]


def bindable(ip: str, port: int) -> bool:
    sock = socket.socket()
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind((ip, port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def fetch(url: str, timeout: float = 2.0) -> tuple[int, dict[str, str], bytes]:
    request = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()
    except urllib.error.HTTPError as error:
        return error.code, {k.lower(): v for k, v in error.headers.items()}, error.read()


def element_text(tree: dict, key: str) -> str:
    return " ".join(
        str(el.get("text") or el.get("label") or "")
        for el in tree.get("elements") or []
        if el.get("key") == key
    )


def wait_for(predicate, timeout: float = 15.0) -> bool:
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
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--tag", default="desktop-v0.0.1-preview.6")
    parser.add_argument("--version", default="0.0.1")
    add_artifact_args(parser)
    args = parser.parse_args()
    mode = resolve_gate_mode(parser, args)
    require(re.fullmatch(r"[0-9a-f]{40}", args.base_commit) is not None, "base commit must be 40-char SHA")
    out_dir = args.output_dir.resolve()
    require(not out_dir.exists() or not any(out_dir.iterdir()), "evidence output dir must be new/empty")
    out_dir.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="min65-ca-gate-"))
    apps = work / "Applications"
    apps.mkdir()
    replacements: dict[str, str] = {}
    try:
        base_env = clean_env()
        require("D6H_ALLOW_FAKE_ADHOC" not in base_env, "gate must not run in fake adhoc mode")
        if mode == "readonly":
            try:
                readonly = prepare_readonly_artifact(
                    artifact_dir=args.artifact_dir,
                    artifact_tar=args.artifact_tar,
                    expected_tag=args.tag,
                    expected_commit=args.base_commit,
                    expected_version=args.version,
                    out_dir=out_dir,
                    work_dir=work,
                )
            except ReadOnlyArtifactError as error:
                raise GateError(str(error)) from error
            artifact = readonly.artifact_dir
            manifest = readonly.manifest
            archive = readonly.archive_path
            extracted = readonly.extracted
            policy = run([
                sys.executable, str(COMMUNITY_POLICY), "verify-artifact",
                "--artifact-dir", str(artifact), "--policy", str(POLICY),
            ], env=base_env)
            require(policy.returncode == 0 and "COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy), f"community policy failed: {output(policy)}")
        else:
            desktop = args.desktop_binary.resolve()
            sidecar = args.gateway_host_program.resolve()
            require(desktop.is_file() and sidecar.is_file(), "release binaries missing")
            artifact = work / "artifact"
            inventory = work / "inventory"
            inv = run([sys.executable, str(INVENTORY), "--output-dir", str(inventory), "--require-clear", "--community-release-policy", str(POLICY)], env=base_env)
            require(inv.returncode == 0 and "COMMUNITY_RELEASE_POLICY: PASS" in output(inv), f"inventory/community policy failed: {output(inv)}")
            require(
                args.singbox_program is not None and args.singbox_source_archive is not None,
                "local packaging requires --singbox-program and --singbox-source-archive for the bundled runtime",
            )
            singbox_source = args.singbox_program.resolve()
            source_archive = args.singbox_source_archive.resolve()
            runtime_manifest = work / "bundled-runtime.manifest.json"
            gen = run([
                sys.executable, str(ROOT / "desktop/scripts/check_bundled_runtime.py"), "generate",
                "--gateway-host-program", str(sidecar),
                "--singbox-program", str(singbox_source),
                "--output", str(runtime_manifest),
                "--desktop-version", args.version,
            ], env=base_env)
            require(gen.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in output(gen),
                    f"bundled runtime manifest generation failed: {output(gen)}")
            pkg = run([
                sys.executable, str(PACKAGE), "package", "--binary", str(desktop),
                "--gateway-host-program", str(sidecar), "--tag", args.tag, "--version", args.version,
                "--singbox-program", str(singbox_source), "--runtime-manifest", str(runtime_manifest),
                "--singbox-source-archive", str(source_archive),
                "--commit", args.base_commit, "--channel", "preview", "--output-dir", str(artifact),
                "--inventory-dir", str(inventory),
            ], env=base_env)
            require(pkg.returncode == 0 and "DESKTOP_PACKAGE_OK" in output(pkg), f"package failed: {output(pkg)}")
            verify = run([
                sys.executable, str(PACKAGE), "verify", "--artifact-dir", str(artifact),
                "--channel", "preview", "--expected-tag", args.tag, "--expected-commit", args.base_commit,
            ], env=base_env)
            require(verify.returncode == 0 and "DESKTOP_PREVIEW_VERIFY: PASS" in output(verify), f"verify failed: {output(verify)}")
            policy = run([
                sys.executable, str(COMMUNITY_POLICY), "verify-artifact", "--artifact-dir", str(artifact), "--policy", str(POLICY),
            ], env=base_env)
            require(policy.returncode == 0 and "COMMUNITY_ARTIFACT_VERIFY: PASS" in output(policy), f"community policy failed: {output(policy)}")
            manifest = json.loads((artifact / "release-manifest.json").read_text(encoding="utf-8"))
            archive = artifact / manifest["archive"]["name"]
            extracted = work / "extracted"
            extracted.mkdir()
            with tarfile.open(archive, "r:gz") as handle:
                handle.extractall(extracted, filter="data")
        source_app = extracted / "ProxyBot.app"
        installed = apps / "ProxyBot.app"
        shutil.copytree(source_app, installed, symlinks=False)
        codesign = run(["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", str(installed)], env=base_env)
        require(codesign.returncode == 0, f"codesign verify failed: {output(codesign)}")
        replacements.update({
            str(installed): "<installed-app>/ProxyBot.app",
            str(installed / "Contents/Resources/bin/proxybot"): "<bundled-sidecar>",
            str(source_app): "<extracted-app>/ProxyBot.app",
            str(work / "artifact"): "<artifact-dir>",
            str(artifact): "<artifact-dir>",
            str(work): "<tmp-work>",
            str(ROOT): "<worktree>",
            str(Path.home()): "<home>",
        })
        if mode == "readonly":
            replacements[str(readonly.archive_path)] = "<artifact-tar>"
        lan_ip = reachable_lan_ip()
        require(bindable(lan_ip, DEFAULT_CA_PORT), f"default CA port {DEFAULT_CA_PORT} is not free for the success evidence")
        replacements[lan_ip] = "<lan-ip>"

        def launch_case(name: str, *, ca_port_env: int | None, blocker: socket.socket | None, expect_available: bool) -> dict:
            case = out_dir / name
            case.mkdir(parents=True, exist_ok=True)
            profile = work / f"profile-{name}"
            profile.mkdir(mode=0o700)
            proxy_port = free_port()
            transparent_port = free_port()
            while transparent_port == proxy_port:
                transparent_port = free_port()
            snap = case / "launch.png"
            tree_path = case / "launch-tree.json"
            status_path = case / "launch-status.json"
            stdout_path = case / "open-stdout.log"
            stderr_path = case / "open-stderr.log"
            env = {
                "PB2_DATA_DIR": str(profile),
                "PB2_BIND_LOOPBACK": "1",
                "PB2_PROXY_PORT": str(proxy_port),
                "PB2_TRANSPARENT_PORT": str(transparent_port),
                "PB2_WEB_PORT": "0",
                "PB2_SPIKE_HEARTBEAT_MS": "0",
                "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
                "PB2_WORKER_EVENT_REFRESH_MS": "10",
                "PB2_INITIAL_ROUTE": "setup",
                "PB2_SPIKE_STATUS_FILE": str(status_path),
            }
            if ca_port_env is not None:
                env["PB2_CA_PORT"] = str(ca_port_env)
            open_cmd = ["/usr/bin/open", "-W", "-n", "--stdout", str(stdout_path), "--stderr", str(stderr_path),
                        *[item for key, value in env.items() for item in ("--env", f"{key}={value}")],
                        "-a", str(installed), "--args", "--snap", str(snap), "--tree", str(tree_path),
                        "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "4", "--realtime", "--settle"]
            proc = subprocess.Popen(open_cmd, cwd=str(work), env=base_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            target_port = ca_port_env if ca_port_env is not None else DEFAULT_CA_PORT
            page_bytes = cert_bytes = None
            page_headers: dict[str, str] = {}
            cert_headers: dict[str, str] = {}
            secret_status: dict[str, int] = {}
            if expect_available:
                def ready() -> bool:
                    if proc.poll() is not None:
                        return False
                    try:
                        status, _, body = fetch(f"http://{lan_ip}:{target_port}/")
                        if status == 200 and b"/ca.crt" in body:
                            return True
                    except Exception:
                        return False
                    return False
                require(wait_for(ready, 15.0), f"{name}: App CA page did not become reachable on {lan_ip}:{target_port}")
                status, page_headers, page_bytes = fetch(f"http://{lan_ip}:{target_port}/")
                require(status == 200 and b"href=\"/ca.crt\"" in page_bytes, f"{name}: GET / failed")
                status, cert_headers, cert_bytes = fetch(f"http://{lan_ip}:{target_port}/ca.crt")
                require(status == 200 and cert_bytes.startswith(b"-----BEGIN CERTIFICATE-----"), f"{name}: GET /ca.crt failed")
                require("application/x-x509-ca-cert" in cert_headers.get("content-type", ""), f"{name}: CA content type missing")
                require("attachment" in cert_headers.get("content-disposition", ""), f"{name}: CA attachment disposition missing")
                require(cert_bytes == (profile / "ca.pem").read_bytes(), f"{name}: served certificate differs from engine ca.pem")
                require(b"PRIVATE KEY" not in page_bytes and b"PRIVATE KEY" not in cert_bytes, f"{name}: private key marker in public response")
                for path in ("/ca.key", "/wireguard/peers.json", "/gateway-handoff.json", "/../ca.pem"):
                    try:
                        secret_status[path], _, body = fetch(f"http://{lan_ip}:{target_port}{path}")
                    except Exception as exc:
                        raise GateError(f"{name}: secret path request failed: {path}: {exc}")
                    require(secret_status[path] == 404, f"{name}: {path} returned {secret_status[path]}")
                    require(b"PRIVATE KEY" not in body and b"BEGIN CERTIFICATE" not in body, f"{name}: {path} leaked content")
                write_text(case / "page.html", sanitize(page_bytes.decode("utf-8", errors="replace"), replacements))
                write_text(case / "ca.crt", cert_bytes.decode("utf-8", errors="replace"))
                require("手动安装" in page_bytes.decode("utf-8", errors="replace") and "ca.key" in page_bytes.decode("utf-8", errors="replace"), f"{name}: manual install instructions missing")
            else:
                # Let the App reach its capture/Setup tree while the blocker owns the port.
                require(wait_for(lambda: proc.poll() is not None or tree_path.is_file(), 15.0), f"{name}: App did not finish/capture")
            try:
                stdout_text, stderr_text = proc.communicate(timeout=40)
            except subprocess.TimeoutExpired:
                proc.kill()
                stdout_text, stderr_text = proc.communicate()
                raise GateError(f"{name}: App/Launcher did not exit")
            require(proc.returncode == 0, f"{name}: open failed rc={proc.returncode}: {sanitize(stderr_text or stdout_text, replacements)}")
            require(snap.is_file() and snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{name}: launch.png invalid")
            require(tree_path.is_file() and status_path.is_file(), f"{name}: tree/status missing")
            tree = json.loads(tree_path.read_text(encoding="utf-8"))
            status_doc = json.loads(status_path.read_text(encoding="utf-8"))
            require(status_doc.get("backend") == "proxybot-engine" and status_doc.get("phase") == "stopped", f"{name}: App backend/cleanup mismatch")
            require(status_doc.get("quit_cleanup_count") == 1 and status_doc.get("bridge_joined") is True and status_doc.get("bridge_closed") is True, f"{name}: quit cleanup incomplete")
            ports_text = element_text(tree, "setup-ports")
            ca_text = element_text(tree, "d5-ca-summary")
            if expect_available:
                require(f"ca={target_port}" in ports_text, f"{name}: Setup does not report ca port: {ports_text}")
                require(f"page=http://{lan_ip}:{target_port}/" in ca_text, f"{name}: Setup does not report real ca page URL: {ca_text}")
                require("certificate_visible=false" in ca_text, f"{name}: Setup CA summary missing visibility state: {ca_text}")
                if ca_port_env is None:
                    require(target_port == DEFAULT_CA_PORT and f"ca={DEFAULT_CA_PORT}" in ports_text, f"{name}: default CA port not 8090")
                release_addr = (lan_ip, target_port)
                require(wait_for(lambda: bindable(*release_addr), 8.0), f"{name}: CA port not released after exit")
            else:
                require("ca=未监听" in ports_text, f"{name}: conflict did not report CA unavailable: {ports_text}")
                require(f"http://{lan_ip}:{DEFAULT_CA_PORT}" not in ca_text and "url=http://" not in ca_text, f"{name}: conflict fabricated CA URL: {ca_text}")
                require(blocker is not None, f"{name}: missing test blocker")
                release_addr = (lan_ip, DEFAULT_CA_PORT)
            write_text(tree_path, sanitize(tree_path.read_text(encoding="utf-8"), replacements))
            write_text(status_path, sanitize(status_path.read_text(encoding="utf-8"), replacements))
            write_text(stdout_path, sanitize(stdout_text or "", replacements))
            write_text(stderr_path, sanitize(stderr_text or "", replacements))
            record = {
                "passed": True,
                "launchMethod": "LaunchServices /usr/bin/open -W -n -a <temp installed ProxyBot.app> --env ... --args --realtime",
                "launchEnv": {
                    "PB2_DATA_DIR": "<tmp-profile>",
                    "PB2_CA_PORT": "ABSENT (default 8090)" if ca_port_env is None else str(ca_port_env),
                    "PB2_GATEWAY_CA_PORT": "not used (only PB2_CA_PORT is supported)",
                    "PROXYBOT_GATEWAY_HOST_PROGRAM": "ABSENT",
                    "D6H_ALLOW_FAKE_ADHOC": "ABSENT",
                },
                "defaultCaPort": DEFAULT_CA_PORT,
                "expectedPort": target_port,
                "setupPorts": sanitize(ports_text, replacements),
                "setupCaSummary": sanitize(ca_text, replacements),
                "openReturnCode": proc.returncode,
                "treeWarnings": tree.get("warnings") or [],
                "status": {k: status_doc.get(k) for k in ("backend", "phase", "route", "bridge_joined", "tasks_stopped", "bridge_closed", "quit_cleanup_count")},
                "caPageServed": expect_available,
                "caCertServed": expect_available,
                "secretPaths": secret_status,
                "certEqualsEngineCaPem": expect_available,
                "portBindableAfterExit": True if expect_available else None,
                "conflictBlockerStillHeldPort": (not bindable(lan_ip, DEFAULT_CA_PORT)) if not expect_available else None,
                "profileCaKeyPresent": (profile / "ca.key").is_file(),
                "profileCaKeyCopiedToEvidence": False,
                "caPublicCertificateSha256": hashlib.sha256((profile / "ca.pem").read_bytes()).hexdigest() if (profile / "ca.pem").is_file() else None,
            }
            write_json(case / "launch-services.json", record)
            return record

        results = {}
        results["default8090"] = launch_case("default-8090", ca_port_env=None, blocker=None, expect_available=True)
        override_port = free_port()
        while override_port == DEFAULT_CA_PORT:
            override_port = free_port()
        results["overridePort"] = launch_case("override-port", ca_port_env=override_port, blocker=None, expect_available=True)
        blocker = socket.socket()
        blocker.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        blocker.bind((lan_ip, DEFAULT_CA_PORT))
        blocker.listen(1)
        try:
            results["conflict8090"] = launch_case("conflict-8090", ca_port_env=None, blocker=blocker, expect_available=False)
        finally:
            blocker.close()
        require(wait_for(lambda: bindable(lan_ip, DEFAULT_CA_PORT), 5.0), "default CA port was not released after removing conflict blocker")
        results["conflict8090"]["portBindableAfterBlockerReleased"] = True
        record = {
            "schemaVersion": 1,
            "task": "MIN-65",
            "artifactMode": "readonly-external" if mode == "readonly" else "local-package",
            "baseCommit": args.base_commit,
            "worktree": "<repo>/.agents/worktrees/dsh-min65-ca-http",
            "tagString": args.tag,
            "tagOrReleaseCreated": False,
            "artifact": {
                "archiveName": manifest["archive"]["name"],
                "archiveBytes": archive.stat().st_size,
                "archiveSha256": sha256_file(archive),
                "manifestFileCount": len(manifest["files"]),
                "sidecarSha256": manifest["bundle"]["gatewayHostProgram"]["sha256"],
            },
            "signing": {"adHocSigned": True, "developerIdSigned": False, "notarized": False, "gatekeeper": False},
            "environment": {
                "hostArch": os.uname().machine,
                "os": os.uname().sysname + " " + os.uname().release,
                "effectiveUid": os.geteuid(),
                "root": os.geteuid() == 0,
                "lanIp": "<lan-ip>",
                "defaultCaPort": DEFAULT_CA_PORT,
                "temporaryProfiles": True,
                "profileCaKeyNeverCopied": True,
            },
            "scenarios": results,
            "uncovered": [
                "Physical phone CA page/QR visit and manual CA trust are MIN-66/68 acceptance, not claimed here.",
                "No root/admin/TUN/pf or Wi-Fi gateway start/stop claim.",
                "No iOS/Android/iOS trust/pinning behavior claim; no release publication.",
            ],
        }
        write_json(out_dir / "real-ca-page-evidence.json", record)
        summary = [
            "MIN-65 real packaged arm64 Desktop public CA HTTP evidence",
            f"base commit: {args.base_commit}",
            f"tag string (NOT created/published): {args.tag}",
            f"archive: {manifest['archive']['name']}",
            f"archive sha256: {record['artifact']['archiveSha256']}",
            f"sidecar sha256: {record['artifact']['sidecarSha256']}",
            (
                "read-only external published artifact mode (no package.py/inventory call); "
                "community policy/codesign: PASS; no fake ad-hoc mode"
                if mode == "readonly"
                else "packager verify/community policy/codesign: PASS; no fake ad-hoc mode"
            ),
            f"default CA port (no PB2_CA_PORT env): {DEFAULT_CA_PORT}; GET / and /ca.crt succeeded on <lan-ip>:{DEFAULT_CA_PORT}; Setup reported real url/page; secret paths 404; port released after exit",
            f"PB2_CA_PORT override: {override_port}; served and Setup reported it; port released",
            f"8090 conflict: App stayed alive/clean, Setup reported ca=未监听 and no CA URL; blocker held port; released after blocker close",
            "served certificate equals engine temp-profile ca.pem; ca.key/peer/handoff paths never served; temporary ca.key never copied to evidence",
            "no root/TUN/pf/SingBox/physical-phone/signing/release/main/push/Linear/tag/Release change",
        ]
        write_text(out_dir / "summary.txt", "\n".join(summary) + "\n")
        print("MIN65_CA_PAGE_GATE: PASS default_ca_port=8090 override=true conflict_unavailable=true secret_paths=false port_release=true")
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
