#!/usr/bin/env python3
"""PB2-D4 / MIN-37 traffic benchmark (macOS arm64): 100k history + continuous events.

Usage: desktop/scripts/traffic-bench.py <release-binary> <out-dir>

Records device, filtering/scroll timing, RSS, bounded loaded rows, detail cache,
mounted virtual rows, and continuous real proxy event handling. Writes
traffic-bench.json and logs into out-dir; exits non-zero on bound violations.
"""
import fcntl
import json
import os
import pathlib
import platform
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

BIN = pathlib.Path(sys.argv[1]).resolve()
OUT = pathlib.Path(sys.argv[2]).resolve()
OUT.mkdir(parents=True, exist_ok=True)
ROOT = pathlib.Path(__file__).resolve().parents[2]
MAX_LOADED_ROWS = 1000
MAX_CACHE_ENTRIES = 4
MAX_CACHE_BYTES = 512 * 1024
MAX_MOUNTED_ROWS = 64
MAX_RSS_BYTES = 512 * 1024 * 1024


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def run_time(cmd, log_path, time_path, env, timeout=40):
    with open(log_path, "w", encoding="utf-8") as log:
        proc = subprocess.run(
            ["/usr/bin/time", "-l", "-o", str(time_path), *cmd],
            stdout=log, stderr=subprocess.STDOUT, env=env, timeout=timeout,
        )
    text = pathlib.Path(time_path).read_text(encoding="utf-8", errors="replace")
    import re
    rss = int(re.search(r"(\d+)\s+maximum resident set size", text).group(1))
    real = float(re.search(r"([\d.]+)\s+real", text).group(1))
    return proc.returncode, {"real_s": real, "rss_bytes": rss}


def lock_free(path):
    if not path.exists():
        return True
    with open(path, "rb") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(f, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            return False


def ports_free(ports):
    ok = True
    for port in ports:
        s = socket.socket()
        # Accepted proxy connections can leave TIME_WAIT tuples; reuseaddr still
        # fails if a live listener/process owns the port, while allowing bind
        # after the closed listener's connections drain.
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", port))
        except OSError:
            ok = False
        finally:
            s.close()
    return ok


def seed_100k(profile, env, scratch):
    seed = subprocess.run(
        [str(BIN), "--snap", str(scratch / "seed.png"),
         "--tree", str(scratch / "seed.json"),
         "--size", "920x720", "--scale", "1", "--theme", "light",
         "--at", "0.2", "--settle"],
        stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT, env=env, timeout=30,
    )
    assert seed.returncode == 0, "bootstrap seed failed"
    conn = sqlite3.connect(profile / "history.sqlite")
    rows = []
    for i in range(100_000):
        rows.append((
            10_000 + i,
            "127.0.0.1" if i % 4 else "10.7.0.2",
            "gateway" if i % 4 == 0 else "local_proxy",
            "unknown",
            "confirmed" if i % 4 == 0 else "unknown",
            "https" if i % 3 == 0 else "http",
            "GET" if i % 3 == 0 else ("POST" if i % 3 == 1 else "PUT"),
            "api.fixture.invalid" if i % 2 == 0 else "cdn.fixture.invalid",
            f"/item/{i}",
            404 if i % 11 == 0 else 200,
            (i % 97) + 3,
            "[]", None, 0, "[]", None, 0,
            "WeChat" if i % 2 == 0 else "Douyin", "rule",
        ))
    conn.executemany(
        "INSERT INTO requests (ts, client_ip, source_type, identity_source, confidence, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated, app, app_source) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    conn.close()


def start_upstream(requests):
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(max(requests, 1))
    port = listener.getsockname()[1]

    def serve():
        for _ in range(requests):
            try:
                conn, _ = listener.accept()
            except OSError:
                break
            with conn:
                conn.settimeout(5)
                data = b""
                while b"\r\n\r\n" not in data:
                    chunk = conn.recv(4096)
                    if not chunk:
                        break
                    data += chunk
                conn.sendall(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                )
        listener.close()

    t = threading.Thread(target=serve, daemon=True)
    t.start()
    return port, t


def send_proxy(proxy_port, upstream_port, path):
    with socket.create_connection(("127.0.0.1", proxy_port), timeout=5) as s:
        s.sendall(
            f"GET http://127.0.0.1:{upstream_port}{path} HTTP/1.1\r\nHost: 127.0.0.1:{upstream_port}\r\nConnection: close\r\n\r\n".encode()
        )
        response = b""
        while True:
            chunk = s.recv(4096)
            if not chunk:
                break
            response += chunk
        return b"200 OK" in response


def main():
    with tempfile.TemporaryDirectory(prefix="proxybot-d4-bench-") as tmp_name:
        tmp = pathlib.Path(tmp_name)
        profile = tmp / "profile"
        headless = tmp / "headless"
        headless.mkdir()
        proxy_port = free_port()
        transparent_port = free_port()
        env = dict(os.environ)
        env.update({
            "PB2_DATA_DIR": str(profile),
            "PROXYBOT_DATA_DIR": str(profile),
            "PB2_BIND_LOOPBACK": "1",
            "PB2_PROXY_PORT": str(proxy_port),
            "PB2_TRANSPARENT_PORT": str(transparent_port),
            "PB2_SPIKE_HEARTBEAT_MS": "0",
            "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
            "PB2_WORKER_EVENT_REFRESH_MS": "10",
            "PB2_TRAFFIC_PAGE_LIMIT": "200",
            "PB2_TRAFFIC_ROWS": str(MAX_LOADED_ROWS),
        })
        seed_100k(profile, env, tmp)

        # A. Headless 100k history: filter, older pagination, detail, pause/resume,
        # scrolling; capture tree/status/RSS/time.
        status_path = OUT / "headless-status.json"
        env_headless = dict(env)
        env_headless["PB2_SPIKE_STATUS_FILE"] = str(status_path)
        tree_path = OUT / "headless-tree.json"
        snap_path = OUT / "headless.png"
        rc, timing = run_time(
            [str(BIN), "--script", str(ROOT / "desktop/scripts/d4-bench-script.json"),
             "--snap", str(snap_path), "--tree", str(tree_path),
             "--size", "920x720", "--scale", "1", "--theme", "light",
             "--at", "4.2", "--realtime", "--settle"],
            OUT / "headless.log", OUT / "headless-time.log", env_headless, timeout=30,
        )
        assert rc == 0, f"headless bench failed rc={rc}"
        tree = json.loads(tree_path.read_text(encoding="utf-8"))
        status = json.loads(status_path.read_text(encoding="utf-8"))
        assert not tree.get("warnings"), f"bench tree warnings: {tree.get('warnings')}"
        mounted = sum(1 for el in tree.get("elements", []) if str(el.get("key", "")).startswith("row-"))
        assert 0 < mounted <= MAX_MOUNTED_ROWS, f"mounted rows {mounted}"
        assert status.get("backend") == "proxybot-engine"
        assert status.get("traffic_filter_active") is True
        assert status.get("traffic_paused") is False
        assert status.get("traffic_detail_cache_entries", 0) <= MAX_CACHE_ENTRIES
        assert status.get("traffic_detail_cache_bytes", 0) <= MAX_CACHE_BYTES
        assert status.get("traffic_loaded_rows", MAX_LOADED_ROWS + 1) <= MAX_LOADED_ROWS
        assert status.get("traffic_total", 0) > 0
        assert status.get("bridge_joined") is True and status.get("tasks_stopped") is True
        assert timing["rss_bytes"] <= MAX_RSS_BYTES, f"headless RSS {timing['rss_bytes']}"
        headless_result = {
            "filter": "method=POST (d4-bench-script)",
            "wall_s": timing["real_s"],
            "rss_bytes": timing["rss_bytes"],
            "loaded_rows": status.get("traffic_loaded_rows"),
            "total_matching": status.get("traffic_total"),
            "mounted_rows": mounted,
            "cache_entries": status.get("traffic_detail_cache_entries"),
            "cache_bytes": status.get("traffic_detail_cache_bytes"),
            "tree_warnings": tree.get("warnings", []),
        }

        # B. Real-window 100k history + 40 continuous real proxy events.
        status_events = OUT / "continuous-status.json"
        env_events = dict(env)
        env_events["PB2_SPIKE_HEARTBEAT_MS"] = "0"
        env_events["PB2_SPIKE_EXIT_AFTER_MS"] = "6000"
        env_events["PB2_SPIKE_STATUS_FILE"] = str(status_events)
        upstream_port, upstream_thread = start_upstream(40)
        time_path = OUT / "continuous-time.log"
        log_file = open(OUT / "continuous.log", "w", encoding="utf-8")
        proc = subprocess.Popen(
            ["/usr/bin/time", "-l", "-o", str(time_path), str(BIN)],
            stdout=log_file, stderr=subprocess.STDOUT, env=env_events,
        )
        deadline = time.time() + 10
        while not status_events.exists() and time.time() < deadline:
            time.sleep(0.03)
        assert status_events.exists(), "continuous window did not start"
        # Wait for the real engine explicit proxy listener to be bound before
        # sending continuous proxy requests (status file is written at setup).
        listen_deadline = time.time() + 10
        while True:
            try:
                probe = socket.create_connection(("127.0.0.1", proxy_port), timeout=0.2)
                probe.close()
                break
            except OSError:
                assert time.time() < listen_deadline, "proxy listener did not start"
                time.sleep(0.03)
        sent = 0
        client_errors = []
        def worker(start):
            nonlocal sent
            for i in range(start, 40, 4):
                try:
                    if send_proxy(proxy_port, upstream_port, f"/load/{i}"):
                        sent += 1
                    else:
                        client_errors.append(f"bad response {i}")
                except OSError as error:
                    client_errors.append(f"{i}: {error}")
        threads = [threading.Thread(target=worker, args=(w,)) for w in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join(timeout=10)
        upstream_thread.join(timeout=5)
        proc.wait(timeout=15)
        log_file.close()
        assert proc.returncode == 0, f"continuous window failed rc={proc.returncode}"
        assert sent == 40, f"sent {sent}/40 errors={client_errors[:3]}"
        import re
        ttext = time_path.read_text(encoding="utf-8", errors="replace")
        rss = int(re.search(r"(\d+)\s+maximum resident set size", ttext).group(1))
        real = float(re.search(r"([\d.]+)\s+real", ttext).group(1))
        cstatus = json.loads(status_events.read_text(encoding="utf-8"))
        assert cstatus.get("phase") == "stopped"
        assert cstatus.get("bridge_joined") is True and cstatus.get("tasks_stopped") is True
        assert cstatus.get("traffic_loaded_rows", MAX_LOADED_ROWS + 1) <= MAX_LOADED_ROWS
        assert cstatus.get("traffic_live_received", 0) >= 40
        assert cstatus.get("traffic_detail_cache_bytes", 0) <= MAX_CACHE_BYTES
        assert cstatus.get("traffic_detail_cache_entries", 0) <= MAX_CACHE_ENTRIES
        assert rss <= MAX_RSS_BYTES, f"continuous RSS {rss}"
        assert ports_free((proxy_port, transparent_port))
        assert lock_free(profile / "profile.lock")
        continuous_result = {
            "requests_sent": sent,
            "window_real_s": real,
            "rss_bytes": rss,
            "live_received": cstatus.get("traffic_live_received"),
            "live_inserted": cstatus.get("traffic_live_inserted"),
            "live_filtered": cstatus.get("traffic_live_filtered"),
            "live_duplicates": cstatus.get("traffic_live_duplicates"),
            "live_overflow": cstatus.get("traffic_live_overflow"),
            "loaded_rows": cstatus.get("traffic_loaded_rows"),
            "cache_entries": cstatus.get("traffic_detail_cache_entries"),
            "cache_bytes": cstatus.get("traffic_detail_cache_bytes"),
            "ports_freed": True,
            "profile_lock_released": True,
        }
        summary = {
            "task": "MIN-37 / PB2-D4 traffic benchmark",
            "device": {
                "platform": platform.platform(),
                "machine": platform.machine(),
                "processor": platform.processor(),
                "python": platform.python_version(),
            },
            "history_rows_seeded": 100_000,
            "limits": {
                "max_loaded_rows": MAX_LOADED_ROWS,
                "max_cache_entries": MAX_CACHE_ENTRIES,
                "max_cache_bytes": MAX_CACHE_BYTES,
                "max_mounted_rows": MAX_MOUNTED_ROWS,
                "max_rss_bytes": MAX_RSS_BYTES,
            },
            "headless": headless_result,
            "continuous_events": continuous_result,
        }
        (OUT / "traffic-bench.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        lines = [
            f"device={platform.platform()} {platform.machine()}",
            f"history_rows=100000",
            f"headless: wall_s={headless_result['wall_s']} rss_bytes={headless_result['rss_bytes']} loaded_rows={headless_result['loaded_rows']} mounted_rows={headless_result['mounted_rows']} cache_entries={headless_result['cache_entries']} cache_bytes={headless_result['cache_bytes']}",
            f"continuous: requests={sent} wall_s={continuous_result['window_real_s']} rss_bytes={continuous_result['rss_bytes']} live_received={continuous_result['live_received']} live_inserted={continuous_result['live_inserted']} overflow={continuous_result['live_overflow']} loaded_rows={continuous_result['loaded_rows']} cache_entries={continuous_result['cache_entries']} cache_bytes={continuous_result['cache_bytes']}",
            "TRAFFIC_BENCH_PASS",
        ]
        (OUT / "traffic-bench.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        print("\n".join(lines))


if __name__ == "__main__":
    main()
