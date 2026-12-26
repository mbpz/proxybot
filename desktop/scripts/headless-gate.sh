#!/usr/bin/env bash
# Deterministic headless regression gate for the MIN-32 Rune spike.
# Usage: headless-gate.sh <spike-binary> [out-dir]
set -euo pipefail
BIN="${1:?usage: headless-gate.sh <spike-binary> [out-dir]}"
OUT_IN="${2:-desktop/artifacts/headless-gate}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, pathlib, subprocess, sys
bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/headless-script.json"
subprocess.run([bin_path, "--snap", str(out / "light.png"), "--tree", str(out / "light-tree.json"),
                "--size", "920x720", "--scale", "1", "--theme", "light", "--at", "0.6"],
               check=True, stdout=subprocess.DEVNULL)
subprocess.run([bin_path, "--script", str(script), "--snap", str(out / "script-dark.png"),
                "--tree", str(out / "script-dark-tree.json"), "--size", "920x720", "--scale", "1",
                "--theme", "light", "--at", "1.6", "--settle"],
               check=True, stdout=subprocess.DEVNULL)
light = out / "light-tree.json"
dark = out / "script-dark-tree.json"
assert light.is_file() and dark.is_file()
lt = json.loads(light.read_text())
dt = json.loads(dark.read_text())
ls = light.read_text()
ds = dark.read_text()
for key in ["theme-toggle", "draft-input", "copy-button", "paste-button", "rows-scroll", "row-0", "bridge-status"]:
    assert key in ls, f"light tree missing {key}"
assert "中文" in ls and "你好，ProxyBot！" in ls, "light tree missing Chinese text"
assert "脚本输入：你好 Rune" in ds, "scripted input did not reach the draft"
assert '"key": "row-0"' not in ds or "row-0" not in ds, "row-0 should unmount after scrolling"
assert "虚拟列表行" in ds, "virtual row text missing after scroll"
assert not lt.get("warnings") and not dt.get("warnings"), "Rune reported tree warnings"
png = out / "script-dark.png"
assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", "script PNG missing/invalid"
print(f"headless gate ok: {out}/light.png, {out}/light-tree.json, {out}/script-dark.png, {out}/script-dark-tree.json")
PY
