#!/usr/bin/env python3
"""MIN-85 / FULLTEST-T14 final host + Xiaomi 9 recovery gate (fail-closed, read-only).

This gate never changes host or phone state. It only collects read-only
evidence and returns PASS only when every mandatory check is positively
verified. Any missing tool, missing permission, missing attestation or
uncertain output is a blocker (FAIL), never a silent skip.

The default run is read-only. The only non-read action is a non-blocking
advisory `flock` probe on the formal profile lock (acquired and released
immediately, no file content written) to prove the OS lease is free. Pass
`--no-probe-lease` to disable even that probe.

Exit codes:
  0  every mandatory check passed (still only "eligible for manual signoff";
     the gate never marks MIN-85 Done by itself)
  2  BLOCKED: one or more fail-closed checks did not pass
  64 usage / capture-baseline error
"""

from __future__ import annotations

import argparse
import dataclasses
import datetime as dt
import fcntl
import hashlib
import json
import os
import re
import stat
import subprocess
import sys
from pathlib import Path
from typing import Any, Iterable, Optional

REPORT_SCHEMA = "t14-final-gate-report/v1"
BASELINE_SCHEMA = "t14-formal-profile-baseline/v1"
ATTESTATION_SCHEMA = "t14-owner-attestation/v1"
LEDGER_SCHEMA = "t14-dependency-ledger/v1"

DEFAULT_PROFILE = Path.home() / "Library/Application Support/ProxyBot"
DEFAULT_TMP_ROOTS = [Path("/private/tmp")]
_tmpdir = os.environ.get("TMPDIR")
if _tmpdir:
    DEFAULT_TMP_ROOTS.append(Path(_tmpdir))

# Ports used by ProxyBot test matrices (defaults + isolated test ranges).
FORBIDDEN_TCP_PORTS = {
    8088, 8089, 8090, 8899,
    18088, 18089, 18090, 18899,
    18188, 18189, 18190,
    18288, 18289, 18290, 19899,
    18388, 18389, 18390,
    18488, 18489, 18490,
    18588, 18589, 18590,
}
FORBIDDEN_UDP_PORTS = {51820}

GATEWAY_STATE_DIR = Path("/tmp/proxybot-gateway")
GATEWAY_LEASE = Path("/tmp/proxybot-gateway-backend.lease")
GATEWAY_TRANSITION = Path("/tmp/proxybot-gateway-backend.transition")
PF_ANCHOR_FILE = Path("/etc/pf.anchors/com.proxybot")
PF_ANCHORS = (
    "com.apple/proxybot",
    "com.apple/proxybot-nat",
    "com.apple/proxybot-rdr",
    "com.apple/proxybot-tun",
)

PROFILE_REQUIRED_FILES = (
    "ca.key",
    "ca.pem",
    "history.sqlite",
    "rules/rules.yaml",
    "rules/passthrough.txt",
)
PROFILE_EMPTY_FILES = ("history.sqlite-wal", "profile.lock")
PROFILE_EPHEMERAL_FILES = ("history.sqlite-shm",)
PROFILE_ABSENT_PATHS = (
    "gateway-handoff.json",
    "profile.json",
    "quic-policy",
    "captures",
)
DEFAULT_REQUIRED_ISSUES = (
    "MIN-68",
    "MIN-77",
    "MIN-78",
    "MIN-81",
    "MIN-82",
    "MIN-84",
    "MIN-86",
)
PARENT_LEDGER_ISSUES = frozenset({"MIN-71"})

FORBIDDEN_PROCESS_NAMES = {
    "sing-box",
    "wg-quick",
    "wireguard-go",
    "wireguard",
    "cargo",
    "rustc",
}
SENSITIVE_FILE_NAMES = {
    "ca.key",
    "history.sqlite",
    "history.sqlite-wal",
    "history.sqlite-shm",
    "peers.json",
    "gateway-handoff.json",
    "handoff.json",
    "state.json",
    "daemon.log",
}
SENSITIVE_SUFFIXES = (
    ".key",
    ".pcap",
    ".pcapng",
    ".har",
    ".sqlite",
    ".sqlite3",
    ".db",
    ".sqlite-wal",
    ".sqlite-shm",
)


@dataclasses.dataclass
class Cmd:
    rc: int
    out: str = ""
    err: str = ""


class Runner:
    """Command runner abstraction so unit tests can inject deterministic outputs."""

    def run(self, argv: list[str], timeout: int = 30) -> Cmd:
        try:
            proc = subprocess.run(
                argv,
                capture_output=True,
                text=True,
                timeout=timeout,
                errors="replace",
            )
            return Cmd(proc.returncode, proc.stdout or "", proc.stderr or "")
        except FileNotFoundError:
            return Cmd(127, "", f"command not found: {argv[0]}")
        except subprocess.TimeoutExpired:
            return Cmd(124, "", f"timeout: {' '.join(argv[:3])}")
        except OSError as error:
            return Cmd(126, "", f"os error: {error}")


@dataclasses.dataclass
class Check:
    id: str
    ok: bool
    summary: str
    blockers: list[str] = dataclasses.field(default_factory=list)
    notes: list[str] = dataclasses.field(default_factory=list)
    evidence: dict[str, Any] = dataclasses.field(default_factory=dict)
    remediation: str = ""
    root_required: bool = False

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "ok": self.ok,
            "summary": self.summary,
            "blockers": self.blockers,
            "notes": self.notes,
            "evidence": self.evidence,
            "remediation": self.remediation,
            "root_required": self.root_required,
        }


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def file_mode(path: Path) -> str:
    return format(stat.S_IMODE(path.stat().st_mode), "04o")


def parse_iso8601(value: str) -> bool:
    if not isinstance(value, str) or not value.strip():
        return False
    candidate = value.strip()
    if candidate.endswith("Z"):
        candidate = candidate[:-1] + "+00:00"
    try:
        dt.datetime.fromisoformat(candidate)
    except ValueError:
        return False
    return True


def detect_lan_ip(runner: Runner) -> Optional[str]:
    route = runner.run(["route", "-n", "get", "default"])
    if route.rc != 0:
        return None
    iface = re.search(r"interface:\s*(\S+)", route.out)
    if not iface:
        return None
    addr = runner.run(["ipconfig", "getifaddr", iface.group(1)])
    if addr.rc != 0:
        return None
    value = addr.out.strip()
    return value or None


class Gate:
    def __init__(
        self,
        cfg: "GateConfig",
        runner: Optional[Runner] = None,
        euid: Optional[int] = None,
        now: Optional[dt.datetime] = None,
    ) -> None:
        self.cfg = cfg
        self.runner = runner or Runner()
        self.euid = os.geteuid() if euid is None else euid
        self.now = now or dt.datetime.now().astimezone()
        self.baseline: Optional[dict[str, Any]] = None
        self.baseline_error: Optional[str] = None
        if cfg.baseline:
            self.baseline, self.baseline_error = self._load_json(Path(cfg.baseline))

    @staticmethod
    def _load_json(path: Path) -> tuple[Optional[dict[str, Any]], Optional[str]]:
        try:
            with path.open("r", encoding="utf-8") as handle:
                data = json.load(handle)
        except FileNotFoundError:
            return None, f"file not found: {path}"
        except (OSError, json.JSONDecodeError) as error:
            return None, f"cannot read JSON {path}: {error}"
        if not isinstance(data, dict):
            return None, f"JSON root is not an object: {path}"
        return data, None

    @property
    def host_lan_ip(self) -> Optional[str]:
        if self.cfg.host_lan_ip:
            return self.cfg.host_lan_ip
        if self.baseline and isinstance(self.baseline.get("host_lan_ip"), str):
            return self.baseline["host_lan_ip"]
        return None

    @property
    def required_issue_ids(self) -> list[str]:
        if self.baseline and isinstance(self.baseline.get("required_issue_ids"), list):
            return [
                str(item)
                for item in self.baseline["required_issue_ids"]
                if str(item) not in PARENT_LEDGER_ISSUES
            ]
        return list(DEFAULT_REQUIRED_ISSUES)

    # ------------------------------------------------------------------ checks

    def check_processes(self) -> Check:
        res = self.runner.run(["ps", "-axo", "pid=,ucomm=,args="])
        source = "ps"
        rows: list[tuple[int, str, str]] = []
        if res.rc == 0:
            for line in res.out.splitlines():
                parts = line.strip().split(None, 2)
                if len(parts) < 2 or not parts[0].isdigit():
                    continue
                pid = int(parts[0])
                ucomm = parts[1]
                args = parts[2] if len(parts) > 2 else ""
                rows.append((pid, ucomm, args))
        else:
            source = "pgrep-fallback"
            res = self.runner.run(
                ["pgrep", "-fl", "proxybot|sing-box|wireguard|wg-quick|cargo|rustc"]
            )
            if res.rc not in (0, 1):
                return Check(
                    "processes",
                    False,
                    "cannot enumerate processes",
                    blockers=[f"ps failed ({res.err.strip()}); pgrep failed ({res.err.strip()})"],
                    remediation="Install working ps/pgrep and re-run as root.",
                    root_required=True,
                )
            for line in res.out.splitlines():
                parts = line.strip().split(None, 2)
                if len(parts) < 2 or not parts[0].isdigit():
                    continue
                pid = int(parts[0])
                ucomm = Path(parts[1]).name
                args = parts[2] if len(parts) > 2 else ""
                rows.append((pid, ucomm, args))

        blockers: list[str] = []
        matched: list[dict[str, Any]] = []
        self_pid = os.getpid()
        for pid, ucomm, args in rows:
            if pid == self_pid:
                continue
            name = Path(ucomm).name.lower()
            argv0 = args.split()[0] if args.strip() else ""
            argv0_name = Path(argv0).name.lower()
            names = {name, argv0_name}
            reason = None
            if any("proxybot" in item for item in names):
                reason = "ProxyBot runtime/test process"
            elif names & FORBIDDEN_PROCESS_NAMES:
                reason = "Gateway/sing-box/WireGuard or build process"
            elif "ProxyBot.app/Contents/MacOS/" in args:
                reason = "ProxyBot.app process"
            if reason:
                snippet = args[:160]
                entry = {
                    "pid": pid,
                    "name": ucomm,
                    "reason": reason,
                    "args": snippet,
                }
                matched.append(entry)
                blockers.append(f"pid {pid} {ucomm}: {reason}")
        if not blockers and self.euid != 0:
            blockers.append(
                "UNVERIFIED: non-root run cannot see root-owned ProxyBot/Gateway processes"
            )
        remediation = (
            "Wait for all other execution lines to finish, stop test processes "
            "normally, then re-run the final gate as root."
        )
        return Check(
            "processes",
            not blockers,
            f"no forbidden test/build processes ({len(matched)} matched; source={source})",
            blockers=blockers,
            evidence={"source": source, "matched": matched},
            remediation=remediation,
            root_required=True,
        )

    @staticmethod
    def _parse_lsof(text: str) -> list[dict[str, Any]]:
        rows: list[dict[str, Any]] = []
        for line in text.splitlines():
            if not line or line.startswith("COMMAND"):
                continue
            parts = line.split()
            if len(parts) < 9:
                continue
            command = parts[0]
            pid = int(parts[1]) if parts[1].isdigit() else -1
            name = " ".join(parts[8:])
            port_matches = re.findall(r":(\d+)(?=\s|$|\(|\))", name)
            port = int(port_matches[-1]) if port_matches else None
            rows.append({"command": command, "pid": pid, "name": name, "port": port})
        return rows

    @staticmethod
    def _is_forbidden_listener(row: dict[str, Any], protocol: str) -> bool:
        command = row["command"].lower()
        if command.startswith("proxybot") or command.startswith("sing-box"):
            return True
        if command.startswith("wireguard") or command.startswith("wg-"):
            return True
        port = row.get("port")
        if protocol == "tcp" and port in FORBIDDEN_TCP_PORTS:
            return True
        if protocol == "udp" and port in FORBIDDEN_UDP_PORTS:
            return True
        return False

    def check_listeners(self) -> Check:
        blockers: list[str] = []
        evidence: dict[str, Any] = {}
        for protocol, argv in (
            ("tcp", ["lsof", "-nP", "-iTCP", "-sTCP:LISTEN"]),
            ("udp", ["lsof", "-nP", "-iUDP"]),
        ):
            res = self.runner.run(argv)
            if res.rc not in (0, 1):
                blockers.append(f"cannot enumerate {protocol.upper()} listeners: {res.err.strip()}")
                continue
            rows = self._parse_lsof(res.out)
            evidence[f"{protocol}_listeners"] = rows
            for row in rows:
                if self._is_forbidden_listener(row, protocol):
                    blockers.append(
                        f"{protocol.upper()} listener {row['command']} pid={row['pid']} "
                        f"name={row['name']}"
                    )
        anchor_file = Path(self.cfg.pf_anchor_file)
        state_dir = Path(self.cfg.gateway_state_dir)
        lease_path = Path(self.cfg.gateway_lease)
        transition_path = Path(self.cfg.gateway_transition)
        if anchor_file.exists() or anchor_file.is_symlink():
            blockers.append(f"pf anchor file still present: {anchor_file}")
        if state_dir.exists() or state_dir.is_symlink():
            blockers.append(f"gateway state/log directory still present: {state_dir}")
        lease_exists = lease_path.exists() or lease_path.is_symlink()
        evidence["gateway_lease_exists"] = lease_exists
        if lease_exists:
            try:
                size = lease_path.stat().st_size
            except OSError as error:
                size = -1
                blockers.append(f"cannot stat gateway lease {lease_path}: {error}")
            evidence["gateway_lease_bytes"] = size
            if size != 0:
                blockers.append(
                    f"durable gateway backend lease record present ({size} bytes; "
                    "active or stale owner)"
                )
            holders = self.runner.run(["lsof", "-t", str(lease_path)])
            if holders.rc == 0 and holders.out.strip():
                blockers.append(
                    f"gateway backend lease held by pid(s): {holders.out.strip()}"
                )
            elif holders.rc not in (0, 1):
                blockers.append(f"cannot inspect gateway lease holders: {holders.err.strip()}")
        transition_exists = transition_path.exists() or transition_path.is_symlink()
        evidence["gateway_transition_exists"] = transition_exists
        if transition_exists:
            holders = self.runner.run(["lsof", "-t", str(transition_path)])
            if holders.rc == 0 and holders.out.strip():
                blockers.append(
                    f"gateway transition gate held by pid(s): {holders.out.strip()}"
                )
            elif holders.rc not in (0, 1):
                blockers.append(f"cannot inspect transition gate holders: {holders.err.strip()}")
        if self.euid != 0:
            blockers.append(
                "UNVERIFIED: non-root lsof cannot see root-owned listeners (sing-box/TUN/root proxy)"
            )
        return Check(
            "listeners",
            not blockers,
            "no test listeners/ports, no gateway state/lease/pf-anchor residue",
            blockers=blockers,
            notes=[
                "forbidden TCP ports: " + ",".join(str(p) for p in sorted(FORBIDDEN_TCP_PORTS)),
                "forbidden UDP ports: " + ",".join(str(p) for p in sorted(FORBIDDEN_UDP_PORTS)),
                "any listener owned by a proxybot/sing-box/wireguard process is forbidden on any port",
            ],
            evidence=evidence,
            remediation=(
                "Let the owning execution line stop its own processes normally; do not "
                "kill other lines' processes from T14. Flush/remove only T14-owned residue "
                "after all lines finish. Re-run as root."
            ),
            root_required=True,
        )

    def check_lease(self) -> Check:
        lock = Path(self.cfg.profile_dir) / "profile.lock"
        blockers: list[str] = []
        evidence: dict[str, Any] = {"lock_path": str(lock)}
        if not lock.exists() or lock.is_symlink():
            return Check(
                "profile_lease",
                False,
                "formal profile.lock missing or symlink",
                blockers=[f"missing regular lock file: {lock}"],
                remediation="Verify profile_dir; never delete/recreate profile.lock while in use.",
            )
        holders = self.runner.run(["lsof", "-t", str(lock)])
        if holders.rc == 0 and holders.out.strip():
            blockers.append(f"formal profile.lock held by pid(s): {holders.out.strip()}")
        elif holders.rc not in (0, 1):
            blockers.append(f"cannot inspect profile.lock holders: {holders.err.strip()}")
        evidence["lsof_holders"] = holders.out.strip()
        if self.cfg.probe_lease:
            try:
                fd = os.open(lock, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
            except OSError as error:
                blockers.append(f"cannot open profile.lock for advisory probe: {error}")
            else:
                try:
                    try:
                        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    except BlockingIOError:
                        blockers.append("formal profile OS lease is held (flock probe failed)")
                    except OSError as error:
                        blockers.append(f"flock probe failed: {error}")
                    else:
                        fcntl.flock(fd, fcntl.LOCK_UN)
                        evidence["flock_probe"] = "free"
                finally:
                    os.close(fd)
        else:
            blockers.append(
                "UNVERIFIED: OS flock probe disabled (--no-probe-lease); final signoff requires it"
            )
        return Check(
            "profile_lease",
            not blockers,
            "formal profile lease is released",
            blockers=blockers,
            evidence=evidence,
            remediation=(
                "Stop the owning ProxyBot process normally; do not delete profile.lock. "
                "Final signoff requires the default non-blocking flock probe."
            ),
        )

    def check_forwarding(self) -> Check:
        blockers: list[str] = []
        values: dict[str, str] = {}
        for key in ("net.inet.ip.forwarding", "net.inet6.ip6.forwarding"):
            res = self.runner.run(["sysctl", "-n", key])
            value = res.out.strip()
            values[key] = value
            if res.rc != 0:
                blockers.append(f"cannot read {key}: {res.err.strip()}")
            elif value != "0":
                blockers.append(f"{key}={value} (expected 0)")
        return Check(
            "forwarding",
            not blockers,
            "IPv4 and IPv6 forwarding restored to 0",
            blockers=blockers,
            evidence=values,
            remediation="Restore forwarding after all Gateway tests finish; do not edit during active tests.",
        )

    def check_pf(self) -> Check:
        blockers: list[str] = []
        evidence: dict[str, Any] = {}
        if self.euid != 0:
            return Check(
                "pf",
                False,
                "pf state UNVERIFIED without root",
                blockers=[
                    "UNVERIFIED: /dev/pf is not readable without root; cannot prove "
                    "ProxyBot pf anchors are unloaded"
                ],
                evidence={"euid": self.euid},
                remediation="Run the final gate as root (`sudo -n` or interactive sudo) after all tests end.",
                root_required=True,
            )
        info = self.runner.run(["pfctl", "-s", "info"])
        if info.rc != 0:
            blockers.append(f"pfctl -s info failed: {info.err.strip()}")
        else:
            status_line = next(
                (line.strip() for line in info.out.splitlines() if line.strip().startswith("Status:")),
                "",
            )
            evidence["pf_status"] = status_line
            if not status_line:
                blockers.append("pfctl -s info had no Status line")
        anchors = self.runner.run(["pfctl", "-s", "Anchors"])
        if anchors.rc != 0:
            blockers.append(f"pfctl -s Anchors failed: {anchors.err.strip()}")
        else:
            listed = [line.strip() for line in anchors.out.splitlines() if "proxybot" in line.lower()]
            evidence["anchor_list_proxybot"] = listed
            if listed:
                blockers.append(f"ProxyBot anchors still listed: {listed}")
        loaded: dict[str, str] = {}
        for anchor in PF_ANCHORS:
            res = self.runner.run(["pfctl", "-a", anchor, "-sr"])
            text = res.out.strip()
            loaded[anchor] = text
            if res.rc != 0:
                blockers.append(f"pfctl -a {anchor} -sr failed: {res.err.strip()}")
            elif text:
                blockers.append(f"pf anchor {anchor} still has rules ({len(text.splitlines())} lines)")
        evidence["anchor_rules"] = {k: v for k, v in loaded.items() if v}
        anchor_file = Path(self.cfg.pf_anchor_file)
        state_dir = Path(self.cfg.gateway_state_dir)
        if anchor_file.exists() or anchor_file.is_symlink():
            blockers.append(f"pf anchor file still present: {anchor_file}")
        evidence["anchor_file_exists"] = anchor_file.exists()
        if state_dir.exists() or state_dir.is_symlink():
            blockers.append(f"gateway state dir still present: {state_dir}")
        evidence["gateway_state_dir_exists"] = state_dir.exists()
        return Check(
            "pf",
            not blockers,
            "pf readable and no ProxyBot anchor/rules/file loaded",
            blockers=blockers,
            evidence=evidence,
            remediation="Run `proxybot gateway stop`/normal recovery as root; flush only ProxyBot anchors.",
            root_required=True,
        )

    def check_launchd(self) -> Check:
        blockers: list[str] = []
        evidence: dict[str, Any] = {}
        res = self.runner.run(["launchctl", "list"])
        if res.rc != 0:
            blockers.append(f"launchctl list failed: {res.err.strip()}")
        else:
            hits = [
                line.strip()
                for line in res.out.splitlines()
                if "proxybot" in line.lower()
            ]
            evidence["launchctl_proxybot_jobs"] = hits
            if hits:
                blockers.append(f"ProxyBot launchd job still loaded: {hits}")
        plist_hits: list[str] = []
        patterns = [Path(item) for item in self.cfg.launchd_dirs]
        for directory in patterns:
            try:
                entries = sorted(directory.glob("*proxybot*"))
            except OSError as error:
                blockers.append(f"cannot list {directory}: {error}")
                continue
            for entry in entries:
                plist_hits.append(str(entry))
        evidence["plist_files"] = plist_hits
        if plist_hits:
            blockers.append(f"ProxyBot launchd plist present: {plist_hits}")
        if self.euid != 0:
            blockers.append(
                "UNVERIFIED: non-root launchctl list cannot prove system LaunchDaemon state"
            )
        return Check(
            "launchd",
            not blockers,
            "no ProxyBot launchd job/plist",
            blockers=blockers,
            evidence=evidence,
            remediation="Unload ONLY test-installed ProxyBot jobs/plists; verify system domain as root.",
            root_required=True,
        )

    def check_profile(self) -> Check:
        blockers: list[str] = []
        notes: list[str] = []
        evidence: dict[str, Any] = {}
        if not self.cfg.baseline:
            return Check(
                "formal_profile",
                False,
                "profile baseline not provided",
                blockers=[
                    "missing --baseline (capture a trusted pre-test baseline with "
                    "`--capture-baseline` into a local non-repo path)"
                ],
                remediation="Capture/reuse the trusted pre-test formal profile baseline.",
            )
        if self.baseline_error or not self.baseline:
            return Check(
                "formal_profile",
                False,
                "profile baseline unreadable",
                blockers=[self.baseline_error or "unknown baseline error"],
                remediation="Provide a valid baseline JSON.",
            )
        baseline = self.baseline
        if baseline.get("schema") != BASELINE_SCHEMA:
            blockers.append(f"baseline schema must be {BASELINE_SCHEMA}")
        required = baseline.get("required_files")
        if not isinstance(required, dict) or not required:
            blockers.append("baseline required_files missing/empty")
            required = {}
        empty_files = set(baseline.get("empty_files", []))
        ephemeral = set(baseline.get("ephemeral_files", []))
        absent_paths = list(baseline.get("absent_paths", []))
        profile_dir = Path(self.cfg.profile_dir)
        evidence["profile_dir"] = str(profile_dir)
        if not profile_dir.is_dir() or profile_dir.is_symlink():
            return Check(
                "formal_profile",
                False,
                "formal profile directory missing or symlink",
                blockers=[f"not a regular directory: {profile_dir}"],
                remediation="Verify the formal profile path; never recreate user profile.",
            )
        files_seen: list[str] = []
        symlinks: list[str] = []
        try:
            for root, dirs, files in os.walk(profile_dir, followlinks=False):
                dirs.sort()
                files.sort()
                root_path = Path(root)
                for name in list(dirs):
                    candidate = root_path / name
                    if candidate.is_symlink():
                        symlinks.append(str(candidate.relative_to(profile_dir)))
                for name in files:
                    candidate = root_path / name
                    rel = candidate.relative_to(profile_dir).as_posix()
                    files_seen.append(rel)
                    if candidate.is_symlink():
                        symlinks.append(rel)
        except OSError as error:
            return Check(
                "formal_profile",
                False,
                "cannot walk formal profile",
                blockers=[f"os.walk failed: {error}"],
                remediation="Re-run with permission to read the formal profile directory.",
            )
        if symlinks:
            blockers.append(f"unexpected symlink(s) in profile: {symlinks}")
        expected_hashes: dict[str, Any] = {}
        for rel in sorted(required):
            spec = required.get(rel)
            path = profile_dir / rel
            if not path.is_file() or path.is_symlink():
                blockers.append(f"required profile file missing: {rel}")
                continue
            actual_bytes = path.stat().st_size
            actual_sha = sha256_file(path)
            actual_mode = file_mode(path)
            expected_sha = str(spec.get("sha256", "")).lower() if isinstance(spec, dict) else ""
            if not re.fullmatch(r"[0-9a-f]{64}", expected_sha):
                blockers.append(f"baseline hash for {rel} is a placeholder/invalid")
            if isinstance(spec, dict) and spec.get("bytes") != actual_bytes:
                blockers.append(
                    f"profile {rel} bytes {actual_bytes} != baseline {spec.get('bytes')}"
                )
            if expected_sha and actual_sha != expected_sha:
                blockers.append(f"profile {rel} sha256 differs from baseline")
            expected_mode = str(spec.get("mode", "")) if isinstance(spec, dict) else ""
            if expected_mode and actual_mode != expected_mode:
                blockers.append(f"profile {rel} mode {actual_mode} != baseline {expected_mode}")
            expected_hashes[rel] = {
                "bytes": actual_bytes,
                "sha256": actual_sha,
                "mode": actual_mode,
                "matches_baseline": bool(
                    expected_sha and actual_sha == expected_sha
                    and isinstance(spec, dict) and spec.get("bytes") == actual_bytes
                ),
            }
        evidence["required_files"] = expected_hashes
        allowed = set(required) | empty_files | ephemeral
        unknown = [rel for rel in files_seen if rel not in allowed]
        evidence["unexpected_files"] = unknown
        if unknown:
            blockers.append(f"unexpected file(s) in formal profile not in baseline: {unknown}")
        for rel in sorted(empty_files):
            path = profile_dir / rel
            if path.exists():
                if not path.is_file() or path.is_symlink():
                    blockers.append(f"empty_file expected regular file: {rel}")
                elif path.stat().st_size != 0:
                    blockers.append(
                        f"{rel} is {path.stat().st_size} bytes (must be 0; no pending SQLite/WAL state)"
                    )
        for rel in ephemeral:
            path = profile_dir / rel
            if path.exists() and path.is_symlink():
                blockers.append(f"ephemeral file is a symlink: {rel}")
        for rel in absent_paths:
            path = profile_dir / rel
            if path.exists() or path.is_symlink():
                blockers.append(f"profile path must be absent/residual: {rel}")
        notes.append(
            "ephemeral runtime sidecars allowed but never hash-pinned: "
            + ", ".join(sorted(ephemeral))
        )
        if not blockers:
            notes.append(
                "history.sqlite-shm mtime may change on read-only SQLite access; "
                "contents of required files match the pinned baseline"
            )
        return Check(
            "formal_profile",
            not blockers,
            "formal profile required hashes/modes match baseline; no unexpected recovery/test residue",
            blockers=blockers,
            notes=notes,
            evidence=evidence,
            remediation=(
                "Never delete/rebuild the user's profile. Resolve only known test residue "
                "(e.g. root-owned quic-policy written by a root Gateway test) with explicit "
                "owner/root approval; record any disposition in the final report."
            ),
        )

    def scan_temp_roots(self) -> Check:
        roots = [Path(item) for item in self.cfg.scan_roots]
        sensitive: list[dict[str, Any]] = []
        residue: list[dict[str, Any]] = []
        errors: list[str] = []
        scanned = 0
        max_entries = self.cfg.max_scan_entries

        def classify_file(path: Path, rel_parts: tuple[str, ...]) -> Optional[str]:
            name = path.name.lower()
            suffix = path.suffix.lower()
            test_ns = (
                any(
                    ("proxybot" in part.lower())
                    or ("pb-" in part.lower())
                    or ("probe" in part.lower())
                    for part in rel_parts
                )
                or "com.proxybot" in name
            )
            if not test_ns:
                if name in {"ca.key", "history.sqlite"} or suffix in {
                    ".pcap", ".pcapng", ".har", ".key",
                }:
                    return "sensitive"
                return None
            if (
                name in SENSITIVE_FILE_NAMES
                or suffix in SENSITIVE_SUFFIXES
                or any(
                    token in name
                    for token in ("secret", "credential", "handoff", "private-key", "peer-key")
                )
            ):
                return "sensitive"
            if name.endswith(".handoff.json") or name.endswith(".handoff"):
                return "sensitive"
            return "residue"

        def walk(directory: Path, rel_prefix: tuple[str, ...], depth: int) -> None:
            nonlocal scanned
            if depth > 7:
                errors.append(f"scan depth limit exceeded at {directory}")
                return
            try:
                iterator = sorted(os.scandir(directory), key=lambda e: e.name)
            except FileNotFoundError:
                return
            except OSError as error:
                errors.append(f"cannot scan directory {directory}: {error}")
                return
            for entry in iterator:
                scanned += 1
                if scanned > max_entries:
                    errors.append(f"scan entry limit {max_entries} exceeded")
                    return
                path = Path(entry.path)
                rel_parts = rel_prefix + (entry.name,)
                info = {
                    "path": str(path),
                    "kind": "symlink" if entry.is_symlink() else (
                        "dir" if entry.is_dir(follow_symlinks=False) else "file"
                    ),
                }
                try:
                    st = entry.stat(follow_symlinks=False)
                    info["bytes"] = st.st_size
                    info["mtime"] = dt.datetime.fromtimestamp(
                        st.st_mtime, tz=dt.timezone.utc
                    ).isoformat()
                except OSError:
                    pass
                test_ns = (
                    any(
                        ("proxybot" in part.lower())
                        or ("pb-" in part.lower())
                        or ("probe" in part.lower())
                        for part in rel_parts
                    )
                    or ("com.proxybot" in entry.name.lower())
                )
                if entry.is_dir(follow_symlinks=False):
                    # Only descend into proxybot/test-probe namespaces.
                    # Walking unrelated macOS per-app TemporaryItems dirs is
                    # noisy, privacy-invasive and often TCC-denied by design.
                    if test_ns:
                        residue.append(info)
                        walk(path, rel_parts, depth + 1)
                elif entry.is_symlink():
                    if test_ns:
                        residue.append(info)
                elif depth == 0 or test_ns:
                    kind = classify_file(path, rel_parts)
                    if kind == "sensitive":
                        sensitive.append(info)
                    elif kind == "residue":
                        residue.append(info)

        for root in roots:
            if not root.exists():
                continue
            walk(root, (), 0)
            if errors and any("limit" in err for err in errors):
                break
        blockers: list[str] = []
        if errors:
            blockers.extend(f"UNVERIFIED temp scan: {err}" for err in errors)
        if sensitive:
            blockers.append(
                f"{len(sensitive)} sensitive proxybot temp artifact(s) present "
                "(e.g. ca.key, raw SQLite, HAR/pcap, handoff/secret)"
            )
        evidence = {
            "scan_roots": [str(item) for item in roots],
            "scanned_entries": scanned,
            "sensitive": sensitive[:100],
            "residue": residue[:100],
            "residue_count": len(residue),
        }
        notes = []
        if residue:
            notes.append(
                "non-sensitive proxybot temp residue still present (logs/reports/savedState/"
                "empty dirs); review before signoff but it is not a secret blocker"
            )
        return Check(
            "temp_sensitive",
            not blockers,
            "no sensitive ca.key/raw SQLite/HAR/pcap/secret/handoff artifacts in temp roots",
            blockers=blockers,
            notes=notes,
            evidence=evidence,
            remediation=(
                "Do NOT delete active execution lines' artifacts from T14. After all lines "
                "finish, the owning line deletes only its known temp profile/data-dir "
                "(including ca.key/history/peers/handoff), and T14 re-scans. Never copy "
                "secrets into evidence; sanitize and recompute MANIFEST."
            ),
        )

    def check_host_network(self) -> Check:
        blockers: list[str] = []
        notes: list[str] = []
        evidence: dict[str, Any] = {}
        route = self.runner.run(["route", "-n", "get", "default"])
        gateway = None
        if route.rc != 0:
            blockers.append(f"cannot read default route: {route.err.strip()}")
        else:
            match = re.search(r"gateway:\s*([0-9.]+)", route.out)
            iface = re.search(r"interface:\s*(\S+)", route.out)
            gateway = match.group(1) if match else None
            evidence["default_gateway"] = gateway
            evidence["default_interface"] = iface.group(1) if iface else None
            if not gateway:
                blockers.append("default route has no IPv4 gateway")
        host_ip = self.host_lan_ip
        evidence["host_lan_ip"] = host_ip
        if gateway and host_ip and gateway == host_ip:
            blockers.append(f"default gateway equals host LAN IP ({host_ip}); host routing suspicious")
        if gateway:
            ping = self.runner.run(["ping", "-c", "1", "-W", "2000", gateway])
            notes.append(f"ping gateway {gateway}: rc={ping.rc} (informational; ICMP may be filtered)")
        for scheme in ("http", "https"):
            res = self.runner.run(
                [
                    "curl", "-sS", "-o", "/dev/null", "-w", "%{http_code}",
                    "--max-time", "20", "--noproxy", "*",
                    f"{scheme}://example.com",
                ],
                timeout=30,
            )
            code = res.out.strip()
            evidence[f"host_{scheme}_example_com"] = code
            if res.rc != 0:
                blockers.append(f"host {scheme}://example.com failed: {res.err.strip()}")
            elif code != "200":
                blockers.append(f"host {scheme}://example.com returned {code!r} (expected 200)")
        return Check(
            "host_network",
            not blockers,
            "Mac resolves/reaches default gateway and example.com HTTP/HTTPS",
            blockers=blockers,
            notes=notes,
            evidence=evidence,
            remediation="Restore normal host networking before signoff; retry after tests stop.",
        )

    # ------------------------------------------------------------- phone checks

    def _adb(self, serial: str, args: list[str], timeout: int = 25) -> Cmd:
        return self.runner.run([self.cfg.adb, "-s", serial, *args], timeout=timeout)

    def check_phone(self) -> Check:
        if self.cfg.host_only:
            return Check(
                "phone_state",
                False,
                "phone checks skipped (--host-only)",
                blockers=["--host-only is a preflight mode, not a final signoff"],
                remediation="Run without --host-only with the Xiaomi 9 serial attached.",
            )
        serial = self.cfg.serial
        blockers: list[str] = []
        notes: list[str] = []
        evidence: dict[str, Any] = {"serial": serial}
        devices = self.runner.run([self.cfg.adb, "devices", "-l"])
        if devices.rc != 0:
            return Check(
                "phone_state",
                False,
                "adb unavailable",
                blockers=[f"adb devices failed: {devices.err.strip()}"],
                remediation="Connect the Xiaomi 9 (f1a524f0) and ensure adb works; do not use ADB to modify network/trust.",
            )
        connected = any(
            re.match(rf"^{re.escape(serial)}\s+device\b", line.strip())
            for line in devices.out.splitlines()
        )
        if not connected:
            return Check(
                "phone_state",
                False,
                f"device {serial} not attached/authorized",
                blockers=[f"adb device {serial} not in 'device' state"],
                remediation="Attach the target Xiaomi 9 and authorize USB debugging; retry.",
            )
        model = self._adb(serial, ["shell", "getprop", "ro.product.model"])
        release = self._adb(serial, ["shell", "getprop", "ro.build.version.release"])
        evidence["model"] = model.out.strip()
        evidence["android_release"] = release.out.strip()
        proxy = self._adb(serial, ["shell", "settings", "get", "global", "http_proxy"])
        global_proxy = proxy.out.strip()
        evidence["global_http_proxy"] = global_proxy
        if proxy.rc != 0:
            blockers.append(f"cannot read global http_proxy: {proxy.err.strip()}")
        elif global_proxy not in {"null", ":0", ""}:
            blockers.append(f"global http_proxy is not off: {global_proxy!r}")
        vpn_app = self._adb(serial, ["shell", "settings", "get", "global", "always_on_vpn_app"])
        evidence["always_on_vpn_app"] = vpn_app.out.strip()
        if vpn_app.rc != 0:
            blockers.append(f"cannot read always_on_vpn_app: {vpn_app.err.strip()}")
        elif vpn_app.out.strip() not in {"null", ""}:
            blockers.append(f"always-on VPN app set: {vpn_app.out.strip()}")
        wifi_status = self._adb(serial, ["shell", "cmd", "wifi", "status"])
        ssid_match = re.search(r'Wifi is connected to "([^"]+)"', wifi_status.out)
        ssid = ssid_match.group(1) if ssid_match else None
        evidence["connected_ssid"] = ssid
        if not ssid:
            blockers.append("Wi-Fi is not connected (cmd wifi status)")

        wifi = self._adb(serial, ["shell", "dumpsys", "wifi"], timeout=40)
        if wifi.rc != 0:
            blockers.append(f"dumpsys wifi failed: {wifi.err.strip()}")
        else:
            if ssid:
                block = find_wifi_config_block(wifi.out, ssid)
                if block is None:
                    blockers.append(f"cannot find saved Wi-Fi config block for SSID {ssid!r}")
                else:
                    evidence["wifi_ip_assignment"] = _line_value(block, "IP assignment:")
                    evidence["wifi_proxy_settings"] = _line_value(block, "Proxy settings:")
                    static_line = _line_value(block, "Static configuration:")
                    evidence["wifi_static_configuration_declared"] = bool(static_line)
                    if evidence["wifi_ip_assignment"] != "DHCP":
                        blockers.append(
                            f"Wi-Fi IP assignment is {evidence['wifi_ip_assignment']!r}, expected DHCP"
                        )
                    if evidence["wifi_proxy_settings"] != "NONE":
                        blockers.append(
                            f"Wi-Fi proxy settings is {evidence['wifi_proxy_settings']!r}, expected NONE"
                        )
                    stale_http = _line_value(block, "HTTP proxy:")
                    if stale_http:
                        evidence["stale_http_proxy_field"] = stale_http
                        blockers.append(
                            "Wi-Fi configuration still contains stale HTTP proxy field "
                            f"({stale_http}); use standard UI/reboot to clear and re-verify"
                        )
                    if static_line and host_lan_ip_in(static_line, self.host_lan_ip):
                        notes.append(
                            "inactive saved Static configuration still mentions host LAN IP; "
                            "IP assignment is DHCP so it is not applied; owner should confirm "
                            "IP settings UI shows DHCP/automatic"
                        )
        connectivity = self._adb(serial, ["shell", "dumpsys", "connectivity"], timeout=40)
        if connectivity.rc != 0:
            blockers.append(f"dumpsys connectivity failed: {connectivity.err.strip()}")
        else:
            agent = find_connected_wifi_agent(connectivity.out)
            if agent is None:
                blockers.append("no CONNECTED WIFI NetworkAgentInfo (or VPN agent present)")
            else:
                caps_ok, cap_reason = wifi_agent_health(agent)
                evidence["wifi_capabilities_ok"] = caps_ok
                if not caps_ok:
                    blockers.append(cap_reason)
                gw = _extract_default_route_gateway(agent)
                dns = _extract_dns_addresses(agent)
                evidence["active_default_gateway"] = gw
                evidence["active_dns"] = dns
                if gw is None:
                    blockers.append("active WIFI LinkProperties has no default route gateway")
                elif self.host_lan_ip and gw == self.host_lan_ip:
                    blockers.append(
                        f"active Wi-Fi default gateway still points to host LAN IP {gw}"
                    )
                server = _extract_server_address(agent)
                evidence["dhcp_server_address"] = server
                if gw and server and gw != server:
                    blockers.append(
                        f"active default gateway {gw} differs from DHCP serverAddress {server}"
                    )
                if self.host_lan_ip and dns and self.host_lan_ip in dns:
                    blockers.append(f"active DNS still points to host LAN IP: {dns}")
                if "HttpProxy" in agent:
                    blockers.append("active WIFI LinkProperties still contains HttpProxy")
            if re.search(r"type:\s*VPN", connectivity.out):
                blockers.append("active VPN NetworkAgentInfo present")
            if re.search(r"Transports:\s*VPN", connectivity.out):
                blockers.append("active VPN transport present")
            notes.append(
                "user CA store is not readable via ADB without root; CA count must be "
                "verified by the owner through standard UI (see owner_attestation)"
            )
        downloads = self._adb(serial, ["shell", "ls", "-1", "/sdcard/Download"])
        if downloads.rc != 0:
            blockers.append(f"cannot list /sdcard/Download: {downloads.err.strip()}")
        else:
            proxybot_files = [
                line.strip()
                for line in downloads.out.splitlines()
                if line.strip() and "proxybot" in line.lower()
            ]
            evidence["download_proxybot_files"] = proxybot_files
            if proxybot_files:
                blockers.append(
                    f"/sdcard/Download still contains proxybot artifact(s): {proxybot_files}"
                )
        shared_storage_files: list[str] = []
        for pattern in ("proxybot*", "pb-*"):
            shared_scan = self._adb(
                serial,
                ["shell", "find", "-L", "/sdcard", "-maxdepth", "3", "-iname", pattern, "-print"],
                timeout=40,
            )
            if shared_scan.rc != 0:
                blockers.append(
                    f"cannot scan shared storage for {pattern!r}: {shared_scan.err.strip()}"
                )
                continue
            shared_storage_files.extend(
                line.strip() for line in shared_scan.out.splitlines() if line.strip()
            )
        evidence["shared_storage_proxybot_files"] = sorted(set(shared_storage_files))
        if shared_storage_files:
            blockers.append(
                "shared storage still contains proxybot/pb test artifact(s): "
                f"{sorted(set(shared_storage_files))}"
            )
        return Check(
            "phone_state",
            not blockers,
            "Xiaomi 9 proxy off, DHCP/auto active, no VPN, Wi-Fi validated, no proxybot shared-storage artifacts",
            blockers=blockers,
            notes=notes,
            evidence=evidence,
            remediation=(
                "Use ONLY standard phone UI or normal reboot to restore Wi-Fi proxy=off / "
                "IP=DHCP / VPN off and delete proxybot/pb test artifacts from shared storage. "
                "Do not use ADB/root to "
                "modify network or trust. Owner must repeat normal reboot if stale proxy cache "
                "remains, then re-run the gate."
            ),
        )

    def check_owner_attestation(self) -> Check:
        blockers: list[str] = []
        notes: list[str] = []
        evidence: dict[str, Any] = {}
        if not self.cfg.attestation:
            return Check(
                "owner_attestation",
                False,
                "owner standard-UI attestation missing",
                blockers=[
                    "missing --attestation: user CA removal, Wi-Fi UI restore, browser load "
                    "and screenshot hashes require owner attestation"
                ],
                remediation="Owner performs the standard UI steps, fills the template, and signs it.",
            )
        path = Path(self.cfg.attestation)
        data, error = self._load_json(path)
        if error or not data:
            return Check(
                "owner_attestation",
                False,
                "owner attestation unreadable",
                blockers=[error or "unknown error"],
                remediation="Provide a valid attestation JSON.",
            )
        evidence["attestation_path"] = str(path)
        evidence["attestation_sha256"] = sha256_file(path)
        if data.get("schema") != ATTESTATION_SCHEMA:
            blockers.append(f"attestation schema must be {ATTESTATION_SCHEMA}")
        if str(data.get("serial", "")) != self.cfg.serial:
            blockers.append(
                f"attestation serial {data.get('serial')!r} != expected {self.cfg.serial!r}"
            )
        if not isinstance(data.get("attested_by"), str) or not data["attested_by"].strip():
            blockers.append("attested_by is required")
        if not parse_iso8601(data.get("attested_at", "")):
            blockers.append("attested_at must be ISO8601")
        if data.get("owner_confirmed") is not True:
            blockers.append("owner_confirmed must be true")
        if data.get("evidence_sanitized") is not True:
            blockers.append("evidence_sanitized must be true")
        if data.get("no_secrets_included") is not True:
            blockers.append("no_secrets_included must be true")

        def require_screenshot(obj: Any, label: str) -> None:
            if not isinstance(obj, dict):
                blockers.append(f"{label}: screenshot object missing")
                return
            raw_path = obj.get("path")
            raw_sha = obj.get("sha256")
            if not isinstance(raw_path, str) or not raw_path:
                blockers.append(f"{label}: screenshot path missing")
                return
            shot = Path(raw_path)
            if not shot.is_absolute():
                blockers.append(f"{label}: screenshot path must be absolute")
                return
            if not shot.is_file():
                blockers.append(f"{label}: screenshot file not found: {shot}")
                return
            actual = sha256_file(shot)
            if not isinstance(raw_sha, str) or actual != raw_sha.lower():
                blockers.append(f"{label}: screenshot sha256 mismatch")
                return
            evidence[label] = {"path": raw_path, "sha256": actual}

        user_ca = data.get("user_ca")
        if not isinstance(user_ca, dict):
            blockers.append("user_ca section missing")
        else:
            before = user_ca.get("proxybot_local_ca_before")
            after = user_ca.get("proxybot_local_ca_after")
            if not isinstance(after, int) or after != 0:
                blockers.append("user_ca.proxybot_local_ca_after must be 0")
            if not isinstance(before, int) or before < 0:
                blockers.append("user_ca.proxybot_local_ca_before must be >= 0 integer")
            elif isinstance(after, int) and before < after:
                blockers.append("user_ca.before < after is inconsistent")
            ub = user_ca.get("unrelated_user_ca_before")
            ua = user_ca.get("unrelated_user_ca_after")
            if not isinstance(ub, int) or not isinstance(ua, int) or ub < 0 or ua < 0:
                blockers.append("user_ca unrelated counts must be non-negative integers")
            elif ub != ua:
                blockers.append(
                    f"unrelated user CA count changed: before={ub} after={ua} (must be unchanged)"
                )
            require_screenshot(user_ca.get("screenshot_before"), "user_ca.before_screenshot")
            require_screenshot(user_ca.get("screenshot_after"), "user_ca.after_screenshot")

        wifi_ui = data.get("wifi_ui")
        if not isinstance(wifi_ui, dict):
            blockers.append("wifi_ui section missing")
        else:
            if str(wifi_ui.get("proxy", "")).lower() not in {"none", "off"}:
                blockers.append("wifi_ui.proxy must be 'none'")
            if str(wifi_ui.get("ip_settings", "")).upper() != "DHCP":
                blockers.append("wifi_ui.ip_settings must be 'DHCP'")
            if not isinstance(wifi_ui.get("normal_reboot_performed"), bool):
                blockers.append("wifi_ui.normal_reboot_performed must be boolean")
            require_screenshot(wifi_ui.get("screenshot"), "wifi_ui.screenshot")

        browser = data.get("browser")
        if not isinstance(browser, dict):
            blockers.append("browser section missing")
        else:
            url = str(browser.get("opened_url", ""))
            if "example.com" not in url or not url.startswith(("http://", "https://")):
                blockers.append("browser.opened_url must be example.com HTTP/HTTPS URL")
            if browser.get("loaded_ok") is not True:
                blockers.append("browser.loaded_ok must be true")
            if browser.get("no_proxy_password_or_warning") is not True:
                blockers.append("browser.no_proxy_password_or_warning must be true")

        downloads = data.get("downloads")
        if not isinstance(downloads, dict):
            blockers.append("downloads section missing")
        else:
            if downloads.get("proxybot_files_removed") is not True:
                blockers.append("downloads.proxybot_files_removed must be true")
            require_screenshot(downloads.get("screenshot"), "downloads.screenshot")

        notes.append(
            "gate verifies attestation schema, counts and screenshot hashes only; it "
            "cannot verify screenshot content. Do not include PIN, unrelated cert details, "
            "secrets, cookies or private traffic."
        )
        return Check(
            "owner_attestation",
            not blockers,
            "owner standard-UI attestation complete and screenshot hashes verified",
            blockers=blockers,
            notes=notes,
            evidence=evidence,
            remediation=(
                "Owner performs CA removal (ProxyBot Local CA entries only), Wi-Fi "
                "proxy=off/IP=DHCP, browser example.com load and screenshots; then re-attest. "
                "Never automate BiometricPrompt/PIN."
            ),
        )

    def check_dependencies(self) -> Check:
        blockers: list[str] = []
        evidence: dict[str, Any] = {}
        if not self.cfg.deps:
            return Check(
                "dependencies",
                False,
                "dependency ledger missing",
                blockers=["missing --deps ledger (MIN-71 final dependency ledger)"],
                remediation="Codex/owner updates the dependency ledger after all predecessors are Done.",
            )
        path = Path(self.cfg.deps)
        data, error = self._load_json(path)
        if error or not data:
            return Check(
                "dependencies",
                False,
                "dependency ledger unreadable",
                blockers=[error or "unknown error"],
                remediation="Provide a valid dependency ledger JSON.",
            )
        if data.get("schema") != LEDGER_SCHEMA:
            blockers.append(f"ledger schema must be {LEDGER_SCHEMA}")
        if not isinstance(data.get("updated_by"), str) or not data["updated_by"].strip():
            blockers.append("ledger updated_by is required")
        if not parse_iso8601(data.get("updated_at", "")):
            blockers.append("ledger updated_at must be ISO8601")
        issues = data.get("issues")
        if not isinstance(issues, dict):
            blockers.append("ledger issues mapping missing")
            issues = {}
        required = sorted(
            (
                set(self.required_issue_ids)
                | {
                    key
                    for key, value in issues.items()
                    if isinstance(value, dict) and value.get("blocks_t14") is True
                }
            )
            - PARENT_LEDGER_ISSUES
        )
        statuses: dict[str, str] = {}
        for issue_id in required:
            entry = issues.get(issue_id)
            if not isinstance(entry, dict):
                blockers.append(f"ledger missing required issue {issue_id}")
                statuses[issue_id] = "MISSING"
                continue
            status = str(entry.get("status", "")).strip()
            statuses[issue_id] = status or "UNKNOWN"
            if status != "Done":
                blockers.append(f"{issue_id} status is {statuses[issue_id]!r}, not Done")
            if status == "Done" and not str(entry.get("evidence", "")).strip():
                blockers.append(f"{issue_id} is Done but ledger evidence is empty")
        if data.get("all_required_done") is not True:
            blockers.append("ledger all_required_done must be true only after all required issues are Done")
        else:
            computed_all_done = all(status == "Done" for status in statuses.values()) and bool(statuses)
            if not computed_all_done:
                blockers.append("ledger claims all_required_done=true but statuses disagree")
        evidence["required_issues"] = statuses
        return Check(
            "dependencies",
            not blockers,
            "all MIN-71/T14 predecessor issues recorded Done with evidence",
            blockers=blockers,
            notes=[
                "gate verifies the ledger snapshot only; Linear status remains authoritative. "
                "Do not mark MIN-85 Done from the gate alone."
            ],
            evidence=evidence,
            remediation=(
                "All physical/privileged tests and their prerequisites must finish; Codex "
                "updates MIN-71/T14 dependency ledger with Done + evidence; then re-run."
            ),
        )

    # ------------------------------------------------------------------- report

    def run(self) -> dict[str, Any]:
        checks = [
            self.check_processes(),
            self.check_listeners(),
            self.check_lease(),
            self.check_forwarding(),
            self.check_pf(),
            self.check_launchd(),
            self.check_profile(),
            self.scan_temp_roots(),
            self.check_host_network(),
            self.check_phone(),
            self.check_owner_attestation(),
            self.check_dependencies(),
        ]
        ok = all(item.ok for item in checks)
        report = {
            "schema": REPORT_SCHEMA,
            "generated_at": self.now.isoformat(),
            "euid": self.euid,
            "read_only": True,
            "overall": "PASS" if ok else "BLOCKED",
            "eligible_for_manual_signoff": ok,
            "t14_done_by_gate": False,
            "checks": [item.to_dict() for item in checks],
            "signoff_rule": (
                "MIN-85/T14 may be marked Done only after overall=PASS, owner standard-UI "
                "attestation is complete, every MIN-71/T14 predecessor is Done, and a "
                "separate final report + sanitized MANIFEST is written and reviewed. "
                "This gate never modifies Linear or signs off by itself."
            ),
        }
        return report


def _line_value(text: str, prefix: str) -> Optional[str]:
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith(prefix):
            return stripped[len(prefix):].strip()
    return None


def host_lan_ip_in(text: str, host_lan_ip: Optional[str]) -> bool:
    return bool(host_lan_ip and re.search(rf"(?<![0-9.]){re.escape(host_lan_ip)}(?![0-9.])", text))


def find_wifi_config_block(dumpsys: str, ssid: str) -> Optional[str]:
    lines = dumpsys.splitlines()
    pattern = re.compile(r'SSID:\s*"' + re.escape(ssid) + r'"')
    for index, line in enumerate(lines):
        if not pattern.search(line):
            continue
        candidate = lines[index:index + 45]
        joined = "\n".join(candidate)
        if "IP assignment:" in joined and "Proxy settings:" in joined:
            return joined
    return None


def find_connected_wifi_agent(connectivity: str) -> Optional[str]:
    for line in connectivity.splitlines():
        if "NetworkAgentInfo{" not in line:
            continue
        if not re.search(r"type:\s*WIFI\[\]", line):
            continue
        if "state: CONNECTED/CONNECTED" not in line:
            continue
        return line
    return None


def wifi_agent_health(agent: str) -> tuple[bool, str]:
    bad: list[str] = []
    if not re.search(r"[& ]VALIDATED[& ]", agent):
        bad.append("WIFI capabilities are not VALIDATED")
    if "NOT_VPN" not in agent:
        bad.append("WIFI capabilities missing NOT_VPN")
    return not bad, "; ".join(bad)


def _extract_default_route_gateway(agent: str) -> Optional[str]:
    match = re.search(r"0\.0\.0\.0/0\s*->\s*([0-9.]+)", agent)
    return match.group(1) if match else None


def _extract_dns_addresses(agent: str) -> list[str]:
    match = re.search(r"DnsAddresses:\s*\[([^\]]*)\]", agent)
    if not match:
        return []
    return re.findall(r"[0-9]+(?:\.[0-9]+){3}", match.group(1))


def _extract_server_address(agent: str) -> Optional[str]:
    match = re.search(r"ServerAddress:\s*/?([0-9]+(?:\.[0-9]+){3})", agent)
    return match.group(1) if match else None


@dataclasses.dataclass
class GateConfig:
    profile_dir: str = str(DEFAULT_PROFILE)
    baseline: Optional[str] = None
    attestation: Optional[str] = None
    deps: Optional[str] = None
    serial: str = "f1a524f0"
    host_lan_ip: Optional[str] = None
    host_only: bool = False
    probe_lease: bool = True
    adb: str = "adb"
    scan_roots: list[str] = dataclasses.field(
        default_factory=lambda: [str(path) for path in DEFAULT_TMP_ROOTS]
    )
    max_scan_entries: int = 20000
    gateway_state_dir: str = str(GATEWAY_STATE_DIR)
    gateway_lease: str = str(GATEWAY_LEASE)
    gateway_transition: str = str(GATEWAY_TRANSITION)
    pf_anchor_file: str = str(PF_ANCHOR_FILE)
    launchd_dirs: list[str] = dataclasses.field(
        default_factory=lambda: [
            str(Path.home() / "Library/LaunchAgents"),
            "/Library/LaunchAgents",
            "/Library/LaunchDaemons",
        ]
    )


def capture_baseline(profile_dir: Path, out_path: Path, host_lan_ip: Optional[str]) -> int:
    if not profile_dir.is_dir() or profile_dir.is_symlink():
        print(f"capture-baseline: not a regular profile dir: {profile_dir}", file=sys.stderr)
        return 64
    required: dict[str, Any] = {}
    for rel in PROFILE_REQUIRED_FILES:
        path = profile_dir / rel
        if not path.is_file() or path.is_symlink():
            print(f"capture-baseline: missing required file: {path}", file=sys.stderr)
            return 64
        required[rel] = {
            "bytes": path.stat().st_size,
            "sha256": sha256_file(path),
            "mode": file_mode(path),
        }
    payload = {
        "schema": BASELINE_SCHEMA,
        "captured_at": dt.datetime.now().astimezone().isoformat(),
        "captured_by": "operator (must be before final tests / trusted pre-test state)",
        "profile_dir": str(profile_dir),
        "host_lan_ip": host_lan_ip,
        "required_files": required,
        "empty_files": list(PROFILE_EMPTY_FILES),
        "ephemeral_files": list(PROFILE_EPHEMERAL_FILES),
        "absent_paths": list(PROFILE_ABSENT_PATHS),
        "required_issue_ids": list(DEFAULT_REQUIRED_ISSUES),
        "warning": (
            "Contains hashes of user-local CA/history metadata. Store outside the "
            "repository and never commit secrets or this baseline."
        ),
    }
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8") as handle:
        json.dump(payload, handle, indent=2, ensure_ascii=False)
        handle.write("\n")
    try:
        os.chmod(out_path, 0o600)
    except OSError:
        pass
    print(f"wrote baseline: {out_path} (keep local; do not commit)")
    return 0


def print_report(report: dict[str, Any]) -> None:
    print(f"T14_FINAL_GATE: {report['overall']}")
    print(
        f"generated_at={report['generated_at']} euid={report['euid']} "
        f"eligible_for_manual_signoff={report['eligible_for_manual_signoff']} "
        f"t14_done_by_gate={report['t14_done_by_gate']}"
    )
    for check in report["checks"]:
        marker = "PASS" if check["ok"] else "FAIL"
        print(f"[{marker}] {check['id']}: {check['summary']}")
        for blocker in check["blockers"]:
            print(f"    - {blocker}")
        for note in check["notes"]:
            print(f"    note: {note}")
    blockers = sum(1 for check in report["checks"] if not check["ok"])
    print(
        f"BLOCKERS={blockers} "
        "-> never write 'cleaned/signed off' or mark MIN-85 Done unless every check is PASS"
    )


def parse_args(argv: Optional[list[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="MIN-85/T14 fail-closed read-only final recovery gate"
    )
    parser.add_argument("--profile-dir", default=str(DEFAULT_PROFILE))
    parser.add_argument("--baseline", help="trusted pre-test formal profile baseline JSON (local, not committed)")
    parser.add_argument("--attestation", help="owner standard-UI attestation JSON")
    parser.add_argument("--deps", help="MIN-71/T14 dependency ledger JSON")
    parser.add_argument("--serial", default="f1a524f0")
    parser.add_argument("--host-lan-ip")
    parser.add_argument("--host-only", action="store_true", help="preflight only: skip phone checks (never signoff)")
    parser.add_argument("--no-probe-lease", action="store_true", help="disable non-blocking flock probe")
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--scan-root", action="append", dest="scan_roots")
    parser.add_argument("--max-scan-entries", type=int, default=20000)
    parser.add_argument("--json-out", help="write full JSON report to this path")
    parser.add_argument("--capture-baseline", help="one-shot: write trusted pre-test baseline JSON to OUT and exit")
    parser.add_argument("--print-json", action="store_true")
    return parser.parse_args(argv)


def main(argv: Optional[list[str]] = None) -> int:
    args = parse_args(argv)
    if args.capture_baseline:
        return capture_baseline(
            Path(args.profile_dir), Path(args.capture_baseline), args.host_lan_ip
        )
    cfg = GateConfig(
        profile_dir=args.profile_dir,
        baseline=args.baseline,
        attestation=args.attestation,
        deps=args.deps,
        serial=args.serial,
        host_lan_ip=args.host_lan_ip,
        host_only=args.host_only,
        probe_lease=not args.no_probe_lease,
        adb=args.adb,
        scan_roots=args.scan_roots or [str(path) for path in DEFAULT_TMP_ROOTS],
        max_scan_entries=args.max_scan_entries,
    )
    gate = Gate(cfg)
    report = gate.run()
    print_report(report)
    if args.json_out:
        out = Path(args.json_out)
        out.parent.mkdir(parents=True, exist_ok=True)
        with out.open("w", encoding="utf-8") as handle:
            json.dump(report, handle, indent=2, ensure_ascii=False)
            handle.write("\n")
        print(f"JSON report: {out}")
    if args.print_json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["overall"] == "PASS" else 2


if __name__ == "__main__":
    raise SystemExit(main())
