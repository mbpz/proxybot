#!/usr/bin/env python3
"""PB2-D3 / MIN-34 release performance and cleanup gate (macOS arm64).

Usage: desktop/scripts/release-perf-gate.py <release-binary> <out-dir>

Measures the fixed-Rune-revision release shell on the real macOS window plus
headless scroll/scripted workloads and compares each metric to the D0/ADR-0019
derived D3 budgets. Writes logs, status JSON and perf-summary.json into out-dir;
exits non-zero if any budget or cleanup invariant fails.
"""
import json
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import time

BIN = pathlib.Path(sys.argv[1]).resolve()
OUT = pathlib.Path(sys.argv[2]).resolve()
OUT.mkdir(parents=True, exist_ok=True)
ROOT = pathlib.Path(__file__).resolve().parents[2]

# Explicit D3 release budgets derived from ADR-0019 / D0 signals:
# - 16.67 ms = 60 fps frame budget named in ADR-0019 and D0 logs
# - cold-start first poll <= 1 s, setup <= 500 ms
# - steady idle marginal CPU over 8 s <= 0.10 s (<= 1.25% of one core)
# - idle RSS <= 300 MiB and 8 s->16 s growth <= 8 MiB
# - input-to-encoded-frame p95 <= 16.67 ms, max <= 33.34 ms (2 frame budget)
# - virtual list scroll/script frame CPU p95 <= 16.67 ms with 0 over-budget frames
# - headless RSS <= 256 MiB; release binary <= 80 MiB
BUDGETS = {
    "setup_ms_max": 500.0,
    "first_poll_ms_max": 1000.0,
    "idle_marginal_cpu_s_max": 0.10,
    "idle_total_cpu_s_max": 1.0,
    "idle_rss_max_bytes": 300 * 1024 * 1024,
    "idle_rss_growth_max_bytes": 8 * 1024 * 1024,
    "input_p95_ms_max": 16.67,
    "input_max_ms_max": 33.34,
    "headless_light_first_frame_ms_max": 100.0,
    "frame_p95_ms_max": 16.67,
    "over_budget_frames_max": 0,
    "headless_rss_max_bytes": 256 * 1024 * 1024,
    "binary_bytes_max": 80 * 1024 * 1024,
    "scroll_mounted_rows_max": 64,
}

results = {}
failures = []


def check(name, actual, limit, condition):
    ok = bool(condition)
    results[name] = {"actual": actual, "budget": limit, "pass": ok}
    if not ok:
        failures.append(f"{name}: actual={actual} budget={limit}")


def run(cmd, log_path, env=None, timeout=60):
    merged = dict(os.environ)
    if env:
        merged.update(env)
    with open(log_path, "w", encoding="utf-8") as log:
        proc = subprocess.run(cmd, stdout=log, stderr=subprocess.STDOUT, env=merged, timeout=timeout)
    return proc.returncode


def time_run(cmd, stdout_path, time_path, env=None, timeout=60):
    merged = dict(os.environ)
    if env:
        merged.update(env)
    with open(stdout_path, "w", encoding="utf-8") as out:
        proc = subprocess.run(
            ["/usr/bin/time", "-l", "-o", str(time_path), *cmd],
            stdout=out,
            stderr=subprocess.STDOUT,
            env=merged,
            timeout=timeout,
        )
    text = time_path.read_text(encoding="utf-8", errors="replace")
    real = float(re.search(r"([\d.]+)\s+real", text).group(1))
    user = float(re.search(r"([\d.]+)\s+user", text).group(1))
    sys_s = float(re.search(r"([\d.]+)\s+sys", text).group(1))
    rss = int(re.search(r"(\d+)\s+maximum resident set size", text).group(1))
    return proc.returncode, {"real": real, "user": user, "sys": sys_s, "cpu": user + sys_s, "rss": rss}


def parse_rune_log(path):
    text = path.read_text(encoding="utf-8", errors="replace")
    m = re.search(
        r"rune: (\d+) frames at 60 fps, gpu init ([\d.]+) ms, first frame ([\d.]+) ms, "
        r"frame cpu mean ([\d.]+) ms p50 ([\d.]+) p95 ([\d.]+) max ([\d.]+), (\d+) instances",
        text,
    )
    if not m:
        raise AssertionError(f"missing rune frame summary in {path}:\n{text[-1000:]}")
    over = re.search(r"frame cpu p99 ([\d.]+) ms, over budget (\d+) of (\d+) frames after the first", text)
    if not over:
        raise AssertionError(f"missing over-budget line in {path}")
    return {
        "frames": int(m.group(1)),
        "gpu_init_ms": float(m.group(2)),
        "first_frame_ms": float(m.group(3)),
        "cpu_mean_ms": float(m.group(4)),
        "cpu_p50_ms": float(m.group(5)),
        "cpu_p95_ms": float(m.group(6)),
        "cpu_max_ms": float(m.group(7)),
        "instances": int(m.group(8)),
        "cpu_p99_ms": float(over.group(1)),
        "over_budget": int(over.group(2)),
        "post_first_frames": int(over.group(3)),
    }


def read_json(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


def main():
    check("binary_bytes", BIN.stat().st_size, BUDGETS["binary_bytes_max"], BIN.stat().st_size <= BUDGETS["binary_bytes_max"])

    # Headless light snapshot + scripted interaction + scroll bench (real release binary).
    headless = OUT / "headless"
    scroll_dir = OUT / "scroll"
    headless.mkdir(exist_ok=True)
    scroll_dir.mkdir(exist_ok=True)
    env_headless = {"PB2_SPIKE_HEARTBEAT_MS": "0", "PB2_BRIDGE_REFRESH_DELAY_MS": "0"}
    rc, light_time = time_run(
        [str(BIN), "--snap", str(headless / "light.png"), "--tree", str(headless / "light-tree.json"),
         "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "0.6"],
        OUT / "headless-light.log", OUT / "headless-light-time.log", env_headless,
    )
    assert rc == 0, "headless light snapshot failed"
    light_log = parse_rune_log(OUT / "headless-light.log")
    check("headless_light_first_frame_ms", light_log["first_frame_ms"], BUDGETS["headless_light_first_frame_ms_max"], light_log["first_frame_ms"] <= BUDGETS["headless_light_first_frame_ms_max"])

    rc, script_time = time_run(
        [str(BIN), "--script", str(ROOT / "desktop/scripts/headless-script.json"),
         "--snap", str(headless / "script-final.png"), "--tree", str(headless / "script-final-tree.json"),
         "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "4.0", "--settle"],
        OUT / "scripted-interaction.log", OUT / "scripted-interaction-time.log", env_headless,
    )
    assert rc == 0, "headless scripted interaction failed"
    script_log = parse_rune_log(OUT / "scripted-interaction.log")
    check("scripted_frame_p95_ms", script_log["cpu_p95_ms"], BUDGETS["frame_p95_ms_max"], script_log["cpu_p95_ms"] <= BUDGETS["frame_p95_ms_max"])
    check("scripted_over_budget_frames", script_log["over_budget"], BUDGETS["over_budget_frames_max"], script_log["over_budget"] <= BUDGETS["over_budget_frames_max"])
    check("scripted_rss_bytes", script_time["rss"], BUDGETS["headless_rss_max_bytes"], script_time["rss"] <= BUDGETS["headless_rss_max_bytes"])
    script_tree = read_json(headless / "script-final-tree.json")
    assert not script_tree.get("warnings"), f"scripted tree warnings: {script_tree.get('warnings')}"

    rc, scroll_time = time_run(
        [str(BIN), "--script", str(ROOT / "desktop/scripts/scroll-bench.json"),
         "--snap", str(scroll_dir / "scroll.png"), "--tree", str(scroll_dir / "scroll-tree.json"),
         "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "1.6", "--settle"],
        OUT / "scroll-bench.log", OUT / "scroll-bench-time.log",
    )
    assert rc == 0, "headless scroll bench failed"
    scroll_log = parse_rune_log(OUT / "scroll-bench.log")
    scroll_tree = read_json(scroll_dir / "scroll-tree.json")
    mounted_rows = sum(1 for element in scroll_tree.get("elements", []) if str(element.get("key", "")).startswith("row-"))
    check("scroll_frame_p95_ms", scroll_log["cpu_p95_ms"], BUDGETS["frame_p95_ms_max"], scroll_log["cpu_p95_ms"] <= BUDGETS["frame_p95_ms_max"])
    check("scroll_over_budget_frames", scroll_log["over_budget"], BUDGETS["over_budget_frames_max"], scroll_log["over_budget"] <= BUDGETS["over_budget_frames_max"])
    check("scroll_rss_bytes", scroll_time["rss"], BUDGETS["headless_rss_max_bytes"], scroll_time["rss"] <= BUDGETS["headless_rss_max_bytes"])
    check("scroll_mounted_rows", mounted_rows, BUDGETS["scroll_mounted_rows_max"], mounted_rows <= BUDGETS["scroll_mounted_rows_max"])

    # Real macOS window cold start samples (heartbeat disabled; auto-exit 1.5s).
    real = OUT / "real-window"
    real.mkdir(exist_ok=True)
    cold = []
    for index in range(1, 6):
        status = real / f"cold-{index}.json"
        rc = run(
            [str(BIN)], real / f"cold-{index}.log",
            {"PB2_SPIKE_HEARTBEAT_MS": "0", "PB2_SPIKE_EXIT_AFTER_MS": "1500",
             "PB2_SPIKE_STATUS_FILE": str(status)},
            timeout=20,
        )
        assert rc == 0, f"cold-start run {index} failed"
        cold.append(read_json(status))
    setup_max = max(item["setup_ms"] for item in cold)
    first_poll_max = max(item["first_poll_ms"] for item in cold)
    check("setup_ms_max", setup_max, BUDGETS["setup_ms_max"], setup_max <= BUDGETS["setup_ms_max"])
    check("first_poll_ms_max", first_poll_max, BUDGETS["first_poll_ms_max"], first_poll_max <= BUDGETS["first_poll_ms_max"])

    # Real window genuine idle (no heartbeat, no status redraws): 8 s and 16 s.
    idle = {}
    for seconds in (8, 16):
        status = real / f"idle-{seconds * 1000}-status.json"
        rc, timing = time_run(
            [str(BIN)], real / f"idle-{seconds * 1000}.log", real / f"idle-{seconds * 1000}-time.log",
            {"PB2_SPIKE_HEARTBEAT_MS": "0", "PB2_SPIKE_EXIT_AFTER_MS": str(seconds * 1000),
             "PB2_SPIKE_STATUS_FILE": str(status)},
            timeout=seconds + 10,
        )
        assert rc == 0, f"idle {seconds}s run failed"
        idle[seconds] = {"timing": timing, "status": read_json(status)}
    marginal_cpu = idle[16]["timing"]["cpu"] - idle[8]["timing"]["cpu"]
    rss_growth = idle[16]["timing"]["rss"] - idle[8]["timing"]["rss"]
    idle16 = idle[16]
    check("idle_marginal_cpu_s", round(marginal_cpu, 4), BUDGETS["idle_marginal_cpu_s_max"], marginal_cpu <= BUDGETS["idle_marginal_cpu_s_max"])
    check("idle_total_cpu_s_16", round(idle16["timing"]["cpu"], 4), BUDGETS["idle_total_cpu_s_max"], idle16["timing"]["cpu"] <= BUDGETS["idle_total_cpu_s_max"])
    check("idle_rss_bytes_16", idle16["timing"]["rss"], BUDGETS["idle_rss_max_bytes"], idle16["timing"]["rss"] <= BUDGETS["idle_rss_max_bytes"])
    check("idle_rss_growth_bytes", rss_growth, BUDGETS["idle_rss_growth_max_bytes"], rss_growth <= BUDGETS["idle_rss_growth_max_bytes"])
    status16 = idle16["status"]
    check("idle_heartbeat_ms", status16["heartbeat_ms"], 0, status16["heartbeat_ms"] == 0)
    check("idle_heartbeat_events", status16["event_count"], 1, status16["event_count"] <= 1)
    check("idle_produced", status16["produced"], 2, status16["produced"] == 2)
    check("idle_cleanup_joined", status16["bridge_joined"] and status16["bridge_closed"] and status16["tasks_stopped"], True,
          status16["bridge_joined"] and status16["bridge_closed"] and status16["tasks_stopped"]
          and not status16["bridge_running"] and status16["quit_cleanup_count"] == 1
          and status16["phase"] == "stopped" and status16["tasks_started"] == 1)

    # Real-window scripted input latency and explicit quit cleanup.
    perf_status = real / "status-window-perf.json"
    rc = run(
        [str(BIN), "--window-script", str(ROOT / "desktop/scripts/window-perf-script.json")],
        real / "window-perf.log",
        {"PB2_SPIKE_HEARTBEAT_MS": "0", "PB2_BRIDGE_REFRESH_DELAY_MS": "250",
         "PB2_SPIKE_STATUS_FILE": str(perf_status)},
        timeout=30,
    )
    assert rc == 0, "window perf script failed"
    perf = read_json(perf_status)
    check("input_samples", perf["input_to_frame_samples"], ">=10", perf["input_to_frame_samples"] >= 10)
    check("input_p95_ms", perf["input_to_frame_p95_ms"], BUDGETS["input_p95_ms_max"], perf["input_to_frame_p95_ms"] <= BUDGETS["input_p95_ms_max"])
    check("input_max_ms", perf["input_to_frame_max_ms"], BUDGETS["input_max_ms_max"], perf["input_to_frame_max_ms"] <= BUDGETS["input_max_ms_max"])
    cleanup_ok = (
        perf["phase"] == "stopped"
        and perf["tasks_started"] == 1
        and perf["tasks_stopped"] is True
        and perf["bridge_closed"] is True
        and perf["bridge_running"] is False
        and perf["bridge_joined"] is True
        and perf["quit_cleanup_count"] == 1
        and perf["operation"] == "刷新快照已取消"
        and perf["navigate_count"] >= 4
        and perf["dialog_open"] is False
        and perf["last_event"] == "quit cleanup complete"
    )
    check("window_perf_cleanup", cleanup_ok, True, cleanup_ok)

    results["d0_baseline_release"] = {
        "note": "M4 macOS arm64 baseline pinned-revision release spike before shell refactor (retained under docs/status/evidence/min34/baseline-release)",
        "cold_setup_ms_max": 64,
        "cold_first_poll_ms_max": 106,
        "idle_16s_setup_ms": 60,
        "idle_16s_first_poll_ms": 96,
        "idle_8000_cpu_s": 0.14,
        "idle_16000_cpu_s": 0.16,
        "idle_16000_rss_bytes": 173178880,
        "idle_marginal_cpu_s": 0.02,
        "idle_rss_growth_bytes": 65536,
        "headless_light_first_frame_ms": 36.92,
        "headless_light_p95_ms": 0.030,
        "headless_light_rss_bytes": 119734272,
        "headless_scroll_frames": 97,
        "scroll_frame_p95_ms": 0.680,
        "scroll_over_budget_frames": 0,
        "headless_scroll_rss_bytes": 124026880,
        "scripted_frame_p95_ms": 0.890,
        "scripted_rss_bytes_old_script": 122961920,
        "binary_size_approx_mib": 44,
    }
    summary = {"binary": str(BIN), "budgets": BUDGETS, "results": results, "failures": failures}
    (OUT / "perf-summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    for name, item in results.items():
        if name == "d0_baseline_release":
            continue
        print(f"{'PASS' if item['pass'] else 'FAIL'} {name}: actual={item['actual']} budget={item['budget']}")
    if failures:
        print("PERF GATE FAILED:", "; ".join(failures))
        return 1
    print("MIN34_RELEASE_PERF_GATE_PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
