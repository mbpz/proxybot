# MIN-66 (parent MIN-63) — Desktop public CA QR + unified Wi-Fi-only onboarding

- **Issue / parent:** MIN-66 / MIN-63 (ADR-0021 decision from MIN-64 commit
  `7dbb6f6`; real CA HTTP listener/bind owned by MIN-65 / DeepSeek).
- **Branch / worktree:** `claude/min66-public-ca-qr` at
  `.agents/worktrees/claude-min66-public-ca-qr`
- **Base:** clean `main@fdb6136a4e4938cd3f3e04852f4057e6bf4774d1` (independent
  branch; no old branch/uncommitted changes mixed in).
- **Scope:** Desktop UI/guide/model + tests + docs/evidence (`desktop/src/lan.rs`
  only drops the now-unused canonical CA URL synthesis helper so QR/page URLs
  are never fabricated from a port). **Not modified:**
  engine CA service, `minimal/**` Lite files, `desktop/src/engine_backend.rs`,
  `desktop/src/d5_runtime_tests.rs`, DeepSeek reports/evidence, main/push/
  Linear/tag/Release.
- **Environment note:** Linear issue descriptions/comments were not reachable
  from this shell (no Linear tool/CLI/export). Implementation follows the
  assigned task brief, supervisor mid-turn messages, and ADR-0021 at
  `dsh-min64-gateway-decision/docs/adr/0021-wifi-only-gateway-and-ca-onboarding.md`
  (commit `7dbb6f6`).

## Implemented

### 1. Public CA QR model (`desktop/src/ca_qr.rs`)

- **One shared model/copy for Setup + Guide** (`PublicCaQrModel`):
  - QR payload is **`SetupInfo.ca_page_url`** — the real-bound public CA page
    URL `http://<LAN>:<ca_port>/`. The phone scans → opens the public CA page →
    taps the page's download link for `ca.crt` → installs the public CA
    manually. **Never encodes direct `/ca.crt`**.
  - Only accepts backend-reported fields (`lan_ip`, non-zero CA port, raw
    `ca_url`, raw `ca_page_url`). A non-zero `ca_port` with empty/mismatched
    `ca_page_url`, no usable LAN, `ca_port=0`, loopback/link-local/`198.18.0.1`
    or mismatched URL yields an honest unavailable state with empty payload/QR
    — no URL/QR fabricated from a port alone (MIN-65 real-bind boundary).
  - QR is rendered as a deterministic black-on-white RGBA bitmap (4-module
    quiet zone, 3px/module, Nearest scaling) via `qrcode` + Rune `Pixels`; it
    contains only the public CA page URL, never `ca.key`, WireGuard/peer
    secrets or handoff material.
- **Setup + Guide QR UI (`components.rs`):**
  - Setup CA card now shows the public CA QR panel (`setup-ca-qr-panel`,
    `setup-ca-qr-image`, `setup-ca-qr-instructions`, `setup-ca-qr-url`) with the
    unified “扫码先打开公开 CA 页面 → 下载 ca.crt → 手动安装” instructions;
    unavailable state shows `setup-ca-qr-unavailable` with the honest reason.
  - Guide HTTP section shows the same QR panel (`guide-ca-qr-*`) and updated
    `ca_install_step`/`ca_page_line` copy. First-open compact “开始使用” card
    stays compact (`guide-prompt` still shows live proxy + public CA state);
    core 920×720 controls remain visible.
  - Setup CA summary now displays `CA：page=...` only (no direct `url=` emphasis);
    `guide-ca-qr-url` displays the backend-bound page URL only.
  - `ca_qr`/`guide` model + UI tests cover available page URL, unbound/mismatched
    URLs, unavailable `ca_port=0`/no-LAN/`198.18.0.1`, bitmap quiet zone/finder
    pattern/determinism, and secrets absence.

### 2. ADR-0021 Wi-Fi-only gateway split + unified copy

- **Ordinary flow (guide section 1):** phone only through Wi‑Fi settings
  (manual HTTP proxy); public CA via the app's public CA QR page download;
  **no WireGuard client and no VPN required**. Stop/restore Wi-Fi proxy/settings.
- **Ordinary gateway (guide `guide-section-singbox`):** Wi‑Fi-only **SingBox
  transparent gateway** only — phone Wi-Fi sets Router/Gateway = Mac LAN IP and
  HTTP proxy = Off; explicit prerequisites: macOS only, root/admin, TUN/pf,
  operator-installed external GPL-3.0 `sing-box` (`with_gvisor` baseline;
  ProxyBot never bundles/down­loads/redistributes it); **Desktop does not
  self-elevate**; missing root/external sing-box/TUN-pf/lease/local proxy or
  unknown state must not be treated as ready; fallback to explicit HTTP proxy.
- **Advanced/developer opt-in (guide `guide-section-wireguard`):** WireGuard RC
  clearly labelled outside ordinary flow; requires phone WireGuard
  client/config/QR + VPN; cannot work by changing only phone Wi-Fi gateway/HTTP
  proxy settings; not ordinary Wi-Fi-only gateway; permission note retained
  (WireGuard RC opt-in itself does not need admin/root/TUN/pf/sing-box).
- **Gateway page UI:** split into `gateway-wifi-card` (ordinary Wi‑Fi-only
  SingBox transparent gateway, `gateway-wifi-prerequisites`,
  `gateway-wifi-availability` honest `UNKNOWN/BLOCKED`/raw available state,
  `gateway-wifi-fallback` HTTP-proxy fallback, `d5-gateway-start/stop-singbox`)
  and `gateway-wireguard-advanced-card` (`gateway-wireguard-advanced-note`,
  `d5-gateway-start/stop-wireguard`). Setup WireGuard peers card gains
  `d5-peer-advanced-note` clearly marking it advanced opt-in.
- **Docs:** `desktop/README.md` guide/LAN/Android sections updated with MIN-66
  public CA QR and Wi‑Fi-only gateway split; root `README.md` / `README.zh-CN.md`
  Desktop preview bullets/sections updated; Android user-CA note now starts from
  the public CA QR page download flow.

## Verification actually run

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **PASS**: 64 passed + `d5_model_harness` 4 passed (new ca_qr model tests, updated guide model tests, new unbound-QR / Gateway split / Setup opt-in UI tests; existing D5 runtime tests intact) |
| `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | **PASS** |
| `cargo fmt --manifest-path desktop/Cargo.toml -- --check` | **PASS** |
| Real arm64 release build + `desktop/scripts/min66-ca-qr-gate.sh <release-bin> docs/status/evidence/min66` | **PASS**: expected_lan=`192.168.3.207`, proxy=`56743`, ca=`56745`, page=`http://192.168.3.207:56745/`; 5 screenshots + 5 trees, no warnings, no `198.18.0.1`; QR rendered in Setup and Guide; unbound/`ca_port=0` shows unavailable without QR; Gateway split order/copy verified |
| QR decode from screenshots (OpenCV QRCodeDetector) | **PASS**: both `setup-ca-qr.png` and `guide-public-ca-qr.png` decode to `http://192.168.3.207:56745/`; no `/ca.crt` direct payload; unavailable/Gateway screenshots decode empty |
| Updated `desktop/scripts/min54-guide-gate.sh` (real arm64 release binary) | **PASS** (new guide copy/QR fallback assertions/keywords) |
| Existing `desktop/scripts/headless-gate.sh` (release binary) | **PASS** |
| Evidence `MANIFEST.sha256` | **PASS** (`shasum -a 256 -c`) |

### Evidence (`docs/status/evidence/min66/`)

- `first-open-core.png` / `-tree.json` (920×720): compact first-open core
  controls remain visible; public CA QR pending/open guidance present.
- `setup-ca-qr.png` / `-tree.json`: Setup public CA QR image + unified
  instructions + backend-bound page URL; `WireGuard peers` marked advanced.
- `guide-public-ca-qr.png` / `-tree.json`: Guide HTTP QR panel, Wi‑Fi-only
  ordinary HTTP flow, ordinary SingBox Wi‑Fi-only gateway with root/TUN/pf +
  external GPL-3.0 sing-box/no self-elevation/HTTP fallback, and advanced
  WireGuard opt-in wording.
- `gateway-wifi-advanced-split.png` / `-tree.json`: ordinary Wi‑Fi-only card
  precedes advanced WireGuard card; prerequisites/availability/fallback and
  start/stop controls present.
- `setup-ca-qr-unavailable.png` / `-tree.json`: `ca_port=0` honest unavailable
  panel, no QR image, no fake URL.
- `qr-decode.txt`, `observed-ui-values.txt`, `desktop-tests.txt`,
  `desktop-clippy.txt`, `min66-gate.txt`, `min54-guide-gate.txt`,
  `headless-gate.txt`, `environment.txt`, `scope-and-limits.txt`,
  `MANIFEST.sha256` (verified, host paths sanitized).

## Untouched / limits / handoff

- **MIN-65 dependency:** this branch does not modify engine CA service or
  `desktop/src/engine_backend.rs`; QR model/UI only renders when backend
  reports a real-bound `ca_page_url` matching reachable LAN + CA port. The
  independent arm64 gate exercises the UI against the branch's existing
  SetupInfo contract; real CA HTTP listener bind/release and packaged app
  evidence must be verified with MIN-65/DeepSeek and supervisor layers.
- **Gateway availability:** no new Desktop backend `compatibility_doctor` query
  was added here because `desktop/src/engine_backend.rs` is owned by MIN-65;
  the UI shows honest `UNKNOWN/BLOCKED` / raw backend fields and prerequisites
  before Start, never fabricates ready, and provides HTTP-proxy fallback.
  Shared doctor availability query remains to be wired by MIN-65/supervisor.
- No `minimal/**` Lite files, engine CA service, main/push/Linear/tag/Release
  changed. No physical Xiaomi/iOS/gateway acceptance claimed; MIN-68/physical
  validation remains UNKNOWN. No self-elevation/root/TUN/pf execution.
