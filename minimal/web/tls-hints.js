(function (root, factory) {
  if (typeof module === "object" && module.exports) {
    module.exports = factory();
  } else {
    root.ProxyBotTlsHints = factory();
  }
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  const CAUSES = {
    caTrust: {
      id: "ca-trust",
      title: "ProxyBot CA is not trusted on the device",
      detail: "Install the CA from the device CA page and enable full trust (iOS: Certificate Trust Settings; Android: user CA). A missing trust step commonly produces CertificateUnknown / unknown_ca.",
    },
    pinning: {
      id: "pinning",
      title: "Application certificate pinning or custom trust store",
      detail: "An app can reject any user-installed CA even when the device trusts it. If an unpinned site works and this host fails repeatedly, consider adding its suffix to the passthrough list.",
    },
    handshakeEof: {
      id: "handshake-eof",
      title: "TLS handshake ended early (EOF or reset)",
      detail: "Closing during the handshake can come from a client rejecting the certificate, certificate pinning, or a network/proxy interruption.",
    },
    network: {
      id: "network",
      title: "Network or proxy path interruption",
      detail: "Check device/computer LAN connectivity, firewall or proxy settings, and whether the connection stayed open long enough to finish the handshake.",
    },
  };

  const NOTE = "A single error such as CertificateUnknown or handshake EOF is a clue, not proof of certificate pinning. Verify CA trust and compare with an unpinned site before changing passthrough rules.";

  const ORDER = ["caTrust", "pinning", "handshakeEof", "network"];

  function causesFor(keys) {
    return keys.map((key) => CAUSES[key]);
  }

  function classifyTlsError(value) {
    const observed = String(value == null ? "" : value).trim();
    const lower = observed.toLowerCase();
    if (!lower) {
      return {
        observed: "",
        possible_causes: causesFor(ORDER),
        definitive: false,
        note: NOTE,
      };
    }

    const keys = new Set();
    if (/certificateunknown|certificate_unknown|unknown_ca|bad_certificate|bad certificate|unknown issuer|certificate verify failed|self-signed/.test(lower)) {
      keys.add("caTrust");
      keys.add("pinning");
    }
    if (/\beof\b|unexpected eof|closed|reset|handshake failure|handshake_failure|alert/.test(lower)) {
      keys.add("handshakeEof");
      keys.add("pinning");
      keys.add("caTrust");
      keys.add("network");
    }
    if (/timeout|timed out|connection refused|refused|unreachable|network/.test(lower)) {
      keys.add("network");
      keys.add("handshakeEof");
    }
    if (!keys.size) {
      for (const key of ORDER) keys.add(key);
    }
    const possible = ORDER.filter((key) => keys.has(key));
    return {
      observed,
      possible_causes: causesFor(possible),
      definitive: false,
      note: NOTE,
    };
  }

  function troubleshootingGuide() {
    return {
      causes: causesFor(ORDER),
      note: NOTE,
    };
  }

  return { classifyTlsError, troubleshootingGuide };
});
