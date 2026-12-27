#!/usr/bin/env bash
# Deterministic headless regression gate for the PB2-D3 Rune production shell.
# Usage: headless-gate.sh <shell-binary> [out-dir]
set -euo pipefail
BIN="${1:?usage: headless-gate.sh <shell-binary> [out-dir]}"
OUT_IN="${2:-desktop/artifacts/headless-gate}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, subprocess, sys
bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/headless-script.json"
env = dict(os.environ)
env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
base = ["--size", "920x720", "--scale", "1", "--theme", "light"]
subprocess.run([bin_path, "--snap", str(out / "light.png"), "--tree", str(out / "light-tree.json"),
                *base, "--at", "0.6"], check=True, stdout=subprocess.DEVNULL, env=env)
subprocess.run([bin_path, "--script", str(script), "--snap", str(out / "script-setup.png"),
                "--tree", str(out / "script-setup-tree.json"), *base, "--at", "2.25", "--settle"],
               check=True, stdout=subprocess.DEVNULL, env=env)
subprocess.run([bin_path, "--script", str(script), "--snap", str(out / "script-final.png"),
                "--tree", str(out / "script-final-tree.json"), *base, "--at", "4.0", "--settle"],
               check=True, stdout=subprocess.DEVNULL, env=env)
lt = json.loads((out / "light-tree.json").read_text())
st = json.loads((out / "script-setup-tree.json").read_text())
ft = json.loads((out / "script-final-tree.json").read_text())
ls = (out / "light-tree.json").read_text()
ss = (out / "script-setup-tree.json").read_text()
fs = (out / "script-final-tree.json").read_text()
for tree, name in [(lt, "light"), (st, "setup"), (ft, "final")]:
    assert not tree.get("warnings"), f"{name} tree has warnings: {tree.get('warnings')}"
    plt = tree.get("elements", [])
    assert len(plt) > 20, f"{name} tree too small"
for key in ["app-root", "app-header", "theme-toggle", "copy-diagnostics-button", "quit-button",
            "nav-traffic", "nav-devices", "nav-gateway", "nav-setup", "bridge-toolbar",
            "refresh-button", "cancel-button", "disconnect-button", "reconnect-button",
            "draft-input", "copy-button", "paste-button", "rows-scroll", "row-0", "bridge-status"]:
    assert key in ls, f"light tree missing {key}"
assert "中文" in ls and "你好，ProxyBot！" in ls, "light tree missing Chinese text"
assert "设置与诊断" in ss and "diagnostics-card" in ss, "setup navigation/diagnostics card missing at 2.25s"
assert "Setup · 设置与诊断" in ss, "setup page title missing"
assert "脚本输入：你好 Rune" in fs, "scripted Chinese typing did not reach draft"
assert "中文IME提交" in fs, "scripted IME preedit/commit did not reach draft"
assert "粘贴脚本文本" in fs, "scripted paste did not reach draft"
assert "流量已清除" in fs and "traffic-empty" in fs, "danger confirm did not clear to empty state"
assert "confirm-modal" not in fs, "confirmation modal should close after confirm"
assert "toast-stack" in fs, "toast stack missing after operations"
assert '"key": "row-0"' not in fs, "row-0 should be gone after clear"
for name in ["light.png", "script-setup.png", "script-final.png"]:
    png = out / name
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{name} missing/invalid"
print(f"headless gate ok: {out}/light.png, {out}/script-setup.png, {out}/script-final.png + trees")
PY
