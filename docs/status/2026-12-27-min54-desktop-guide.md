# MIN-54 — Desktop 应用内使用指南 / 开始使用

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/min54-desktop-guide` at
  `.agents/worktrees/claude-min54-desktop-guide`
- **Base:** `main@13a4f9ce8cebbaaec56de245d24c3c4b703db7e8`
- **Status:** independently reviewed, corrected in `a4ba752`, and merged into
  `main` at `509a7c3`. The supervisor review corrected the WireGuard permission
  wording and made the default zero-CA-port transfer steps explicit; the real
  arm64 guide gate was independently rerun successfully after that correction.
- **Ownership:** UI/guide only. **Not modified:** `desktop/src/engine_backend.rs`,
  `desktop/src/d5_runtime_tests.rs`, release package/policy/preview workflow,
  `crates/**`, `minimal/**`. No Rust engine/core business logic changes.
- **Environment note:** Linear issue description/comments were not reachable
  from this worktree shell (no Linear tool/CLI/export available). The
  implementation follows the assigned MIN-54 task brief; the supervisor should
  reconcile any additional issue comments before merge.

## 1. User-facing result

Desktop now has an unmistakable in-app Chinese **使用指南/开始使用** without
sacrificing core controls:

- **Always visible:** header accent **使用指南** button (`guide-button`) on every
  route.
- **First open:** compact non-blocking **开始使用** card (`guide-prompt`) on
  Traffic showing live proxy target, Gateway state and full CA fallback line,
  with buttons `打开使用指南` / `收起`; dismissible for the session without
  removing the header entry.
- **Setup / Gateway:** prominent top-of-page **打开使用指南**
  (`guide-entry-setup` / `guide-entry-gateway`, `guide-entry-open-button`).
- **Guide panel:** scrollable modal (`guide-modal`, `guide-scroll`) with close
  button (`guide-close-button`, `guide-footer-close-button`) and proper Rune
  `.modal(true, ...)` Escape dismissal; closed guide leaves navigation,
  Traffic controls, and toolbar usable. Desktop and narrow 620×720 viewports
  wrap text and scroll without hiding the close affordance.
- **Dynamic, truthful data** (`desktop/src/guide.rs::GuideModel`): reads current
  `d5_setup` when loaded, otherwise real `AppSnapshot.setup` (LAN hint / proxy
  port / CA port / platform), and connection/Gateway summaries. It never invents
  a LAN IP or CA URL when loading/unlistened. On open while connected it
  requests fresh Setup and Gateway status.
  - Current real capture renders e.g. `HTTP 代理 198.18.0.1:57714` from the
    real engine snapshot (port assigned per run).
  - Default Desktop `ca_port=0` has no CA page listener, so the guide renders
    the real **CA 页面：未监听/未提供（ca_port=0）** and gives an ordinary-user
    fallback: in Setup → CA card use **显示 CA 证书 / 复制 CA 证书**, then use
    AirDrop or system files to send it to the phone; **only transfer `ca.crt`
    (CA certificate), never transfer `ca.key`/private key**. When Setup reports
    a real `ca_page_url`, the guide renders that live URL and browser install
    step (model + headless UI test cover `http://198.18.0.1:18090/`).
- **Guide content (Chinese concise steps):**
  1. **HTTP proxy + CA (default recommendation):** same Wi-Fi → device Wi-Fi
     manual HTTP proxy with dynamic IP/port → install/trust CA (dynamic CA page
     or Setup certificate fallback; iOS Certificate Trust Settings / Android
     user CA) → Traffic view/details → restore device proxy / stop or quit;
     TLS pinning/non-HTTP limits and authorization warning.
  2. **Gateway · WireGuard (Beta / Release Candidate, opt-in):** Setup →
     WireGuard peers add device → show/copy QR or config → clean one-time
     secret → Gateway start WireGuard (confirm) → use VPN → stop WireGuard and
     restore device network; explicit Beta/RC limits, no GA/default switch,
     physical matrix incomplete, no physical-device acceptance claim. Step 5
     explicitly states **WireGuard RC opt-in needs no administrator/root/TUN/
     pf/sing-box privileges**, and that only section 3 SingBox Beta advanced
     compatibility needs local admin privileges plus user-supplied external
     `sing-box`.
  3. **SingBox Beta (advanced only):** only with local admin privileges and a
     user-supplied external `sing-box` (GPL-3.0; never downloaded/bundled/
     modified); advanced compatibility/fallback, not default; stop path and
     real-error handling.
  4. **Page explanations + safety + stop/uninstall + minimum troubleshooting:**
     Traffic / Devices / Gateway / Setup; sensitive `ca.key`, captures, peer
     config/QR, tokens; one-time secret cleanup; quit stops capture/releases
     profile/ports; uninstall removes app only by default and does not delete
     profile/CA/capture data; troubleshooting for no traffic, CA page, TLS/
     pinning, Gateway errors/recovery, profile busy; unsigned community and no
     Apple signing/notarization/Gatekeeper claim.

## 2. Code changes

- **New:** `desktop/src/guide.rs` — `GuideModel` dynamic extraction + 4 model
  unit tests (loading never invents IP/URL; snapshot live LAN/port/CA page;
  zero CA port honest fallback; Setup override + CA URL + gateway state).
- **`desktop/src/app.rs`:** `guide_open` / `guide_prompt_dismissed` UI state and
  `open_guide` / `close_guide` / `toggle_guide` / `dismiss_guide_prompt` /
  `guide_prompt_visible`; opening while connected refreshes Setup/Gateway.
- **`desktop/src/components.rs`:** header accent button, first-open prompt card,
  Setup/Gateway entry cards, responsive scrollable guide dialog rendering all
  sections with dynamic values; no external URLs/CLI-only instructions.
- **`desktop/src/lifecycle.rs`:** Escape closes guide when no confirm dialog;
  Cmd/Ctrl+1..4 closes guide before route switch.
- **`desktop/src/main.rs`:** `mod guide;`.
- **`desktop/src/tests.rs`:** 3 headless UI tests (first-open+modal+Setup/Gateway
  entries+Escape; narrow 620×720 closed-guide non-blocking + modal readable;
  live Setup CA page URL rendering).
- **Scripts:** `desktop/scripts/min54-guide-script.json`,
  `desktop/scripts/min54-guide-gate.sh` (repeatable real binary evidence gate).
- **Docs:** `desktop/README.md` new Chinese in-app guide section; root
  `README.md` / `README.zh-CN.md` mention guide entry and dynamic behavior.
- **Report/evidence:** this file +
  `docs/status/evidence/min54/` (`MANIFEST.sha256` verified).

## 3. Verification actually run

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` (temp target) | **PASS**: main **46 passed**, `d5_model_harness` **4 passed** (includes 4 new guide model + 3 new guide UI tests; all existing tests intact) |
| `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | **PASS** (no warnings) |
| `cargo fmt --manifest-path desktop/Cargo.toml -- --check` | **PASS** |
| Existing `desktop/scripts/headless-gate.sh` (debug binary) | **PASS** (no regression in shell/traffic/theme/danger confirm/draft flows) |
| Real arm64 release build (`aarch64-apple-darwin`, release, locked) | **PASS**: Mach-O arm64 `proxybot-desktop-spike`, see `environment.txt` for current bytes/SHA-256 |
| Real arm64 `desktop/scripts/min54-guide-gate.sh <release-bin> docs/status/evidence/min54` | **PASS**: 6 screenshots + 6 trees, no warnings, dynamic real proxy/gateway values, guide closed leaves core controls present |
| Evidence `MANIFEST.sha256` | **PASS** (`shasum -a 256 -c`) |
| `git diff --check` / scope check | see final commit report; only UI/docs/scripts/evidence changed |

### Real arm64 screenshot/tree evidence (`docs/status/evidence/min54/`)

- `first-open-prompt.png` / `-tree.json` (920×720): header button + compact
  first-open card; tree has real `HTTP 代理：198.18.0.1:57714`, real CA
  `未监听/未提供（ca_port=0）` plus AirDrop/system-file/`ca.crt`/`ca.key`
  guidance, and `Gateway：none · state=stopped ...`.
- `first-open-prompt-narrow.png` / `-tree.json` (620×720): readable narrow
  prompt, core controls remain present.
- `guide-desktop.png` / `-tree.json` (920×720): all five guide sections and
  dynamic status; scrollable panel.
- `guide-narrow.png` / `-tree.json` (620×720): narrow readable scrollable guide
  with close button/footer; dynamic values present.
- `setup-guide-entry.png` / `-tree.json`: Setup top entry card + live ports/CA
  summary.
- `gateway-guide-entry.png` / `-tree.json`: Gateway top entry card + real
  Gateway status/controls.
- Logs: `tests.txt`, `clippy.txt`, `fmt-check.txt`, `headless-gate.txt`,
  `guide-gate.txt`, `environment.txt`, `scope-and-limits.txt`,
  `MANIFEST.sha256`. No host absolute paths in evidence.

## 4. Supervisor review fix (follow-up commit)

The supervisor review identified that `guide-wireguard-step-5` wrongly said
“需要 macOS 与管理员权限”. Fixed in this follow-up:

- **WireGuard wording corrected:** step 5 now says **WireGuard RC opt-in 不需要
  管理员权限（无需 root/TUN/pf/sing-box）**; only section 3 **SingBox Beta
  高级兼容路径** requires local admin privileges and user-supplied external
  `sing-box`. Grep/scan found no other WireGuard admin claim in guide/UI/docs;
  tests assert both the positive WireGuard statement and absence of the old
  phrase.
- **CA fallback made ordinary-user actionable:** default `ca_port=0` still
  reports the real **CA 页面：未监听/未提供** status, and now instructs:
  Setup CA card **显示 CA 证书 / 复制 CA 证书** → use **隔空投送或系统文件** to
  send to the phone → **只传 `ca.crt`，绝不要传 `ca.key`**; model, UI tests,
  real gate assertions, screenshots/trees, and `desktop/README.md` updated.
- **Compact first-open card:** the prompt was tightened so the expanded CA line
  does not push existing Traffic pagination controls below the 920×720 viewport
  (existing D4 traffic test passes again; core controls remain visible).
- Re-ran `cargo test` (46 + 4), `cargo clippy -D warnings`, `cargo fmt --check`,
  existing `headless-gate.sh`, rebuilt real arm64 release binary, and reran
  `min54-guide-gate.sh`; refreshed all screenshots/trees/logs/`MANIFEST.sha256`.

## 5. Non-claims / boundaries

- This is local headless real-arm64 release-binary evidence with a temporary
  real-engine profile; it is **not** physical iPhone/Android/desktop WireGuard
  acceptance and not a new Preview release.
- No Apple Developer ID/notarization/Gatekeeper/App Store claim; community
  Preview remains unsigned.
- Gateway remains Beta; WireGuard is opt-in RC; SingBox is advanced only with
  admin privileges and external user-supplied `sing-box`; no bundled GPL binary.
- The in-app guide dynamically reflects whatever real Setup/Gateway state exists;
  it does not change engine_backend behavior or create a CA web listener.
