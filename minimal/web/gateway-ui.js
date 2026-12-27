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
    if (transport === "wireguard") return "WireGuard (Release Candidate, opt-in)";
    if (transport === "singbox") return "SingBox (Beta compatibility)";
    return "none";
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
    identityLabel,
    identityClass,
    transportLabel,
    peerStatusText,
    timelineLabel,
    policyClass,
    healthClass,
  };
});
