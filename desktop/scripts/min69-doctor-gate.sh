#!/usr/bin/env bash
# MIN-69 real arm64 UI gate: Desktop typed backend/bridge read-only
# compatibility_doctor for SingBox (ordinary Wi-Fi-only card) and WireGuard
# (advanced opt-in card), overall + per-check statuses, honest failure fallback.
# Also guards MIN-89 doctor scroll reachability (920x720 / 620x720) and MIN-90
# narrow-window confirm modal button bounds (920x720 / 640x900 / 620x720).
# Usage: min69-doctor-gate.sh <desktop-binary> <out-dir>
set -euo pipefail
BIN="${1:?usage: min69-doctor-gate.sh <desktop-binary> <out-dir>}"
OUT_IN="${2:?usage: min69-doctor-gate.sh <desktop-binary> <out-dir>}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
python3 -I - "$BIN" "$OUT" <<'PY'
import json, os, pathlib, socket, subprocess, sys, tempfile

bin_path, out = sys.argv[1:3]
out = pathlib.Path(out)

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

def element_text(tree, key):
    for element in tree.get("elements", []):
        if element.get("key") == key:
            return element.get("text") or element.get("accessible_name") or ""
    raise AssertionError(f"missing element {key}")

def element_exists(tree, key):
    return any(element.get("key") == key for element in tree.get("elements", []))

def element(tree, key):
    for item in tree.get("elements", []):
        if item.get("key") == key:
            return item
    raise AssertionError(f"missing element {key}")

def a11y_find(node, key):
    if node.get("key") == key:
        return node
    for child in node.get("children", []):
        found = a11y_find(child, key)
        if found is not None:
            return found
    return None

def doctor_check_elements(tree, prefix):
    return [
        item for item in tree.get("elements", [])
        if (item.get("key") or "").startswith(prefix)
        and item.get("key") != f"{prefix}box"
    ]

proxy_port = free_port()
transparent_port = free_port()

def run(label, size, profile, script_events=None, at="1.2"):
    env = dict(os.environ)
    env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
    env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
    env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
    env["PB2_BIND_LOOPBACK"] = "1"
    env["PB2_PROXY_PORT"] = str(proxy_port)
    env["PB2_TRANSPARENT_PORT"] = str(transparent_port)
    env["PB2_WEB_PORT"] = "0"
    env["PB2_CA_PORT"] = "0"
    env["PB2_DATA_DIR"] = str(profile)
    env["PB2_INITIAL_ROUTE"] = "gateway"
    args = [bin_path, "--scale", "1", "--theme", "light", "--realtime",
            "--size", size, "--at", at, "--settle",
            "--snap", str(out / f"{label}.png"),
            "--tree", str(out / f"{label}-tree.json")]
    if script_events is not None:
        script_path = out / f"{label}-script.json"
        script_path.write_text(json.dumps({"events": script_events}) + "\n")
        args += ["--script", str(script_path)]
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, env=env)
    tree_text = (out / f"{label}-tree.json").read_text()
    # Sanitize the ephemeral test profile path before storing evidence.
    tree_text = tree_text.replace(str(profile), "<profile>")
    (out / f"{label}-tree.json").write_text(tree_text)
    tree = json.loads(tree_text)
    assert not tree.get("warnings"), f"{label} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{label} tree too small"
    png = out / f"{label}.png"
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
    return tree, tree_text

observed = {}
layout_observed = {}
with tempfile.TemporaryDirectory(prefix="proxybot-min69-doctor-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    for label, size in [("gateway-doctor-regular", "920x720"),
                        ("gateway-doctor-narrow", "640x900")]:
        tree, text = run(label, size, profile)
        required_keys = [
            "gateway-page", "gateway-wifi-card", "gateway-wifi-title",
            "gateway-wifi-prerequisites", "gateway-wifi-availability",
            "gateway-wifi-doctor-overall", "gateway-wifi-doctor-check-box",
            "gateway-wifi-doctor-check-privileges",
            "gateway-wifi-fallback", "gateway-wifi-controls",
            "gateway-wireguard-advanced-card", "gateway-wireguard-advanced-title",
            "gateway-wireguard-advanced-note", "gateway-wireguard-doctor-overall",
            "gateway-wireguard-doctor-check-box",
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
            "gateway-wireguard-doctor-fallback",
            "gateway-wireguard-advanced-controls",
        ]
        for key in required_keys:
            assert element_exists(tree, key), f"{label} missing key {key}"
        wifi_check_keys = [
            e.get("key", "") for e in tree.get("elements", [])
            if e.get("key", "").startswith("gateway-wifi-doctor-check-")
            and e.get("key") != "gateway-wifi-doctor-check-box"
        ]
        wireguard_check_keys = [
            e.get("key", "") for e in tree.get("elements", [])
            if e.get("key", "").startswith("gateway-wireguard-doctor-check-")
            and e.get("key") != "gateway-wireguard-doctor-check-box"
        ]
        assert len(wifi_check_keys) == 14, f"{label} expected 14 SingBox doctor checks, got {len(wifi_check_keys)}"
        assert len(wireguard_check_keys) == 10, f"{label} expected 10 WireGuard doctor checks, got {len(wireguard_check_keys)}"
        wifi_overall = element_text(tree, "gateway-wifi-doctor-overall")
        wg_overall = element_text(tree, "gateway-wireguard-doctor-overall")
        wifi_priv = element_text(tree, "gateway-wifi-doctor-check-privileges")
        wg_prereq = element_text(tree, "gateway-wireguard-doctor-check-wireguard_prerequisites")
        wifi_avail = element_text(tree, "gateway-wifi-availability")
        wifi_fallback = element_text(tree, "gateway-wifi-fallback")
        wg_fallback = element_text(tree, "gateway-wireguard-doctor-fallback")
        assert "overall=BLOCKED" in wifi_overall and "effective=singbox" in wifi_overall, wifi_overall
        assert "[BLOCKED]" in wifi_priv, wifi_priv
        assert "overall=BLOCKED" in wg_overall and "effective=wireguard" in wg_overall, wg_overall
        assert "[BLOCKED]" in wg_prereq, wg_prereq
        assert "未就绪" in wifi_avail and "HTTP 代理" in wifi_avail, wifi_avail
        assert "HTTP 代理" in wifi_fallback
        assert "HTTP 代理" in wg_fallback
        assert "overall=OK" not in wifi_overall and "overall=OK" not in wg_overall
        assert "PRIVATE KEY" not in text and "Authorization:" not in text
        assert text.find("gateway-wifi-card") < text.find("gateway-wireguard-advanced-card")
        observed[label] = {
            "size": size,
            "wifi_overall": wifi_overall,
            "wifi_privileges": wifi_priv,
            "wifi_availability": wifi_avail,
            "wireguard_overall": wg_overall,
            "wireguard_prerequisites": wg_prereq,
            "wireguard_fallback": wg_fallback,
        }

    # MIN-89: the cards must include their full doctor feedback height and the
    # outer gateway-scroll must reach the late checks and fallback at 920x720
    # and 620x720, with no nested scroll trap clipping the doctor check text.
    for label, size in [("gateway-doctor-scroll-regular", "920x720"),
                        ("gateway-doctor-scroll-narrow", "620x720")]:
        events = [
            {"t": 1.0, "type": "wheel", "key": "gateway-scroll", "dy": -5000},
            {"t": 1.35, "type": "wheel", "key": "gateway-scroll", "dy": -5000},
        ]
        tree, text = run(label, size, profile, script_events=events, at="2.2")
        assert "PRIVATE KEY" not in text and "Authorization:" not in text
        for key in [
            "gateway-page", "gateway-wifi-card", "gateway-wifi-controls",
            "gateway-wifi-doctor-check-box",
            "gateway-wireguard-advanced-card",
            "gateway-wireguard-advanced-controls",
            "gateway-wireguard-doctor-check-box",
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
            "gateway-wireguard-doctor-check-migration_and_rollback",
            "gateway-wireguard-doctor-fallback",
            "d5-gateway-refresh", "d5-gateway-start-singbox",
            "d5-gateway-stop-singbox", "d5-gateway-start-wireguard",
            "d5-gateway-stop-wireguard",
        ]:
            assert element_exists(tree, key), f"{label} missing key {key}"
        wifi_checks = doctor_check_elements(tree, "gateway-wifi-doctor-check-")
        wireguard_checks = doctor_check_elements(tree, "gateway-wireguard-doctor-check-")
        assert len(wifi_checks) == 14, f"{label} expected 14 SingBox checks, got {len(wifi_checks)}"
        assert len(wireguard_checks) == 10, f"{label} expected 10 WireGuard checks, got {len(wireguard_checks)}"
        page = element(tree, "gateway-page")["rect"]
        scroll_rect = element(tree, "gateway-scroll")["rect"]
        for card_key, box_key, prefix in [
            ("gateway-wifi-card", "gateway-wifi-doctor-check-box", "gateway-wifi-doctor-check-"),
            ("gateway-wireguard-advanced-card", "gateway-wireguard-doctor-check-box", "gateway-wireguard-doctor-check-"),
        ]:
            card = element(tree, card_key)["rect"]
            box_el = element(tree, box_key)
            assert not box_el.get("clips"), f"{label} {box_key} still clips: {box_el}"
            assert "scroll" not in box_el, f"{label} {box_key} still has a nested scroll: {box_el}"
            box_node = a11y_find(tree.get("accessibility", {}), box_key)
            assert box_node is not None, f"{label} missing a11y node {box_key}"
            assert box_node.get("role") != "scroll-view", f"{label} {box_key} a11y role regression: {box_node}"
            assert "scroll" not in box_node, f"{label} {box_key} a11y scroll regression: {box_node}"
            checks = doctor_check_elements(tree, prefix)
            assert checks, f"{label} missing checks for {prefix}"
            for check in checks:
                r = check["rect"]
                assert r[1] >= card[1] - 0.5 and r[1] + r[3] <= card[1] + card[3] + 0.5, (
                    f"{label} {card_key} height does not include {check.get('key')}: card={card} check={r}"
                )
                assert r[0] >= scroll_rect[0] - 0.5 and r[0] + r[2] <= scroll_rect[0] + scroll_rect[2] + 0.5, (
                    f"{label} {check.get('key')} overflows gateway-scroll horizontally: check={r} scroll={scroll_rect}"
                )
                assert r[1] >= page[1] - 0.5 and r[1] + r[3] <= page[1] + page[3] + 0.5, (
                    f"{label} {check.get('key')} outside gateway-page content: check={r} page={page}"
                )
        for card_key in ["gateway-wifi-card", "gateway-wireguard-advanced-card"]:
            card = element(tree, card_key)["rect"]
            assert card[1] >= page[1] - 0.5 and card[1] + card[3] <= page[1] + page[3] + 0.5, (
                f"{label} {card_key} outside gateway-page content: card={card} page={page}"
            )
        for key in [
            "d5-gateway-refresh", "d5-gateway-start-singbox", "d5-gateway-stop-singbox",
            "d5-gateway-start-wireguard", "d5-gateway-stop-wireguard",
        ]:
            r = element(tree, key)["rect"]
            assert r[0] >= scroll_rect[0] - 0.5 and r[0] + r[2] <= scroll_rect[0] + scroll_rect[2] + 0.5, (
                f"{label} {key} overflows gateway-scroll horizontally: {r}"
            )
            assert r[1] >= page[1] - 0.5 and r[1] + r[3] <= page[1] + page[3] + 0.5, (
                f"{label} {key} outside gateway-page content: {r}"
            )
        scroll_node = a11y_find(tree.get("accessibility", {}), "gateway-scroll")
        assert scroll_node is not None and scroll_node.get("role") == "scroll-view", scroll_node
        scroll = scroll_node.get("scroll")
        assert isinstance(scroll, list) and len(scroll) >= 3, f"{label} missing scroll metrics: {scroll}"
        assert scroll[1] > 0.0, f"{label} did not scroll: {scroll}"
        assert abs(scroll[1] - scroll[2]) <= 2.0, f"{label} not at max scroll: {scroll}"
        vp = tree["viewport"]
        def visible_area(rect):
            x0 = max(rect[0], scroll_rect[0], 0.0)
            y0 = max(rect[1], scroll_rect[1], 0.0)
            x1 = min(rect[0] + rect[2], scroll_rect[0] + scroll_rect[2], vp[0])
            y1 = min(rect[1] + rect[3], scroll_rect[1] + scroll_rect[3], vp[1])
            return max(0.0, x1 - x0) * max(0.0, y1 - y0)
        bottom_visible = {}
        for key in [
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
            "gateway-wireguard-doctor-check-migration_and_rollback",
            "gateway-wireguard-doctor-fallback",
        ]:
            area = visible_area(element(tree, key)["rect"])
            bottom_visible[key] = area
            assert area > 1.0, f"{label} {key} not visible at scroll bottom: {area}"
        layout_observed[label] = {
            "size": size,
            "warnings": tree.get("warnings"),
            "page_rect": page,
            "scroll_rect": scroll_rect,
            "scroll_metrics": scroll,
            "bottom_visible_area": bottom_visible,
        }

    # MIN-90: dangerous-action confirm modal and both buttons stay within the
    # window and modal at 920x720, 640x900 and 620x720 without executing it.
    for label, size in [("confirm-modal-regular", "920x720"),
                        ("confirm-modal-640", "640x900"),
                        ("confirm-modal-620", "620x720")]:
        events = [{"t": 0.8, "type": "tap", "key": "d5-gateway-start-singbox"}]
        tree, text = run(label, size, profile, script_events=events, at="1.4")
        for key in ["confirm-scrim", "confirm-modal", "confirm-cancel", "confirm-confirm"]:
            assert element_exists(tree, key), f"{label} missing key {key}"
        vp = tree["viewport"]
        modal = element(tree, "confirm-modal")["rect"]
        cancel = element(tree, "confirm-cancel")["rect"]
        confirm = element(tree, "confirm-confirm")["rect"]
        def within_viewport(rect):
            return (rect[0] >= -0.01 and rect[1] >= -0.01
                    and rect[0] + rect[2] <= vp[0] + 0.01
                    and rect[1] + rect[3] <= vp[1] + 0.01)
        def within_modal(rect):
            return (rect[0] >= modal[0] - 0.01
                    and rect[1] >= modal[1] - 0.01
                    and rect[0] + rect[2] <= modal[0] + modal[2] + 0.01
                    and rect[1] + rect[3] <= modal[1] + modal[3] + 0.01)
        assert within_viewport(modal), f"{label} modal outside viewport: {modal} vp={vp}"
        for name, rect in [("cancel", cancel), ("confirm", confirm)]:
            assert within_viewport(rect), f"{label} {name} outside viewport: {rect} vp={vp}"
            assert within_modal(rect), f"{label} {name} outside modal: {rect} modal={modal}"
        modal_node = a11y_find(tree.get("accessibility", {}), "confirm-modal")
        assert modal_node is not None and modal_node.get("role") == "dialog", modal_node
        for key in ["confirm-cancel", "confirm-confirm"]:
            node = a11y_find(tree.get("accessibility", {}), key)
            assert node is not None and node.get("role") == "button", f"{label} missing button a11y {key}"
            assert "click" in (node.get("actions") or []), f"{label} {key} not clickable: {node}"
            assert within_viewport(node["bounds"]), f"{label} a11y {key} outside viewport: {node['bounds']}"
        assert "这是危险操作" in text and "确认执行" in text and "取消" in text
        assert "Gateway 控制失败" not in text and "permission denied" not in text
        layout_observed[label] = {
            "size": size,
            "warnings": tree.get("warnings"),
            "modal_rect": modal,
            "cancel_rect": cancel,
            "confirm_rect": confirm,
        }

(out / "observed-ui-values.json").write_text(json.dumps(observed, ensure_ascii=False, indent=2) + "\n")
(out / "layout-observed.json").write_text(json.dumps(layout_observed, ensure_ascii=False, indent=2) + "\n")
print("MIN-69 doctor gate ok:", ", ".join(str(out / n) for n in [
    "gateway-doctor-regular.png", "gateway-doctor-regular-tree.json",
    "gateway-doctor-narrow.png", "gateway-doctor-narrow-tree.json",
    "gateway-doctor-scroll-regular.png", "gateway-doctor-scroll-regular-tree.json",
    "gateway-doctor-scroll-narrow.png", "gateway-doctor-scroll-narrow-tree.json",
    "confirm-modal-regular.png", "confirm-modal-regular-tree.json",
    "confirm-modal-640.png", "confirm-modal-640-tree.json",
    "confirm-modal-620.png", "confirm-modal-620-tree.json",
    "observed-ui-values.json", "layout-observed.json"]))
PY
