# ProxyBot native desktop shell (PB2-D3 / MIN-34)

**Status: D3 entry gate + modular production shell with real
`proxybot-engine`/`proxybot-core` integration; accepted and merged into `main`
by `0c226eef4e8cb6cedb04b90537a53bca9dc74b6b` after independent supervisor
review (desktop 26/26, engine 174 + contract suites, minimal 43 + 8,
clippy/fmt and evidence verification).**
It remains isolated from the shipping `minimal/` application: no Rune dependency,
source or build flag enters the Lite CLI, and `minimal/` is unchanged. The fixed
Rune pin URL/rev/features (`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`) is
unchanged; per supervisor review, `desktop/Cargo.toml` and `Cargo.git.toml` now
include allowed local path dependencies `proxybot-core`/`proxybot-engine`,
`Cargo.lock` was regenerated offline (307 packages, 50 Rune git packages, 3 local
path packages), and `rune-pin.json` lock hash was refreshed. D4/D5 complete
Traffic/Devices/Gateway/Setup controls remain out of scope; D3 leaves typed
contracts and placeholders.

Protocol/bridge/redaction/budget/limits: [`docs/desktop-shell-contract.md`](../docs/desktop-shell-contract.md).
Decision record: [ADR-0019](../docs/adr/0019-rune-native-ui-feasibility.md).

## Open-source community Preview (MIN-38 D6-L)

The project owner has decided that the current Desktop edition is an open-source
community edition, offered as a downloadable/installable **unsigned Preview**.
It is **not submitted to the App Store**. The community Preview does not require
Apple Developer ID credentials and makes no Apple signing, notarization,
stapling, Gatekeeper-acceptance or Apple-trust claim. Strict/commercial mode
keeps the strict `--require-clear` license gate and the optional D6-K signed
dry-run; no stable/GA claim is made here.

### Download, verify and install an unsigned Preview

1. Open the GitHub Releases page for ProxyBot and select a published
   `desktop-vX.Y.Z-preview.N` **pre-release** (this document does not create a
   tag or Release).
2. Download
   `proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz`,
   `proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz.sha256`,
   `release-manifest.json`, `THIRD_PARTY_INVENTORY.json`,
   `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_NOTICES.md`,
   `THIRD_PARTY_LICENSES.md`, `RELEASE-STATUS.txt` and the `licenses/` directory
   from that Release.
3. Verify the download before extracting:

   ```bash
   shasum -a 256 -c proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz.sha256
   ```

4. Extract the archive and read `RELEASE-STATUS.txt`, the notices/licenses and
   the SBOM:

   ```bash
   tar -xzf proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz
   ```

5. Run `ProxyBot.app` from the extracted folder, or move it to `/Applications`.
   Because the community Preview is **unsigned and not notarized**, macOS
   Gatekeeper may block or warn on first launch. If you choose to proceed after
   reviewing the source, checksum and notices, use Finder's explicit Open
   confirmation or System Settings > Privacy & Security's "Open Anyway". This
   is a user decision on an unsigned build, not a claim that Gatekeeper or
   Apple trusts it. If you are not comfortable with that, build from source
   below.
6. To remove it, move `ProxyBot.app` to the Trash and remove the Desktop
   profile/data directory you configured (the default is the platform
   `ProxyBot` Desktop data directory; see the app's Setup page for the active
   path).

### Gateway control and bundled CLI sidecar (MIN-53)

Previews built from MIN-53 include the arm64 minimal ProxyBot CLI at
`ProxyBot.app/Contents/Resources/bin/proxybot`. Gateway Start/Stop resolves a
usable `PROXYBOT_GATEWAY_HOST_PROGRAM` override first and otherwise uses that
bundled sidecar; no environment variable is needed when launching the packaged
app normally. A development build without either a valid override or the
bundled sidecar reports a diagnostic configuration error.

- **WireGuard (Release Candidate, opt-in):** Start/Stop invoke the bundled CLI.
  Start requires a peer configured in Setup (or with `gateway peer add`);
  without peer state the UI shows the real peer-state error. The WireGuard
  daemon is detached by design, so closing the UI after Start does not stop it:
  use Stop to terminate it and clean its state and handoff key.
- **SingBox Beta compatibility:** the Desktop app does not self-elevate and does
  not bundle sing-box. A non-root Start shows an actionable message naming the
  root requirement and external sing-box configuration
  (`PROXYBOT_SINGBOX_PROGRAM`). SingBox Beta is not claimed to work without
  root or an external sing-box.

The packager records the sidecar path/kind/bytes/SHA-256/executable metadata in
`release-manifest.json`, preserves mode `0755` in the archive and includes the
file in the ad-hoc bundle signature. The release verifier and community policy
reject missing, non-executable, wrong-architecture, hash/bytes-mismatched or
fixture-only sidecars in production. See
[`docs/desktop-release-notes.md`](../docs/desktop-release-notes.md) and the
MIN-53 report/evidence for the real packaged arm64 app results.

### Build from source (alternative)

The community edition can be built without Apple credentials on macOS arm64:

```bash
git clone https://github.com/mbpz/proxybot.git
cd proxybot
git checkout <release-commit-or-tag>
cargo build --release --locked \
  --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml
# binary: desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike
cargo build --release --locked --target aarch64-apple-darwin \
  --manifest-path minimal/Cargo.toml --target-dir desktop/target
# Gateway CLI sidecar: desktop/target/aarch64-apple-darwin/release/proxybot
```

This requires Rust and the macOS command-line tools. A source build is not a
Developer ID signed/notarized app bundle either; the same unsigned/not-notarized
limitations apply. The packaged unsigned Preview can also be reproduced with
the release package/verification scripts documented in
[`docs/desktop-release-contract.md`](../docs/desktop-release-contract.md).
When packaging manually, pass
`--gateway-host-program desktop/target/aarch64-apple-darwin/release/proxybot`
to the packager. The published `preview.3` predates this sidecar; a new Preview
tag/Release is a separate owner action and is not created by this document.

### License/notice policy for the community edition

The community release is **notice-preserved, not a license-clearance rewrite**.
`rune-a11y@0.0.1` remains `UNKNOWN` (its AccessKit/Chromium/kurbo provenance is
not fully verifiable); it is not reclassified as traceable and no combined SPDX
expression or legal conclusion is invented. The owner-approved, hash-fixed
policy `.github/scripts/desktop_community_release_policy.json` permits this one
UNKNOWN for the unsigned community Preview only when the release includes and
verifies:

- the pinned AccessKit MIT/Apache/Chromium license texts;
- the pinned kurbo MIT/Apache license texts;
- the `RUNE-A11Y-THIRD_PARTY_NOTICES.md` notice and Rune root notice/license
  copies;
- registry notices/license texts and `THIRD_PARTY_SBOM.cdx.json` / inventory.

The Preview workflow invokes the strict `--require-clear` gate together with
the explicit `--community-release-policy` and verifies the packaged archive
with `desktop_community_release_policy.py verify-artifact`. Strict/commercial
invocation (`--require-clear` without that policy) still fails closed while any
UNKNOWN exists; the policy is not a substitute for legal clearance or a legal
opinion. See [`docs/desktop-release-notes.md`](../docs/desktop-release-notes.md)
and [`docs/desktop-release-contract.md`](../docs/desktop-release-contract.md).

## D4 Traffic shell (MIN-37 / PB2-D4 — accepted on main)

Implemented on branch `claude/pb2-d4-traffic` (based on `main@c6b9b2f`, merged
`main@aa7a468` before final validation) and accepted into `main` at `528afb3`.
The Traffic page is implemented on the
D3 real-engine typed bridge: bounded filter/pagination `Query::ListRequests`
with `ListFilter`/`PageCursor`, on-demand `RequestDetail`/`TlsHosts`/`WsHosts`/
`WsFrames`, typed `ClearCaptures`, coalesced live worker event batches with
explicit pause/freeze wording and gap markers, bounded detail cache/body
truncation with sensitive cleanup, and explicit user-triggered HAR/cURL export
boundaries. See [`docs/desktop-traffic-contract.md`](../docs/desktop-traffic-contract.md)
and [`docs/status/2026-12-27-min37-pb2-d4-traffic.md`](../docs/status/2026-12-27-min37-pb2-d4-traffic.md).
D4 scripts: `desktop/scripts/d4-traffic-gate.sh`, `d4-traffic-script.json`,
`d4-bench-script.json`, `traffic-bench.py`; 100k history + continuous proxy
events benchmark evidence is under `docs/status/evidence/min37/`. Core/engine
gaps (`ListFilter` path-only, `RequestSummary` error, no capture pause API) are
recorded in the contract without editing crates/core/engine or D5 files.

## Real engine backend (supervisor review follow-up)

- Production `AppState::default/new` always constructs
  `desktop/src/engine_backend.rs::EngineBackend`; `MockEngineBackend` and custom
  failure backends are `cfg(test)`-only for deterministic queue/redaction tests.
- `EngineBackend` runs on a dedicated blocking `pb2-engine-backend` worker owned
  by the Tokio bridge; UI `view`/`poll` never opens SQLite/TLS/sockets or large
  files. `AppConfig` injects explicit `data_dir`/proxy/transparent/web/ca ports
  and loopback/LAN bind (`PB2_DATA_DIR`/`PROXYBOT_DATA_DIR`, `PB2_PROXY_PORT`,
  `PB2_TRANSPARENT_PORT`, `PB2_WEB_PORT`, `PB2_CA_PORT`,
  `PB2_BIND_LOOPBACK`). Default data-dir is the engine platform path only when
  no override is given.
- **D2 lease lifecycle:** `ProfileLease::acquire` happens before Engine/Store/
  rules/CA/listeners; `Engine::open_with_profile` (with `EngineConfig::
  with_profile_lease`) opens real SQLite schema; `CaptureRuntime::start`
  (`RuntimeConfig::with_profile_lease`) binds real explicit-proxy and
  transparent listeners and CA in the leased profile. The lease/runtime/engine/
  event thread live in the bridge-owned `EngineResources` guard and are released
  only after CaptureRuntime shutdown/join, Engine shutdown/join, event thread
  join and backend worker drop. Reconnect success also hands a newly opened
  event stream to the bridge (`adopt_event_stream`: `Some` replaces/drops any
  old receiver, `None` preserves the existing receiver), so Busy→release→
  Reconnect captures auto-refresh metrics/snapshots without manual refresh.
  Busy/schema failures are typed (`profile_busy`/`profile_schema`) in UI error/
  toast/status `backend_error_kind`, never switch profiles or fall back to Mock.
- Real snapshots map `Query::Setup`, `Query::Sources`, `Query::ListDevices`,
  `Query::GatewayStatus`, paged `Query::ListRequests` and
  `Command::ClearCaptures` into metadata-only redacted `AppSnapshot`
  (`traffic`/`sources`/`devices`/`gateway`/`setup`/profile schema). No headers/
  bodies/tokens/CA keys/peer config in snapshots; arbitrary path/name strings
  redacted. Real engine `subscribe()` request/ws events forward from a bounded
  channel and coalesce into metrics + throttled snapshot refresh
  (`PB2_WORKER_EVENT_REFRESH_MS`, default 25 ms).
- Engine idle poll fallback was raised 50 ms→500 ms
  (`crates/proxybot-engine/src/api.rs`) after the real-engine idle CPU gate
  showed 20 Hz worker wakeups; engine/minimal regression suites pass.
  Desktop does not publish D2 `profile.json` discovery because D3 exposes no
  local Web/CA HTTP UI listener; Busy is still enforced by OS lease.

## D3 entry gate — release performance on macOS arm64

Baseline fixed-rev release spike is retained under
`docs/status/evidence/min34/baseline-release/`; final real-engine evidence is
under `docs/status/evidence/min34/` (`perf-summary.json` authoritative; **27/27
checks PASS**, `MIN34_RELEASE_PERF_GATE_PASS`).

| Area | Budget | Release baseline spike | Final real-engine shell |
| --- | --- | --- | --- |
| Cold start `setup_ms` max/5 | ≤ 500 ms | 64 ms | 114 ms |
| Cold start `first_poll_ms` max/5 | ≤ 1000 ms | 106 ms | 193 ms |
| Idle 8 s CPU (user+sys) | reference | 0.14 s | 0.25 s |
| Idle 16 s CPU (user+sys) | ≤ 1.0 s | 0.16 s | 0.26 s |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 179.4 MiB |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −96 KiB |
| Idle heartbeat/events (`PB2_SPIKE_HEARTBEAT_MS=0`) | no periodic redraw | produced 0 / event 0 | heartbeat 0, produced 2, event 1 |
| Real-window input→encoded p95 (25 synthetic samples) | ≤ 16.67 ms | not instrumented | 13.23 ms p95 / 15.10 ms max |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over | 0.89 ms, 0/96 | 1.49 ms, 0/181 |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over | 0.68 ms, 0/96 | 1.27 ms, 0/96 |
| Mounted virtual rows (10,000 SQLite rows) | ≤ 64 | ≤33 | 33 |
| Headless light first frame | ≤ 100 ms | 36.92 ms | 47.97 ms |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 131.6 MiB |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 135.3 MiB |
| Scripted interaction RSS | ≤ 256 MiB | 117.3 MiB (old script) | 137.2 MiB |
| Release binary size | ≤ 80 MiB | ~44 MiB | 54.69 MiB |

The synthetic input fallback now stamps handler dispatch time (not the script's
scheduled timestamp) so harness timer jitter is not counted; native OS input
still uses Rune `FrameEncoded::input_to_frame` when present. Input values are
synthetic scripted events, not physical human timing. Clipboard synthetic run:
draft 76→152 bytes, 13 samples p95 6.37 ms/max 6.53 ms, cleanup/lease release
verified.

## Production shell modules

The former 821-line `desktop/src/main.rs` is now a 28-line entry point over:

- `src/rune_ui.rs` — `RuneUi` adapter: Rune `App`/`AppSpec`/`Runtime`, hooks,
  headless `settle_ready` readiness, frame telemetry.
- `src/app.rs` — typed `AppState`/`AppConfig`, real `EngineBackend` production
  constructor, snapshot/operation/error-kind/toast/dialog state, status assembly.
- `src/bridge.rs` — Tokio `EngineBridge`, dedicated `pb2-engine-backend` worker,
  typed backend/event/command/error/snapshot contract, bounded coalescing queue,
  backpressure metrics, cancellation, reconnect, explicit close/join, real worker
  event stream + throttled refresh.
- `src/engine_backend.rs` — real `ProfileLease`/Engine/Store/CaptureRuntime
  backend with bridge-owned resource guard and redacted real-query mapping.
- `src/navigation.rs`, `src/theme.rs`, `src/components.rs`, `src/dialogs.rs` —
  Traffic/Devices/Gateway/Setup nav + real snapshot/sources/placeholders, tokens,
  toast stack, dangerous confirm modal, 10k virtual rows/IME/copy-paste.
- `src/diagnostics.rs`, `src/lifecycle.rs`, `src/redaction.rs` — redacted
  diagnostics/latency/status (`backend`/`backend_error_kind`), idempotent
  quit/close/force cleanup, redaction choke point.
- `src/tests.rs` — **26 tests** (5 real-engine integration tests covering temp
  profile startup/query/ClearCaptures SQLite changes/lease held+released/Busy+
  schema typed errors/reconnect event-stream adoption after Busy + listener
  cleanup/cancel+Drop/real worker event bursts/backpressure; shell/redaction/
  exit tests retained).

Rune types remain in desktop UI modules; core/engine/minimal remain Rune-free.
No D7 external control port or D2 discovery publication added (no Web/CA HTTP UI
listener in D3).

## Build, test and gates

Normal release build defaults data-dir to the engine platform profile; headless
and perf commands must inject a temporary profile and ports as gates do.

```bash
# Tests (25) + clippy + fmt
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --manifest-path desktop/Cargo.toml
CARGO_PROFILE_DEV_DEBUG=0 cargo clippy --locked --all-targets --no-deps \
  --manifest-path desktop/Cargo.toml -- -D warnings
cargo fmt --manifest-path desktop/Cargo.toml --check

# Release build + real-engine headless gate (temp profile + 10k SQLite fixture)
cargo build --release --locked --manifest-path desktop/Cargo.toml
BIN=desktop/target/release/proxybot-desktop-spike
sh desktop/scripts/headless-gate.sh "$BIN" docs/status/evidence/min34/headless

# Release perf/cleanup budgets (temp real profiles + real listeners/engine)
python3 desktop/scripts/release-perf-gate.py "$BIN" docs/status/evidence/min34

# Pin/lock/license closure (allows only proxybot-core/engine local path deps)
python3 -I desktop/scripts/check_rune_pin.py

# Regression suites for the engine idle-poll fix
cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml
cargo test --locked --manifest-path minimal/Cargo.toml
```

Manual headless/publication commands must set a temp profile/ports, e.g.:

```bash
PB2_DATA_DIR=/tmp/proxybot-profile PB2_BIND_LOOPBACK=1 \
PB2_PROXY_PORT=18088 PB2_TRANSPARENT_PORT=18089 \
PB2_BRIDGE_REFRESH_DELAY_MS=0 PB2_SPIKE_HEARTBEAT_MS=0 \
"$BIN" --script desktop/scripts/headless-script.json \
  --snap out.png --tree out-tree.json --size 920x720 --scale 1 --at 4.0 --realtime --settle
```

Real-window runs use a temporary profile and reserved loopback ports; clipboard
script needs seeded rows for `rows-scroll` and synthetic pasteboard (not
physical Cmd+C/V or OS IME). `perf-interaction-script.json` is the deterministic
non-connection-dependent fixture for headless perf frame/RSS measurement;
`headless-script.json` is the full functional gate fixture run with wall-clock
pacing and `--settle` readiness.

## Explicitly blocked / not claimed

- **Windows x64 real-window runtime smoke: BLOCKED** (no Windows host/window or
  Windows target toolchain in this environment). MIN-47 compile-only precheck
  remains historical; no Windows runtime UI validation is claimed.
- **Physical OS IME (Pinyin/Japanese/Windows IME), physical Cmd/Ctrl+C/V/X/A,
  drag/selection, VoiceOver/accessibility, multi-monitor and real OS resize:
  BLOCKED** — no human/physical input or accessibility harness here.
- **Apple Developer ID signing/notarization/stapler/Gatekeeper acceptance and
  App Store distribution are not claimed** (the open-source community Preview
  is explicitly unsigned; D6-K optional signed dry-run remains separate).
  **`rune-a11y` full license clearance remains UNKNOWN** (community notice
  preservation includes its verified texts but is not legal clearance).
  `rune bundle`/installer flow, pinned Rune 1.99.1 toolchain, long-lived soak,
  privileged live Gateway start/stop, physical-device validation, D2 discovery
  metadata publication (no Web/CA HTTP UI listener) and D7 external control
  port remain out of scope/blocked.
- Full network-isolated `git-source-gate.sh` rerun was not performed here; its
  copy logic was updated for allowed path deps and syntax checked.

## Historical D0 / MIN-43 / MIN-47 records

The original feasibility spike evidence remains under `desktop/artifacts/` and
`docs/status/evidence/min47/` (debug D0/MIN-43 measurements, MIN-47 clean git-source
build and Windows compile precheck, pin/license closure). Historical artifacts
are unchanged; the single pin manifest is `desktop/rune-pin.json`, checker
`desktop/scripts/check_rune_pin.py`, license record `desktop/licenses/` +
`desktop/THIRD_PARTY_NOTICES.md`.
