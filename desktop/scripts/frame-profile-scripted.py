#!/usr/bin/env python3
"""Run the release-perf-gate scripted interaction with RUNE_FRAME_LOG.

Requires a Desktop GUI binary built with Rune's `frame-profile` feature (for
example the CI-only artifact from desktop-trial-profile.yml). Uses an isolated
temporary HOME/profile, random loopback ports and the same 10,000-row fixture
as release-perf-gate.py; never touches the real user profile/CA or budgets.

Prints the frames whose wall-clock frame time (`ms` = update_ms + encode_ms)
exceeds the 60 fps budget, with thread CPU (`cpu_ms`) and phase CPU fields from
the Rune frame log, and writes frame-profile-summary.json into --out-dir.
"""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
DEFAULT_SCRIPT = ROOT / "desktop/scripts/perf-interaction-script.json"
FPS = 60.0
BUDGET_MS = 1000.0 / FPS

RUN_SUMMARY = re.compile(
    r"rune: (\d+) frames at 60 fps, gpu init ([\d.]+) ms, first frame ([\d.]+) ms, "
    r"frame cpu mean ([\d.]+) ms p50 ([\d.]+) p95 ([\d.]+) max ([\d.]+), (\d+) instances"
)
OVER_SUMMARY = re.compile(
    r"frame cpu p99 ([\d.]+) ms, over budget (\d+) of (\d+) frames after the first"
)
PHASES = ("view_cpu", "commit_cpu", "layout_cpu", "text_cpu", "paint_cpu", "apply_cpu")


def free_ports(count: int) -> list[int]:
    socks = []
    ports = []
    try:
        for _ in range(count):
            sock = socket.socket()
            sock.bind(("127.0.0.1", 0))
            socks.append(sock)
            ports.append(sock.getsockname()[1])
    finally:
        for sock in socks:
            sock.close()
    return ports


def isolated_env(tmp: pathlib.Path) -> dict[str, str]:
    home = tmp / "home"
    home.mkdir(exist_ok=True)
    tmpdir = tmp / "tmp"
    tmpdir.mkdir(exist_ok=True)
    profile = tmp / "profile"
    proxy_port, transparent_port = free_ports(2)
    env = dict(os.environ)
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
    })
    return env


def seed_fixture(binary: pathlib.Path, profile: pathlib.Path, tmp: pathlib.Path, env: dict[str, str]) -> None:
    seed = subprocess.run(
        [str(binary), "--snap", str(tmp / "seed.png"), "--tree", str(tmp / "seed-tree.json"),
         "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "0.2", "--settle"],
        stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT, env=env, timeout=60,
    )
    assert seed.returncode == 0, "fixture seed bootstrap failed"
    db = profile / "history.sqlite"
    assert db.is_file(), "real engine did not create history.sqlite"
    conn = sqlite3.connect(db)
    rows = [
        (1000 + i, "local_proxy", "unknown", "unknown", "http",
         "GET" if i % 3 == 0 else "POST",
         "api.fixture.invalid" if i % 2 == 0 else "cdn.fixture.invalid",
         f"/item/{i}", 404 if i % 11 == 0 else 200, (i % 97) + 3,
         "[]", None, 0, "[]", None, 0)
        for i in range(10_000)
    ]
    conn.executemany(
        "INSERT INTO requests (ts, source_type, identity_source, confidence, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    conn.close()


def parse_frame_log(path: pathlib.Path, budget_ms: float) -> tuple[list[dict], int]:
    rows = []
    over = []
    if not path.is_file():
        raise RuntimeError(f"RUNE frame log missing: {path}")
    for line_no, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise RuntimeError(f"invalid frame log line {line_no}: {error}") from error
        if row.get("end"):
            continue
        if "k" not in row or "ms" not in row:
            continue
        rows.append(row)
        # The gate counts frames after the first (k > 0) whose wall frame time
        # (ui_ms = update_ms + encode_ms = ms) is strictly over the budget.
        if int(row["k"]) > 0 and float(row["ms"]) > budget_ms:
            over.append(row)
    return rows, over


def describe(row: dict, budget_ms: float) -> dict:
    def value(key: str):
        return row.get(key)

    return {
        "k": row.get("k"),
        "approx_t_s": round(float(row.get("k", 0)) / FPS, 3),
        "ms_wall": value("ms"),
        "budget_ms": round(budget_ms, 6),
        "over_by_ms": round(float(row.get("ms", 0.0)) - budget_ms, 3),
        "update_ms": value("update_ms"),
        "encode_ms": value("encode_ms"),
        "thread_cpu_ms": value("cpu_ms"),
        "view_cpu": value("view_cpu"),
        "commit_cpu": value("commit_cpu"),
        "layout_cpu": value("layout_cpu"),
        "text_cpu": value("text_cpu"),
        "paint_cpu": value("paint_cpu"),
        "apply_cpu": value("apply_cpu"),
        "events": value("events"),
        "commits": value("commits"),
        "shaped": value("shaped"),
        "animating": value("animating"),
        "why": value("why"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path, help="Desktop GUI binary built with rune/frame-profile")
    parser.add_argument("--out-dir", required=True, type=pathlib.Path)
    parser.add_argument("--script", type=pathlib.Path, default=DEFAULT_SCRIPT)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--budget-ms", type=float, default=BUDGET_MS)
    args = parser.parse_args()

    binary = args.binary.resolve()
    assert binary.is_file(), f"binary missing: {binary}"
    out_dir = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    binary_sha = hashlib.sha256(binary.read_bytes()).hexdigest()
    summary = {
        "binary": str(binary),
        "binary_sha256": binary_sha,
        "binary_bytes": binary.stat().st_size,
        "script": str(args.script.resolve()),
        "fps": FPS,
        "budget_ms": args.budget_ms,
        "runs": [],
    }

    for run_index in range(1, args.runs + 1):
        tmp = pathlib.Path(tempfile.mkdtemp(prefix="min82-frame-profile-"))
        try:
            env = isolated_env(tmp)
            profile = pathlib.Path(env["PB2_DATA_DIR"])
            seed_fixture(binary, profile, tmp, env)
            frame_log = out_dir / f"frames-run{run_index}.jsonl"
            run_log = out_dir / f"run{run_index}.log"
            if frame_log.exists():
                frame_log.unlink()
            env["RUNE_FRAME_LOG"] = str(frame_log)
            started = time.time()
            with open(run_log, "w", encoding="utf-8") as log:
                proc = subprocess.run(
                    [str(binary), "--script", str(args.script),
                     "--snap", str(out_dir / f"perf-script-run{run_index}.png"),
                     "--tree", str(out_dir / f"perf-script-run{run_index}-tree.json"),
                     "--size", "920x720", "--scale", "1", "--theme", "light",
                     "--at", "3.0", "--settle"],
                    stdout=log, stderr=subprocess.STDOUT, env=env, timeout=120,
                )
            elapsed = round(time.time() - started, 2)
            text = run_log.read_text(encoding="utf-8", errors="replace")
            m = RUN_SUMMARY.search(text)
            o = OVER_SUMMARY.search(text)
            if not m or not o:
                print(text[-1000:], file=sys.stderr)
                raise RuntimeError(f"run {run_index}: missing rune summary (rc={proc.returncode})")
            if not frame_log.is_file() or frame_log.stat().st_size == 0:
                raise RuntimeError(
                    f"run {run_index}: RUNE_FRAME_LOG was not written; binary likely lacks rune/frame-profile"
                )
            rows, over_rows = parse_frame_log(frame_log, args.budget_ms)
            parsed_over = len(over_rows)
            gate_over = int(o.group(2))
            if parsed_over != gate_over:
                print(
                    f"warning: parsed over-budget frames {parsed_over} != rune summary count {gate_over}",
                    file=sys.stderr,
                )
            over_described = [describe(row, args.budget_ms) for row in over_rows]
            top = sorted(rows, key=lambda row: float(row.get("ms") or 0.0), reverse=True)[:10]
            run_result = {
                "run": run_index,
                "exit_code": proc.returncode,
                "wall_s": elapsed,
                "frames_logged": len(rows),
                "summary": {
                    "frames": int(m.group(1)),
                    "first_frame_ms": float(m.group(3)),
                    "mean_ms": float(m.group(4)),
                    "p50_ms": float(m.group(5)),
                    "p95_ms": float(m.group(6)),
                    "max_ms": float(m.group(7)),
                    "p99_ms": float(o.group(1)),
                    "over_budget": gate_over,
                    "post_first_frames": int(o.group(3)),
                },
                "over_budget_frames": over_described,
                "top_frames": [describe(row, args.budget_ms) for row in top],
                "frame_log": str(frame_log),
                "run_log": str(run_log),
            }
            summary["runs"].append(run_result)
            print(
                f"run {run_index}: frames={int(m.group(1))} p95={float(m.group(6)):.3f}ms "
                f"p99={float(o.group(1)):.3f}ms over_budget={gate_over}/{int(o.group(3))} "
                f"logged_rows={len(rows)}"
            )
            if not over_described:
                print("  no frame after the first exceeded budget")
            for item in over_described:
                print(
                    "  OVER k={k} (t~{approx_t_s}s) ms={ms_wall:.3f} (update={update_ms:.3f} "
                    "encode={encode_ms:.3f}) thread_cpu={thread_cpu_ms} "
                    "phases_cpu[view={view_cpu} commit={commit_cpu} layout={layout_cpu} "
                    "text={text_cpu} paint={paint_cpu} apply={apply_cpu}] "
                    "events={events} shaped={shaped} commits={commits} animating={animating} why={why}".format(**item)
                )
            print("  top frames by wall ms:")
            for item in run_result["top_frames"][:5]:
                print(
                    "    k={k} ms={ms_wall:.3f} update={update_ms:.3f} encode={encode_ms:.3f} "
                    "thread_cpu={thread_cpu_ms} events={events} shaped={shaped} commits={commits}".format(**item)
                )
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
    summary_path = out_dir / "frame-profile-summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"summary: {summary_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
