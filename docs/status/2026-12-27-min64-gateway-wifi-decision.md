# MIN-63 / MIN-64 — Wi-Fi-only gateway decision and CA backend gap

- **Parent:** MIN-63 (phone Wi-Fi-only onboarding, unified CA download/install).
- **Decision task:** MIN-64.
- **Branch / worktree:** `dsh/min64-gateway-decision` at
  `.agents/worktrees/dsh-min64-gateway-decision`.
- **Base:** clean `main@fdb6136a4e4938cd3f3e04852f4057e6bf4774d1`.
- **Deliverable:** [ADR-0021](../adr/0021-wifi-only-gateway-and-ca-onboarding.md)
  plus this decision/implementation checklist. **No production code, UI,
  guide, Lite UI or release file was changed by MIN-64.**
- **Follow-up:** MIN-65 implements the engine/Desktop public CA HTTP backend;
  MIN-66/MIN-67 own Desktop/Lite UI wording and QR; MIN-68 owns real-device
  acceptance.

## Conclusion (short)

**WireGuard cannot be made Wi-Fi-only by phone Wi-Fi settings.** It is a VPN
protocol requiring a WireGuard client and imported peer config/QR/VPN tunnel.
Setting only a phone's Wi-Fi Router/Gateway field or HTTP proxy field does not
establish a WireGuard handshake. WireGuard remains an explicit **advanced/
developer RC opt-in**, outside ordinary gateway mode.

**The only ordinary Wi-Fi-only gateway path is the existing SingBox
transparent gateway (macOS TUN/pf).** Phone Wi-Fi sets Router/Gateway = the
Mac's reachable LAN IPv4 and HTTP proxy = off; traffic reaches the Mac
transparent adapter, then ProxyBot's local capture proxy. This path is macOS
only, requires **root/admin** privileges for TUN/pf/sing-box supervision, and
requires an operator-installed external **GPL-3.0 sing-box** (`with_gvisor`
baseline) that ProxyBot does not bundle or redistribute. Desktop does not
self-elevate. If these prerequisites are unavailable, the product must report
blocked/unknown honestly and fall back to explicit HTTP proxy—not claim the
gateway is ready.

## Findings from current code (base fdb6136)

| Surface | Verified behavior |
| --- | --- |
| Lite ordinary mode | `proxybot start` runs the explicit HTTP proxy; `serve_ca_page` binds a LAN-accessible CA page with `GET /` and `GET /ca.crt` (`minimal/src/web.rs`). |
| Lite gateway mode | `gateway start` defaults to SingBox Beta compatibility. `preflight_singbox`/`start` require root (`gateway start requires root`), local proxy on `127.0.0.1:8088`, and an external sing-box binary found via explicit path/env/candidates. `gateway supervise` also requires root. `--transport wireguard` is explicit opt-in. |
| Lite availability probe | `gateway doctor` → `crates/proxybot-engine/src/gateway/doctor.rs::compatibility_doctor` is side-effect-free: selection, host-wide lease, local proxy, root, default route/LAN, read-only TUN warning/unknown, root-only pf inspection, external sing-box stat/executable, version/build-tags UNKNOWN, LaunchDaemon. |
| Desktop control | `desktop/src/engine_backend.rs::gateway_control_provider` delegates SingBox Start/Stop to `gateway::run::start/stop` (same root/external-sing-box gate); WireGuard Start/Stop uses the bundled CLI sidecar and profile-scoped daemon. Desktop has no self-elevation. |
| Desktop capability | `SetupInfo.gateway_supported = cfg!(target_os = "macos")` only; no Desktop query equivalent to Lite `gateway doctor` and no root/sing-box availability in Setup. This is a UX/backend-exposure gap for MIN-66/67. |
| Desktop CA | `desktop/src/engine_backend.rs::build_setup` currently formats `ca_url`/`ca_page_url` from `ca_port` + `platform::lan_ip()` without an engine CA HTTP listener. `desktop/src/lan.rs::canonical_ca_urls` already provides the shared reachable-LAN canonicalization; Desktop runtime (`crates/proxybot-engine/src/runtime/server.rs`) has no CA page listener. MIN-65 must implement the real listener and make Setup report only a successful bind. |
| Existing docs | `docs/gateway-release-notes.md` already states SingBox device Wi-Fi gateway = Mac LAN IP + HTTP proxy off and root/TUN/pf/external sing-box; WireGuard section explicitly requires importing config/QR. Existing Preview guide may still present both as "Gateway" actions, which MIN-66/67 must separate. |

## Minimal implementation checklist

1. **MIN-65 (backend, this agent’s next branch):** engine runtime owns a public
   CA HTTP listener on canonical reachable LAN IPv4 + configured non-zero
   `ca_port`; serve only `GET /` (ordinary-user download/manual-install
   instructions) and `GET /ca.crt` (current public `ca.pem` with download
   type/disposition). Never serve `ca.key`, WireGuard private keys, peer state,
   handoff secrets, arbitrary files or traversal. Setup/D5 reports
   `ca_url`/`ca_page_url`/usable CA port only after a real bind; no LAN, port
   zero or bind failure gives an honest unavailable state. Shutdown/exit
   releases the port. Add targeted tests and real packaged evidence.
2. **MIN-66 (Desktop UI/guide owner, not edited here):** split ordinary
   gateway (SingBox transparent Wi-Fi gateway) from advanced/developer
   WireGuard opt-in; show root/external-sing-box/TUN/pf prerequisites and
   availability before Start; expose the shared doctor/capability model to the
   UI; no fake ready state, no hidden elevation; CA QR only when backend
   reports a real bound URL; offer explicit HTTP-proxy fallback.
3. **MIN-67 (Lite UI/guide owner, not edited here):** align Lite/Desktop
   ordinary/gateway step names, order, states and cleanup; keep CA page
   download/manual-install and QR consistent; keep WireGuard in the explicit
   advanced opt-in section and out of Wi-Fi-only gateway instructions.
4. **MIN-68 (physical acceptance):** authorized Android (e.g. Xiaomi Mi 10)
   with HTTP proxy off and Wi-Fi gateway = Mac LAN IP, real root transparent
   gateway + operator-installed external sing-box, public CA page download +
   manual user-CA install/trust, traffic and cleanup. iOS/other platforms and
   the WireGuard physical matrix remain UNKNOWN unless separately tested.

## What MIN-64 did and did not verify

- Source inspection against clean `main@fdb6136` confirmed the control paths,
  root/sing-box requirements, doctor checks, existing Lite CA page and the
  missing Desktop CA listener. No code change was needed to establish the
  decision; existing doctor tests are the engine evidence for the probe model.
- No physical phone, Wi-Fi gateway, root TUN/pf or external sing-box start was
  executed by MIN-64; those remain UNKNOWN until MIN-68/operator validation.
- No guide/components/README/Lite UI edits; no main/push/Linear/tag/Release
  change. `docs/adr/README.md` only indexes ADR-0021.
