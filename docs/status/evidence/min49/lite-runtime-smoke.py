#!/usr/bin/env python3
import base64
import concurrent.futures
import hashlib
import http.server
import json
import os
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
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

def reserve(host="127.0.0.1"):
    s = socket.socket()
    s.bind((host, 0))
    port = s.getsockname()[1]
    s.close()
    return port

def read_until(sock, needle, limit=65536):
    data = b""
    while needle not in data:
        chunk = sock.recv(4096)
        if not chunk:
            break
        data += chunk
        if len(data) > limit:
            raise AssertionError("header exceeded limit")
    return data

def read_all(sock, limit=2 * 1024 * 1024):
    data = b""
    while True:
        try:
            chunk = sock.recv(4096)
        except socket.timeout:
            break
        if not chunk:
            break
        data += chunk
        if len(data) > limit:
            raise AssertionError("body exceeded limit")
    return data

def parse_headers(raw):
    head, _, rest = raw.partition(b"\r\n\r\n")
    lines_ = head.decode("latin1").split("\r\n")
    headers = {}
    for line in lines_[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    return lines_[0], headers, rest

def curl_http_via(proxy_addr, upstream_addr, path):
    s = socket.create_connection(proxy_addr, timeout=5)
    host = f"{upstream_addr[0]}:{upstream_addr[1]}"
    req = (
        f"GET http://{host}{path} HTTP/1.1\r\n"
        f"Host: {host}\r\nConnection: close\r\n\r\n"
    )
    s.sendall(req.encode())
    data = read_all(s)
    s.close()
    head, _, body = data.partition(b"\r\n\r\n")
    text = data.decode("latin1")
    return head.decode("latin1"), body, text

def api_json(web_port, path):
    with urllib.request.urlopen(f"http://127.0.0.1:{web_port}{path}", timeout=5) as resp:
        return json.loads(resp.read().decode())

def wait_setup(web_port, timeout=10):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            return api_json(web_port, "/api/setup")
        except Exception as exc:
            last = exc
            time.sleep(0.1)
    raise AssertionError(f"web UI did not become ready: {last}")

def wait_request(web_port, path, timeout=5):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            page = api_json(web_port, "/api/requests?limit=200")
            for item in page.get("items", []):
                if item.get("path") == path:
                    return item
        except Exception as exc:
            last = exc
        time.sleep(0.05)
    raise AssertionError(f"request {path} not captured: {last}")

def wait_ws(web_port, host, timeout=5):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            frames = api_json(web_port, f"/api/ws?host={host}&limit=500")
            c2s = [f for f in frames if f.get("direction") == "c2s" and f.get("payload") == "hello"]
            s2c = [f for f in frames if f.get("direction") == "s2c" and f.get("payload") == "echo:hello"]
            if c2s and s2c:
                return frames
        except Exception:
            pass
        time.sleep(0.05)
    raise AssertionError("websocket frames not captured")

class HttpHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        body = f"smoke-ok {self.path}".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass

class SmokeHttpServer(http.server.ThreadingHTTPServer):
    request_queue_size = 128

def start_http_upstream():
    server = SmokeHttpServer(("127.0.0.1", 0), HttpHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, server.server_address

def start_ws_upstream():
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", 0))
    listener.listen(8)
    addr = listener.getsockname()
    stop = threading.Event()

    def handle(conn):
        try:
            conn.settimeout(5)
            raw = read_until(conn, b"\r\n\r\n")
            _, headers, _ = parse_headers(raw)
            key = headers["sec-websocket-key"]
            accept = base64.b64encode(
                hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
            ).decode()
            conn.sendall(
                (
                    "HTTP/1.1 101 Switching Protocols\r\n"
                    "Upgrade: websocket\r\nConnection: Upgrade\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
                ).encode()
            )
            while not stop.is_set():
                head = conn.recv(2)
                if len(head) < 2:
                    break
                opcode = head[0] & 0x0F
                masked = head[1] & 0x80
                length = head[1] & 0x7F
                if length == 126:
                    length = int.from_bytes(conn.recv(2), "big")
                elif length == 127:
                    length = int.from_bytes(conn.recv(8), "big")
                mask = conn.recv(4) if masked else b"\x00\x00\x00\x00"
                payload = b""
                while len(payload) < length:
                    payload += conn.recv(length - len(payload))
                if masked:
                    payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
                if opcode == 8:
                    break
                if opcode == 1:
                    reply = ("echo:" + payload.decode()).encode()
                    conn.sendall(bytes([0x81, len(reply)]) + reply)
        except Exception:
            pass
        finally:
            try:
                conn.close()
            except Exception:
                pass

    def loop():
        listener.settimeout(0.2)
        while not stop.is_set():
            try:
                conn, _ = listener.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=handle, args=(conn,), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()
    return listener, addr, stop

def masked_text(text):
    payload = text.encode()
    mask = bytes([0x11, 0x22, 0x33, 0x44])
    frame = bytes([0x81, 0x80 | len(payload)]) + mask
    return frame + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))

def ws_via_proxy(proxy_port, ws_addr):
    s = socket.create_connection(("127.0.0.1", proxy_port), timeout=5)
    host = f"{ws_addr[0]}:{ws_addr[1]}"
    req = (
        f"GET http://{host}/ws HTTP/1.1\r\nHost: {host}\r\n"
        "Upgrade: websocket\r\nConnection: Upgrade\r\n"
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
        "Sec-WebSocket-Version: 13\r\n\r\n"
    )
    s.sendall(req.encode())
    raw = read_until(s, b"\r\n\r\n")
    status, _, rest = parse_headers(raw)
    check(status.startswith("HTTP/1.1 101"), "explicit proxy accepted websocket upgrade")
    s.sendall(masked_text("hello"))
    buf = rest
    while len(buf) < 2:
        buf += s.recv(64)
    length = buf[1] & 0x7F
    while len(buf) < 2 + length:
        buf += s.recv(64)
    echoed = buf[2:2 + length].decode()
    s.close()
    check(echoed == "echo:hello", "websocket echo frame forwarded through proxy")
    return echoed

def start_tls_upstream(cert, key):
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", 0))
    listener.listen(8)
    addr = listener.getsockname()
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    stop = threading.Event()

    def loop():
        listener.settimeout(0.2)
        while not stop.is_set():
            try:
                conn, _ = listener.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=handle_tls, args=(conn, ctx), daemon=True).start()

    def handle_tls(conn, ctx):
        try:
            conn.settimeout(5)
            tls = ctx.wrap_socket(conn, server_side=True)
            data = read_until(tls, b"\r\n\r\n")
            if not data:
                return
            body = b"tls-smoke-ok"
            tls.sendall(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n"
                + f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n".encode()
                + body
            )
            try:
                tls.unwrap()
            except Exception:
                pass
        except Exception:
            pass
        finally:
            try:
                conn.close()
            except Exception:
                pass

    threading.Thread(target=loop, daemon=True).start()
    return listener, addr, stop

def tls_via_proxy(proxy_port, host, port, ca_pem, path):
    raw = socket.create_connection(("127.0.0.1", proxy_port), timeout=5)
    raw.settimeout(10)
    raw.sendall(
        f"CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n".encode()
    )
    head = read_until(raw, b"\r\n\r\n")
    status, _, _ = parse_headers(head)
    check(status.startswith("HTTP/1.1 200"), f"proxy accepted CONNECT {host}:{port} for {path}")
    ctx = ssl.create_default_context(cafile=ca_pem)
    tls = ctx.wrap_socket(raw, server_hostname=host)
    tls.sendall(f"GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n".encode())
    data = read_all(tls)
    tls.close()
    text = data.decode("latin1")
    head, _, body = text.partition("\r\n\r\n")
    check("200 OK" in head and len(body) > 0, f"TLS MITM response received for {path}")
    return head, body

def ensure_free_ports(ports):
    for host, port in ports:
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind((host, port))
        finally:
            s.close()

def wait_exit(proc, timeout=10):
    try:
        return proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
        raise AssertionError("proxybot did not exit after SIGINT")

def start_proxybot(binary, data_dir, proxy_port, transparent_port, web_port, ca_port, out_path):
    out = open(out_path, "wb")
    proc = subprocess.Popen(
        [
            binary, "start", "--no-open",
            "--proxy-port", str(proxy_port),
            "--transparent-port", str(transparent_port),
            "--web-port", str(web_port),
            "--ca-port", str(ca_port),
            "--lan-ip", "127.0.0.1",
            "--data-dir", data_dir,
        ],
        stdout=out,
        stderr=subprocess.STDOUT,
    )
    setup = wait_setup(web_port)
    return proc, out, setup

def main():
    tmpdir = tempfile.mkdtemp(prefix="proxybot-min48-smoke-")
    data_dir = os.path.join(tmpdir, "data")
    os.makedirs(data_dir)
    proxy_port = reserve("0.0.0.0")
    transparent_port = reserve("127.0.0.1")
    web_port = reserve("127.0.0.1")
    ca_port = reserve("0.0.0.0")
    log(f"binary={BINARY}")
    log(f"data_dir={data_dir}")
    log(f"ports proxy={proxy_port} transparent={transparent_port} web={web_port} ca={ca_port}")

    http_server, http_addr = start_http_upstream()
    ws_listener, ws_addr, ws_stop = start_ws_upstream()
    upstreams = [(http_server, None), (ws_listener, ws_stop)]
    tls_listener = None
    tls_stop = None
    proc = None
    out = None
    try:
        proc, out, setup = start_proxybot(
            BINARY, data_dir, proxy_port, transparent_port, web_port, ca_port,
            os.path.join(tmpdir, "proxybot-run1.log"),
        )
        log(f"setup.platform={setup['platform']} proxy_port={setup['proxy_port']} transparent_port={setup['transparent_port']} web_port={setup['web_port']} ca_port={setup['ca_port']}")
        log(f"setup.ca_url={setup['ca_url']} passthrough_path={setup['passthrough_path']}")
        expected_platform = "macos" if sys.platform == "darwin" else sys.platform
        check(setup["platform"] == expected_platform and setup["proxy_port"] == proxy_port and setup["transparent_port"] == transparent_port, "CLI/Web setup metadata matches start arguments")
        check(setup["ca_url"] == f"http://127.0.0.1:{ca_port}/ca.crt", "CA URL preserved")
        check(setup["web_port"] == web_port and setup["ca_port"] == ca_port, "web/CA ports preserved")

        ca_pem_path = os.path.join(data_dir, "ca.pem")
        ca_key_path = os.path.join(data_dir, "ca.key")
        check(os.path.exists(ca_pem_path) and os.path.exists(ca_key_path), "runtime generated ca.pem/ca.key in data dir")
        with urllib.request.urlopen(f"http://127.0.0.1:{ca_port}/ca.crt", timeout=5) as resp:
            served_ca = resp.read()
        with open(ca_pem_path, "rb") as handle:
            file_ca = handle.read()
        check(served_ca == file_ca, "CA page serves persisted ca.pem bytes")
        with urllib.request.urlopen(f"http://127.0.0.1:{web_port}/", timeout=5) as resp:
            index_html = resp.read().decode()
        check(resp.status == 200 and "<html" in index_html.lower(), "embedded Web UI index served")
        check(api_json(web_port, "/api/gateway/status").get("source") in ("none", "singbox", "wireguard"), "gateway status endpoint reachable")

        head, body, _ = curl_http_via(("127.0.0.1", proxy_port), http_addr, "/http-smoke")
        check(body == b"smoke-ok /http-smoke", "explicit HTTP proxy forwarded local upstream response")
        row = wait_request(web_port, "/http-smoke")
        check(row["host"] == "127.0.0.1" and row["scheme"] == "http" and row["status"] == 200, "explicit HTTP request captured in SQLite/API")
        detail = api_json(web_port, f"/api/requests/{row['id']}")
        check(detail["resp_body"]["text"] == "smoke-ok /http-smoke", "explicit HTTP response body captured")

        head, body, _ = curl_http_via(("127.0.0.1", transparent_port), http_addr, "/transparent-smoke")
        check(body == b"smoke-ok /transparent-smoke", "transparent adapter forwarded plain HTTP request")
        trow = wait_request(web_port, "/transparent-smoke")
        check(trow["status"] == 200 and trow["source_type"] == "local_proxy", "transparent HTTP request captured")

        ws_via_proxy(proxy_port, ws_addr)
        frames = wait_ws(web_port, "127.0.0.1")
        log(f"ws_frames={len(frames)} c2s_payload=hello s2c_payload=echo:hello host=127.0.0.1")

        tls_head, tls_body = tls_via_proxy(proxy_port, "example.com", 443, ca_pem_path, "/")
        log(f"tls_mitm upstream=example.com status=200 body_bytes={len(tls_body)}")
        tls_row = wait_request(web_port, "/")
        check(tls_row["host"] == "example.com" and tls_row["scheme"] == "https" and tls_row["status"] == 200, "TLS MITM request captured with host/scheme/status")
        deadline = time.time() + 5
        tls_detail = None
        while time.time() < deadline:
            tls_detail = api_json(web_port, f"/api/requests/{tls_row['id']}")
            if tls_detail.get("resp_body", {}).get("text"):
                break
            time.sleep(0.05)
        check(bool(tls_detail["resp_body"]["text"]), "TLS MITM response body captured")
        tls_hosts = api_json(web_port, "/api/tls/hosts")
        check(any(h["host"] == "example.com" for h in tls_hosts), "TLS attempt host recorded")

        def one_burst(index):
            head, body, _ = curl_http_via(("127.0.0.1", proxy_port), http_addr, f"/burst-{index}")
            return body
        with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
            bodies = list(pool.map(one_burst, range(24)))
        mismatches = [
            (index, body[:200])
            for index, body in enumerate(bodies)
            if body != f"smoke-ok /burst-{index}".encode()
        ]
        if mismatches:
            log(f"burst_mismatches={mismatches!r}")
        check(not mismatches, "24 concurrent capture requests succeeded")
        deadline = time.time() + 5
        burst_count = 0
        while time.time() < deadline:
            page = api_json(web_port, "/api/requests?limit=200")
            burst_count = sum(1 for item in page.get("items", []) if item.get("path", "").startswith("/burst-"))
            if burst_count == 24:
                break
            time.sleep(0.05)
        check(burst_count == 24, "concurrent burst requests all captured")

        out.flush()
        proc.send_signal(signal.SIGINT)
        code = wait_exit(proc)
        out.close()
        log(f"run1 exit_code={code}")
        check(code == 0, "run1 exited cleanly after SIGINT")
        ensure_free_ports([("0.0.0.0", proxy_port), ("127.0.0.1", transparent_port), ("127.0.0.1", web_port), ("0.0.0.0", ca_port)])
        log("PASS all proxy/transparent/web/CA ports released after shutdown/join")

        proc, out, setup = start_proxybot(
            BINARY, data_dir, proxy_port, transparent_port, web_port, ca_port,
            os.path.join(tmpdir, "proxybot-run2.log"),
        )
        log("restarted proxybot on same ports and data dir")
        old_page = api_json(web_port, "/api/requests?limit=200")
        old_paths = {item["path"] for item in old_page.get("items", [])}
        check({"/http-smoke", "/transparent-smoke", "/"} <= old_paths, "restart preserved SQLite capture history")
        head, body, _ = curl_http_via(("127.0.0.1", proxy_port), http_addr, "/after-restart")
        check(body == b"smoke-ok /after-restart", "proxy capture works after restart")
        wait_request(web_port, "/after-restart")
        out.flush()
        proc.send_signal(signal.SIGINT)
        code = wait_exit(proc)
        out.close()
        log(f"run2 exit_code={code}")
        check(code == 0, "run2 exited cleanly after SIGINT")
        ensure_free_ports([("0.0.0.0", proxy_port), ("127.0.0.1", transparent_port), ("127.0.0.1", web_port), ("0.0.0.0", ca_port)])
        log("PASS ports released again after restart shutdown")
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            try:
                proc.wait(timeout=5)
            except Exception:
                pass
        if out is not None and not out.closed:
            out.close()
        for listener, stop in upstreams:
            if stop is not None:
                stop.set()
            try:
                listener.shutdown(socket.SHUT_RDWR)
            except Exception:
                pass
            try:
                listener.close()
            except Exception:
                pass
        try:
            http_server.shutdown()
            http_server.server_close()
        except Exception:
            pass
        subprocess.run(["rm", "-rf", tmpdir], check=False)

    log("LITE_RUNTIME_SMOKE_PASS")

if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        log(f"FAIL {exc}")
        with open(REPORT, "w") as handle:
            handle.write("\n".join(lines) + "\n")
        raise
    with open(REPORT, "w") as handle:
        handle.write("\n".join(lines) + "\n")
