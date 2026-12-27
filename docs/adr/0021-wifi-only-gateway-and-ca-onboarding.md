# ADR-0021: Wi-Fi-only gateway mode and public CA onboarding boundary

- **Status:** Proposed — MIN-64 engineering decision for MIN-63; pending
  supervisor/owner review. MIN-65 implements the Desktop public CA backend in a
  dependent branch; UI/guide owners implement MIN-66/MIN-67 separately.
- **Date:** 2026-12-27
- **Issues:** MIN-63 (parent), MIN-64 (decision), MIN-65 (Desktop public CA),
  MIN-66/MIN-67 (UI/Lite alignment), MIN-68 (physical acceptance)
- **Related:** ADR-0002 (explicit proxy first), ADR-0010 (Gateway Beta),
  ADR-0015 (GatewayTransport boundary), ADR-0016 (WireGuard data plane),
  ADR-0020 (community distribution and Gateway Beta/RC)

## Context

MIN-63 requires Lite and Desktop ordinary/gateway onboarding to use only phone
Wi-Fi settings, with a public CA page reached by QR and manual certificate
installation. The current product has two distinct data planes:

1. **WireGuard** is a VPN protocol. A phone must run a WireGuard client and
   import a peer configuration/QR, then enable a VPN tunnel. Setting a phone
   Wi-Fi gateway/router or HTTP proxy field cannot perform the WireGuard
   handshake or establish that tunnel. WireGuard therefore **cannot** be the
   ordinary-user Wi-Fi-only gateway path, regardless of wording.
2. **SingBox/TUN/pf** is the transparent gateway data plane. The phone can set
   its Wi-Fi gateway/router to the Mac's LAN IPv4 and turn HTTP proxy off; the
   Mac routes the phone's traffic through its TUN/pf transparent adapter into
   ProxyBot's local capture proxy. Existing code implements this path, but it
   requires macOS root privileges, TUN/pf, and an externally installed
   GPL-3.0 sing-box binary that ProxyBot does not bundle or redistribute.

Desktop currently exposes both a WireGuard button and a SingBox Beta button,
but only `SetupInfo.gateway_supported = cfg!(target_os = "macos")` is surfaced
as capability information; there is no Desktop availability query equivalent
to the Lite `gateway doctor`. Desktop also has no engine-owned public CA HTTP
listener yet: Setup currently constructs `ca_url`/`ca_page_url` from a
configured `ca_port` and LAN IP without proving a listener is bound (MIN-65
fixes this). Lite already has `serve_ca_page` and `gateway doctor`, so the
capability model must be shared rather than re-invented.

## Decision

1. **Ordinary Wi-Fi-only "gateway mode" means transparent SingBox/TUN/pf
   gateway only.** The supported phone-side steps are Wi-Fi IP settings with
   Router/Gateway = the Mac's reachable LAN IPv4 and HTTP proxy = off. The
   ordinary UI must not offer WireGuard as a Wi-Fi-only gateway path. If a
   phone/OS cannot set a gateway address or the Mac backend is unavailable,
   the product must fall back to the explicit HTTP-proxy mode with an honest
   explanation, not claim gateway mode is ready.
2. **WireGuard is an explicit advanced/developer opt-in, not ordinary gateway
   mode.** Keep the existing Rust-native WireGuard transport, peer/QR and
   explicit `--transport wireguard` controls, but label and place them outside
   the ordinary Wi-Fi-only onboarding flow. WireGuard instructions must state
   that they require a WireGuard client/config/VPN and do not work by setting
   only Wi-Fi gateway/proxy fields. No wording or capability probe may imply
   otherwise.
3. **macOS privilege and external sing-box are explicit prerequisites.**
   Transparent SingBox requires root for TUN/pf/sing-box supervision and a
   separately installed, unmodified GPL-3.0 sing-box built with the supported
   `with_gvisor` baseline. ProxyBot does not bundle, link or redistribute
   sing-box; operator GPL compliance and installation are the operator's
   responsibility. The Desktop app does not self-elevate; a root CLI or
   operator-installed LaunchDaemon is required. Missing root, missing/non-
   executable sing-box, TUN/pf uncertainty, a held host-wide lease, a missing
   local capture proxy, or unknown version/build tags must be reported as
   blocked/warning/unknown, never as ready.
4. **One side-effect-free availability model.** Reuse
   `crates/proxybot-engine/src/gateway/doctor.rs::compatibility_doctor`
   (selection, host-wide lease, local capture proxy 127.0.0.1:8088, root,
   default-route/LAN, TUN read-only warning/unknown, pf read-only checks,
   external sing-box stat/executable checks, version/build-tag UNKNOWN,
   launchd) as the engine source of truth, together with
   `TransportCapabilities`. Desktop needs a typed backend query exposing this
   model to the UI (MIN-66/67); `gateway_supported` alone is insufficient. The
   probe must stay read-only: no start/stop, no TUN/pf mutation, no execution
   of user-supplied paths, no new privilege path, and no secrets/output of
   private keys. Lite `gateway doctor` and a future Desktop query must agree on
   checks and labels.
5. **Public CA onboarding is a real, narrowly scoped HTTP service.** Desktop
   must bind an engine-owned public CA HTTP listener only when a valid
   phone-facing LAN IPv4 and non-zero CA port are available; `GET /` serves
   ordinary-user download/manual-install instructions and `GET /ca.crt` serves
   the current public `ca.pem` with a download disposition/type. The listener
   must never expose `ca.key`, WireGuard private keys, peer configuration,
   handoff secrets, arbitrary files or directory traversal. Setup/D5 may report
   `ca_url`, `ca_page_url` and a usable CA port only after a real successful
   bind; bind failure, port zero or no valid LAN must produce an honest
   unavailable state rather than a fabricated URL. Shutdown/exit must release
   the listener/port. QR rendering and wording stay with MIN-66; Lite's
   existing CA page behavior is the reference for MIN-67 alignment.
6. **Ownership and physical boundary.** MIN-64 changes decision/report/ADR
   documentation only. MIN-65 owns engine runtime/CA/server,
   `desktop/src/engine_backend.rs` and targeted tests. MIN-66/67 own UI/guide
   files and desktop/Lite wording; this decision does not edit
   `desktop/src/guide.rs`, `desktop/src/components.rs`, `minimal/web/index.html`
   or root README files. MIN-68 must verify the real phone matrix; this ADR does
   not claim physical-device or iOS acceptance.

## Minimal implementation checklist

- **MIN-65 (this assigned backend branch):**
  - Add an engine-owned public CA listener to the Desktop capture runtime:
    bind only the canonical reachable LAN IPv4 + configured CA port (no
    wildcard expansion beyond the existing LAN contract), serve only `GET /`
    and `GET /ca.crt`, use the current engine CA public certificate, and
    stop/join/close the listener on runtime shutdown.
  - In `desktop/src/engine_backend.rs`, start/stop that listener with the
    runtime and make `SetupInfo` (`ca_port`, `ca_url`, `ca_page_url`) report
    the actual successful bind address only; populate no URL and an honest
    unavailable state on port zero, no usable LAN, bind conflict or runtime
    failure. Keep secrets out of the service and tests.
  - Add targeted tests for `/` and `/ca.crt` content, exact public CA bytes,
    absence of `ca.key`/WireGuard/handoff material, unreachable/no-LAN and
    failed-bind states, and port release on shutdown.
- **MIN-66 (Desktop UI/guide owner):**
  - Split ordinary gateway (SingBox transparent Wi-Fi gateway) from
    advanced/developer WireGuard opt-in; show root/external-sing-box/TUN-pf
    prerequisites and the shared availability state before offering Start;
    provide explicit HTTP-proxy fallback; add CA QR only from a real bound URL.
  - Expose the Desktop typed availability query backed by
    `compatibility_doctor`/`TransportCapabilities`; do not add any self-
    elevation or hide blocked/unknown checks.
- **MIN-67 (Lite UI/guide owner):**
  - Align ordinary/gateway step names, ordering, states and cleanup wording
    with Desktop; keep Lite CA page (`serve_ca_page`) and QR/manual-install
    instructions consistent; present WireGuard only as the explicit advanced
    opt-in and never as Wi-Fi-only gateway.
- **MIN-68 (acceptance):**
  - Verify on authorized real Android (e.g. Xiaomi Mi 10) with HTTP proxy off
    and Wi-Fi gateway set to the Mac LAN IP, real root transparent gateway and
    operator-installed external sing-box, public CA page download and manual
    user-CA installation/trust, plus cleanup. Keep iOS/unknown platforms and
    WireGuard physical matrix as explicit UNKNOWN until separately tested.

## Consequences

- Ordinary users get an honest Wi-Fi-only gateway option only where macOS
  privileges and external sing-box are actually available; WireGuard remains
  available to advanced/developer users but is not misrepresented as a
  Wi-Fi-only path.
- The product depends on an operator-supplied GPL-3.0 sing-box for transparent
  gateway; no GPL binary is bundled and no root escalation is hidden in the
  Desktop app. Unavailable environments must fall back to explicit HTTP proxy
  or clearly direct the operator to CLI/admin setup.
- Desktop CA URL truthfulness requires the MIN-65 listener before MIN-66 can
  render QR/links; users with no LAN or failed bind get explicit instructions
  or manual transfer instead of a fake reachable URL.
- Physical phone transparent-gateway and CA installation remain unverified
  here; this decision is not evidence of Wi-Fi-only gateway acceptance.

## Evidence

- WireGuard is VPN/client based: `minimal/src/main.rs` Gateway WIREGUARD help
  (`gateway peer add`, import QR/config, VPN), `docs/gateway-release-notes.md`
  WireGuard RC section, and `crates/proxybot-engine/src/gateway/wireguard_daemon.rs`.
- Transparent SingBox requirements and controls:
  `crates/proxybot-engine/src/gateway/run.rs::preflight_singbox` /
  `start`/`supervise` (root, 127.0.0.1:8088, external sing-box),
  `crates/proxybot-engine/src/gateway/transport.rs::SingBoxTransport`, and
  `desktop/src/engine_backend.rs::gateway_control_provider` (Desktop SingBox
  start delegates to `gateway::run::start`; no self-elevation).
- Side-effect-free availability probes:
  `crates/proxybot-engine/src/gateway/doctor.rs::compatibility_doctor` tests
  cover root, external sing-box, lease, TUN/pf unknown/warning, local proxy
  and version/build-tag UNKNOWN.
- Lite CA page reference: `minimal/src/web.rs::serve_ca_page` (`GET /`,
  `GET /ca.crt`) and `minimal/src/main.rs` CA listener setup.
- Desktop CA gap and LAN contract: `desktop/src/engine_backend.rs::build_setup`
  currently constructs URLs from `ca_port`/LAN without a listener;
  `desktop/src/lan.rs::canonical_ca_urls` is the same-source LAN/port rule;
  `crates/proxybot-engine/src/runtime/server.rs` is the engine runtime where
  MIN-65 adds the listener.
- Source base for this decision: clean
  `main@fdb6136a4e4938cd3f3e04852f4057e6bf4774d1`.
