const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
const gatewayUi = require("./gateway-ui.js");
const gatewayUiJs = fs.readFileSync(path.join(__dirname, "gateway-ui.js"), "utf8");

let checks = 0;
function check(name, fn) {
  fn();
  checks += 1;
  console.log(`ok - ${name}`);
}

check("TLS panel does not hardcode the macOS passthrough path", () => {
  assert.ok(!html.includes("~/Library/Application Support/ProxyBot/rules/passthrough.txt"));
  assert.ok(html.includes('id="passthrough-path"'));
  assert.ok(html.includes("setup.passthrough_path"));
});

check("TLS panel does not claim CertificateUnknown equals pinning", () => {
  assert.ok(!html.includes("CertificateUnknown = certificate pinning"));
  assert.ok(html.includes('/tls-hints.js'));
  assert.ok(html.includes('id="tls-error-check"'));
});

check("runtime path helper separates Windows and macOS paths", () => {
  const match = html.match(/function setupPath\(setup, \.\.\.parts\) \{[\s\S]*?\n\}/);
  assert.ok(match, "setupPath helper not found");
  const setupPath = new Function(`${match[0]}; return setupPath;`)();
  assert.equal(
    setupPath({ platform: "windows", data_dir: "C:\\Users\\tester\\AppData\\Local\\ProxyBot" }, "rules", "passthrough.txt"),
    "C:\\Users\\tester\\AppData\\Local\\ProxyBot\\rules\\passthrough.txt"
  );
  assert.equal(
    setupPath({ platform: "macos", data_dir: "/Users/tester/Library/Application Support/ProxyBot/" }, "rules", "passthrough.txt"),
    "/Users/tester/Library/Application Support/ProxyBot/rules/passthrough.txt"
  );
  assert.equal(
    setupPath({ platform: "macos", data_dir: "/custom/data" }, "rules", "apps.yaml"),
    "/custom/data/rules/apps.yaml"
  );
});


check("Gateway panel and device registry are wired into the local UI", () => {
  for (const needle of [
    'id="tab-gateway"',
    'id="view-gateway"',
    'id="gateway-panel"',
    'id="gateway-summary"',
    'id="gateway-content"',
    'id="devices-panel"',
    'id="devices-list"',
    'id="devices-notice"',
    'src="/gateway-ui.js"',
    '"/api/gateway/status"',
    '/api/registry/devices/${encodeURIComponent(device.device_id)}/rename',
    '/api/registry/devices/${encodeURIComponent(device.device_id)}/revoke',
    '/api/registry/devices/${encodeURIComponent(device.device_id)}/delete',
    "data-action=\"rename\"",
    "data-action=\"revoke\"",
    "data-action=\"delete\"",
  ]) {
    assert.ok(html.includes(needle), `missing ${needle}`);
  }
  assert.ok(gatewayUiJs.includes("ProxyBotGatewayUI"));
  assert.ok(html.indexOf('src="/gateway-ui.js"') < html.lastIndexOf("<script>"));
});

check("Setup presents Rust WireGuard first and preserves SingBox Beta compatibility", () => {
  const wireguardAt = html.indexOf("Rust WireGuard first");
  const singboxCompatAt = html.indexOf("SingBox Beta compatibility mode");
  assert.ok(wireguardAt > 0, "WireGuard-first summary missing");
  assert.ok(singboxCompatAt > wireguardAt, "SingBox compatibility must follow WireGuard guidance");
  for (const command of [
    'proxybot gateway peer add "Phone" --qr terminal',
    "proxybot gateway start --transport wireguard",
    "proxybot gateway status",
    "proxybot gateway stop",
    "sudo proxybot gateway start",
  ]) {
    assert.ok(html.includes(command), `missing setup command ${command}`);
  }
  assert.ok(html.includes("id=\"wg-peer-state\""));
  assert.ok(html.includes("id=\"wg-daemon-state\""));
  assert.ok(html.includes("one-time QR/config"));
  assert.ok(html.includes("not physical-device validation"));
  assert.ok(html.includes("not a claim of physical phone/browser validation"));
  assert.ok(!html.includes("HTTP/80: verified on phone"));
  assert.ok(!html.includes("TUN ingress: verified"));
  assert.ok(!html.includes("HTTPS decryption: verified"));
  assert.ok(html.includes("No direct UDP NAT, QUIC decryption, DNS decryption, or DNS inspection is claimed"));
});

check("Gateway helpers keep confirmed, inferred, unknown and policy semantics distinct", () => {
  assert.equal(gatewayUi.identityLabel({ confidence: "confirmed" }), "WireGuard confirmed");
  assert.equal(gatewayUi.identityLabel({ confidence: "inferred" }), "TUN inferred");
  assert.equal(gatewayUi.identityLabel({ confidence: "unknown" }), "identity unknown");
  assert.equal(gatewayUi.identityLabel({ source_type: "local_proxy" }), "local proxy");
  assert.equal(gatewayUi.identityClass({ confidence: "confirmed" }), "identity-confirmed");
  assert.equal(gatewayUi.identityClass({ confidence: "inferred" }), "identity-inferred");
  assert.equal(gatewayUi.identityClass({ confidence: "unknown" }), "identity-unknown");

  const wireguardPolicy = {
    http: { handling: "captured", inspection: "inspected" },
    https: { handling: "captured", inspection: "inspected" },
    dns: { handling: "relay", inspection: "uninspected" },
    udp: { handling: "blocked", inspection: "uninspected" },
    quic: { handling: "blocked", inspection: "uninspected" },
    ipv6: { handling: "blocked", inspection: "uninspected" },
  };
  const rows = Object.fromEntries(gatewayUi.policyRows(wireguardPolicy).map((row) => [row.key, row]));
  assert.equal(rows.dns.text, "relay/uninspected");
  assert.equal(rows.udp.text, "blocked/uninspected");
  assert.equal(rows.quic.text, "blocked/uninspected");
  assert.equal(rows.ipv6.text, "blocked/uninspected");
  assert.notEqual(rows.quic.handling, "direct");
  assert.equal(gatewayUi.policyClass(rows.quic.handling), "policy-blocked");
  assert.equal(gatewayUi.policyClass(rows.dns.handling), "policy-relay");

  const unknownRows = gatewayUi.policyRows(null);
  assert.equal(unknownRows.length, 6);
  assert.ok(unknownRows.every((row) => row.text === "unknown/unknown"));

  const counters = Object.fromEntries(gatewayUi.counterRows({
    http_captured: 2,
    https_captured: null,
    dns_relayed: 3,
    quic_blocked: 0,
    udp_blocked: undefined,
  }).map((row) => [row.key, row]));
  assert.equal(counters.http_captured.value, "2");
  assert.equal(counters.https_captured.value, "unknown");
  assert.equal(counters.https_captured.unknown, true);
  assert.equal(counters.quic_blocked.value, "0");
  assert.equal(counters.udp_blocked.value, "unknown");
  assert.equal(Object.keys(counters).length, 13);
  assert.equal(gatewayUi.formatCount(null), "unknown");
  assert.equal(gatewayUi.formatCount(0), "0");
  assert.equal(gatewayUi.formatBytes(2048), "2.0 KiB");
  assert.equal(gatewayUi.peerStatusText({ online: true }), "online");
  assert.equal(gatewayUi.peerStatusText({ online: false, last_handshake_at_ms: 1 }), "idle / handshake old");
  assert.equal(gatewayUi.peerStatusText({ online: false, last_handshake_at_ms: null }), "no handshake");
  assert.equal(
    gatewayUi.transportLabel("wireguard"),
    "WireGuard (Release Candidate, opt-in)"
  );
  assert.ok(gatewayUi.transportLabel("singbox").includes("SingBox (Beta compatibility)"));
  assert.equal(gatewayUi.healthClass("running"), "health-running");
  assert.equal(gatewayUi.healthClass("stale"), "health-warn");
  assert.equal(gatewayUi.timelineLabel("counters_updated"), "Counters updated");
});

check("Gateway freshness distinguishes live samples from unknown counters", () => {
  assert.equal(
    gatewayUi.freshnessText({ counters_status: "live", updated_at_ms: 1_000 }, 6_000),
    "live · updated 5s ago"
  );
  assert.equal(
    gatewayUi.freshnessText({ counters_status: "unknown", updated_at_ms: null }, 6_000),
    "unknown · updated unknown"
  );
  assert.equal(gatewayUi.freshnessText(null, 6_000), "unknown (no traffic sample)");
  assert.equal(gatewayUi.formatAge(null, 6_000), "unknown");
  assert.equal(gatewayUi.formatTimestamp(0), "unknown");
});

check("Gateway UI is responsive and exposes accessible status regions", () => {
  assert.ok(html.includes("@media (max-width: 760px)"));
  assert.ok(html.includes("overflow-x: auto"));
  assert.ok(html.includes('role="status"'));
  assert.ok(html.includes('aria-live="polite"'));
  assert.ok(html.includes("button:focus-visible"));
  assert.ok(html.includes("aria-pressed"));
});

check("Embedded dashboard JavaScript and gateway-ui.js parse cleanly", () => {
  const start = html.lastIndexOf("<script>") + "<script>".length;
  const end = html.lastIndexOf("</script>");
  assert.ok(start > 0 && end > start, "inline script not found");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "proxybot-ui-syntax-"));
  try {
    const inline = path.join(dir, "index-inline.js");
    fs.writeFileSync(inline, html.slice(start, end));
    for (const file of [inline, path.join(__dirname, "gateway-ui.js")]) {
      const result = spawnSync(process.execPath, ["--check", file], { encoding: "utf8" });
      assert.equal(result.status, 0, `${file} syntax error:\n${result.stderr}`);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

console.log(`ui regression tests: ${checks} passed`);
