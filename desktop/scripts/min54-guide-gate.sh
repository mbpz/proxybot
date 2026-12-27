#!/usr/bin/env bash
# MIN-54 in-app usage guide evidence gate: real desktop binary + real engine
# temp profile; captures desktop/narrow guide screenshots and UI trees.
# Usage: min54-guide-gate.sh <desktop-binary> <out-dir>
set -euo pipefail
BIN="${1:?usage: min54-guide-gate.sh <desktop-binary> <out-dir>}"
OUT_IN="${2:?usage: min54-guide-gate.sh <desktop-binary> <out-dir>}"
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

base_env = dict(os.environ)
base_env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
base_env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
base_env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
base_env["PB2_BIND_LOOPBACK"] = "1"
proxy_port = free_port()
base_env["PB2_PROXY_PORT"] = str(proxy_port)
base_env["PB2_TRANSPARENT_PORT"] = str(free_port())
base_env["PB2_WEB_PORT"] = "0"
base_env["PB2_CA_PORT"] = "0"
base_env.pop("PB2_DATA_DIR", None)
base_env.pop("PROXYBOT_DATA_DIR", None)
base = ["--scale", "1", "--theme", "light", "--realtime"]

def run(label, size, *, route=None, use_script=False, at="0.9"):
    env = dict(base_env)
    if route:
        env["PB2_INITIAL_ROUTE"] = route
    args = [bin_path, *base, "--size", size, "--at", at, "--settle",
            "--snap", str(out / f"{label}.png"), "--tree", str(out / f"{label}-tree.json")]
    if use_script:
        args[1:1] = ["--script", str(script)]
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, env=env)
    tree_text = (out / f"{label}-tree.json").read_text()
    tree = json.loads(tree_text)
    assert not tree.get("warnings"), f"{label} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{label} tree too small"
    png = (out / f"{label}.png")
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
    return tree, tree_text

with tempfile.TemporaryDirectory(prefix="proxybot-min54-guide-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    base_env["PB2_DATA_DIR"] = str(profile)
    # Bootstrap/kick real engine snapshot in this temp profile.
    subprocess.run([bin_path, *base, "--size", "920x720", "--at", "0.8", "--settle",
                    "--snap", str(pathlib.Path(tmp) / "seed.png"),
                    "--tree", str(pathlib.Path(tmp) / "seed-tree.json")],
                   check=True, stdout=subprocess.DEVNULL, env=base_env)

    first_tree, first = run("first-open-prompt", "920x720", at="0.9")
    assert "guide-button" in first and "guide-prompt" in first
    assert "guide-prompt-proxy" in first and "guide-prompt-ca" in first
    assert "开始使用" in first
    assert re.search(r"HTTP 代理 \d+\.\d+\.\d+\.\d+:\d+", first), "first-open prompt missing dynamic proxy target"
    assert f":{proxy_port}" in first, "first-open prompt missing configured proxy port"
    assert "公开 CA 二维码" in first
    assert "隔空投送" in first and "系统文件" in first
    assert "只传公开 CA 证书（ca.crt）" in first and "绝不要传 ca.key" in first
    # Closed guide/prompt does not remove core controls.
    for key in ["app-header", "nav-traffic", "nav-devices", "nav-gateway", "nav-setup",
                "bridge-toolbar", "refresh-button", "disconnect-button", "reconnect-button"]:
        assert f'"key": "{key}"' in first, f"first-open tree missing core key {key}"
    assert '"key": "guide-modal"' not in first

    narrow_prompt_tree, narrow_prompt = run("first-open-prompt-narrow", "620x720", at="0.9")
    assert "guide-button" in narrow_prompt and "guide-prompt" in narrow_prompt
    assert "开始使用" in narrow_prompt
    assert "公开 CA 二维码" in narrow_prompt
    assert "隔空投送" in narrow_prompt and "系统文件" in narrow_prompt
    assert "只传公开 CA 证书（ca.crt）" in narrow_prompt and "绝不要传 ca.key" in narrow_prompt
    assert re.search(r"HTTP 代理 \d+\.\d+\.\d+\.\d+:\d+", narrow_prompt)
    assert f":{proxy_port}" in narrow_prompt
    assert '"key": "guide-modal"' not in narrow_prompt

    guide_tree, guide = run("guide-desktop", "920x720", use_script=True, at="0.9")
    for key in ["guide-modal", "guide-title", "guide-close-button", "guide-footer-close-button",
                "guide-dynamic", "guide-dynamic-http", "guide-dynamic-ca", "guide-dynamic-gateway",
                "guide-section-http", "guide-section-wireguard", "guide-section-singbox",
                "guide-section-pages", "guide-section-safety", "guide-http-step-1",
                "guide-http-step-2", "guide-http-step-3", "guide-ca-qr-panel",
                "guide-ca-qr-title", "guide-ca-qr-instructions", "guide-ca-qr-unavailable",
                "guide-android-ca-note", "guide-http-step-4",
                "guide-http-step-5", "guide-wifi-gateway-note",
                "guide-singbox-step-1", "guide-singbox-step-2", "guide-singbox-step-3",
                "guide-singbox-step-4", "guide-singbox-step-5",
                "guide-wireguard-advanced-note", "guide-wireguard-step-1", "guide-wireguard-step-2",
                "guide-wireguard-step-3", "guide-wireguard-step-4", "guide-wireguard-step-5",
                "guide-page-traffic",
                "guide-page-devices", "guide-page-gateway", "guide-page-setup",
                "guide-safety-1", "guide-stop-uninstall", "guide-troubleshooting"]:
        assert f'"key": "{key}"' in guide, f"guide-desktop missing {key}"
    for text in ["使用指南 · 开始使用", "推荐：通过 Wi‑Fi 设置接入（HTTP 代理 + 公开 CA 二维码）",
                 "普通网关（Wi‑Fi-only）：SingBox 透明网关", "高级/开发者 opt-in：WireGuard RC",
                 "页面说明（Traffic / Devices / Gateway / Setup）",
                 "最低排障", "停止/卸载", "ca.key", "显示 CA 证书", "公开 CA 二维码暂不可用",
                 "隔空投送", "系统文件", "只传公开 CA 证书（ca.crt）", "绝不要传 ca.key",
                 "Android HTTPS / 用户 CA 说明", "信任的凭据 → 用户",
                 "小米/MIUI 自带浏览器", "并非来自可信的授权中心", "curl --cacert",
                 "仅用于排查", "退出 60", "不会自动安装为系统根 CA",
                 "不要关闭或忽略安全警告",
                 "WireGuard RC opt-in 不需要管理员权限",
                 "手机只通过 Wi‑Fi 设置接入",
                 "不需要安装 WireGuard 客户端，也不需要手机 VPN",
                 "需要 root/管理员权限、TUN/pf",
                 "外部 GPL-3.0 sing-box",
                 "Desktop 不自提权",
                 "改用第 1 节 HTTP 代理",
                 "手机必须安装 WireGuard 客户端、导入 peer 配置/QR 并启用 VPN",
                 "不属于普通 Wi‑Fi-only 网关主流程"]:
        assert text in guide, f"guide-desktop missing text {text}"
    assert "WireGuard 验收矩阵未完成，不声称真机验收；需要 macOS 与管理员权限" not in guide
    assert "用设备 WireGuard 客户端扫码/导入" not in guide
    assert "设备开启 WireGuard VPN 后访问" not in guide
    assert re.search(r"HTTP 代理：\d+\.\d+\.\d+\.\d+:\d+", guide), "guide-desktop missing dynamic real proxy target"
    assert f":{proxy_port}" in guide, "guide-desktop missing real configured proxy port"
    assert "Gateway：" in guide and "公开 CA 二维码" in guide

    narrow_tree, narrow = run("guide-narrow", "620x720", use_script=True, at="0.9")
    for key in ["guide-modal", "guide-title", "guide-scroll", "guide-close-button",
                "guide-section-http", "guide-section-wireguard", "guide-section-singbox",
                "guide-section-pages", "guide-section-safety", "guide-troubleshooting"]:
        assert f'"key": "{key}"' in narrow, f"guide-narrow missing {key}"
    for text in ["推荐：通过 Wi‑Fi 设置接入（HTTP 代理 + 公开 CA 二维码）",
                 "普通网关（Wi‑Fi-only）：SingBox 透明网关",
                 "高级/开发者 opt-in：WireGuard RC", "最低排障", "关闭指南"]:
        assert text in narrow, f"guide-narrow missing {text}"

    setup_tree, setup = run("setup-guide-entry", "920x720", route="setup", at="0.9")
    for key in ["guide-button", "guide-entry-setup", "guide-entry-setup-text",
                "guide-entry-open-button"]:
        assert f'"key": "{key}"' in setup, f"setup tree missing {key}"
    assert "第一次使用？打开应用内使用指南" in setup

    gateway_tree, gateway = run("gateway-guide-entry", "920x720", route="gateway", at="0.9")
    for key in ["guide-button", "guide-entry-gateway", "guide-entry-gateway-text",
                "guide-entry-open-button"]:
        assert f'"key": "{key}"' in gateway, f"gateway tree missing {key}"
    assert "第一次使用？打开应用内使用指南" in gateway

print("MIN-54 guide gate ok:",
      ", ".join(str(out / n) for n in [
          "first-open-prompt.png", "first-open-prompt-narrow.png",
          "guide-desktop.png", "guide-narrow.png",
          "setup-guide-entry.png", "gateway-guide-entry.png"]),
      "+ trees")
PY
