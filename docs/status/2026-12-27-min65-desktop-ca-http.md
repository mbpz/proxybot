# MIN-65 — Desktop public CA HTTP service and real Setup URLs

- **Parent:** MIN-63 (phone Wi-Fi-only onboarding / unified CA download and
  manual installation).
- **Decision dependency:** [MIN-64 / ADR-0021](../adr/0021-wifi-only-gateway-and-ca-onboarding.md)
  and [MIN-64 report](2026-12-27-min64-gateway-wifi-decision.md).
- **Branch / worktree:** `dsh/min65-ca-http` at
  `.agents/worktrees/dsh-min65-ca-http`, stacked on MIN-64 commit
  `7dbb6f6aa11943dc8108ca17d5986e32cb1056fe`.
- **Status:** implementation, targeted/real-App verification and evidence
  complete; pending supervisor review/merge. No main/push/Linear/tag/Release
  change and no release publication.
- **Ownership:** engine runtime/CA/server (`crates/proxybot-engine/src/runtime/
  ca_page.rs`, `mod.rs`, `server.rs`), `desktop/src/engine_backend.rs`,
  `desktop/src/app.rs` default CA port (supervisor addendum), targeted Rust
  tests, MIN-65 gate script/report/evidence. No change to guide/components,
  README/Lite UI, package/signing scripts, stable workflow or main.

## 1. Implementation

### Engine-owned public CA page (`runtime/ca_page.rs`)

- Added a dependency-free (tokio only) HTTP/1.1 GET-only service with two fixed
  routes:
  - `GET /`: ordinary-user page with a `/ca.crt` download link and
    iPhone/Android manual user-CA installation/trust instructions; explicitly
    states it serves only the public CA and never `ca.key`/WireGuard/handoff
    secrets.
  - `GET /ca.crt`: exact current engine public `ca.pem` bytes with
    `application/x-x509-ca-cert; charset=utf-8` and
    `attachment; filename="proxybot-ca.crt"` (matching the core/Lite CA
    contract).
- Any other path (including `/ca.key`, peer state, handoff file, traversal) is
  `404`; non-GET is `405`; requests are bounded to 8 KiB and 5 seconds; no
  filesystem path is accepted. Responses use `no-store`, `nosniff`,
  `Referrer-Policy: no-referrer`, and a restrictive CSP on the HTML page.
- **Supervisor addendum — concurrency/slow client isolation:** connections are
  bounded by a semaphore (8 concurrent) and tracked in a `JoinSet`; each
  accepted connection is served in its own task with a 5s total bound. A
  partial/slow client no longer blocks other phone requests; excess connections
  are dropped rather than queued unboundedly. Shutdown aborts/joins active
  connections and drops the listener, releasing the port.
- `RuntimeConfig` gained optional `ca_page_bind` (default `None`, Lite adapter
  behavior unchanged) and `with_ca_page_bind`. `CaptureRuntime` returns the
  actual `ca_page_addr()` only after a successful bind. A bind failure logs a
  warning and leaves the runtime running with `ca_page_addr = None` rather than
  failing the whole Desktop or fabricating a URL.
- `RuntimeStart`/`RuntimeSupervisor`/`join_network_tasks` own the CA page task
  with the same bounded join/abort and port-release lifecycle as proxy and
  transparent tasks.

### Desktop binding and Setup truthfulness (`engine_backend.rs`)

- `ca_page_bind_address` reuses the same MIN-60/61 reachable-LAN rule
  (`crate::lan::usable_lan_ip`) plus configured `ca_port`; loopback, link-local,
  benchmark/TUN `198.18.0.0/15`, unspecified and port `0` never produce a CA
  bind.
- `build_setup` initially emits `ca_port=0` and empty `ca_url`/`ca_page_url`.
  After `CaptureRuntime::start`, `apply_ca_page_addr` overlays only the actual
  bound `SocketAddr`: success sets `ca_port`, canonical
  `http://<bound-ip>:<port>/ca.crt` and `http://<bound-ip>:<port>/`; failure,
  no bind or no LAN forces `ca_port=0` and empty URLs.
- Both `build_snapshot` and `d5_setup` apply the runtime binding overlay, and
  `EngineResources.setup` is updated after runtime start. Setup/D5 therefore
  report only a real listener; `ca_port=0` makes Setup/guide show "未监听" and
  fall back to local certificate show/copy rather than a fake URL.
- Runtime shutdown (normal App exit/Drop) calls `CaptureRuntime::shutdown`,
  which signals CA page shutdown, joins/aborts its task and releases the port
  before the profile lease is released.

### Default port (supervisor addendum, `desktop/src/app.rs`)

- `AppConfig::default()` and `AppConfig::from_env()` now default `ca_port` to
  **8090** (same non-privileged convention as Lite and the Desktop fixture) so
  normal Desktop startup exposes the CA page without requiring an environment
  variable.
- `PB2_CA_PORT` still overrides the port; `0` disables the listener. Invalid
  values fall back to 8090. If 8090 is already occupied (e.g. Lite or another
  service), Desktop stays alive and reports the honest unavailable state
  (`ca_port=0`, empty URLs) instead of failing or claiming a URL.
- Added `ca_port_default_tests::desktop_default_ca_port_is_safe_and_env_overrides_it`
  covering default, engine options propagation, override, disable and invalid
  parse fallback.

### Tests added

- `crates/proxybot-engine/src/runtime/ca_page.rs` unit tests:
  - LAN bind rules (accept private/fixture IPv4; reject loopback/benchmark/
    link-local/port 0/empty/wildcard).
  - GET `/` + `/ca.crt` success, exact public PEM, headers, secret paths 404,
    POST 405, port release after shutdown.
  - Slow partial client does not block a normal CA request.
- `crates/proxybot-engine/tests/min65_ca_page.rs` integration tests:
  - Real `CaptureRuntime` reports actual bound CA address, serves only public
    content, port released on shutdown, restart on the same port reuses the
    same CA; secret paths 404.
  - Occupied CA port: runtime still starts with `ca_page_addr() == None` (no
    fake URL) and stops cleanly.
- `desktop/src/engine_backend.rs` tests:
  - `ca_page_binding_and_setup_only_report_a_real_listener`: same LAN helper,
    pre-bind Setup has no URL, successful bind sets canonical URLs, unavailable
    binding clears them.
- `desktop/src/app.rs`: default/override/disable CA port test above.

## 2. Verification (raw results)

- Engine full release suite: **194 lib tests: 188 passed, 0 failed, 6 ignored**;
  integration/contract targets all passed, 0 failed.
- Targeted ca_page unit tests: **3 passed, 0 failed**.
- `min65_ca_page` integration: **2 passed, 0 failed**.
- Desktop release full suite final rerun: **59 bin tests + 4
  d5_model_harness tests passed, 0 failed**. The first full run hit one timing
  failure in the existing mock-based
  `d5_setup_headless_regular_and_narrow_explicit_secret_roundtrip_and_cleanup`;
  the isolated rerun and the full rerun passed with no code change (the failing
  first log is retained in evidence for transparency; its config explicitly
  uses `ca_port=0` and mock backend).
- `cargo check --release --manifest-path crates/Cargo.toml -p proxybot-engine --lib`
  and desktop `--tests` check: PASS.
- Engine/desktop `cargo clippy --release --all-targets -- -D warnings`: PASS;
  `cargo fmt --check`: PASS.

### Real packaged arm64 App evidence

The gate builds the real Preview package from the MIN-65 arm64 release
binaries with the real inventory/packager/verify/community policy and **no
fake ad-hoc mode**; it launches the real packaged App through LaunchServices
with a temporary profile and records Setup tree/screenshot/status. Evidence
tag string `desktop-v0.0.1-preview.6` is **not** created/published; package
recorded base commit `7dbb6f6...` (MIN-65 code was the working tree at capture;
final commit SHA is reported in the handoff).

| Scenario | Observed result |
| --- | --- |
| Ordinary launch, **no `PB2_CA_PORT` env** | Default CA port **8090** was bound on the reachable LAN IPv4 (redacted as `<lan-ip>` in evidence). `GET /` returned the manual-install page with `/ca.crt` link; `GET /ca.crt` returned the exact engine temp-profile `ca.pem`, CA content-type and attachment disposition. Setup tree reported `ca=8090` and `CA：url=http://<lan-ip>:8090/ca.crt · page=http://<lan-ip>:8090/`. `ca.key`, `wireguard/peers.json`, `gateway-handoff.json`, `/../ca.pem` all returned 404 with no content; CA port was bindable again after App exit. |
| `PB2_CA_PORT=<free override>` | Override port was bound/served; Setup reported the override port and canonical URLs; port released after exit. |
| Default 8090 occupied by gate blocker | App stayed alive/clean; Setup reported `ca=未监听` and empty `url=`/`page=`; no fake URL. Blocker held 8090, then released; 8090 became bindable. |

The served certificate equals the engine's public `ca.pem`; the temporary
profile's `ca.key` was never copied into evidence and no private key material
or absolute host paths are present. The archive SHA-256 and sidecar metadata
are recorded in `real-ca-page-evidence.json`/`summary.txt`.

Evidence: `docs/status/evidence/min65/` contains `real-ca-page-evidence.json`,
`summary.txt`, three scenario directories (`page.html`, public `ca.crt`,
screenshots, sanitized trees/status/logs, `launch-services.json`), raw
engine/desktop test logs (including the first-run D5 timing log and isolated/
full rerun), clippy/check/build logs, `test-summary.txt`, `environment.txt`,
`scope.txt` and `MANIFEST.sha256`.

## 3. Uncovered / non-claims

- Physical phone QR scan, opening the CA page from a real phone, manual
  CA install/trust and Wi-Fi HTTP-proxy/gateway traffic remain MIN-66/MIN-68
  (and Lite parity MIN-67); this task does not claim physical-device
  acceptance.
- A true no-LAN host was not separately launched (would require network
  change); the no-LAN/loopback/benchmark rejection and empty Setup result are
  covered by `ca_bind_address`/`ca_page_bind_address`/`apply_ca_page_addr`
  tests and the engine bind-failure test. No fake HOME was used.
- No root/admin TUN/pf, external sing-box, WireGuard VPN, iOS/Android trust
  policy, pinning bypass, notarization, App Store or stable/GA claim.
- No guide/components/README/Lite UI or release workflow/package/signing
  changes; no main/push/Linear/tag/Release change or publication.
