const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
const caHtml = fs.readFileSync(path.join(__dirname, "ca.html"), "utf8");
const gatewayUi = require("./gateway-ui.js");
const gatewayUiJs = fs.readFileSync(path.join(__dirname, "gateway-ui.js"), "utf8");

let checks = 0;
function check(name, fn) {
  fn();
  checks += 1;
  console.log(`ok - ${name}`);
}

check("Lite and public CA pages use the shared product mark", () => {
  for (const page of [html, caHtml]) {
    assert.ok(page.includes('<link rel="icon" type="image/svg+xml" href="/brand/ProxyBot.svg" />'));
    assert.ok(page.includes('src="/brand/ProxyBot.svg"'));
    assert.ok(page.includes('alt="" aria-hidden="true"'));
  }
});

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

check("Setup uses Wi-Fi-only onboarding and keeps WireGuard as advanced opt-in only", () => {
  const caAt = html.indexOf('id="ca-onboarding"');
  const wifiAt = html.indexOf('id="wifi-only-capture"');
  const verifyAt = html.indexOf('id="verify"');
  const cleanupAt = html.indexOf('id="cleanup"');
  const advancedAt = html.indexOf('id="wireguard-advanced"');
  assert.ok(caAt > 0 && wifiAt > caAt, "CA onboarding must precede phone Wi-Fi settings");
  assert.ok(verifyAt > wifiAt && cleanupAt > verifyAt, "Verify/cleanup must follow phone settings");
  assert.ok(advancedAt > cleanupAt, "WireGuard advanced section must be outside the ordinary Wi-Fi-only flow");

  const ordinary = html.slice(wifiAt, advancedAt);
  assert.ok(ordinary.includes("Option A — Explicit HTTP proxy"), "HTTP proxy option missing");
  assert.ok(ordinary.includes("Option B — Wi-Fi-only Gateway"), "Wi-Fi-only transparent gateway option missing");
  assert.ok(ordinary.includes("SingBox/TUN/pf"), "transparent backend label missing");
  assert.ok(ordinary.includes("Router/Gateway"), "phone Wi-Fi gateway field missing");
  assert.ok(ordinary.includes("HTTP proxy = Off"), "Wi-Fi-only gateway must require HTTP proxy off");
  assert.ok(html.includes("More security settings"), "Xiaomi/MIUI full CA install path missing");
  assert.ok(html.includes("tested path on Xiaomi/MIUI Android 13"), "Xiaomi/MIUI tested-path note missing");
  assert.ok(ordinary.includes("IP settings → Static"), "Wi-Fi-only gateway static IP step missing");
  assert.ok(ordinary.includes("same-subnet phone IP"), "same-subnet phone IP requirement missing");
  assert.ok(ordinary.includes("DNS = the value previously issued by the router/DHCP"), "Wi-Fi-only gateway DNS prerequisite missing");
  assert.ok(ordinary.includes("VPN = Off"), "Wi-Fi-only gateway VPN-off prerequisite missing");
  assert.ok(ordinary.includes("DHCP/Automatic"), "Wi-Fi-only gateway DHCP restore step missing");
  assert.ok(ordinary.includes("MIUI stale-proxy cache"), "MIUI stale-proxy cache note missing");
  assert.ok(ordinary.includes("reboot the phone"), "MIUI reboot fallback note missing");
  assert.ok(ordinary.includes("keep IP settings on DHCP/Automatic"), "explicit proxy must keep DHCP");
  assert.ok(ordinary.includes("root"), "root prerequisite missing");
  assert.ok(ordinary.includes("GPL-3.0"), "external sing-box GPL prerequisite missing");
  assert.ok(ordinary.includes("does not bundle"), "non-bundled sing-box boundary missing");
  assert.ok(ordinary.includes("does not self-elevate"), "no self-elevation statement missing");
  assert.ok(ordinary.includes("proxybot gateway doctor"), "doctor availability guide missing");
  assert.ok(ordinary.includes('sudo proxybot gateway start --transport singbox'), "SingBox start command missing");
  assert.ok(!ordinary.includes("gateway start --transport wireguard"), "WireGuard must not be an ordinary gateway option");
  assert.ok(!ordinary.includes("gateway peer add"), "WireGuard peer import must not be in ordinary onboarding");
  assert.ok(ordinary.includes("Restore") || ordinary.includes("restore") || html.slice(cleanupAt, advancedAt).includes("restore"), "cleanup wording missing");

  const wireguard = html.slice(advancedAt);
  for (const needle of [
    "Advanced / developer opt-in — WireGuard VPN (NOT Wi-Fi-only)",
    "WireGuard is a VPN protocol, not an ordinary Wi-Fi-only gateway",
    "must run a WireGuard client",
    "enable a VPN tunnel",
    "cannot establish WireGuard",
    'proxybot gateway peer add "Phone" --qr terminal',
    "proxybot gateway start --transport wireguard",
    "proxybot gateway status",
    "proxybot gateway stop",
    'id="wg-peer-state"',
    'id="wg-daemon-state"',
    "one-time config/QR",
    "not physical phone validation",
    "No direct UDP NAT, QUIC decryption, DNS decryption, or DNS inspection is claimed",
  ]) {
    assert.ok(wireguard.includes(needle), `missing advanced WireGuard wording/command: ${needle}`);
  }
  assert.ok(!html.includes("Rust WireGuard first"), "legacy WireGuard-first ordinary gateway label remains");
  assert.ok(!html.includes("HTTP/80: verified on phone"));
  assert.ok(!html.includes("TUN ingress: verified"));
  assert.ok(!html.includes("HTTPS decryption: verified"));
  assert.ok(html.includes('id="qr"'));
  assert.ok(html.includes("setup.ca_page_url"));
  assert.ok(html.includes("install it manually"));
  assert.ok(html.includes("CA certificate") && html.includes("ca.key"));
  assert.ok(html.includes('id="gateway-doctor-summary"'));
  assert.ok(html.includes('id="gateway-tab-doctor-summary"'));
  assert.ok(html.includes('id="wireguard-advanced"'));
});

check("Setup opens with the five-step HTTP guide and keeps diagnostics collapsed", () => {
  const quickAt = html.indexOf('id="quick-start"');
  const advancedAt = html.indexOf('id="advanced-setup"');
  assert.ok(quickAt > 0 && advancedAt > quickAt, "beginner guide must precede advanced setup");
  const quick = html.slice(quickAt, advancedAt);
  for (const needle of [
    "新手快速开始：先用 HTTP 代理",
    "第一次使用只做这五步",
    "安装 CA（只在需要查看 HTTPS 时做）",
    "IP、路由器和 DNS 全部保持自动",
    "在客户端打开 <code>https://example.com</code>",
    "把客户端 HTTP 代理改回“关闭/无”",
    "只有 App 不读取代理时，再用 Gateway",
    'id="quick-proxy-addr"',
    'id="quick-ca-page"',
    'id="quick-gateway-addr"',
  ]) {
    assert.ok(quick.includes(needle), `beginner guide missing ${needle}`);
  }
  assert.ok(!quick.includes("compatibility doctor"), "doctor details leaked into beginner guide");
  assert.ok(
    html.slice(advancedAt, html.indexOf('id="gateway-setup"')).includes("高级设置与诊断（普通用户不需要）"),
    "advanced diagnostics label missing"
  );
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
  assert.ok(gatewayUi.transportLabel("wireguard").includes("WireGuard"));
  assert.ok(gatewayUi.transportLabel("wireguard").includes("not Wi-Fi-only"));
  assert.ok(gatewayUi.transportLabel("wireguard").includes("VPN"));
  assert.ok(gatewayUi.transportLabel("singbox").includes("SingBox"));
  assert.ok(gatewayUi.transportLabel("singbox").includes("Wi-Fi-only"));
  assert.equal(gatewayUi.healthClass("running"), "health-running");
  assert.equal(gatewayUi.healthClass("stale"), "health-warn");
  assert.equal(gatewayUi.timelineLabel("counters_updated"), "Counters updated");
});

check("Gateway doctor helpers keep blocked/warning/unknown distinct and never report unknown as OK", () => {
  assert.equal(gatewayUi.doctorStatusLabel("ok"), "OK");
  assert.equal(gatewayUi.doctorStatusLabel("warning"), "WARN");
  assert.equal(gatewayUi.doctorStatusLabel("blocked"), "BLOCKED");
  assert.equal(gatewayUi.doctorStatusLabel("unknown"), "UNKNOWN");
  assert.equal(gatewayUi.doctorStatusLabel(undefined), "UNKNOWN");
  assert.equal(gatewayUi.doctorStatusClass("blocked"), "health-bad");
  assert.equal(gatewayUi.doctorStatusClass("warning"), "health-warn");
  assert.equal(gatewayUi.doctorStatusClass("unknown"), "health-muted");
  const report = {
    effective_transport: "singbox",
    overall: "blocked",
    checks: [
      { id: "privileges", title: "root privilege", status: "blocked", detail: "needs root", hint: "sudo" },
      { id: "singbox_version_compatibility", title: "sing-box version", status: "unknown", detail: "not verified" },
      { id: "backend_lease", title: "lease", status: "ok", detail: "free" },
      { id: "launchd_service", title: "LaunchDaemon", status: "warning", detail: "installed" },
    ],
  };
  const summary = gatewayUi.doctorSummary(report);
  assert.ok(summary.includes("BLOCKED"));
  assert.ok(summary.includes("singbox"));
  assert.ok(summary.includes("1 blocked"));
  assert.ok(summary.includes("1 warning"));
  assert.ok(summary.includes("1 unknown"));
  assert.equal(gatewayUi.doctorSummary(null), "Gateway availability unavailable.");
  const rows = gatewayUi.doctorChecks(report);
  assert.equal(rows.length, 4);
  assert.equal(rows[0].statusLabel, "BLOCKED");
  assert.equal(rows[0].hint, "sudo");
  assert.equal(rows[1].statusLabel, "UNKNOWN");
  assert.notEqual(rows[1].statusLabel, "OK");
  assert.equal(rows[3].statusLabel, "WARN");
  assert.equal(gatewayUi.doctorChecks(null).length, 0);
  assert.ok(html.includes("/api/gateway/doctor?transport="));
  assert.ok(html.includes("loadGatewayDoctor(\"singbox\""));
  assert.ok(html.includes("loadGatewayDoctor(\"wireguard\""));
  assert.ok(html.includes("GWUI.doctorChecks"));
  assert.ok(html.includes("gateway-tab-doctor-summary"));
});

check("Public CA page serves scan-download-manual-install Wi-Fi-only guidance only", () => {
  assert.ok(caHtml.includes("ProxyBot public CA setup"));
  assert.ok(caHtml.includes("Download CA certificate"));
  assert.ok(caHtml.includes("Scan the public CA QR code"));
  assert.ok(caHtml.includes("install manually"));
  assert.ok(caHtml.includes("{{CA_URL}}"));
  assert.ok(caHtml.includes("{{PROXY}}"));
  assert.ok(caHtml.includes("{{GATEWAY_SECTION}}"));
  assert.ok(caHtml.includes("iPhone / iPad"));
  assert.ok(caHtml.includes("Android"));
  assert.ok(caHtml.includes("More security settings"));
  assert.ok(caHtml.includes("Trusted credentials"));
  assert.ok(caHtml.includes("Wi-Fi"));
  assert.ok(caHtml.includes("HTTP proxy"));
  assert.ok(caHtml.includes("Router/Gateway"));
  assert.ok(caHtml.includes("keep IP settings on DHCP/Automatic"));
  assert.ok(caHtml.includes("MIUI stale-proxy cache"));
  assert.ok(caHtml.includes("reboot the phone"));
  assert.ok(caHtml.includes("restore IP settings to DHCP/Automatic") || caHtml.includes("{{GATEWAY_CLEANUP}}"));
  assert.ok(caHtml.includes("Clean up and restore"));
  assert.ok(caHtml.includes("ca.key"));
  assert.ok(caHtml.includes("never served here") || caHtml.includes("are never served here"));
  assert.ok(!caHtml.includes("WireGuard"));
  assert.ok(!caHtml.includes("--transport wireguard"));
  assert.ok(!caHtml.includes("gateway peer add"));
  assert.ok(!caHtml.includes("VPN tunnel"));
  assert.ok(!caHtml.includes("VPN client"));
  assert.ok(!caHtml.includes("<script"));
  assert.ok(!caHtml.toLowerCase().includes("begin certificate"));
  assert.ok(!caHtml.toLowerCase().includes("private key-----"));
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

check("Gateway flow evidence renderer is aggregate-only and distinct from plaintext", () => {
  const live = gatewayUi.flowEvidenceView(
    {
      freshness: "live",
      updated_at_ms: 1_000,
      scope: "l3_l4_metadata_only",
      application_plaintext: false,
      capture_error: "pcap read failed: example",
      counters: {
        l3_packets: 3,
        l3_bytes: 180,
        l4_flows: 1,
        l4_packets: 2,
        l4_bytes: 160,
        per_class: {
          ipv4_tcp_80: { packets: 2, bytes: 120 },
          ipv4_udp_443: { packets: 1, bytes: 60 },
        },
      },
    },
    6_000
  );
  assert.equal(live.freshness, "live");
  assert.equal(live.freshness_text, "live · updated 5s ago");
  assert.equal(live.application_plaintext, false);
  assert.ok(live.scope_text.includes("L3/L4 metadata only"));
  assert.ok(live.scope_text.includes("not application plaintext"));
  assert.ok(live.scope_text.includes("forwarding/decryption proof"));
  assert.equal(live.capture_error, "pcap read failed: example");
  assert.equal(live.rows.find((row) => row.key === "l3_packets").value, "3");
  assert.equal(live.rows.find((row) => row.key === "l3_bytes").value, "180");
  assert.equal(live.rows.find((row) => row.key === "l4_flows").value, "1");
  assert.equal(live.rows.find((row) => row.key === "l4_packets").value, "2");
  assert.equal(live.rows.find((row) => row.key === "l4_bytes").value, "160");
  assert.ok(live.rows.every((row) => !row.unknown));
  assert.equal(live.class_rows.length, 15);
  assert.equal(
    live.class_rows.find((row) => row.key === "ipv4_tcp_80").value,
    "2 / 120 B"
  );
  assert.equal(
    live.class_rows.find((row) => row.key === "ipv4_udp_443").value,
    "1 / 60 B"
  );
  assert.equal(
    live.class_rows.find((row) => row.key === "ipv6_other").value,
    "unknown"
  );

  const unknown = gatewayUi.flowEvidenceView(null, 6_000);
  assert.equal(unknown.freshness, "unknown");
  assert.equal(unknown.freshness_text, "unknown (no L3/L4 observation)");
  assert.equal(unknown.application_plaintext, false);
  assert.ok(unknown.scope_text.includes("no application plaintext claim"));
  assert.ok(unknown.rows.every((row) => row.value === "unknown" && row.unknown));
  assert.equal(unknown.class_rows.length, 0);

  const unavailable = gatewayUi.flowEvidenceView(
    {
      freshness: "unavailable",
      updated_at_ms: null,
      scope: "l3_l4_metadata_only",
      capture_error: "open BPF failed",
      counters: {
        l3_packets: null,
        l3_bytes: null,
        l4_flows: null,
        l4_packets: null,
        l4_bytes: null,
      },
    },
    6_000
  );
  assert.equal(unavailable.freshness_text, "unavailable · updated unknown");
  assert.ok(unavailable.rows.every((row) => row.value === "unknown" && row.unknown));
  assert.equal(unavailable.class_rows.length, 0);
  assert.equal(unavailable.capture_error, "open BPF failed");

  const plaintext = gatewayUi.flowEvidenceView(
    { freshness: "live", scope: "application", application_plaintext: true },
    6_000
  );
  assert.equal(plaintext.application_plaintext, true);
  assert.ok(plaintext.scope_text.includes("application plaintext reported"));
});

check("Gateway page renders L3/L4 flow evidence without claiming plaintext", () => {
  assert.ok(html.includes("gateway-flow-evidence"));
  assert.ok(html.includes("L3/L4 flow observation"));
  assert.ok(html.includes("flow.class_rows"));
  assert.ok(html.includes("flowEvidenceView(status.flow_evidence, now)"));
  assert.ok(
    gatewayUi
      .flowScopeText("l3_l4_metadata_only", false)
      .includes("not application plaintext")
  );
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

check("Quick-start and roadmap docs track the current Desktop Preview version", () => {
  const repo = path.join(__dirname, "..", "..");
  const desktopToml = fs.readFileSync(path.join(repo, "desktop", "Cargo.toml"), "utf8");
  const version = (desktopToml.match(/^version\s*=\s*"([^"]+)"/m) || [])[1];
  assert.ok(version, "desktop/Cargo.toml package version not found");
  for (const rel of [
    "README.md",
    "docs/getting-started.md",
    "docs/zh/getting-started.md",
    "docs/roadmap.md",
  ]) {
    const text = fs.readFileSync(path.join(repo, rel), "utf8");
    const versions = [...text.matchAll(/desktop-v(\d+\.\d+\.\d+)-preview\.\d+/g)].map(
      (match) => match[1]
    );
    assert.ok(versions.length > 0, `${rel} missing Desktop Preview tag`);
    assert.ok(versions.includes(version), `${rel} missing current Desktop Preview ${version}`);
    for (const found of versions) {
      assert.equal(found, version, `${rel} references stale Desktop Preview ${found}`);
    }
  }
});

console.log(`ui regression tests: ${checks} passed`);
