# MIN-67 (parent MIN-63) — Lite Wi-Fi-only onboarding and public CA manual-install convergence

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/min67-lite-wifi-ca` at
  `.agents/worktrees/claude-min67-lite-wifi-ca`
- **Base:** local `main@fdb6136a4e4938cd3f3e04852f4057e6bf4774d1`
- **Decision input:** ADR-0021 (`Wi-Fi-only gateway mode and public CA onboarding
  boundary`) at `7dbb6f6` from the MIN-64 worktree, plus the assigned MIN-67
  brief. MIN-64/MIN-65/MIN-66 branches are not merged into this branch's base;
  docs reference ADR-0021 and should merge with/after MIN-64.
- **Status:** Lite Web UI / public CA template / tests / Lite docs complete.
  Desktop and engine CA backend were **not modified**; no desktop/Rune, `crates/`,
  `main`, push, Linear, tag or Release changes.
- **Delivery commit:** the commit that adds this file (SHA reported to the
  supervisor).

## 1. User-facing result

### Wi-Fi-only ordinary onboarding (Lite)

- **Setup** tab now leads with **1. Public CA — scan, download `ca.crt`, install
  manually**, followed by **2. Set the phone Wi-Fi only**:
  - **Option A — Explicit HTTP proxy (supported, no admin):** phone Wi-Fi
    Configure proxy → Manual → `<LAN IP>:8088`; leave Router/Gateway and DNS
    unchanged.
  - **Option B — Wi-Fi-only Gateway (macOS Beta; transparent SingBox/TUN/pf):**
    the **only** ordinary Wi-Fi-only gateway path. Phone Wi-Fi
    **Router/Gateway = Mac LAN IPv4**, **HTTP proxy = Off**, DNS may stay on the
    router. States macOS root/TUN/pf + separately installed, unmodified
    GPL-3.0 sing-box (`-tags with_gvisor`) prerequisites explicitly; ProxyBot
    does not bundle/link/redistribute it and does not self-elevate. Shows
    read-only engine doctor checks and instructs falling back to explicit HTTP
    proxy when phone/OS cannot set gateway or checks are blocked/warning/unknown
    (never reported ready).
- **3. Verify** and **4. Clean up and restore** cover phone Wi-Fi restore
  (HTTP proxy Off/Automatic; Router/Gateway Automatic/DHCP if gateway was used),
  stopping Gateway/capture, and removing `ProxyBot Local CA`.
- **Advanced / developer opt-in — WireGuard VPN (NOT Wi-Fi-only)** is placed
  *after* ordinary steps/cleanup and explicitly states WireGuard requires a
  WireGuard client, imported peer config/QR and an active VPN tunnel; setting
  only Wi-Fi Router/Gateway or HTTP proxy fields cannot establish it. Existing
  peer/start/status/stop commands remain, with their own read-only doctor
  checks.

### Public CA page and QR

- Setup QR resolves to the public CA page (`/api/qr.svg?data=<ca_page_url>`),
  with a caption stating it encodes only the public CA page URL; no keys/configs.
- Served `GET /` (`minimal/web/ca.html` + `web.rs::ca_page`) now instructs:
  scan QR → open public CA page → **Download CA certificate** (`ca.crt`) →
  **manually install/trust** on iOS (profile + Certificate Trust Settings) or
  Android (user CA under Trusted credentials → User; Android 7+ client-specific
  trust limits; do not disable warnings or root), then Wi-Fi-only capture
  (Option A HTTP proxy / Option B transparent SingBox gateway), verify and
  clean up. The ordinary CA page has **no WireGuard/VPN-client instructions**
  and serves only public certificate/instructions (`GET /` and `GET /ca.crt`);
  no `ca.key`, private keys, peer configs or scripts.
- Lite CLI `list`, gateway help/startup labels and Lite docs now use the same
  Wi-Fi-only/advanced-WireGuard split and public CA manual-install flow.

### Read-only availability model in Lite Web UI

- New `GET /api/gateway/doctor?transport=singbox|wireguard` (macOS only; `501`
  on non-macOS; unknown transport `400`) delegates to
  `proxybot_engine::gateway::doctor::compatibility_doctor` on `spawn_blocking`.
  It accepts only the fixed transport selector (no arbitrary user paths), is
  side-effect-free, starts/stops nothing, and serializes the typed report.
- `gateway-ui.js` gained doctor status/summary/check helpers; Setup and Gateway
  tabs render overall `INFO/OK/WARN/UNKNOWN/BLOCKED` and per-check details/hints.
  Unknown/warning/blocked are never rendered as ready/OK. Transport labels now
  distinguish `SingBox (Wi-Fi-only transparent gateway · macOS Beta)` from
  `WireGuard (advanced developer opt-in — VPN, not Wi-Fi-only)`.

## 2. Changed files

- `minimal/src/web.rs`: public CA page placeholders/gateway section; new
  `/api/gateway/doctor` route/handler; tests for CA page content/no secrets/no
  WireGuard and typed doctor endpoint (macOS + non-macOS fallback).
- `minimal/web/ca.html`: public-CA-only, Wi-Fi-only/manual-install template.
- `minimal/web/index.html`: Setup/Gateway step reorder, advanced WireGuard
  section separation, public CA QR caption/values, doctor rendering/fetch.
- `minimal/web/gateway-ui.js`: Wi-Fi-only/advanced transport labels + doctor
  formatting helpers.
- `minimal/web/ui-regression.test.cjs`: updated setup ordering/commands/CA-page/
  doctor helper coverage (11 checks).
- `minimal/src/main.rs`: Lite CLI help/startup labels split ordinary Wi-Fi-only
  gateway vs advanced/developer WireGuard VPN opt-in.
- Docs: `minimal/README.md`, `docs/gateway-beta.md`, `docs/getting-started.md`,
  `docs/index.md`, `docs/architecture.md`, root `README.md`/`README.zh-CN.md`
  (Lite onboarding/CA/Gateway sections only; release status untouched).
- Evidence: `docs/status/evidence/min67/*`.

**Not modified:** `desktop/**`, `crates/**` (engine/core CA/gateway backend),
`.github/**`, `minimal/install.sh`, `uninstall.sh`, `package.sh`/`package.ps1`,
release/tag/policy files, main/push/Linear.

## 3. Verification (all run in this worktree)

| Check | Command | Result |
| --- | --- | --- |
| Lite Rust tests | `cargo test --locked --manifest-path minimal/Cargo.toml` | **45 passed + 8 passed, 0 failed** (includes new CA-page + doctor endpoint tests; MIN-46 parity retained) |
| Lite clippy | `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | pass |
| Curl JS tests | `node --test minimal/web/curl.test.mjs` | pass (`fail 0`) |
| TLS hints tests | `node minimal/web/tls-hints.test.cjs` | 5 passed |
| UI regression tests | `node minimal/web/ui-regression.test.cjs` | **11 passed** (Wi-Fi-only order, advanced WireGuard separation, CA page, doctor helpers, JS syntax) |
| Formatting | `rustfmt --edition 2021 --check minimal/src/web.rs` | pass |
| Full Lite fmt | `cargo fmt --manifest-path minimal/Cargo.toml --check` | exit 1 on **pre-existing** drift (`main.rs`, `maintenance.rs`, `sniff.rs`, `tun_probe.rs`); not reformatted here; changed `web.rs` clean |
| CLI/Web/CA/doctor smoke | debug binary + curl assertions | `MIN67_SMOKE_OK` (see `evidence/min67/smoke.txt`) |

Smoke asserted: public CA page (`GET /` on CA port) has manual-install, Wi-Fi-only
HTTP proxy/Router-Gateway, root/GPL-3.0/non-bundled/doctor wording and **no**
WireGuard/VPN-tunnel/private-key content; `GET /ca.crt` has CA download
content-type/disposition and is a public certificate only (no private key);
`/api/qr.svg` returns SVG; Setup HTML has CA onboarding before Wi-Fi settings,
Option A/B, and advanced WireGuard after cleanup; `/api/gateway/doctor` returns
typed `singbox`/`wireguard` reports (`schema_version=1`, checks, no private
key), unknown transport is 400; CLI `--version=2.2.0` and `list` show the split
Wi-Fi-only/advanced wording. On this host doctor reported `blocked` honestly
(non-root/no external sing-box in test environment), not ready.

Evidence files: `docs/status/evidence/min67/{environment,minimal-test,minimal-clippy,curl-test,tls-hints-test,ui-regression-test,web-rs-fmt,smoke}.txt` + `MANIFEST.sha256`. Full `cargo fmt --manifest-path minimal/Cargo.toml --check` remains pre-existing drift in unmodified baseline files; its raw colored output is intentionally not stored.

## 4. Uncovered / handoff

1. **No physical phone / MIN-68 acceptance:** no Android/iOS device, real root
   TUN/pf or external sing-box start/stop, Wi-Fi-only gateway routing, or actual
   QR scan/manual CA install was exercised here. Desktop/CLI automated checks
   are not physical acceptance.
2. **No Desktop/engine CA backend changes:** MIN-65/MIN-66 remain separate;
   Lite's existing `serve_ca_page` listener was aligned via template/handler
   wording only (no new backend bind logic). `/api/gateway/doctor` is macOS-only
   and returns `501` elsewhere; Windows was not cross-compiled in this worktree
   (UI hides gateway/advanced sections when `gateway_supported=false`).
3. **ADR merge ordering:** ADR-0021 lives on MIN-64 (`7dbb6f6`), not in this
   branch's `main@fdb6136` base; docs links assume MIN-64 merges before/with
   this branch. No ADR file was modified here.
4. **Linear:** full MIN-63 parent / MIN-67 description/comments were not fetched
   from Linear (no Linear MCP/CLI/OAuth in this shell); implementation follows
   ADR-0021, the MIN-64 report, and the supervisor brief explicitly waiving
   Linear OAuth/browser lookup.
5. **Visual/browser rendering:** coverage is template/JS unit checks + curl
   static/API smoke, not screenshots or a real browser visual regression.
6. **WireGuard behavior:** runtime/CLI behavior is unchanged; only labels,
   placement, help text and docs now frame it as explicit advanced/developer VPN
   opt-in. No new WireGuard daemon/start test beyond existing suite.
