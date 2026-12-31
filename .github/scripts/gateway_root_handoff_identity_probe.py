#!/usr/bin/env python3
"""End-to-end profile handoff identity probe for root Gateway validation.

Reads the one-time handoff token from the running supervisor's private
sing-box config, sends real HTTP requests through the ProxyBot proxy, and
checks the recorded identity in the explicit profile's history.sqlite. The
token and key material stay in memory: nothing here prints or writes them.
"""

from __future__ import annotations

import argparse
import json
import socket
import ssl
import sqlite3
import sys
import time
import uuid
from pathlib import Path


def _recv_headers(sock: socket.socket, limit: int = 65536) -> bytes:
    data = b""
    while b"\r\n\r\n" not in data and len(data) < limit:
        chunk = sock.recv(4096)
        if not chunk:
            break
        data += chunk
    return data


def _plain_proxy_get(host: str, port: int, url: str, token: str | None) -> str:
    sock = socket.create_connection((host, port), timeout=20)
    try:
        headers = [
            f"GET {url} HTTP/1.1",
            "Host: example.com",
            "Connection: close",
        ]
        if token is not None:
            headers.append(f"X-ProxyBot-Handoff: {token}")
        request = "\r\n".join(headers) + "\r\n\r\n"
        sock.sendall(request.encode("ascii"))
        sock.settimeout(5)
        data = b""
        try:
            while len(data) < 65536:
                chunk = sock.recv(4096)
                if not chunk:
                    break
                data += chunk
        except (TimeoutError, socket.timeout):
            pass
        return data.decode("utf-8", errors="replace")
    finally:
        sock.close()


def _tls_proxy_get(host: str, port: int, path: str, token: str) -> str:
    sock = socket.create_connection((host, port), timeout=20)
    try:
        connect = (
            "CONNECT example.com:443 HTTP/1.1\r\n"
            "Host: example.com:443\r\n"
            f"X-ProxyBot-Handoff: {token}\r\n"
            "Connection: keep-alive\r\n\r\n"
        )
        sock.sendall(connect.encode("ascii"))
        response = _recv_headers(sock)
        first = response.split(b"\r\n", 1)[0].decode("latin-1", errors="replace")
        if " 200" not in first:
            raise RuntimeError(f"proxy CONNECT did not return 200: {first}")
        context = ssl._create_unverified_context()
        with context.wrap_socket(sock, server_hostname="example.com") as tls:
            request = (
                f"GET {path} HTTP/1.1\r\n"
                "Host: example.com\r\n"
                "Connection: close\r\n\r\n"
            )
            tls.sendall(request.encode("ascii"))
            tls.settimeout(10)
            data = b""
            try:
                while len(data) < 65536:
                    chunk = tls.recv(4096)
                    if not chunk:
                        break
                    data += chunk
            except (TimeoutError, socket.timeout):
                pass
            return data.decode("utf-8", errors="replace")
    finally:
        sock.close()


def _wait_row(
    history: Path, path: str, timeout_secs: float = 25.0
) -> tuple[str, str | None, str, str, str]:
    deadline = time.time() + timeout_secs
    last_error = "no row"
    while time.time() < deadline:
        try:
            connection = sqlite3.connect(f"file:{history}?mode=ro", uri=True)
            try:
                row = connection.execute(
                    "SELECT source_type, client_ip, identity_source, confidence, status "
                    "FROM requests WHERE path = ? ORDER BY id DESC LIMIT 1",
                    (path,),
                ).fetchone()
            finally:
                connection.close()
            if row is not None:
                return row
        except sqlite3.Error as error:
            last_error = type(error).__name__
        time.sleep(0.5)
    raise RuntimeError(f"no history row for {path} ({last_error})")


def _load_token(state_file: Path, config_override: Path | None) -> str:
    if config_override is not None:
        config_path = config_override
    else:
        state = json.loads(state_file.read_text(encoding="utf-8"))
        log_dir = Path(state["log_dir"])
        config_path = log_dir / "singbox.json"
    config = json.loads(config_path.read_text(encoding="utf-8"))
    for outbound in config.get("outbounds", []):
        if outbound.get("tag") == "mitm":
            token = outbound.get("headers", {}).get("X-ProxyBot-Handoff")
            if isinstance(token, str) and token.startswith("v1."):
                return token
    raise RuntimeError("running sing-box config has no handoff token")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state-file", type=Path, required=True)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--config", type=Path, help="override sing-box config path for local tests")
    parser.add_argument("--proxy-host", default="127.0.0.1")
    parser.add_argument("--proxy-port", type=int, default=8088)
    parser.add_argument("--client-ip", default="192.168.3.235")
    args = parser.parse_args(argv)

    history = args.profile / "history.sqlite"
    key_file = args.profile / "gateway-handoff.json"
    if not history.is_file():
        print(f"FAIL: handoff identity: missing profile history {history}")
        return 1
    if not key_file.is_file():
        print("FAIL: handoff identity: profile gateway-handoff.json missing")
        return 1

    token = _load_token(args.state_file, args.config)
    marker = uuid.uuid4().hex[:10]

    baseline_path = f"/t07-baseline-{marker}"
    _plain_proxy_get(
        args.proxy_host,
        args.proxy_port,
        f"http://example.com{baseline_path}",
        None,
    )
    baseline = _wait_row(history, baseline_path)
    if baseline[0] != "local_proxy" or baseline[2] != "unknown":
        print(
            "FAIL: handoff identity negative baseline "
            f"source_type={baseline[0]} identity_source={baseline[2]}"
        )
        return 1
    print("PASS: handoff identity baseline without token stays local_proxy/unknown")

    forged_path = f"/t07-forged-{marker}"
    tampered = token[:-1] + ("A" if token[-1] != "A" else "B")
    _plain_proxy_get(
        args.proxy_host,
        args.proxy_port,
        f"http://example.com{forged_path}",
        tampered,
    )
    forged = _wait_row(history, forged_path)
    if forged[0] != "local_proxy" or forged[2] != "unknown":
        print(
            "FAIL: handoff identity forged token elevated "
            f"source_type={forged[0]} identity_source={forged[2]}"
        )
        return 1
    print("PASS: handoff identity forged token is rejected")

    handoff_path = f"/t07-handoff-{marker}"
    _tls_proxy_get(args.proxy_host, args.proxy_port, handoff_path, token)
    handoff = _wait_row(history, handoff_path)
    source_type, client_ip, identity_source, confidence, status = handoff
    ok = (
        source_type == "gateway"
        and client_ip == args.client_ip
        and identity_source == "tun_source_ip"
        and confidence == "inferred"
        and status is not None
    )
    if not ok:
        print(
            "FAIL: handoff identity mismatch "
            f"source_type={source_type} client_ip={client_ip} "
            f"identity_source={identity_source} confidence={confidence}"
        )
        return 1
    print(
        "PASS: handoff identity verified "
        f"source_type={source_type} client_ip={client_ip} "
        f"identity_source={identity_source} confidence={confidence}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
