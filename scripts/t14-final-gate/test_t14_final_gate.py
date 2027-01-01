#!/usr/bin/env python3
"""Unit tests for the MIN-85/T14 fail-closed final gate (no host/phone side effects)."""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import t14_final_gate as gate  # noqa: E402

SERIAL = "f1a524f0"

WIFI_CLEAN_BLOCK = """\
ID: 0 SSID: "TestSSID" PROVIDER-NAME: null BSSID: null FQDN: null
IP config:
IP assignment: DHCP
Static configuration: IP address 192.168.3.235/24 Gateway 192.168.3.207  DNS servers: [ 192.168.3.1 ] Domains
Proxy settings: NONE
"""

WIFI_CONNECTIVITY = (
    "  NetworkAgentInfo{ ni{[type: WIFI[], state: CONNECTED/CONNECTED, reason: (unspecified)]} "
    "lp{{InterfaceName: wlan0 LinkAddresses: [ 192.168.3.235/24 ] "
    "DnsAddresses: [ /192.168.3.1 ] Domains: null MTU: 0 ServerAddress: /192.168.3.1 "
    "Routes: [ 192.168.3.0/24 -> 0.0.0.0 wlan0 mtu 0,0.0.0.0/0 -> 192.168.3.1 wlan0 mtu 0 ]}} "
    "nc{[ Transports: WIFI Capabilities: NOT_METERED&INTERNET&NOT_RESTRICTED&TRUSTED&NOT_VPN"
    "&VALIDATED&NOT_ROAMING&FOREGROUND SSID: \"TestSSID\" ]} }\n"
)


class FakeRunner(gate.Runner):
    def __init__(self, handler):
        self.handler = handler
        self.calls = []

    def run(self, argv, timeout=30):
        self.calls.append(list(argv))
        result = self.handler(list(argv))
        if result is None:
            return gate.Cmd(1, "", f"unhandled fake command: {argv}")
        return result


def success_handler(overrides=None):
    overrides = overrides or {}

    def handler(argv):
        if argv[0] in overrides:
            return overrides[argv[0]](argv)
        if argv[0] == "ps":
            return gate.Cmd(0, "    1 launchd /sbin/launchd\n  100 zsh -lc echo hi\n")
        if argv[0] == "lsof":
            if "-iTCP" in argv or "-iUDP" in argv:
                return gate.Cmd(
                    0,
                    "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n"
                    "rapportd 688 doug 9u IPv4 0x1 0t0 TCP *:51900 (LISTEN)\n"
                    "DeepSeek 2240 doug 24u IPv4 0x2 0t0 TCP 127.0.0.1:49153 (LISTEN)\n",
                )
            return gate.Cmd(1, "", "")
        if argv[0] == "sysctl":
            return gate.Cmd(0, "0\n")
        if argv[0] == "route":
            return gate.Cmd(0, "gateway: 192.168.3.1\ninterface: en1\n")
        if argv[0] == "ping":
            return gate.Cmd(0, "")
        if argv[0] == "curl":
            return gate.Cmd(0, "200\n")
        if argv[0] == "pfctl":
            if argv[1:] == ["-s", "info"]:
                return gate.Cmd(0, "Status: Disabled for all interfaces\n")
            if argv[1:] == ["-s", "Anchors"]:
                return gate.Cmd(0, "")
            if len(argv) >= 2 and argv[1] == "-a":
                return gate.Cmd(0, "")
            return gate.Cmd(1, "", "unexpected pfctl")
        if argv[0] == "launchctl":
            return gate.Cmd(0, "PID\tStatus\tLabel\n")
        if argv[0] == "adb":
            if len(argv) >= 2 and argv[1] == "devices":
                return gate.Cmd(0, f"List of devices attached\n{SERIAL}\tdevice usb:3-1 model:MI_9\n")
            shell = argv[4:]
            if shell == ["getprop", "ro.product.model"]:
                return gate.Cmd(0, "MI 9\n")
            if shell == ["getprop", "ro.build.version.release"]:
                return gate.Cmd(0, "11\n")
            if shell == ["settings", "get", "global", "http_proxy"]:
                return gate.Cmd(0, "null\n")
            if shell == ["settings", "get", "global", "always_on_vpn_app"]:
                return gate.Cmd(0, "null\n")
            if shell == ["cmd", "wifi", "status"]:
                return gate.Cmd(0, 'Wifi is connected to "TestSSID"\n')
            if shell == ["dumpsys", "wifi"]:
                return gate.Cmd(0, WIFI_CLEAN_BLOCK)
            if shell == ["dumpsys", "connectivity"]:
                return gate.Cmd(0, WIFI_CONNECTIVITY)
            if shell == ["ls", "-1", "/sdcard/Download"]:
                return gate.Cmd(0, "Documents\npersonal-photo.jpg\n")
            if (
                len(shell) == 8
                and shell[:6]
                == ["find", "-L", "/sdcard", "-maxdepth", "3", "-iname"]
                and shell[-1] == "-print"
            ):
                return gate.Cmd(0, "")
            return gate.Cmd(1, "", f"unhandled adb shell: {shell}")
        return None

    return handler


def write_file(path: Path, data: bytes, mode: int = 0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    os.chmod(path, mode)


def screenshot(tmp: Path, name: str, data: bytes):
    path = tmp / name
    write_file(path, data)
    return {"path": str(path), "sha256": hashlib.sha256(data).hexdigest()}


def make_env(tmp: Path, *, euid: int = 0, probe_lease: bool = True, handler=None):
    profile = tmp / "Profile"
    (profile / "rules").mkdir(parents=True)
    write_file(profile / "ca.key", b"fixture-private-key", 0o600)
    write_file(profile / "ca.pem", b"fixture-public-cert")
    write_file(profile / "history.sqlite", b"fixture-history-db")
    write_file(profile / "history.sqlite-wal", b"")
    write_file(profile / "history.sqlite-shm", b"fixture-shm")
    write_file(profile / "profile.lock", b"", 0o600)
    write_file(profile / "rules" / "rules.yaml", b"rules: []\n")
    write_file(profile / "rules" / "passthrough.txt", b"example.test\n")
    baseline = tmp / "baseline.json"
    assert gate.capture_baseline(profile, baseline, "192.168.3.207") == 0

    attestation = tmp / "attestation.json"
    attestation.write_text(
        json.dumps(
            {
                "schema": gate.ATTESTATION_SCHEMA,
                "serial": SERIAL,
                "attested_by": "owner",
                "attested_at": "2026-12-31T16:30:00+08:00",
                "owner_confirmed": True,
                "evidence_sanitized": True,
                "no_secrets_included": True,
                "user_ca": {
                    "proxybot_local_ca_before": 2,
                    "proxybot_local_ca_after": 0,
                    "unrelated_user_ca_before": 3,
                    "unrelated_user_ca_after": 3,
                    "screenshot_before": screenshot(tmp, "ca-before.png", b"before"),
                    "screenshot_after": screenshot(tmp, "ca-after.png", b"after"),
                },
                "wifi_ui": {
                    "network": "TestSSID",
                    "proxy": "none",
                    "ip_settings": "DHCP",
                    "normal_reboot_performed": True,
                    "screenshot": screenshot(tmp, "wifi.png", b"wifi"),
                },
                "browser": {
                    "opened_url": "https://example.com/",
                    "loaded_ok": True,
                    "no_proxy_password_or_warning": True,
                },
                "downloads": {
                    "proxybot_files_removed": True,
                    "screenshot": screenshot(tmp, "downloads.png", b"downloads"),
                },
            },
            ensure_ascii=False,
            indent=2,
        ),
        encoding="utf-8",
    )

    deps = tmp / "deps.json"
    deps.write_text(
        json.dumps(
            {
                "schema": gate.LEDGER_SCHEMA,
                "updated_at": "2026-12-31T17:00:00+08:00",
                "updated_by": "Codex",
                "all_required_done": True,
                "issues": {
                    issue: {"status": "Done", "evidence": "fixture", "blocks_t14": True}
                    for issue in gate.DEFAULT_REQUIRED_ISSUES
                },
            },
            indent=2,
        ),
        encoding="utf-8",
    )
    scan = tmp / "scan"
    scan.mkdir()
    launchd = tmp / "launchd"
    launchd.mkdir()
    cfg = gate.GateConfig(
        profile_dir=str(profile),
        baseline=str(baseline),
        attestation=str(attestation),
        deps=str(deps),
        serial=SERIAL,
        host_lan_ip="192.168.3.207",
        probe_lease=probe_lease,
        scan_roots=[str(scan)],
        launchd_dirs=[str(launchd)],
        gateway_state_dir=str(tmp / "gwstate"),
        gateway_lease=str(tmp / "gw.lease"),
        gateway_transition=str(tmp / "gw.transition"),
        pf_anchor_file=str(tmp / "pf.anchor"),
    )
    return SimpleNamespace(
        tmp=tmp,
        profile=profile,
        baseline=baseline,
        attestation=attestation,
        deps=deps,
        scan=scan,
        cfg=cfg,
        runner=FakeRunner(handler or success_handler()),
        euid=euid,
    )


class GateTests(unittest.TestCase):
    def test_env_full_pass(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            report = gate.Gate(env.cfg, env.runner, euid=env.euid).run()
            failed = [c for c in report["checks"] if not c["ok"]]
            self.assertEqual(failed, [], msg=json.dumps(failed, ensure_ascii=False, indent=2))
            self.assertEqual(report["overall"], "PASS")
            self.assertTrue(report["eligible_for_manual_signoff"])
            self.assertFalse(report["t14_done_by_gate"])

    def test_non_root_blocks_root_visibility(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), euid=1000)
            report = gate.Gate(env.cfg, env.runner, euid=1000).run()
            failed = {c["id"] for c in report["checks"] if not c["ok"]}
            self.assertTrue({"processes", "listeners", "pf", "launchd"} <= failed)
            self.assertEqual(report["overall"], "BLOCKED")

    def test_process_and_listener_block(self):
        def handler(argv):
            if argv[0] == "ps":
                return gate.Cmd(
                    0,
                    "    1 launchd /sbin/launchd\n 9999 proxybot_engine gateway test\n"
                    " 9998 tee /tmp/proxybot-min82/log\n",
                )
            if argv[0] == "lsof" and "-iTCP" in argv:
                return gate.Cmd(
                    0,
                    "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n"
                    "proxybot 9999 doug 15u IPv4 0x1 0t0 TCP 127.0.0.1:51762 (LISTEN)\n"
                    "node 123 doug 5u IPv4 0x2 0t0 TCP *:18388 (LISTEN)\n",
                )
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            proc = gate.Gate(env.cfg, env.runner, euid=0).check_processes()
            listeners = gate.Gate(env.cfg, env.runner, euid=0).check_listeners()
            self.assertFalse(proc.ok)
            self.assertIn("9999", " ".join(proc.blockers))
            self.assertEqual(len(proc.evidence["matched"]), 1)
            self.assertFalse(listeners.ok)
            self.assertTrue(any("51762" in b for b in listeners.blockers))
            self.assertTrue(any("18388" in b for b in listeners.blockers))

    def test_pgrep_fallback_filters_worktree_path(self):
        def handler(argv):
            if argv[0] == "ps":
                return gate.Cmd(1, "", "ps denied")
            if argv[0] == "pgrep":
                return gate.Cmd(
                    0,
                    "100 /bin/zsh -lc cd /home/user/proxybot && echo hi\n"
                    "200 /private/tmp/x/extract/proxybot start --data-dir /tmp/x\n",
                )
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            result = gate.Gate(env.cfg, env.runner, euid=0).check_processes()
            self.assertFalse(result.ok)
            self.assertEqual(len(result.evidence["matched"]), 1)
            self.assertEqual(result.evidence["matched"][0]["pid"], 200)

    def test_profile_unknown_file_and_hash_and_wal(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            (env.profile / "quic-policy").write_text("direct")
            check = gate.Gate(env.cfg, env.runner, euid=0).check_profile()
            self.assertFalse(check.ok)
            self.assertTrue(any("quic-policy" in b for b in check.blockers))
            (env.profile / "quic-policy").unlink()
            (env.profile / "history.sqlite").write_bytes(b"changed")
            check = gate.Gate(env.cfg, env.runner, euid=0).check_profile()
            self.assertFalse(check.ok)
            self.assertTrue(any("sha256 differs" in b for b in check.blockers))
            (env.profile / "history.sqlite-wal").write_bytes(b"pending")
            check = gate.Gate(env.cfg, env.runner, euid=0).check_profile()
            self.assertFalse(check.ok)
            self.assertTrue(any("history.sqlite-wal" in b for b in check.blockers))

    def test_lease_probe_detects_held_lock(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            lock = env.profile / "profile.lock"
            holder = subprocess.Popen(
                [
                    sys.executable,
                    "-c",
                    "import sys,fcntl,time\n"
                    "f=open(sys.argv[1],'r+')\n"
                    "fcntl.flock(f,fcntl.LOCK_EX)\n"
                    "print('LOCKED',flush=True)\n"
                    "time.sleep(30)\n",
                    str(lock),
                ],
                stdout=subprocess.PIPE,
                text=True,
            )
            try:
                self.assertEqual(holder.stdout.readline().strip(), "LOCKED")
                check = gate.Gate(env.cfg, env.runner, euid=0).check_lease()
                self.assertFalse(check.ok)
                self.assertTrue(any("flock probe" in b for b in check.blockers))
            finally:
                holder.terminate()
                holder.wait(timeout=5)
                if holder.stdout:
                    holder.stdout.close()

    def test_lease_probe_disabled_blocks(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), probe_lease=False)
            check = gate.Gate(env.cfg, env.runner, euid=0).check_lease()
            self.assertFalse(check.ok)
            self.assertTrue(any("UNVERIFIED" in b for b in check.blockers))

    def test_forwarding_pf_launchd(self):
        def handler(argv):
            if argv[0] == "sysctl" and argv[-1] == "net.inet.ip.forwarding":
                return gate.Cmd(0, "1\n")
            if argv[0] == "pfctl" and argv[1:] == ["-s", "info"]:
                return gate.Cmd(0, "Status: Enabled for all interfaces\n")
            if argv[0] == "pfctl" and argv[1:] == ["-s", "Anchors"]:
                return gate.Cmd(0, "com.apple/proxybot-tun\n")
            if argv[0] == "pfctl" and len(argv) >= 4 and argv[1] == "-a":
                return gate.Cmd(0, "rdr pass on en1 inet proto tcp from any to any port 80\n")
            if argv[0] == "launchctl":
                return gate.Cmd(0, "123 0 com.proxybot.gateway\n")
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            g = gate.Gate(env.cfg, env.runner, euid=0)
            self.assertFalse(g.check_forwarding().ok)
            pf = g.check_pf()
            self.assertFalse(pf.ok)
            self.assertTrue(any("anchor" in b for b in pf.blockers))
            ld = g.check_launchd()
            self.assertFalse(ld.ok)
            self.assertTrue(any("launchd job" in b for b in ld.blockers))

    def test_temp_scan_sensitive_vs_residue(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root / "proxybot-wg-r2-123" / "data" / "ca.key", b"secret", 0o600)
            write_file(root / "proxybot-wg-r2-123" / "data" / "history.sqlite", b"db")
            write_file(root / "proxybot-capture-direct-handoff-1-2.sqlite-wal", b"wal")
            write_file(root / "proxybot-store-har-window-2.sqlite", b"db")
            write_file(root / "foo.pcap", b"pcap")
            write_file(root / "proxybot-dsh-evidence" / "REPORT.md", b"sanitized report")
            cfg = gate.GateConfig(
                baseline=None,
                scan_roots=[str(root)],
                gateway_state_dir=str(root / "none-gw"),
                gateway_lease=str(root / "none-lease"),
                gateway_transition=str(root / "none-transition"),
                pf_anchor_file=str(root / "none-pf"),
                launchd_dirs=[str(root / "none-launchd")],
            )
            check = gate.Gate(cfg, FakeRunner(success_handler()), euid=0).scan_temp_roots()
            self.assertFalse(check.ok)
            sensitive_paths = " ".join(item["path"] for item in check.evidence["sensitive"])
            for needle in ("ca.key", "history.sqlite", "handoff-1-2.sqlite-wal", "har-window-2.sqlite", "foo.pcap"):
                self.assertIn(needle, sensitive_paths)
            self.assertNotIn("REPORT.md", sensitive_paths)

    def test_temp_scan_only_evidence_residue_passes(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root / "proxybot-dsh-evidence" / "REPORT.md", b"sanitized report")
            write_file(root / "com.proxybot.desktop.savedState" / "state.bin", b"state")
            cfg = gate.GateConfig(
                baseline=None,
                scan_roots=[str(root)],
                gateway_state_dir=str(root / "none-gw"),
                gateway_lease=str(root / "none-lease"),
                gateway_transition=str(root / "none-transition"),
                pf_anchor_file=str(root / "none-pf"),
                launchd_dirs=[str(root / "none-launchd")],
            )
            check = gate.Gate(cfg, FakeRunner(success_handler()), euid=0).scan_temp_roots()
            self.assertTrue(check.ok, msg=json.dumps(check.to_dict(), ensure_ascii=False))
            self.assertTrue(check.notes)
            self.assertGreater(check.evidence["residue_count"], 0)

    def test_gateway_lease_nonempty_blocks(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            lease = Path(env.cfg.gateway_lease)
            lease.write_text('{"owner":"singbox-supervisor","pid":123}')
            check = gate.Gate(env.cfg, env.runner, euid=0).check_listeners()
            self.assertFalse(check.ok)
            self.assertTrue(any("durable gateway backend lease" in b for b in check.blockers))
            lease.write_text("")
            check = gate.Gate(env.cfg, env.runner, euid=0).check_listeners()
            self.assertTrue(check.ok, msg=json.dumps(check.to_dict(), ensure_ascii=False))

    def test_phone_stale_proxy_downloads_static_and_vpn(self):
        def handler(argv):
            if argv[0] == "adb" and len(argv) >= 4 and argv[1] == "-s":
                shell = argv[4:]
                if shell == ["dumpsys", "wifi"]:
                    return gate.Cmd(
                        0,
                        WIFI_CLEAN_BLOCK + "HTTP proxy: [192.168.3.207] 18388 xl=\n",
                    )
                if shell == ["ls", "-1", "/sdcard/Download"]:
                    return gate.Cmd(
                        0, "proxybot-ca.crt\nproxybot-ca (1).crt\nproxybot-phone-mi9-ca.crt\n"
                    )
                if shell == ["dumpsys", "connectivity"]:
                    return gate.Cmd(0, WIFI_CONNECTIVITY + "  NetworkAgentInfo{ type: VPN[] }\n")
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            check = gate.Gate(env.cfg, env.runner, euid=0).check_phone()
            self.assertFalse(check.ok)
            joined = " ".join(check.blockers)
            self.assertIn("stale HTTP proxy", joined)
            self.assertIn("proxybot artifact", joined)
            self.assertIn("VPN", joined)

        def handler_static(argv):
            if argv[0] == "adb" and len(argv) >= 4 and argv[1] == "-s":
                shell = argv[4:]
                if shell == ["dumpsys", "wifi"]:
                    return gate.Cmd(0, WIFI_CLEAN_BLOCK.replace("IP assignment: DHCP", "IP assignment: STATIC"))
                if shell == ["dumpsys", "connectivity"]:
                    return gate.Cmd(
                        0,
                        WIFI_CONNECTIVITY.replace("&VALIDATED&", "&").replace(
                            "0.0.0.0/0 -> 192.168.3.1", "0.0.0.0/0 -> 192.168.3.207"
                        ),
                    )
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler_static)
            check = gate.Gate(env.cfg, env.runner, euid=0).check_phone()
            self.assertFalse(check.ok)
            joined = " ".join(check.blockers)
            self.assertIn("expected DHCP", joined)
            self.assertIn("VALIDATED", joined)
            self.assertIn("host LAN IP", joined)

    def test_phone_shared_storage_proxybot_artifacts_block(self):
        def handler(argv):
            if argv[0] == "adb" and len(argv) >= 4 and argv[1] == "-s":
                shell = argv[4:]
                if (
                    len(shell) == 8
                    and shell[:6]
                    == ["find", "-L", "/sdcard", "-maxdepth", "3", "-iname"]
                    and shell[-1] == "-print"
                    and shell[-2] == "proxybot*"
                ):
                    return gate.Cmd(
                        0,
                        "/sdcard/proxybot-mi9-window.xml\n"
                        "/sdcard/Download/proxybot-ca.crt\n",
                    )
                if (
                    len(shell) == 8
                    and shell[:6]
                    == ["find", "-L", "/sdcard", "-maxdepth", "3", "-iname"]
                    and shell[-2] == "pb-*"
                ):
                    return gate.Cmd(0, "/sdcard/pb-lite-probe-notes.txt\n")
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            check = gate.Gate(env.cfg, env.runner, euid=0).check_phone()
            self.assertFalse(check.ok)
            self.assertIn(
                "/sdcard/proxybot-mi9-window.xml",
                check.evidence["shared_storage_proxybot_files"],
            )
            self.assertIn(
                "/sdcard/pb-lite-probe-notes.txt",
                check.evidence["shared_storage_proxybot_files"],
            )
            self.assertTrue(
                any("shared storage still contains" in blocker for blocker in check.blockers)
            )

    def test_phone_host_only_never_passes(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            env.cfg.host_only = True
            check = gate.Gate(env.cfg, env.runner, euid=0).check_phone()
            self.assertFalse(check.ok)

    def test_attestation_missing_invalid_screenshot(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            env.cfg.attestation = None
            self.assertFalse(gate.Gate(env.cfg, env.runner, euid=0).check_owner_attestation().ok)
            env.cfg.attestation = str(env.attestation)
            data = json.loads(env.attestation.read_text())
            data["user_ca"]["unrelated_user_ca_after"] = 2
            data["user_ca"]["screenshot_after"]["sha256"] = "0" * 64
            env.attestation.write_text(json.dumps(data))
            check = gate.Gate(env.cfg, env.runner, euid=0).check_owner_attestation()
            self.assertFalse(check.ok)
            joined = " ".join(check.blockers)
            self.assertIn("unrelated user CA count changed", joined)
            self.assertIn("screenshot sha256 mismatch", joined)

    def test_dependencies_not_done_or_missing_evidence(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            data = json.loads(env.deps.read_text())
            data["issues"]["MIN-77"]["status"] = "In Progress"
            data["all_required_done"] = False
            env.deps.write_text(json.dumps(data))
            check = gate.Gate(env.cfg, env.runner, euid=0).check_dependencies()
            self.assertFalse(check.ok)
            self.assertTrue(any("MIN-77" in b for b in check.blockers))
            data["issues"]["MIN-77"]["status"] = "Done"
            data["issues"]["MIN-77"]["evidence"] = " "
            data["all_required_done"] = True
            env.deps.write_text(json.dumps(data))
            check = gate.Gate(env.cfg, env.runner, euid=0).check_dependencies()
            self.assertFalse(check.ok)
            self.assertTrue(any("evidence is empty" in b for b in check.blockers))

    def test_min71_parent_ledger_is_not_a_required_t14_dependency(self):
        self.assertNotIn("MIN-71", gate.DEFAULT_REQUIRED_ISSUES)
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            data = json.loads(env.deps.read_text())
            data["issues"]["MIN-71"] = {
                "status": "In Progress",
                "evidence": "master ledger closes after T14",
                "blocks_t14": False,
            }
            data["all_required_done"] = True
            env.deps.write_text(json.dumps(data))
            check = gate.Gate(env.cfg, env.runner, euid=0).check_dependencies()
            self.assertTrue(check.ok, check.blockers)
            self.assertNotIn("MIN-71", check.evidence["required_issues"])

    def test_legacy_baseline_and_ledger_cannot_require_parent_min71(self):
        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td))
            baseline = json.loads(env.baseline.read_text())
            baseline["required_issue_ids"].append("MIN-71")
            env.baseline.write_text(json.dumps(baseline))
            data = json.loads(env.deps.read_text())
            data["issues"]["MIN-71"] = {
                "status": "In Progress",
                "evidence": "master ledger closes after T14",
                "blocks_t14": True,
            }
            data["all_required_done"] = True
            env.deps.write_text(json.dumps(data))
            check = gate.Gate(env.cfg, env.runner, euid=0).check_dependencies()
            self.assertTrue(check.ok, check.blockers)
            self.assertNotIn("MIN-71", check.evidence["required_issues"])

    def test_host_network_failure(self):
        def handler(argv):
            if argv[0] == "curl" and "https://example.com" in argv[-1] and len(argv) > 4:
                return gate.Cmd(0, "500\n")
            return success_handler()(argv)

        with tempfile.TemporaryDirectory() as td:
            env = make_env(Path(td), handler=handler)
            check = gate.Gate(env.cfg, env.runner, euid=0).check_host_network()
            self.assertFalse(check.ok)
            self.assertTrue(any("returned '500'" in b for b in check.blockers))

    def test_capture_baseline_missing_file(self):
        with tempfile.TemporaryDirectory() as td:
            profile = Path(td) / "P"
            profile.mkdir()
            self.assertEqual(gate.capture_baseline(profile, Path(td) / "b.json", None), 64)


if __name__ == "__main__":
    unittest.main()
