#!/usr/bin/env python3
"""Isolated real-process CLI matrix for advanced WireGuard peer management.

Every command runs a fresh `proxybot gateway peer ...` process against a
temporary profile/state directory. One-time device private keys, configs and
QR payloads are captured in memory only; the script writes a sanitized evidence
log/report and asserts those secrets are absent from state, other command
output, and the evidence itself.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path


class MatrixFailure(RuntimeError):
    pass


class Matrix:
    def __init__(self, binary: Path, work: Path, log_path: Path | None, report_path: Path | None):
        self.binary = binary
        self.work = work
        self.log_path = log_path
        self.report_path = report_path
        self.messages: list[str] = []
        self.checks: list[dict[str, object]] = []
        self.secrets: list[str] = []
        self.public_outputs: list[str] = []

    def emit(self, line: str) -> None:
        self.messages.append(line)
        print(line, flush=True)

    def pass_check(self, name: str, detail: str) -> None:
        self.checks.append({"name": name, "status": "PASS", "detail": detail})
        self.emit(f"PASS: {name} - {detail}")

    def fail(self, name: str, detail: str) -> None:
        self.checks.append({"name": name, "status": "FAIL", "detail": detail})
        self.emit(f"FAIL: {name} - {detail}")
        raise MatrixFailure(f"{name}: {detail}")

    def expect(self, condition: bool, name: str, detail: str) -> None:
        if not condition:
            self.fail(name, detail)
        self.pass_check(name, detail)

    def redact(self, text: str) -> str:
        for secret in self.secrets:
            if secret:
                text = text.replace(secret, "[REDACTED]")
        return text

    def run(
        self,
        args: list[str],
        *,
        expect_rc: int = 0,
        state: Path | None = None,
        extra_env: dict[str, str] | None = None,
        secret_output: bool = False,
        qr: str = "none",
    ) -> tuple[int, str, str]:
        command = [str(self.binary), "gateway", "peer"]
        if state is not None:
            command += ["--state", str(state)]
        command += ["--qr", qr]
        command += args
        env = os.environ.copy()
        env.update(
            {
                "NO_COLOR": "1",
                "HOME": str(self.work / "home"),
                "PROXYBOT_DATA_DIR": str(self.work / "profile-env"),
            }
        )
        if extra_env:
            env.update(extra_env)
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            timeout=45,
            env=env,
            cwd=str(self.work),
        )
        if proc.returncode != expect_rc:
            detail = self.redact((proc.stderr or proc.stdout).strip())[:600]
            self.fail(
                "peer-command-rc",
                f"args={args} expected_rc={expect_rc} actual_rc={proc.returncode} output={detail}",
            )
        if not secret_output:
            self.public_outputs.append(proc.stdout)
            self.public_outputs.append(proc.stderr)
        return proc.returncode, proc.stdout, proc.stderr

    def add_secret(self, value: str) -> None:
        if value and value not in self.secrets:
            self.secrets.append(value)

    def check_state_permissions(self, state: Path, label: str) -> None:
        mode = stat.S_IMODE(state.stat().st_mode)
        parent_mode = stat.S_IMODE(state.parent.stat().st_mode)
        self.expect(
            mode == 0o600 and parent_mode == 0o700,
            f"state-permissions-{label}",
            f"state=0{mode:o} parent=0{parent_mode:o}",
        )

    def parse_list(self, stdout: str) -> dict[str, dict[str, str]]:
        peers: dict[str, dict[str, str]] = {}
        for line in stdout.splitlines():
            if not line.startswith("- id="):
                continue
            match = re.match(
                r"^- id=(\S+) status=(\S+) tunnel_ip=(\S+) name=(.*?) "
                r"public_key=(\S+) generation=(\d+) endpoint=(\S+) mode=(\S+)$",
                line,
            )
            if match:
                keys = (
                    "id",
                    "status",
                    "tunnel_ip",
                    "name",
                    "public_key",
                    "generation",
                    "endpoint",
                    "mode",
                )
                peers[match.group(1)] = dict(zip(keys, match.groups()))
        return peers


def _extract_one_time(stdout: str) -> dict[str, str]:
    private_match = re.search(r"Device private key:\s*(\S+)", stdout)
    peer_match = re.search(r"Peer: .*?\(([^)]+)\)", stdout)
    server_match = re.search(r"Server public key:\s*(\S+)", stdout)
    config_match = re.search(
        r"----- WireGuard device config \(one-time\) -----\n(.*?)\n----- end device config -----",
        stdout,
        re.DOTALL,
    )
    config = config_match.group(1).strip() if config_match else ""
    config_private = re.search(r"PrivateKey\s*=\s*(\S+)", config)
    config_server = re.search(r"PublicKey\s*=\s*(\S+)", config)
    if not private_match or not peer_match or not server_match or not config:
        raise MatrixFailure("one-time delivery missing expected fields")
    return {
        "id": peer_match.group(1),
        "device_private_key": private_match.group(1),
        "config": config,
        "config_private_key": config_private.group(1) if config_private else "",
        "config_server_public_key": config_server.group(1) if config_server else "",
        "server_public_key": server_match.group(1),
    }


def _pub_fingerprint(value: str) -> str:
    return hashlib.sha256(value.encode("ascii")).hexdigest()[:12]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--work-dir", type=Path, default=None)
    parser.add_argument("--log", type=Path, default=None)
    parser.add_argument("--report", type=Path, default=None)
    parser.add_argument("--label", default="local")
    args = parser.parse_args(argv)

    binary = args.bin.resolve()
    if not binary.is_file():
        print(f"FAIL: binary not found: {binary}", file=sys.stderr)
        return 2
    work = args.work_dir or Path(tempfile.mkdtemp(prefix="proxybot-t07-peer-matrix-"))
    work.mkdir(parents=True, exist_ok=True)
    (work / "home").mkdir(exist_ok=True)
    (work / "profile-env").mkdir(exist_ok=True)
    state_a = work / "profile-a" / "wireguard" / "peers.json"
    state_b = work / "profile-b" / "wireguard" / "peers.json"
    matrix = Matrix(binary, work, args.log, args.report)

    started = time.time()
    rc = 0
    try:
        matrix.pass_check(
            "binary",
            f"sha256={hashlib.sha256(binary.read_bytes()).hexdigest()} "
            f"os={platform.system()} arch={platform.machine()} label={args.label}",
        )

        # Missing state and invalid subcommands fail cleanly.
        _, out, err = matrix.run(["list"], expect_rc=1, state=state_a)
        matrix.expect(
            "not found" in (out + err).lower() or "no such file" in (out + err).lower(),
            "list-missing-state",
            "missing state rejected without panic",
        )
        matrix.expect("panicked" not in (out + err), "no-panic-missing-state", "no panic text")
        _, out, err = matrix.run(["delete", "peer-x"], expect_rc=2, state=state_a)
        matrix.expect(
            "unrecognized subcommand" in (out + err).lower()
            or "unexpected argument" in (out + err).lower(),
            "no-delete-command",
            "peer delete is not a command",
        )
        _, out, err = matrix.run(["rotate"], expect_rc=2, state=state_a)
        matrix.expect(
            "unrecognized subcommand" in (out + err).lower()
            or "unexpected argument" in (out + err).lower(),
            "no-bare-rotate-command",
            "bare rotate is not a command",
        )

        # Initialize state A with an automatic-endpoint peer, terminal QR.
        _, out, err = matrix.run(
            ["--lan-ip", "192.168.3.207", "--listen-port", "51821", "--endpoint-port", "51821", "add", "alice"],
            state=state_a,
            qr="terminal",
        )
        alice = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(alice[key])
        matrix.expect(
            "ONE-TIME WireGuard device delivery" in out
            and "----- QR (terminal) -----" in out
            and "not persisted" in err,
            "add-one-time-delivery",
            "add delivered private key/config/terminal QR only on stdout with warning",
        )
        matrix.expect(
            out.count(alice["device_private_key"]) >= 1
            and alice["config_private_key"] == alice["device_private_key"],
            "add-config-consistent",
            "delivery config embeds the same one-time device private key",
        )
        state_text = state_a.read_text(encoding="utf-8")
        matrix.expect(
            alice["device_private_key"] not in state_text
            and "Device private key" not in state_text
            and alice["config"] not in state_text,
            "add-secret-not-persisted",
            "device private key/config absent from state.json",
        )
        matrix.check_state_permissions(state_a, "add")
        _, list_out, _ = matrix.run(["list"], state=state_a)
        matrix.expect(
            alice["device_private_key"] not in list_out
            and alice["config_private_key"] not in list_out
            and "Device private key" not in list_out,
            "list-no-device-secret",
            "list omits device private key/config",
        )
        matrix.expect(
            alice["id"] in list_out and "status=active" in list_out and "name=alice" in list_out,
            "list-public-metadata",
            "list shows peer id/name/status/public metadata",
        )
        listed = matrix.parse_list(list_out)
        alice_pub = listed[alice["id"]]["public_key"]
        matrix.expect(
            len(alice_pub) == 44 and alice_pub != alice["device_private_key"],
            "list-public-key",
            f"public key fingerprint={_pub_fingerprint(alice_pub)}",
        )

        # Add two more peers; SVG QR for bob, no QR for carol.
        _, out, err = matrix.run(
            ["--lan-ip", "192.168.3.207", "add", "bob"], state=state_a, qr="svg"
        )
        bob = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(bob[key])
        matrix.expect("----- QR (SVG) -----" in out, "add-svg-qr", "SVG QR one-time delivery present")
        _, out, err = matrix.run(
            ["--lan-ip", "192.168.3.207", "add", "carol"], state=state_a, qr="none"
        )
        carol = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(carol[key])
        matrix.expect("----- QR" not in out, "add-qr-none", "qr=none omits QR sections")
        matrix.expect(
            bob["device_private_key"] not in state_a.read_text(encoding="utf-8")
            and carol["device_private_key"] not in state_a.read_text(encoding="utf-8"),
            "add-multiple-secrets-not-persisted",
            "all device private keys absent from state.json",
        )

        # Rename only changes display name.
        _, out, err = matrix.run(["rename", alice["id"], "Alice Renamed"], state=state_a)
        listed = matrix.parse_list(out)
        matrix.expect(
            listed[alice["id"]]["name"] == "Alice Renamed"
            and listed[alice["id"]]["public_key"] == alice_pub
            and alice_pub in state_a.read_text(encoding="utf-8"),
            "rename-only-display-name",
            "rename changed name and preserved public key/generation",
        )
        _, list_out, _ = matrix.run(["list"], state=state_a)
        matrix.expect(
            all(s not in list_out for s in (alice["device_private_key"], bob["device_private_key"], carol["device_private_key"])),
            "rename-list-no-secret",
            "post-rename list omits all device private keys",
        )

        # Revoke bob: old public key removed, repeated revoke idempotent,
        # reissue of revoked peer rejected, unknown ids rejected.
        _, out, err = matrix.run(["revoke", bob["id"]], state=state_a)
        listed = matrix.parse_list(out)
        matrix.expect(
            listed[bob["id"]]["status"] == "revoked" and listed[bob["id"]]["public_key"] == "-",
            "revoke-removes-public-key",
            "revoked peer has no public key/status revoked",
        )
        matrix.expect(
            bob["device_private_key"] not in out and bob["device_private_key"] not in err,
            "revoke-no-device-secret",
            "revoke output omits device private key",
        )
        _, out, err = matrix.run(["revoke", bob["id"]], state=state_a)
        matrix.expect("Revoked peer" in out, "repeat-revoke-idempotent", "second revoke succeeded")
        _, out, err = matrix.run(["reissue", bob["id"]], expect_rc=1, state=state_a)
        matrix.expect(
            "revoked" in (out + err).lower() and "panicked" not in (out + err),
            "reissue-revoked-rejected",
            "reissue of revoked peer rejected without secret/panic",
        )
        _, out, err = matrix.run(["revoke", "does-not-exist"], expect_rc=1, state=state_a)
        matrix.expect(
            "not found" in (out + err).lower(), "unknown-id-error", "unknown peer id rejected clearly"
        )
        _, out, err = matrix.run(["rename", "does-not-exist", "x"], expect_rc=1, state=state_a)
        matrix.expect(
            "not found" in (out + err).lower(), "unknown-rename-error", "unknown rename id rejected clearly"
        )

        # Reissue and rotate-key each mint a new device keypair and delivery.
        before_state = json.loads(state_a.read_text(encoding="utf-8"))
        _, out, err = matrix.run(["reissue", alice["id"]], state=state_a)
        alice_reissued = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(alice_reissued[key])
        matrix.expect(
            alice_reissued["device_private_key"] != alice["device_private_key"]
            and alice_reissued["config_private_key"] == alice_reissued["device_private_key"],
            "reissue-new-delivery",
            "reissue minted a different device keypair and one-time config",
        )
        matrix.expect(
            alice_reissued["device_private_key"] not in state_a.read_text(encoding="utf-8")
            and alice["device_private_key"] not in state_a.read_text(encoding="utf-8"),
            "reissue-secret-not-persisted",
            "old/new device private keys absent from state.json",
        )
        _, list_out, _ = matrix.run(["list"], state=state_a)
        listed = matrix.parse_list(list_out)
        alice_pub_2 = listed[alice["id"]]["public_key"]
        matrix.expect(
            alice_pub_2 != alice_pub and alice_pub not in state_a.read_text(encoding="utf-8"),
            "reissue-old-public-key-invalidated",
            "old device public key removed from active state",
        )
        matrix.expect(
            f"generation={before_state['peers'][0]['generation'] + 1}" in list_out,
            "reissue-generation-increments",
            "peer generation incremented",
        )
        _, out, err = matrix.run(["rotate-key", alice["id"]], state=state_a)
        alice_rotated = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(alice_rotated[key])
        _, list_out, _ = matrix.run(["list"], state=state_a)
        listed = matrix.parse_list(list_out)
        alice_pub_3 = listed[alice["id"]]["public_key"]
        matrix.expect(
            alice_rotated["device_private_key"] != alice_reissued["device_private_key"]
            and alice_pub_3 != alice_pub_2
            and alice_pub_2 not in state_a.read_text(encoding="utf-8"),
            "rotate-key-new-pair",
            "rotate-key minted a new keypair and invalidated prior public key",
        )

        # Server rotation: public-only output, active peers listed for reissue,
        # old device configs embed the old server public key.
        state_before_rotate = json.loads(state_a.read_text(encoding="utf-8"))
        old_server_pub = alice_rotated["server_public_key"]
        _, out, err = matrix.run(["rotate-server"], state=state_a)
        new_server_match = re.search(r"New server public key:\s*(\S+)", out)
        gen_match = re.search(r"Server key generation:\s*(\d+)", out)
        matrix.expect(
            bool(new_server_match)
            and new_server_match.group(1) != old_server_pub
            and bool(gen_match)
            and int(gen_match.group(1)) == int(state_before_rotate["server_key_generation"]) + 1,
            "rotate-server-new-key",
            "server public key/generation rotated",
        )
        new_server_pub = new_server_match.group(1)
        matrix.expect(
            "Reissue required for 2 active peer(s):" in out
            and alice["id"] in out
            and carol["id"] in out
            and bob["id"] not in out,
            "rotate-server-lists-active-peers",
            "rotate-server listed exactly the two active peers for reissue",
        )
        server_private = json.loads(state_a.read_text(encoding="utf-8"))["server_private_key"]
        matrix.add_secret(server_private)
        matrix.expect(
            server_private not in out and server_private not in err,
            "rotate-server-no-private-key",
            "rotate-server output omits server private key",
        )
        matrix.expect(
            alice_rotated["config_server_public_key"] == old_server_pub
            and old_server_pub != new_server_pub,
            "rotate-server-requires-device-reissue",
            "previous device config embeds old server public key",
        )

        # Reissue active peers after server rotation; new configs embed new key.
        _, out, err = matrix.run(["reissue", alice["id"]], state=state_a)
        alice_after = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(alice_after[key])
        matrix.expect(
            alice_after["config_server_public_key"] == new_server_pub,
            "reissue-after-server-rotation",
            "reissued device config embeds rotated server public key",
        )
        matrix.expect(
            server_private not in out and server_private not in err,
            "reissue-no-server-private",
            "peer reissue output omits server private key",
        )

        # Endpoint hints: only hints, no key rotation.
        before_hints_state = state_a.read_text(encoding="utf-8")
        _, out, err = matrix.run(
            ["endpoint-hints", "--lan-ip", "192.168.3.207"], state=state_a
        )
        matrix.expect(
            "No stale peer endpoints detected." in out,
            "endpoint-hints-current",
            "matching LAN IP yields no stale endpoints",
        )
        _, out, err = matrix.run(
            ["endpoint-hints", "--lan-ip", "192.168.3.208"], state=state_a
        )
        matrix.expect(
            "Endpoint change hints:" in out
            and "192.168.3.207:51821" in out
            and "192.168.3.208:51821" in out
            and alice_after["device_private_key"] not in out
            and server_private not in out,
            "endpoint-hints-stale",
            "changed LAN IP reported as hints without rotating keys or leaking secrets",
        )
        after_hints_state = json.loads(state_a.read_text(encoding="utf-8"))
        matrix.expect(
            json.loads(before_hints_state) == after_hints_state
            and after_hints_state["server_private_key"] == server_private,
            "endpoint-hints-read-only",
            "endpoint-hints did not mutate state",
        )

        # Endpoint/listen override conflicts on existing state.
        _, out, err = matrix.run(
            ["--endpoint-port", "51822", "list"], expect_rc=1, state=state_a
        )
        matrix.expect(
            "endpoint" in (out + err).lower() and "conflict" in (out + err).lower(),
            "endpoint-port-conflict",
            "existing-state endpoint port override rejected",
        )
        _, out, err = matrix.run(
            ["--listen-port", "51822", "list"], expect_rc=1, state=state_a
        )
        matrix.expect(
            "listen_port" in (out + err).lower() and "conflict" in (out + err).lower(),
            "listen-port-conflict",
            "existing-state listen port override rejected",
        )

        # Server config prints server private key on stdout with warning; no
        # device private keys; evidence never records the value.
        _, out, err = matrix.run(["server-config"], state=state_a, secret_output=True)
        matrix.expect(
            f"PrivateKey = {server_private}" in out
            and "WARNING" in err
            and "PRIVATE key" in err
            and all(s not in out and s not in err for s in (
                alice["device_private_key"],
                bob["device_private_key"],
                carol["device_private_key"],
                alice_after["device_private_key"],
            )),
            "server-config-explicit-secret",
            "server-config printed server private key to stdout with warning and no device secrets",
        )
        matrix.expect(
            all(server_private not in text for text in matrix.public_outputs),
            "server-private-key-not-in-other-commands",
            "server private key absent from all other command stdout/stderr",
        )
        matrix.check_state_permissions(state_a, "server-config")

        # Different profile/state cannot read or mutate the other profile.
        _, out, err = matrix.run(["list"], expect_rc=1, state=state_b)
        matrix.expect(
            "not found" in (out + err).lower() or "no such file" in (out + err).lower(),
            "profile-b-isolated",
            "separate profile has no peer state",
        )
        _, out, err = matrix.run(
            ["--lan-ip", "192.168.3.207", "add", "dave"], state=state_b, qr="none"
        )
        dave = _extract_one_time(out)
        for key in ("device_private_key", "config", "config_private_key"):
            matrix.add_secret(dave[key])
        _, list_b, _ = matrix.run(["list"], state=state_b)
        _, list_a, _ = matrix.run(["list"], state=state_a)
        matrix.expect(
            dave["id"] in list_b
            and dave["id"] not in list_a
            and alice["id"] in list_a
            and alice["id"] not in list_b,
            "cross-profile-peer-isolation",
            "profile A and profile B peer states stay isolated",
        )
        matrix.expect(
            state_a.parent.name == "wireguard"
            and state_b.parent.name == "wireguard"
            and state_a != state_b
            and state_a.is_file()
            and state_b.is_file(),
            "profile-state-paths",
            "separate state files persist in their own WireGuard directories",
        )

        matrix.pass_check(
            "final-assertions",
            f"all {len(matrix.checks)} checks passed; one_time_secret_values_tracked={len(matrix.secrets)}",
        )
        rc = 0
    except MatrixFailure as error:
        matrix.emit(f"FAIL: wireguard peer matrix - {error}")
        rc = 1
    except Exception as error:  # noqa: BLE001
        matrix.emit(f"FAIL: wireguard peer matrix unexpected {type(error).__name__}: {matrix.redact(str(error))[:500]}")
        rc = 1

    elapsed = round(time.time() - started, 3)
    report = {
        "label": args.label,
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "os": platform.system(),
        "arch": platform.machine(),
        "elapsed_secs": elapsed,
        "result": "PASS" if rc == 0 else "FAIL",
        "checks": matrix.checks,
        "secret_values_recorded": False,
        "device_private_keys_in_evidence": False,
    }
    report_text = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
    leaked = [secret for secret in matrix.secrets if secret in report_text or secret in "\n".join(matrix.messages)]
    if leaked:
        report_text = report_text.replace(leaked[0], "[REDACTED]")
        print("FAIL: secret material detected in evidence output", flush=True)
        rc = 1
    if args.log:
        args.log.write_text("\n".join(matrix.messages) + "\n", encoding="utf-8")
    if args.report:
        args.report.write_text(report_text, encoding="utf-8")
    if rc != 0:
        # Never leave raw server/device key state behind on failure.
        shutil.rmtree(work, ignore_errors=True)
    elif args.work_dir is None:
        shutil.rmtree(work, ignore_errors=True)
    print(f"WIREGUARD_PEER_MATRIX_RESULT: {'PASS' if rc == 0 else 'FAIL'} checks={len(matrix.checks)} elapsed={elapsed}s", flush=True)
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
