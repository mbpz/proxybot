#!/usr/bin/env python3
"""Run a bounded, real-window Desktop soak with scripted UI input.

This consumes an already-built CI trial binary. It never builds or packages an
artifact, never touches the user's real profile, and keeps the temporary CA and
SQLite profile outside the evidence directory. Only the generated event plan,
resource samples, GUI log, final status and summary are retained.
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import socket
import sqlite3
import subprocess
import tempfile
import time


def free_ports(count: int) -> list[int]:
    listeners: list[socket.socket] = []
    ports: list[int] = []
    try:
        for _ in range(count):
            listener = socket.socket()
            listener.bind(("127.0.0.1", 0))
            listeners.append(listener)
            ports.append(listener.getsockname()[1])
    finally:
        for listener in listeners:
            listener.close()
    return ports


def process_sample(pid: int, monotonic_start: float) -> dict[str, float | int]:
    result = subprocess.run(
        # macOS ps accepts one comma-delimited -o specification here; separate
        # rss= and pcpu= argv entries are rejected as an illegal argument.
        ["ps", "-p", str(pid), "-o", "rss=,pcpu="],
        text=True,
        capture_output=True,
        check=False,
    )
    fields = result.stdout.split()
    rss_kb = int(fields[0]) if len(fields) >= 1 else -1
    cpu_percent = float(fields[1]) if len(fields) >= 2 else -1.0
    threads = subprocess.run(
        ["ps", "-M", "-p", str(pid)],
        text=True,
        capture_output=True,
        check=False,
    )
    thread_count = max(0, len(threads.stdout.splitlines()) - 1)
    fds = subprocess.run(
        ["lsof", "-nP", "-p", str(pid)],
        text=True,
        capture_output=True,
        check=False,
    )
    return {
        "elapsed_s": round(time.monotonic() - monotonic_start, 3),
        "rss_kb": rss_kb,
        "cpu_percent": cpu_percent,
        "threads": thread_count,
        "fds": max(0, len(fds.stdout.splitlines()) - 1),
    }


def seed_profile(binary: pathlib.Path, profile: pathlib.Path, out: pathlib.Path,
                 env: dict[str, str], rows: int) -> None:
    seed = subprocess.run(
        [
            str(binary), "--snap", str(out / "seed.png"), "--tree",
            str(out / "seed-tree.json"), "--size", "920x720", "--scale", "1",
            "--theme", "light", "--at", "0.2", "--settle",
        ],
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        timeout=60,
    )
    (out / "seed.log").write_text(seed.stdout, encoding="utf-8")
    if seed.returncode != 0:
        raise RuntimeError(f"fixture bootstrap failed with rc={seed.returncode}")
    database = profile / "history.sqlite"
    if not database.is_file():
        raise RuntimeError("real engine did not create history.sqlite")
    fixture = [(
        1000 + index,
        "local_proxy",
        "unknown",
        "unknown",
        "http",
        "GET" if index % 3 == 0 else "POST",
        "api.fixture.invalid" if index % 2 == 0 else "cdn.fixture.invalid",
        f"/soak/{index}",
        404 if index % 11 == 0 else 200,
        (index % 97) + 3,
        "[]",
        None,
        0,
        "[]",
        None,
        0,
    ) for index in range(rows)]
    connection = sqlite3.connect(database)
    connection.executemany(
        "INSERT INTO requests (ts, source_type, identity_source, confidence, "
        "scheme, method, host, path, status, duration_ms, req_headers, req_body, "
        "req_truncated, resp_headers, resp_body, resp_truncated) "
        "VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        fixture,
    )
    connection.commit()
    connection.close()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True, type=pathlib.Path)
    parser.add_argument("--out", required=True, type=pathlib.Path)
    parser.add_argument("--duration-seconds", type=float, default=3600.0)
    parser.add_argument("--event-interval", type=float, default=0.25)
    parser.add_argument("--fixture-rows", type=int, default=10_000)
    parser.add_argument("--sample-seconds", type=float, default=30.0)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)

    events: list[dict[str, object]] = [
        {"t": 0.20, "focus_key": "draft-input", "ring": True},
        {"t": 0.30, "type": "type", "text": "GUI soak Rune 20261231", "every": 0.05},
    ]
    keys = ("theme-toggle", "nav-devices", "nav-gateway", "nav-setup", "nav-traffic")
    timestamp = 1.0
    key_index = 0
    while timestamp < args.duration_seconds - 1.5:
        # The Rune script accepts single-key "key" as used by every existing
        # gate. Keep the fixture in that public format.
        events.append({"t": round(timestamp, 3), "type": "tap", "key": keys[key_index % len(keys)]})
        timestamp += args.event_interval
        key_index += 1
    # Finish on the Traffic page and exercise the same cancel paths as the
    # established window-perf script so quit cleanup is deterministic even
    # after thousands of rapid route/theme changes.
    for offset, key in (
        (1.2, "nav-traffic"),
        (1.0, "refresh-button"),
        (0.85, "cancel-button"),
        (0.65, "danger-clear-button"),
        (0.45, "confirm-cancel"),
        (0.2, "quit-button"),
    ):
        events.append({
            "t": round(args.duration_seconds - offset, 3),
            "type": "tap",
            "key": key,
        })
    (out / "events.json").write_text(json.dumps({"events": events}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    with tempfile.TemporaryDirectory(prefix="proxybot-gui-soak-") as temporary:
        root = pathlib.Path(temporary)
        home, tmpdir, profile = root / "home", root / "tmp", root / "profile"
        home.mkdir(), tmpdir.mkdir()
        proxy_port, transparent_port = free_ports(2)
        env = {
            key: value for key, value in os.environ.items()
            if not key.startswith(("PB2_", "PROXYBOT_", "RUNE_", "D6H_"))
        }
        env.update({
            "HOME": str(home),
            "TMPDIR": str(tmpdir),
            "PB2_DATA_DIR": str(profile),
            "PROXYBOT_DATA_DIR": str(profile),
            "PB2_BIND_LOOPBACK": "1",
            "PB2_PROXY_PORT": str(proxy_port),
            "PB2_TRANSPARENT_PORT": str(transparent_port),
            "PB2_WEB_PORT": "0",
            "PB2_CA_PORT": "0",
            "PB2_SPIKE_HEARTBEAT_MS": "0",
            "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
            "PB2_WORKER_EVENT_REFRESH_MS": "10",
            "PB2_SPIKE_STATUS_FILE": str(out / "status.json"),
        })
        seed_profile(binary, profile, out, env, args.fixture_rows)

        started = time.monotonic()
        with (out / "gui.log").open("wb") as log:
            process = subprocess.Popen(
                [str(binary), "--window-script", str(out / "events.json")],
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
            samples = (out / "resources.jsonl").open("w", encoding="utf-8")
            # Avoid a launch race before the kernel exposes resource counters.
            next_sample = 2.0
            try:
                while process.poll() is None:
                    elapsed = time.monotonic() - started
                    if elapsed >= next_sample:
                        sample = process_sample(process.pid, started)
                        if sample["rss_kb"] >= 0:
                            samples.write(json.dumps(sample) + "\n")
                            samples.flush()
                        next_sample = elapsed + args.sample_seconds
                    if elapsed > args.duration_seconds + 180:
                        process.kill()
                        raise RuntimeError("GUI soak exceeded duration plus cleanup allowance")
                    time.sleep(1.0)
            finally:
                samples.close()
            returncode = process.wait()

    status = json.loads((out / "status.json").read_text(encoding="utf-8"))
    cleanup_ok = (
        returncode == 0
        and status.get("backend") == "proxybot-engine"
        and status.get("phase") == "stopped"
        and status.get("tasks_stopped") is True
        and status.get("bridge_closed") is True
        and status.get("quit_cleanup_count") == 1
    )
    ports_released = True
    for port in (proxy_port, transparent_port):
        probe = socket.socket()
        try:
            probe.bind(("127.0.0.1", port))
        except OSError:
            ports_released = False
        finally:
            probe.close()
    summary = {
        "binary": str(binary),
        "binary_sha256": subprocess.check_output(["shasum", "-a", "256", str(binary)], text=True).split()[0],
        "duration_requested_s": args.duration_seconds,
        "event_count": len(events),
        "event_interval_s": args.event_interval,
        "fixture_rows": args.fixture_rows,
        "elapsed_s": round(time.monotonic() - started, 3),
        "returncode": returncode,
        "cleanup_ok": cleanup_ok,
        "ports_released": ports_released,
        "input_to_frame_samples": status.get("input_to_frame_samples"),
        "navigate_count": status.get("navigate_count"),
        "last_event": status.get("last_event"),
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))
    return 0 if cleanup_ok and ports_released else 1


if __name__ == "__main__":
    raise SystemExit(main())
