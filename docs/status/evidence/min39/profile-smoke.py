#!/usr/bin/env python3
"""MIN-39 / PB2-D2 release-binary profile lease, discovery and schema smoke."""
import json
import os
import signal
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import urllib.request

BINARY = sys.argv[1]
REPORT = sys.argv[2]

lines = []
def log(message):
    print(message, flush=True)
    lines.append(message)

def check(condition, message):
    if not condition:
        raise AssertionError(message)
    log(f"PASS {message}")

def reserve_ports():
    sockets = []
    ports = []
    while len(ports) < 4:
        sock = socket.socket()
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        if port not in ports:
            sockets.append(sock)
            ports.append(port)
        else:
            sock.close()
    for sock in sockets:
        sock.close()
    return {
        "proxy": ports[0],
        "transparent": ports[1],
        "web": ports[2],
        "ca": ports[3],
    }

def port_args(ports):
    return [
        "--proxy-port", str(ports["proxy"]),
        "--transparent-port", str(ports["transparent"]),
        "--web-port", str(ports["web"]),
        "--ca-port", str(ports["ca"]),
    ]

def base_args(data_dir, ports):
    return [
        "start", "--no-open", "--lan-ip", "127.0.0.1",
        "--data-dir", data_dir,
    ] + port_args(ports)

def clean_env():
    env = dict(os.environ)
    env.pop("PROXYBOT_DATA_DIR", None)
    env.pop("PROXYBOT_TRANSPARENT_BIND", None)
    return env

def start_server(data_dir, ports, log_path):
    handle = open(log_path, "wb")
    proc = subprocess.Popen(
        [BINARY] + base_args(data_dir, ports),
        stdout=handle,
        stderr=subprocess.STDOUT,
        env=clean_env(),
    )
    return proc, handle

def wait_ready(proc, web_port, log_path):
    deadline = time.time() + 20
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise AssertionError(
                f"proxybot exited early ({proc.returncode}): {open(log_path).read()}"
            )
        try:
            with urllib.request.urlopen(
                f"http://127.0.0.1:{web_port}/api/setup", timeout=1
            ) as response:
                if response.status == 200:
                    return
        except Exception as exc:
            last = exc
            time.sleep(0.05)
    raise AssertionError(f"web UI not ready: {last}")

def stop_gracefully(proc, log_path, timeout=15):
    proc.send_signal(signal.SIGINT)
    try:
        code = proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)
        raise AssertionError(f"SIGINT did not stop proxybot: {open(log_path).read()}")
    return code

def run_exit(data_dir, ports, timeout=15):
    result = subprocess.run(
        [BINARY] + base_args(data_dir, ports),
        capture_output=True,
        text=True,
        env=clean_env(),
        timeout=timeout,
    )
    return result

def assert_ports_free(ports):
    for host, port in [
        ("127.0.0.1", ports["proxy"]),
        ("127.0.0.1", ports["transparent"]),
        ("127.0.0.1", ports["web"]),
        ("127.0.0.1", ports["ca"]),
    ]:
        sock = socket.socket()
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            sock.bind((host, port))
        finally:
            sock.close()

def no_partial_init(data_dir):
    for rel in [
        "history.sqlite",
        "ca.pem",
        "ca.key",
        "profile.json",
        os.path.join("rules", "apps.yaml"),
        os.path.join("rules", "passthrough.txt"),
    ]:
        path = os.path.join(data_dir, rel)
        check(not os.path.exists(path), f"no partial side-effect file {rel}")

def read_discovery(data_dir):
    with open(os.path.join(data_dir, "profile.json"), encoding="utf-8") as handle:
        return json.load(handle)

tmpdir = tempfile.mkdtemp(prefix="proxybot-min39-smoke-")
processes = []
handles = []

def cleanup():
    for proc in processes:
        if proc.poll() is None:
            proc.kill()
            try:
                proc.wait(timeout=5)
            except Exception:
                pass
    for handle in handles:
        if not handle.closed:
            handle.close()

def main():
    try:
        # 1. Normal start publishes validated non-sensitive discovery metadata.
        dir_one = os.path.join(tmpdir, "profile-one")
        os.makedirs(dir_one)
        ports_one = reserve_ports()
        log_one = os.path.join(tmpdir, "one.log")
        first, handle = start_server(dir_one, ports_one, log_one)
        processes.append(first)
        handles.append(handle)
        wait_ready(first, ports_one["web"], log_one)
        discovery_one = read_discovery(dir_one)
        check(discovery_one["discovery_version"] == 1, "discovery_version is 1")
        check(discovery_one["app_version"] == "2.1.1", "discovery advertises package version")
        check(discovery_one["pid"] == first.pid, "discovery pid matches owner process")
        check(discovery_one["ui_url"] == f"http://127.0.0.1:{ports_one['web']}", "discovery UI URL matches web port")
        check(discovery_one["schema"] == {"generation": 1, "min_reader": 1, "max_writer": 1}, "discovery schema generation/min_reader/max_writer")
        check("proxy" in discovery_one["capabilities"], "discovery capabilities include proxy")
        raw_discovery = open(os.path.join(dir_one, "profile.json"), encoding="utf-8").read()
        check("PRIVATE KEY" not in raw_discovery and "token" not in raw_discovery.lower(), "discovery contains no secret/key/token fields")
        check(stat.S_IMODE(os.stat(os.path.join(dir_one, "profile.json")).st_mode) == 0o600, "discovery file mode is 0600")
        ca_before = open(os.path.join(dir_one, "ca.pem"), "rb").read()
        ca_key_before = open(os.path.join(dir_one, "ca.key"), "rb").read()
        db_before = open(os.path.join(dir_one, "history.sqlite"), "rb").read()
        discovery_bytes_before = open(os.path.join(dir_one, "profile.json"), "rb").read()

        # 2. Same-profile second instance fails typed/busy with occupant hints, no side effects.
        ignored_ports = reserve_ports()
        second = run_exit(dir_one, ignored_ports)
        check(second.returncode != 0, "same-profile second start fails non-zero")
        combined = second.stdout + second.stderr
        check("already in use" in combined, "busy error says profile already in use")
        check("ProxyBot 2.1.1" in combined, "busy error shows occupant version")
        check(f"http://127.0.0.1:{ports_one['web']}" in combined, "busy error shows existing Lite UI URL")
        check("--data-dir" in combined, "busy error suggests switching --data-dir")
        check(open(os.path.join(dir_one, "ca.pem"), "rb").read() == ca_before, "busy instance leaves CA unchanged")
        check(open(os.path.join(dir_one, "ca.key"), "rb").read() == ca_key_before, "busy instance leaves CA key unchanged")
        check(open(os.path.join(dir_one, "history.sqlite"), "rb").read() == db_before, "busy instance leaves SQLite unchanged")
        check(open(os.path.join(dir_one, "profile.json"), "rb").read() == discovery_bytes_before, "busy instance leaves discovery unchanged")
        assert_ports_free(ignored_ports)
        wait_ready(first, ports_one["web"], log_one)
        check(True, "first owner remains healthy after rejected second instance")

        # 3. Forged busy discovery is not trusted; SIGKILL recovery replaces stale metadata.
        forged = dict(discovery_one)
        forged["app_version"] = "9.9.9-forged"
        forged["ui_url"] = "http://127.0.0.1:1"
        forged["token"] = "super-secret-token"
        with open(os.path.join(dir_one, "profile.json"), "w", encoding="utf-8") as handle:
            json.dump(forged, handle)
        os.chmod(os.path.join(dir_one, "profile.json"), 0o600)
        other_ports = reserve_ports()
        forged_run = run_exit(dir_one, other_ports)
        check(forged_run.returncode != 0, "busy profile rejects instance despite tampered discovery")
        forged_text = forged_run.stdout + forged_run.stderr
        check("9.9.9-forged" not in forged_text and "super-secret-token" not in forged_text, "forged discovery fields are not trusted or echoed")
        first.kill()
        first.wait(timeout=10)
        check(os.path.exists(os.path.join(dir_one, "profile.json")), "SIGKILL leaves stale discovery file")
        second_ports = reserve_ports()
        log_two = os.path.join(tmpdir, "two.log")
        recovered, handle_two = start_server(dir_one, second_ports, log_two)
        processes.append(recovered)
        handles.append(handle_two)
        wait_ready(recovered, second_ports["web"], log_two)
        discovery_two = read_discovery(dir_one)
        check(discovery_two["pid"] == recovered.pid, "recovered owner publishes its own pid")
        check(discovery_two["instance_id"] != discovery_one["instance_id"], "recovered owner uses a fresh instance id")
        check(discovery_two["profile_hash"] == discovery_one["profile_hash"], "recovered owner keeps same profile hash")
        check(open(os.path.join(dir_one, "ca.pem"), "rb").read() == ca_before, "recovery preserves CA certificate")
        check(open(os.path.join(dir_one, "ca.key"), "rb").read() == ca_key_before, "recovery preserves CA key")
        code = stop_gracefully(recovered, log_two)
        check(code == 0, "graceful SIGINT exits 0")
        check(not os.path.exists(os.path.join(dir_one, "profile.json")), "graceful shutdown removes discovery metadata")
        assert_ports_free(second_ports)

        # 4. Newer incompatible schema rejected before any DB/CA/profile/listener write.
        schema_dir = os.path.join(tmpdir, "schema-newer")
        os.makedirs(schema_dir)
        db_path = os.path.join(schema_dir, "history.sqlite")
        conn = sqlite3.connect(db_path)
        conn.executescript(
            """
            CREATE TABLE requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                client_ip TEXT,
                scheme TEXT NOT NULL,
                method TEXT NOT NULL,
                host TEXT NOT NULL,
                path TEXT NOT NULL,
                status INTEGER,
                duration_ms INTEGER,
                app TEXT,
                app_source TEXT,
                req_headers TEXT NOT NULL,
                req_body BLOB,
                req_truncated INTEGER NOT NULL DEFAULT 0,
                resp_headers TEXT NOT NULL,
                resp_body BLOB,
                resp_truncated INTEGER NOT NULL DEFAULT 0,
                content_type TEXT,
                error TEXT
            );
            INSERT INTO requests (ts, scheme, method, host, path, req_headers, resp_headers)
            VALUES (100, 'http', 'GET', 'future.test', '/keep', '[]', '[]');
            CREATE TABLE proxybot_schema_meta (
                id INTEGER PRIMARY KEY,
                generation INTEGER NOT NULL,
                min_reader INTEGER NOT NULL,
                max_writer INTEGER NOT NULL
            );
            INSERT INTO proxybot_schema_meta VALUES (1, 2, 2, 2);
            """
        )
        conn.commit()
        conn.close()
        schema_bytes_before = open(db_path, "rb").read()
        schema_ports = reserve_ports()
        schema_run = run_exit(schema_dir, schema_ports)
        check(schema_run.returncode != 0, "newer incompatible schema fails non-zero")
        schema_text = schema_run.stdout + schema_run.stderr
        check("schema" in schema_text and "refusing before any write" in schema_text, "schema rejection explains pre-write refusal")
        check(open(db_path, "rb").read() == schema_bytes_before, "incompatible schema database bytes unchanged")
        check(not os.path.exists(os.path.join(schema_dir, "ca.pem")) and not os.path.exists(os.path.join(schema_dir, "ca.key")), "incompatible schema creates no CA")
        check(not os.path.exists(os.path.join(schema_dir, "profile.json")), "incompatible schema publishes no discovery")
        check(not os.path.exists(os.path.join(schema_dir, "rules", "apps.yaml")), "incompatible schema creates no rules")
        assert_ports_free(schema_ports)
        conn = sqlite3.connect(db_path)
        check(conn.execute("SELECT host, path FROM requests WHERE id=1").fetchone() == ("future.test", "/keep"), "incompatible schema preserves existing row")
        check(conn.execute("SELECT generation, min_reader, max_writer FROM proxybot_schema_meta").fetchone() == (2, 2, 2), "incompatible schema metadata unchanged")
        conn.close()

        # 5. Occupied port fails after lock, releases lock, leaves no DB/CA/rules/discovery.
        blocked_dir = os.path.join(tmpdir, "port-occupied")
        os.makedirs(blocked_dir)
        blocked_ports = reserve_ports()
        blocker = socket.socket()
        blocker.bind(("0.0.0.0", blocked_ports["proxy"]))
        blocker.listen(1)
        try:
            blocked_run = run_exit(blocked_dir, blocked_ports)
            check(blocked_run.returncode != 0, "occupied port fails non-zero")
            check("already in use" in (blocked_run.stdout + blocked_run.stderr), "occupied port error identifies in-use port")
            no_partial_init(blocked_dir)
        finally:
            blocker.close()
        blocked_log = os.path.join(tmpdir, "blocked-retry.log")
        retry, handle_retry = start_server(blocked_dir, blocked_ports, blocked_log)
        processes.append(retry)
        handles.append(handle_retry)
        wait_ready(retry, blocked_ports["web"], blocked_log)
        check(read_discovery(blocked_dir)["pid"] == retry.pid, "profile lock released after failed port probe and retry succeeds")
        code = stop_gracefully(retry, blocked_log)
        check(code == 0, "retry instance exits cleanly")
        check(not os.path.exists(os.path.join(blocked_dir, "profile.json")), "retry graceful exit clears discovery")

        log("MIN39_PROFILE_SMOKE_PASS")
    finally:
        with open(REPORT, "w", encoding="utf-8") as handle:
            handle.write("\n".join(lines) + "\n")
        cleanup()
        subprocess.run(["rm", "-rf", tmpdir], check=False)

if __name__ == "__main__":
    main()
