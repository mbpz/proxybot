/*
 * Pure formatting helpers for the Gateway + device registry UI panel.
 * Kept separate from index.html so regression tests can exercise the
 * unknown/blocked/inferred/confirmed semantics without a browser.
 */
(function (root, factory) {
  if (typeof module === "object" && module.exports) module.exports = factory();
  else root.ProxyBotGatewayUI = factory();
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  const PATH_CLASSES = [
    ["http", "HTTP"],
    ["https", "HTTPS"],
    ["dns", "DNS"],
    ["udp", "UDP"],
    ["quic", "QUIC"],
    ["ipv6", "IPv6"],
  ];

  const COUNTERS = [
    ["http_captured", "HTTP captured"],
    ["https_captured", "HTTPS captured"],
    ["dns_queries", "DNS queries"],
    ["dns_relayed", "DNS relayed"],
    ["dns_direct", "DNS direct"],
    ["dns_failures", "DNS failures"],
    ["udp_direct", "UDP direct"],
    ["udp_blocked", "UDP blocked"],
    ["quic_direct", "QUIC direct"],
    ["quic_blocked", "QUIC blocked"],
    ["ipv6_dropped", "IPv6 dropped"],
    ["other_dropped", "Other dropped"],
    ["rejected_packets", "Rejected WG packets"],
  ];

  const FLOW_COUNTERS = [
    ["l3_packets", "L3 packets"],
    ["l3_bytes", "L3 bytes"],
    ["l4_flows", "L4 retained flows"],
    ["l4_packets", "L4 packets"],
    ["l4_bytes", "L4 bytes"],
  ];

  const FLOW_CLASSES = [
    ["ipv4_tcp_80", "IPv4 TCP 80"],
    ["ipv4_tcp_443", "IPv4 TCP 443"],
    ["ipv4_tcp_other", "IPv4 TCP other"],
    ["ipv4_udp_53", "IPv4 UDP 53"],
    ["ipv4_udp_443", "IPv4 UDP 443"],
    ["ipv4_udp_other", "IPv4 UDP other"],
    ["ipv4_other", "IPv4 other"],
    ["ipv6_tcp_80", "IPv6 TCP 80"],
    ["ipv6_tcp_443", "IPv6 TCP 443"],
    ["ipv6_tcp_other", "IPv6 TCP other"],
    ["ipv6_udp_53", "IPv6 UDP 53"],
    ["ipv6_udp_443", "IPv6 UDP 443"],
    ["ipv6_udp_other", "IPv6 UDP other"],
    ["ipv6_icmpv6", "IPv6 ICMPv6"],
    ["ipv6_other", "IPv6 other"],
  ];

  function textOrUnknown(value) {
    if (value === null || value === undefined || value === "") return "unknown";
    return String(value);
  }

  function formatCount(value) {
    if (value === null || value === undefined) return "unknown";
    return String(value);
  }

  function formatAge(ms, nowMs) {
    if (ms === null || ms === undefined || !Number.isFinite(Number(ms))) return "unknown";
    const now = nowMs === undefined ? Date.now() : Number(nowMs);
    const delta = Math.max(0, now - Number(ms));
    const seconds = Math.floor(delta / 1000);
    if (seconds < 5) return "just now";
    if (seconds < 60) return `${seconds}s ago`;
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return `${minutes}m ago`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return `${hours}h ago`;
    const days = Math.floor(hours / 24);
    return `${days}d ago`;
  }

  function formatTimestamp(ms) {
    if (ms === null || ms === undefined || !Number.isFinite(Number(ms)) || Number(ms) <= 0) {
      return "unknown";
    }
    return new Date(Number(ms)).toLocaleString([], { hour12: false });
  }

  function formatBytes(bytes) {
    if (bytes === null || bytes === undefined || !Number.isFinite(Number(bytes))) return "unknown";
    const value = Number(bytes);
    if (value < 1024) return `${value} B`;
    if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KiB`;
    if (value < 1024 * 1024 * 1024) return `${(value / (1024 * 1024)).toFixed(1)} MiB`;
    return `${(value / (1024 * 1024 * 1024)).toFixed(1)} GiB`;
  }

  function pathPolicy(policy, key) {
    const entry = policy && policy[key];
    if (!entry) return { handling: "unknown", inspection: "unknown" };
    return {
      handling: textOrUnknown(entry.handling),
      inspection: textOrUnknown(entry.inspection),
    };
  }

  function policyRows(policy) {
    return PATH_CLASSES.map(([key, label]) => {
      const entry = pathPolicy(policy, key);
      return {
        key,
        label,
        handling: entry.handling,
        inspection: entry.inspection,
        text: `${entry.handling}/${entry.inspection}`,
      };
    });
  }

  function counterRows(counters) {
    const source = counters || {};
    return COUNTERS.map(([key, label]) => ({
      key,
      label,
      value: formatCount(source[key]),
      unknown: source[key] === null || source[key] === undefined,
    }));
  }

  function freshnessText(traffic, nowMs) {
    if (!traffic) return "unknown (no traffic sample)";
    const status = textOrUnknown(traffic.counters_status);
    if (traffic.updated_at_ms === null || traffic.updated_at_ms === undefined) {
      return `${status} · updated unknown`;
    }
    return `${status} · updated ${formatAge(traffic.updated_at_ms, nowMs)}`;
  }

  function flowCounterRows(counters) {
    const source = counters || {};
    return FLOW_COUNTERS.map(([key, label]) => ({
      key,
      label,
      value: formatCount(source[key]),
      unknown: source[key] === null || source[key] === undefined,
    }));
  }

  function flowClassRows(perClass) {
    const source = perClass || {};
    return FLOW_CLASSES.map(([key, label]) => {
      const entry = source[key] || {};
      const packets = entry.packets;
      const bytes = entry.bytes;
      const unknown =
        packets === null ||
        packets === undefined ||
        bytes === null ||
        bytes === undefined;
      return {
        key,
        label,
        packets,
        bytes,
        value: unknown
          ? "unknown"
          : `${formatCount(packets)} / ${formatBytes(bytes)}`,
        unknown,
      };
    });
  }

  function flowFreshnessText(flow, nowMs) {
    if (!flow) return "unknown (no L3/L4 observation)";
    const freshness = textOrUnknown(flow.freshness);
    if (flow.updated_at_ms === null || flow.updated_at_ms === undefined) {
      return `${freshness} · updated unknown`;
    }
    return `${freshness} · updated ${formatAge(flow.updated_at_ms, nowMs)}`;
  }

  function flowScopeText(scope, applicationPlaintext) {
    if (applicationPlaintext === true) {
      return "application plaintext reported by source";
    }
    if (scope === "l3_l4_metadata_only") {
      return "L3/L4 metadata only — observed packet/flow metadata, not application plaintext, payload, or forwarding/decryption proof";
    }
    return "unknown evidence scope — no application plaintext claim";
  }

  function flowEvidenceView(flow, nowMs) {
    const source = flow || {};
    const scope = textOrUnknown(source.scope);
    const applicationPlaintext = source.application_plaintext === true;
    const perClass =
      (source.counters && source.counters.per_class) || {};
    const classRows = Object.keys(perClass).length
      ? flowClassRows(perClass)
      : [];
    return {
      freshness: textOrUnknown(source.freshness),
      freshness_text: flowFreshnessText(flow || null, nowMs),
      counters: source.counters || {},
      rows: flowCounterRows(source.counters),
      class_rows: classRows,
      capture_error: source.capture_error || null,
      scope,
      scope_text: flowScopeText(scope, applicationPlaintext),
      application_plaintext: applicationPlaintext,
      updated_at_ms:
        source.updated_at_ms === undefined ? null : source.updated_at_ms,
    };
  }

  function identityLabel(item) {
    if (!item) return "unknown";
    if (item.source_type && item.source_type !== "gateway") return "local proxy";
    const confidence = item.confidence || item.identity || "";
    const identitySource = item.identity_source || "";
    if (confidence === "confirmed" || identitySource === "wireguard_peer") {
      return "WireGuard confirmed";
    }
    if (confidence === "inferred" || identitySource === "tun_source_ip") {
      return "TUN inferred";
    }
    return "identity unknown";
  }

  function identityClass(item) {
    const label = identityLabel(item);
    if (label === "WireGuard confirmed") return "identity-confirmed";
    if (label === "TUN inferred") return "identity-inferred";
    if (label === "identity unknown") return "identity-unknown";
    return "identity-local";
  }

  function transportLabel(transport) {
    if (transport === "wireguard") return "WireGuard (advanced developer opt-in — VPN, not Wi-Fi-only)";
    if (transport === "singbox") return "SingBox (Wi-Fi-only transparent gateway · macOS Beta)";
    return "none";
  }

  function doctorStatusLabel(status) {
    switch (status) {
      case "info": return "INFO";
      case "ok": return "OK";
      case "warning": return "WARN";
      case "blocked": return "BLOCKED";
      default: return "UNKNOWN";
    }
  }

  function doctorStatusClass(status) {
    switch (status) {
      case "ok": return "health-running";
      case "info": return "identity-local";
      case "warning": return "health-warn";
      case "blocked": return "health-bad";
      default: return "health-muted";
    }
  }

  function doctorSummary(report) {
    if (!report) return "Gateway availability unavailable.";
    const checks = Array.isArray(report.checks) ? report.checks : [];
    const blocked = checks.filter((check) => check.status === "blocked").length;
    const warning = checks.filter((check) => check.status === "warning").length;
    const unknown = checks.filter((check) => check.status === "unknown").length;
    const overall = doctorStatusLabel(report.overall);
    const effective = report.effective_transport || "unknown";
    return `${overall} · ${effective} · ${blocked} blocked · ${warning} warning · ${unknown} unknown · ${checks.length} checks`;
  }

  function doctorChecks(report) {
    const checks = report && Array.isArray(report.checks) ? report.checks : [];
    return checks.map((check) => ({
      id: check.id || "",
      title: check.title || check.id || "check",
      status: check.status || "unknown",
      statusLabel: doctorStatusLabel(check.status),
      statusClass: doctorStatusClass(check.status),
      detail: check.detail || "",
      hint: check.hint || "",
    }));
  }

  function peerStatusText(peer) {
    if (!peer) return "unknown";
    if (peer.online) return "online";
    if (peer.last_handshake_at_ms === null || peer.last_handshake_at_ms === undefined) {
      return "no handshake";
    }
    return "idle / handshake old";
  }

  function timelineLabel(kind) {
    switch (kind) {
      case "instance_started": return "Instance started";
      case "state_updated": return "State updated";
      case "counters_updated": return "Counters updated";
      case "peer_handshake": return "Peer handshake";
      case "error": return "Error";
      default: return textOrUnknown(kind);
    }
  }

  function policyClass(handling) {
    switch (handling) {
      case "captured": return "policy-captured";
      case "direct": return "policy-direct";
      case "relay": return "policy-relay";
      case "blocked": return "policy-blocked";
      case "unsupported": return "policy-unsupported";
      default: return "policy-unknown";
    }
  }

  function healthClass(health) {
    if (health === "running") return "health-running";
    if (health === "stale" || health === "starting" || health === "stopping") return "health-warn";
    if (health === "recovery_failed" || health === "exited") return "health-bad";
    return "health-muted";
  }

  return {
    formatCount,
    formatAge,
    formatTimestamp,
    formatBytes,
    policyRows,
    counterRows,
    freshnessText,
    flowCounterRows,
    flowClassRows,
    flowFreshnessText,
    flowScopeText,
    flowEvidenceView,
    identityLabel,
    identityClass,
    transportLabel,
    doctorStatusLabel,
    doctorStatusClass,
    doctorSummary,
    doctorChecks,
    peerStatusText,
    timelineLabel,
    policyClass,
    healthClass,
  };
});
