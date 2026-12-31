#!/usr/bin/env bash
# MIN-66 real arm64 UI/guide gate: public CA QR (backend-reported page URL only),
# Wi-Fi-only gateway split and advanced WireGuard opt-in wording.
# Usage: min66-ca-qr-gate.sh <desktop-binary> <out-dir>
set -euo pipefail
BIN="${1:?usage: min66-ca-qr-gate.sh <desktop-binary> <out-dir>}"
OUT_IN="${2:?usage: min66-ca-qr-gate.sh <desktop-binary> <out-dir>}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, re, socket, subprocess, sys, tempfile

bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/min54-guide-script.json"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

def host_expected_lan():
    override = os.environ.get("MIN66_EXPECTED_LAN_IP", "").strip()
    if override:
        return override
    try:
        ifconfig = subprocess.check_output(["ifconfig"], text=True)
    except Exception:
        return None
    blocks, cur = [], []
    for line in ifconfig.splitlines():
        if line and not line[0].isspace():
            if cur:
                blocks.append(cur)
            cur = [line]
        elif cur:
            cur.append(line)
    if cur:
        blocks.append(cur)
    hardware = set()
    try:
        netsetup = subprocess.check_output(["networksetup", "-listallhardwareports"], text=True, stderr=subprocess.DEVNULL)
        port = None
        for line in netsetup.splitlines():
            line = line.strip()
            if line.startswith("Hardware Port:"):
                port = line.split(":", 1)[1].strip().lower()
            elif line.startswith("Device:") and port:
                device = line.split(":", 1)[1].strip()
                if any(k in port for k in ("wi-fi", "wifi", "ethernet", " lan")) and "bridge" not in port:
                    hardware.add(device)
    except Exception:
        pass
    candidates = []
    for block in blocks:
        name = block[0].split(":", 1)[0]
        flags = block[0].split("flags=", 1)[1].split("mtu", 1)[0] if "flags=" in block[0] else ""
        if "LOOPBACK" in flags or "POINTPOINT" in flags or "POINTOPOINT" in flags:
            continue
        if "UP" not in flags or "RUNNING" not in flags:
            continue
        inet = None
        status = None
        for line in block[1:]:
            s = line.strip()
            if s.startswith("inet "):
                inet = s.split()[1]
            elif s.startswith("status:"):
                status = s.split(":", 1)[1].strip()
        if not inet or status == "inactive" or (hardware and name not in hardware):
            continue
        parts = inet.split(".")
        if len(parts) != 4:
            continue
        try:
            nums = [int(p) for p in parts]
        except ValueError:
            continue
        private = nums[0] == 10 or (nums[0] == 172 and 16 <= nums[1] <= 31) or (nums[0] == 192 and nums[1] == 168)
        if private and not (nums[0] == 198 and nums[1] in (18, 19)):
            candidates.append((name, inet))
    if not candidates:
        return None
    candidates.sort()
    return candidates[0][1]

expected_lan = host_expected_lan()
if not expected_lan:
    raise SystemExit("cannot determine expected physical LAN IP; set MIN66_EXPECTED_LAN_IP")

def run(label, size, *, route=None, use_script=False, ca_port=0, at="0.9"):
    env = dict(os.environ)
    env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
    env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
    env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
    env["PB2_BIND_LOOPBACK"] = "1"
    env["PB2_PROXY_PORT"] = str(proxy_port)
    env["PB2_TRANSPARENT_PORT"] = str(transparent_port)
    env["PB2_WEB_PORT"] = "0"
    env["PB2_CA_PORT"] = str(ca_port)
    env["PB2_DATA_DIR"] = str(profile)
    if route:
        env["PB2_INITIAL_ROUTE"] = route
    args = [bin_path, "--scale", "1", "--theme", "light", "--realtime",
            "--size", size, "--at", at, "--settle",
            "--snap", str(out / f"{label}.png"), "--tree", str(out / f"{label}-tree.json")]
    if use_script:
        args[1:1] = ["--script", str(script)]
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, env=env)
    tree_text = (out / f"{label}-tree.json").read_text()
    tree = json.loads(tree_text)
    assert not tree.get("warnings"), f"{label} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{label} tree too small"
    assert "198.18.0.1" not in tree_text, f"{label} exposed TUN benchmark IP"
    png = out / f"{label}.png"
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
    return tree, tree_text

def element_text(tree_text, key):
    tree = json.loads(tree_text)
    for element in tree.get("elements", []):
        if element.get("key") == key:
            return element.get("text") or element.get("accessible_name") or ""
    raise AssertionError(f"missing element {key}")

proxy_port = free_port()
transparent_port = free_port()
ca_port = free_port()
with tempfile.TemporaryDirectory(prefix="proxybot-min66-ca-qr-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    # Bootstrap real engine temp profile/snapshot; scratch files stay in temp.
    seed_env = dict(os.environ)
    seed_env.update({
        "PB2_BRIDGE_REFRESH_DELAY_MS": "0", "PB2_SPIKE_HEARTBEAT_MS": "0",
        "PB2_WORKER_EVENT_REFRESH_MS": "10", "PB2_BIND_LOOPBACK": "1",
        "PB2_PROXY_PORT": str(proxy_port), "PB2_TRANSPARENT_PORT": str(transparent_port),
        "PB2_WEB_PORT": "0", "PB2_CA_PORT": str(ca_port), "PB2_DATA_DIR": str(profile),
    })
    subprocess.run([bin_path, "--scale", "1", "--theme", "light", "--realtime",
                    "--size", "920x720", "--at", "0.8", "--settle",
                    "--snap", str(pathlib.Path(tmp) / "seed.png"),
                    "--tree", str(pathlib.Path(tmp) / "seed-tree.json")],
                   check=True, stdout=subprocess.DEVNULL, env=seed_env)

    first_tree, first = run("first-open-core", "920x720", ca_port=ca_port, at="0.9")
    for key in ["guide-button", "guide-prompt", "nav-traffic", "nav-devices", "nav-gateway",
                "nav-setup", "bridge-toolbar", "refresh-button", "disconnect-button", "reconnect-button"]:
        assert f'"key": "{key}"' in first, f"first-open core missing {key}"
    assert "开始使用" in first and "公开 CA 二维码" in first
    assert "198.18.0.1" not in first

    setup_tree, setup = run("setup-ca-qr", "920x720", route="setup", ca_port=ca_port, at="0.9")
    for key in ["setup-ca-qr-panel", "setup-ca-qr-title", "setup-ca-qr-image",
                "setup-ca-qr-instructions", "setup-ca-qr-url"]:
        assert f'"key": "{key}"' in setup, f"setup QR missing {key}"
    for text in ["公开 CA 二维码", "扫码先打开公开 CA 页面", "下载公开 CA 证书（ca.crt）", "手动安装"]:
        assert text in setup, f"setup QR missing text {text}"
    qr_page = element_text(setup, "setup-ca-qr-url")
    expected_page = f"http://{expected_lan}:{ca_port}/"
    assert qr_page == f"公开 CA 页面：{expected_page}", qr_page
    assert expected_page in setup and "/ca.crt" not in qr_page
    assert f"CA：page={expected_page}" in setup

    guide_tree, guide = run("guide-public-ca-qr", "920x720", use_script=True, ca_port=ca_port, at="1.2")
    for key in ["guide-ca-qr-panel", "guide-ca-qr-title", "guide-ca-qr-image",
                "guide-ca-qr-instructions", "guide-ca-qr-url",
                "guide-section-http", "guide-section-singbox", "guide-section-wireguard",
                "guide-wifi-gateway-note", "guide-wireguard-advanced-note"]:
        assert f'"key": "{key}"' in guide, f"guide QR missing {key}"
    qr_page_guide = element_text(guide, "guide-ca-qr-url")
    assert qr_page_guide == f"公开 CA 页面：{expected_page}", qr_page_guide
    for text in ["推荐：通过 Wi‑Fi 设置接入（HTTP 代理 + 公开 CA 二维码）",
                 "手机只通过 Wi‑Fi 设置接入",
                 "不需要安装 WireGuard 客户端，也不需要手机 VPN",
                 "普通网关（Wi‑Fi-only）：SingBox 透明网关",
                 "需要 root/管理员权限、TUN/pf",
                 "外部 GPL-3.0 sing-box",
                 "Desktop 不自提权",
                 "改用第 1 节 HTTP 代理",
                 "高级/开发者 opt-in：WireGuard RC",
                 "手机必须安装 WireGuard 客户端、导入 peer 配置/QR 并启用 VPN",
                 "只改手机 Wi‑Fi 网关或 HTTP 代理无法完成 WireGuard 握手",
                 "不属于普通 Wi‑Fi-only 网关主流程",
                 "扫码先打开公开 CA 页面", "下载公开 CA 证书（ca.crt）", "手动安装",
                 "Android HTTPS / 用户 CA 说明",
                 "更多安全设置", "重启手机", "IP 设置 → 静态", "DHCP/自动"]:
        assert text in guide, f"guide missing text {text}"
    assert "用设备 WireGuard 客户端扫码/导入" not in guide
    assert "设备开启 WireGuard VPN 后访问" not in guide
    assert "需要 macOS 与管理员权限" not in guide
    assert "只有第 3 节 SingBox Beta 高级兼容路径需要本机管理员权限" not in guide

    gateway_tree, gateway = run("gateway-wifi-advanced-split", "920x720", route="gateway", ca_port=ca_port, at="0.9")
    for key in ["gateway-wifi-card", "gateway-wifi-title", "gateway-wifi-prerequisites",
                "gateway-wifi-availability", "gateway-wifi-doctor-overall",
                "gateway-wifi-doctor-check-box", "gateway-wifi-fallback", "gateway-wifi-controls",
                "d5-gateway-refresh", "d5-gateway-start-singbox", "d5-gateway-stop-singbox",
                "gateway-wireguard-advanced-card", "gateway-wireguard-advanced-title",
                "gateway-wireguard-advanced-note", "gateway-wireguard-doctor-overall",
                "gateway-wireguard-doctor-check-box", "gateway-wireguard-doctor-fallback",
                "gateway-wireguard-advanced-controls",
                "d5-gateway-start-wireguard", "d5-gateway-stop-wireguard"]:
        assert f'"key": "{key}"' in gateway, f"gateway split missing {key}"
    for text in ["普通网关（Wi‑Fi-only）：SingBox 透明网关",
                 "Xiaomi/MIUI Android 13 实测需进入 Wi‑Fi 详情 → IP 设置 → 静态",
                 "DNS=原路由器/DHCP 下发的值",
                 "HTTP 代理设为关闭、VPN=关闭",
                 "测试后改回 DHCP/自动并确认联网恢复",
                 "root/TUN/pf", "外部 GPL-3.0 sing-box", "Desktop 不自提权",
                 "回退 HTTP 代理", "高级/开发者 opt-in：WireGuard RC",
                 "WireGuard 客户端", "VPN", "不属于普通 Wi‑Fi-only 网关主流程",
                 "只读 doctor（SingBox/TUN/pf）", "只读 doctor（WireGuard VPN opt-in）",
                 "doctor overall=", "effective=singbox", "effective=wireguard"]:
        assert text in gateway, f"gateway split missing text {text}"
    assert gateway.find("gateway-wifi-card") < gateway.find("gateway-wireguard-advanced-card")
    assert "设备开启 WireGuard VPN 后访问" not in gateway
    assert "doctor overall=OK" not in gateway
    assert "可用性：doctor overall=OK" not in gateway

    unavail_tree, unavail = run("setup-ca-qr-unavailable", "920x720", route="setup", ca_port=0, at="0.9")
    assert '"key": "setup-ca-qr-unavailable"' in unavail
    assert '"key": "setup-ca-qr-image"' not in unavail
    assert "公开 CA 二维码暂不可用" in unavail
    assert "ca_port=0" in unavail
    assert "http://:0" not in unavail and "/ca.crt" not in element_text(unavail, "setup-ca-qr-unavailable")

print(f"MIN-66 CA QR gate ok: expected_lan={expected_lan} proxy_port={proxy_port} ca_port={ca_port} page={expected_page}",
      ", ".join(str(out / n) for n in [
          "first-open-core.png", "setup-ca-qr.png", "guide-public-ca-qr.png",
          "gateway-wifi-advanced-split.png", "setup-ca-qr-unavailable.png"]),
      "+ trees")
PY
