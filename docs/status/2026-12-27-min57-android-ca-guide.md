# MIN-62 (parent MIN-57) — Android HTTPS / user CA guide and documentation

- **Issue / parent:** MIN-62 / MIN-57
- **Branch / worktree:** `claude/min57-android-ca-guide` at
  `.agents/worktrees/claude-min57-android-ca-guide`
- **Base:** clean `main@aa06882ae030a4e8996b655e4acf01bb87cb9846`
  (independent branch; no MIN-60/61/54 working-tree changes mixed in).
- **Scope:** in-app guide + Desktop/Root README Android HTTPS/CA docs + guide
  tests + real arm64 gate evidence/report. **Not modified:**
  `desktop/src/engine_backend.rs`, `desktop/src/d5_runtime_tests.rs`,
  `gateway/wireguard_daemon.rs`, DeepSeek reports/evidence, release
  package/policy/preview workflow, main/push/Linear/tag/Release.
- **Environment note:** Linear issue comments were not reachable from this
  shell; implementation follows the assigned MIN-62 brief and the existing
  `docs/status/2026-12-26-physical-android-phone-validation.md` plus the stated
  Xiaomi 10 / Android 13 findings. No physical phone was controlled here, so
  final physical verification remains with the supervisor layer.

## What changed

- **In-app guide (`desktop/src/guide.rs`):** new `android_ca_note()` rendered
  in the HTTP section as `guide-android-ca-note` (compact first-open card and
  core steps remain unchanged/visible). Content states:
  - ProxyBot CA is installed as an Android **user CA**; **no root required**;
    current Preview does **not auto-install a system root CA**; confirm
    `ProxyBot Local CA` in **Settings → Security/Encryption & credentials →
    Trusted credentials → User**.
  - User CAs only affect clients that choose to trust user CAs: apps such as
    Chrome that honor user CAs can complete HTTPS capture; MIUI/Xiaomi's
    built-in browser, some OEM browsers, system tools (including no-argument
    `curl`), and certificate-pinning apps may still warn (“并非来自可信的授权
    中心” / not from a trusted authority), fail, or appear only as TLS attempts
    in Traffic — not proof the CA is missing.
  - `curl --cacert <ca.crt>` is **diagnostic only** for one request/one file
    (e.g. `http=200`, `ssl_verify=0`); it does not mean the Android browser or
    system trust store trusts the CA; no-argument system `curl` exiting 60 is
    expected in that case.
  - **Do not disable/ignore security warnings and do not root the phone.**
    Use a client that honors user CAs or configure passthrough if an app
    rejects user CA; test only owned/authorized devices.
  - **Cleanup:** remove `ProxyBot Local CA` from Trusted credentials → User;
    restore device Wi-Fi HTTP proxy to Off/Automatic; stop/exit ProxyBot on Mac
    (and any Gateway session).
- **Docs:** `desktop/README.md` new “Android HTTPS / 用户 CA 说明（MIN-62）”
  section and guide bullet link; root `README.md` / `README.zh-CN.md` new
  “Android HTTPS / user CA notes” / “Android HTTPS / 用户 CA 说明” section
  with the Xiaomi 10 / Android 13 validation observations and client-specific
  trust boundary; Data and CA sections cross-reference it.
- **Tests/gate:** new guide model unit test for Android note; headless UI tests
  assert key and required phrases; `desktop/scripts/min54-guide-gate.sh` asserts
  `guide-android-ca-note` and key phrases in desktop/narrow trees.

## Verification actually run

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **PASS**: 50 passed + d5_model_harness 4 passed (new Android CA note model test + updated guide UI assertions; existing tests intact) |
| `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | **PASS** |
| `cargo fmt --manifest-path desktop/Cargo.toml -- --check` | **PASS** |
| Real arm64 release build + `desktop/scripts/min54-guide-gate.sh <release-bin> docs/status/evidence/min57-android-ca` | **PASS**: 6 screenshots + 6 trees, no warnings; `guide-android-ca-note` present with all required Android/CA phrases; first-open compact card still present/core controls visible |
| Evidence `MANIFEST.sha256` | **PASS** (`shasum -a 256 -c`) |

## Evidence (`docs/status/evidence/min57-android-ca/`)

- Screenshots/trees: `first-open-prompt`, `first-open-prompt-narrow`,
  `guide-desktop`, `guide-narrow`, `setup-guide-entry`, `gateway-guide-entry`
  (`.png` + `-tree.json`).
- `observed-ui-values.txt` includes the rendered `guide-android-ca-note` text
  and first-open prompt values; `desktop-tests.txt`, `desktop-clippy.txt`,
  `fmt-check.txt`, `android-ca-gate.txt`, `environment.txt`,
  `scope-and-limits.txt`, `MANIFEST.sha256` (verified, sanitized host paths).

## Limits / handoff

- **Independent-branch baseline note:** this branch starts from clean
  `main@aa06882`, before MIN-60/61. Therefore the dynamic LAN address visible in
  these screenshots is the pre-existing `198.18.0.1` selection bug; MIN-60/61
  fix it when layered/merged. The target evidence here is the Android CA note
  and unchanged first-open core steps.
- No physical Xiaomi control in this session; the Xiaomi 10 / Android 13
  observations came from the assigned findings and historical docs; no new
  physical-device acceptance is claimed. Current Preview does not
  automatically install a system root CA; user-CA trust remains client-specific
  and some apps/OEM browsers/pinned apps will still warn or fail without any
  security-warning bypass.
