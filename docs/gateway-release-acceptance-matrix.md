# Gateway Release acceptance matrix (MIN-24 / GW-R9)

- **Status:** NOT A RELEASE. This is a historical audit matrix for the Rust WireGuard-first Gateway on `main@02f9467`. **Open-source closure update (ADR-0020, 2026-12-27):** MIN-26 decision is made — Gateway stays **Beta**, WireGuard stays **RC opt-in**, legacy default remains **SingBox Beta compatibility**, explicit `--transport singbox` is fallback/rollback, and no GA/default switch/Release is claimed. Apple Developer ID/notarization/stapling/Gatekeeper are no longer blockers or claimed (unsigned community artifacts). MIN-24 physical matrix remains BLOCKED/UNEXECUTED as recorded below and is recommended Canceled/non-blocking for community Preview; no physical acceptance is claimed. Historical row statuses/evidence are retained.
- **Date:** 2026-12-27
- **Baseline:** `main@02f9467f5809ca566b396f11c9e58f54aa9bec44`; worktree branch `dsh/pb2-gw-r9-acceptance`; ProxyBot 2.1.1; macOS 27.3.1 arm64; rustc/cargo 1.100.1; local release binary SHA-256 `af102573bf6cdc750b72b91fbd13c883586542e593707ead97a845627da7f3ad`.
- **Machine-readable matrix:** [`docs/status/evidence/min24/acceptance-matrix.json`](status/evidence/min24/acceptance-matrix.json) and [`physical-matrix.json`](status/evidence/min24/physical-matrix.json).
- **Evidence levels are separate:** automated contract, local release smoke, hosted CI/VM, and physical device. Only real iPhone + real Android + standard desktop WireGuard client evidence can satisfy R9-D; unit tests, CI, VM, isolated loopback tests and the prior Mi 10 explicit-proxy record do **not** count as Gateway physical acceptance.

## Status summary

| Row | Issue | Automated contract | Local release smoke | Physical device | Overall |
| --- | --- | --- | --- | --- | --- |
| GW-RELEASE | MIN-15 | PARTIAL | PARTIAL | BLOCKED | NOT_RELEASE |
| R1/GW-R1 | MIN-16 | PASS | PASS | NOT_APPLICABLE | AUTOMATED_PASS_NOT_RELEASE |
| R2/GW-R2 | MIN-17 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R3/GW-R3 | MIN-18 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R4/GW-R4 | MIN-19 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R5/GW-R5 | MIN-20 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R6/GW-R6 | MIN-21 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R7/GW-R7 | MIN-22 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R8/GW-R8 | MIN-23 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R9/GW-R9 | MIN-24 | PASS | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R10/GW-R10 | MIN-25 | PARTIAL | PASS | BLOCKED | PARTIAL_AUTOMATED_PHYSICAL_BLOCKED |
| R10a/GW-R10a | MIN-40 | PASS | PASS | NOT_APPLICABLE | AUTOMATED_PASS |
| R10b/GW-R10b | MIN-41 | PARTIAL | PARTIAL | BLOCKED | PARTIAL_AUTOMATED_PHYSICAL_BLOCKED |
| R10c/GW-R10c | MIN-42 | PASS | PASS | NOT_APPLICABLE | AUTOMATED_PASS_LEGAL_UNKNOWN |
| R11/GW-R11 | MIN-26 | NOT_EXECUTED | NOT_EXECUTED | BLOCKED | NOT_EXECUTED_BLOCKED |
| R12/GW-R12 | MIN-29 | PASS | PASS | NOT_APPLICABLE | AUTOMATED_PASS_NOT_RELEASE |
| MIN-27 | MIN-27 | NOT_EXECUTED | NOT_APPLICABLE | NOT_APPLICABLE | POST_GA_NOT_APPLICABLE |
| MIN-28 | MIN-28 | CANCELED | NOT_APPLICABLE | NOT_APPLICABLE | CANCELED_NOT_APPLICABLE |

## Row details and gaps

### GW-RELEASE — MIN-15 Gateway Release umbrella / GA closure

- Release gate: yes
- Automated contract: **PARTIAL** — R1-R8/R12 implementation slices and automated tests exist; R9 physical matrix and R10 Go/No-Go and R11 decision are not complete.
- Local release smoke: **PARTIAL** — Main@02f9467 tests/smokes pass locally; no signed Release artifact or physical acceptance.
- Physical device: **BLOCKED** — No physical iPhone/Android/desktop WireGuard client in this environment; no signed/notarized Release; no MIN-26 decision.
- Evidence: `docs/gateway-release-acceptance-matrix.md`, `docs/status/evidence/min24/acceptance-matrix.json`
- Gaps/blockers: R9-D physical matrix not executed; MIN-26 GA/default decision not made; MIN-25 Go/No-Go technical verdict not completed here; MIN-23 Apple credentials/notarization/Gatekeeper/legal review BLOCKED or UNKNOWN

### R1/GW-R1 — MIN-16 GatewayTransport boundary and WireGuard/SingBox dual-backend contract

- Release gate: yes
- Automated contract: **PASS** — Fake transport lifecycle/snapshot/capability/failure tests and engine lease/exclusivity contracts pass on main@02f9467; default remained SingBox before the MIN-26 decision (ADR-0020 keeps it SingBox).
  - Commands: `cargo test --locked --manifest-path crates/Cargo.toml`; `cargo test --locked --manifest-path crates/Cargo.toml --test gateway_lease_contract --test gateway_runtime_contract --test gateway_compat_contract`
- Local release smoke: **PASS** — Gateway CLI compatibility smoke and fresh default-not-flipped checks pass.
- Physical device: **NOT_APPLICABLE** — Contract boundary has no separate physical-device gate; device behavior is covered by R2-R7/R9 rows.
- Evidence: `docs/status/2026-12-27-min29-gw-r12-singbox-compat.md`, `docs/status/evidence/min24/gateway-cli-compat-smoke.txt`
- Gaps/blockers: Physical/Release acceptance is tracked by R9/R11; Default switch is deferred to MIN-26

### R2/GW-R2 — MIN-17 Rust-native WireGuard data plane (boringtun/smoltcp, TCP handoff)

- Release gate: yes
- Automated contract: **PASS** — Engine WireGuard runtime tests (real loopback handshake, netstack TCP, DNS/UDP policy, revocation, restart/port release) pass in crates tests; gateway runtime contract starts real WireGuard transport.
- Local release smoke: **PASS** — Local release CLI smoke starts/stops the Rust WireGuard daemon and prints typed outcomes; no physical client was used.
- Physical device: **BLOCKED** — No real iPhone/Android/desktop WireGuard client available; standard-client interop and first unpinned HTTPS capture on a physical device are not executed.
  - Required environment: Authorized physical iPhone/Android/desktop with installed standard WireGuard client
- Evidence: `docs/status/evidence/min24/crates-test.txt`, `docs/status/evidence/min24/gateway-contracts-summary.txt`
- Gaps/blockers: No independent real client handshake/first HTTPS capture; No MTU/fragmentation/physical reconnect evidence

### R3/GW-R3 — MIN-18 WireGuard peer configuration, key lifecycle and QR onboarding

- Release gate: yes
- Automated contract: **PASS** — WireGuard peer manager key/permission/redaction/rotation tests pass; CLI smoke covers peer add/list/rotate/revoke/server-config with one-time key delivery and no secret leaks.
- Local release smoke: **PASS** — Local peer CLI and QR/config generation checks pass in min49 CLI smoke; no physical import.
- Physical device: **BLOCKED** — No physical standard WireGuard client to import config/QR and complete onboarding.
  - Required environment: Authorized phone or desktop WireGuard client
- Evidence: `docs/status/evidence/min24/min49-gateway-cli-smoke.txt`
- Gaps/blockers: Physical config/QR import and endpoint change flow not exercised

### R4/GW-R4 — MIN-19 Authenticated handoff and typed PeerContext metadata

- Release gate: yes
- Automated contract: **PASS** — Handoff key/signature/redaction tests, forged/replayed token rejection, WireGuard/TUN typed identity tests and gateway runtime contract pass on main.
- Local release smoke: **PASS** — CLI/daemon lifecycle smoke confirms typed WireGuard daemon state without exposing handoff tokens.
- Physical device: **BLOCKED** — Physical WireGuard flow to Hudsucker capture/confirmed device on a real client not executed.
  - Required environment: Authorized physical WireGuard client
- Evidence: `docs/status/2026-12-26-min19-gateway-handoff.md`, `docs/status/2026-12-26-min25-gateway-r10-hardening.md`
- Gaps/blockers: Physical-device identity/handoff acceptance not executed

### R5/GW-R5 — MIN-20 DNS/UDP/QUIC policy and non-HTTP observability

- Release gate: yes
- Automated contract: **PASS** — Policy/counter truthfulness tests and engine WireGuard DNS/UDP/QUIC/IPv6 fail-closed tests pass; no counter is fabricated as zero/unknown; no physical IPv6/UDP/QUIC leak test.
- Local release smoke: **PASS** — Gateway CLI compatibility smoke and local release checks report policy without overclaiming.
- Physical device: **BLOCKED** — No physical device evidence for IPv4 capture, IPv6 no-leak, UDP/QUIC blocking/counters or DNS behavior.
  - Required environment: Authorized physical device + DNS/QUIC/IPv6-capable test network
- Evidence: `docs/status/2026-12-26-min20-gateway-policy.md`
- Gaps/blockers: Physical IPv6/UDP/QUIC policy and DNS observations not executed; no decryption of DNS/QUIC claimed

### R6/GW-R6 — MIN-21 Rust device registry and WireGuard confirmed / TUN inferred identity semantics

- Release gate: yes
- Automated contract: **PASS** — Engine registry/identity tests and real Hudsucker TLS/registry E2E tests pass; revoked/unknown peers rejected; TUN remains inferred/unknown.
- Local release smoke: **PASS** — CLI/daemon smoke confirms running daemon state and peer list; no physical peer identity session.
- Physical device: **BLOCKED** — No physical device session to confirm registry row/session count/revocation on real client.
  - Required environment: Authorized physical WireGuard client
- Evidence: `docs/status/2026-12-26-min25-gateway-r10-hardening.md`, `docs/status/2026-12-26-min41-gateway-r10b-soak.md`
- Gaps/blockers: No physical-device registry/session evidence

### R7/GW-R7 — MIN-22 Gateway Web UI, health timeline and onboarding guidance

- Release gate: yes
- Automated contract: **PASS** — Node UI regression 9/9 and Rust gateway UI/core parity tests pass on main; localized/transport labels and no-overclaim checks pass.
- Local release smoke: **PASS** — Release binary package/UI assets present; no live browser/physical-device UI session.
- Physical device: **BLOCKED** — No physical iPhone/Android/desktop browser or interactive UI automation was run; earlier min22 record explicitly says no real browser automation.
  - Required environment: Authorized phone/desktop browser + running Gateway daemon and peer
- Evidence: `docs/status/2026-12-26-min22-gateway-ui.md`
- Gaps/blockers: No physical/browser UI acceptance; No screenshots/narrow-screen physical evidence in this run

### R8/GW-R8 — MIN-23 Rust Gateway Release packaging, signing/notarization and license compliance

- Release gate: yes
- Automated contract: **PASS** — Pinned cargo-deny advisories/licenses/sources ok; deterministic inventory/SBOM/license bundle check ok; release-asset/signing workflow fake-tool regression PASS=9 on main.
- Local release smoke: **PASS** — Local package build + archive/checksum/notice content + rc-smoke pass; release manifest/signing scripts are verified with fake tools only.
- Physical device: **BLOCKED** — Apple Developer ID/notary credentials absent; no signed/notarized Gateway Release; clean external-Mac Gatekeeper and qualified legal review of the 6 UNKNOWN text packages not executed.
  - Required environment: Apple Developer ID P12/keychain/notary secrets in CI; real tag run; external macOS machine; qualified legal review
- Evidence: `docs/status/2026-12-27-min23-gw-r8-release-license.md`, `docs/legal/gateway-dependency-audit.md`
- Gaps/blockers: Apple signing/notarization/Gatekeeper BLOCKED; 6 license-text packages UNKNOWN; No signed Release artifact

### R9/GW-R9 — MIN-24 Rust WireGuard Gateway Release acceptance matrix and physical-device evidence (this task)

- Release gate: yes
- Automated contract: **PASS** — Independent main@02f9467 automated batch: crates tests (core 3+18, engine 174 passed/6 ignored, integration suites), gateway runtime/compat/lease contracts, minimal 43+8 tests, release build, Gateway CLI compat smoke 58 PASS, min49 CLI smoke 27 PASS, Lite runtime smoke 27 PASS, rc-smoke 25 PASS, cargo-deny/inventory/UI tests all pass.
- Local release smoke: **PASS** — All requested local release smokes executed on main@02f9467 with temporary loopback ports; evidence sanitized (no capture bodies/keys/tokens).
- Physical device: **BLOCKED** — adb devices -l empty; no authorized Android/iOS/desktop WireGuard client; no physical R9-D test executed. R9-D matrix remains BLOCKED/UNEXECUTED.
  - Required environment: Authorized real iPhone, Android phone and desktop WG client; test network/host; ability to restore network/VPN/proxy
- Evidence: `docs/status/evidence/min24/acceptance-matrix.json`, `docs/gateway-release-acceptance-matrix.md`, `docs/status/2026-12-27-min24-gw-r9-acceptance-matrix.md`
- Gaps/blockers: R9-D physical matrix not executed; MIN-24 may be Done only after all P0/physical gates pass

### R10/GW-R10 — MIN-25 Rust WireGuard performance, compatibility, security and long-run hardening

- Release gate: yes
- Automated contract: **PARTIAL** — Current main unit/integration tests (real handshake, netstack, handoff, policy, caps, key lifecycle, R10a timeout tests) pass; prior MIN-25 local benchmark/soak reports exist. R10b ignored daemon/TLS/slow-sink soak gates were NOT rerun in this R9-B batch; no physical WireGuard implementation interop.
- Local release smoke: **PASS** — Release build and local smokes have no leak/errors; R10 benchmark/soak thresholds are not re-validated in this R9-B run.
- Physical device: **BLOCKED** — No physical standard WireGuard client at iPhone/Android/desktop level; no independent implementation interop, physical IPv6/QUIC, sleep/Wi-Fi/network-change, long-hours soak or production benchmark.
  - Required environment: Physical iPhone/Android/desktop WireGuard clients on controlled network; long soak environment; independent WireGuard implementation
- Evidence: `docs/status/2026-12-26-min25-gateway-r10-hardening.md`, `docs/status/2026-12-26-min41-gateway-r10b-soak.md`
- Gaps/blockers: R10b ignored soak not rerun in R9-B; No Go/No-Go performance/security verdict in this task; Physical client interop/IPv6/QUIC/sleep/Wi-Fi/restart/network-change evidence absent; No long-hours production soak

### R10a/GW-R10a — MIN-40 Transparent adapter first-byte/idle timeouts and slowloris bounds

- Release gate: yes
- Automated contract: **PASS** — Transparent adapter first-byte/idle timeout, partial HTTP/TLS record, slow-upload/keepalive and idle-TLS tests pass in minimal-test on main@02f9467 (slow_first_byte_connections_time_out_release_slots_and_count_limit, partial_http_header..., partial_tls_record...); prior MIN-40 record documents bounds.
- Local release smoke: **PASS** — Local Lite runtime smoke and gateway compat smoke complete without timeout-related failures.
- Physical device: **NOT_APPLICABLE** — Local adapter timeout behavior is not separately required as a physical-device gate; physical device coverage is under R9-D/R10.
- Evidence: `docs/status/2026-12-26-min40-transparent-timeouts.md`
- Gaps/blockers: No physical-device-specific slowloris test

### R10b/GW-R10b — MIN-41 Detached WireGuard daemon key lifecycle E2E and soak/RSS baseline

- Release gate: yes
- Automated contract: **PARTIAL** — Prior MIN-41 report records detached daemon E2E + short/moderate soak PASS with RSS/fd/thread observations; current R9-B ran engine tests but did NOT rerun the ignored r10b soak script (not part of requested batch).
- Local release smoke: **PARTIAL** — Current release build and CLI daemon smoke pass; ignored r10b soak was not rerun in this worktree.
- Physical device: **BLOCKED** — No physical-device detach-after-crash/long soak; prior report explicitly no physical WireGuard device/independent implementation.
  - Required environment: Long soak host + physical WireGuard client
- Evidence: `docs/status/2026-12-26-min41-gateway-r10b-soak.md`
- Gaps/blockers: r10b ignored soak/RSS gate not rerun in R9-B; Short/moderate soak is not hours-long production proof; No physical interop

### R10c/GW-R10c — MIN-42 Dependency vulnerability and license gate (cargo-deny/advisory)

- Release gate: yes
- Automated contract: **PASS** — Pinned cargo-deny 0.22.3 offline gate: advisories ok, licenses ok, sources ok against deny.toml; deterministic inventory/SBOM/license bundle check passes; 6 license-text UNKNOWNs explicit; legal review not completed.
- Local release smoke: **PASS** — Release/package local checks pass; no GPL/sing-box bundled; signing/notarization remains BLOCKED under R8/MIN-23.
- Physical device: **NOT_APPLICABLE** — Dependency/license gate is local metadata/tooling; legal review remains an external gate (UNKNOWN).
- Evidence: `docs/status/2026-12-26-min42-supply-chain.md`
- Gaps/blockers: Qualified legal review and 6 UNKNOWN license texts remain open; RUSTSEC-2026-0620 time-boxed ignore to 2027-06-30

### R11/GW-R11 — MIN-26 WireGuard Gateway Release Candidate default switch and GA decision

- Release gate: yes
- Automated contract: **NOT_EXECUTED** — Default is NOT switched: LEGACY_DEFAULT_TRANSPORT=SingBox and gateway start defaults to singbox; gateway compat smoke asserts explicit WireGuard selection only.
- Local release smoke: **NOT_EXECUTED** — No GA/default switch or Release publication performed; must await R1-R10/R12 and physical evidence + MIN-25 Go/No-Go.
- Physical device: **BLOCKED** — MIN-24 physical acceptance is BLOCKED; R10 Go/No-Go and MIN-23 signing/legal gates open. No Release declaration.
  - Required environment: All P0/physical/security/license/signing gates, then explicit MIN-26 decision
- Evidence: `docs/status/2026-12-27-min29-gw-r12-singbox-compat.md`
- Gaps/blockers: Default switch intentionally not done; GA decision not made; No Release claim

### R12/GW-R12 — MIN-29 SingBoxTransport Beta compatibility boundary, downgrade and migration

- Release gate: yes
- Automated contract: **PASS** — Engine lease/transition/compat/doctor contracts and 58-pass gateway CLI compat smoke on main@02f9467; default stayed SingBox before the MIN-26 decision (ADR-0020 keeps it SingBox); data preservation tested.
- Local release smoke: **PASS** — Gateway CLI compat smoke verifies explicit selection, lease conflict, doctor and rollback with no secret leak.
- Physical device: **NOT_APPLICABLE** — Compatibility/migration boundary is not a physical-device claim; physical Gate for WireGuard is R9-D.
- Evidence: `docs/status/2026-12-27-min29-gw-r12-singbox-compat.md`
- Gaps/blockers: No MIN-26 default switch; SingBox Beta compatibility GPL external boundary unchanged

### MIN-27 — MIN-27 Post-GA capture enhancements (rules/actions/replay/addon hooks)

- Release gate: no / not a Gateway Release gate
- Automated contract: **NOT_EXECUTED** — Post-GA enhancement; no implementation/evidence in this release gate.
- Local release smoke: **NOT_APPLICABLE** — Not part of the Gateway Release acceptance gate.
- Physical device: **NOT_APPLICABLE** — Post-GA row, not a physical-device gate for MIN-24.
- Evidence: `docs/roadmap.md`
- Gaps/blockers: Not implemented; must not be counted as Gateway Release evidence

### MIN-28 — MIN-28 Canceled gost MIT fallback evaluation

- Release gate: no / not a Gateway Release gate
- Automated contract: **CANCELED** — Owner canceled fallback evaluation after Rust WireGuard-first decision.
- Local release smoke: **NOT_APPLICABLE** — No release artifact requirement.
- Physical device: **NOT_APPLICABLE** — Canceled row.
- Evidence: `docs/status.md`
- Gaps/blockers: Canceled by owner; not a Gateway Release gate

## R9-D physical-device matrix (all BLOCKED/UNEXECUTED)

Device probe on this host (`docs/status/evidence/min24/device-probe.txt`): `adb devices -l` printed an empty device list (no authorized Android); `xcrun devicectl` is unavailable and no iPhone/pairing was present; no WireGuard app was found in `/Applications` and `wg` is not on PATH. No unknown software was installed and no phone/desktop settings were changed.

| Device class | Required | Status | Evidence / gap |
| --- | --- | --- | --- |
| Physical iPhone | yes | **BLOCKED** | `docs/status/evidence/min24/device-probe.txt`; No iPhone detected; xcrun devicectl unavailable; no iPhone WireGuard client tested; No physical Gatekeeper/iPhone Gateway phone evidence |
| Physical Android phone | yes | **BLOCKED** | `docs/status/evidence/min24/device-probe.txt`; adb devices -l returned an empty list (no authorized device); No Android WireGuard app/browser test executed in this run |
| Standard desktop WireGuard client | yes | **BLOCKED** | `docs/status/evidence/min24/device-probe.txt`; No WireGuard app in /Applications and no wg CLI found; No desktop client import/capture policy/reconnect test |

| Required physical check | iPhone | Android | Desktop WG | Gap |
| --- | --- | --- | --- | --- |
| first_unpinned_https_decrypt_capture | BLOCKED | BLOCKED | BLOCKED | First unpinned HTTPS request decrypted and captured; device identity confirmed/inferred correctly; no authorized device executed this check |
| ipv4_capture | BLOCKED | BLOCKED | BLOCKED | IPv4 TCP/80 and TCP/443 capture reaches Hudsucker/registry; no authorized device executed this check |
| ipv6_policy | BLOCKED | BLOCKED | BLOCKED | IPv6 handled as blocked/unsupported with no silent leak; not claimed decrypted; no authorized device executed this check |
| udp_quic_policy | BLOCKED | BLOCKED | BLOCKED | UDP/QUIC policy matches relay/blocked/uninspected reports and counts; no authorized device executed this check |
| disconnect_reconnect | BLOCKED | BLOCKED | BLOCKED | Disconnect/reconnect restores session and capture without identity crossover; no authorized device executed this check |
| host_ip_network_change | BLOCKED | BLOCKED | BLOCKED | Host IP/network change detected; stale/restart recovery documented; no silent broken state; no authorized device executed this check |
| stop_restart | BLOCKED | BLOCKED | BLOCKED | Gateway stop/restart releases/rebinds ports and preserves peer/device data; no authorized device executed this check |
| delete_device_cleanup | BLOCKED | BLOCKED | BLOCKED | Delete/revoke peer and cleanup key/state/ports; removed device no longer captures; no authorized device executed this check |
| failure_recovery | BLOCKED | BLOCKED | BLOCKED | Failure/restart recovery leaves no orphan listeners or stale ownership; documented rollback; no authorized device executed this check |

Prior evidence explicitly **not** counted as Gateway physical acceptance:

- docs/status/2026-12-26-physical-android-phone-validation.md — Xiaomi Mi 10 Android 13 explicit-LAN-proxy HTTP/HTTPS only (not Gateway/WireGuard; no WireGuard client)
- docs/status/2026-12-26-min11-clean-host-validation.md — hosted GitHub ephemeral macOS VM (not physical Mac; explicit proxy/System-keychain path, not Gateway physical)
- docs/status/2026-12-26-min41-gateway-r10b-soak.md — local loopback/in-process WireGuard soak (not physical client)

## Reproduction commands for the automated matrix (main@02f9467)

```bash
# crates unit/integration + engine contracts
cargo test --locked --manifest-path crates/Cargo.toml
cargo test --locked --manifest-path crates/Cargo.toml --test gateway_runtime_contract --test gateway_compat_contract --test gateway_lease_contract
# minimal tests and release build
cargo test --locked --manifest-path minimal/Cargo.toml
cargo build --release --locked --manifest-path minimal/Cargo.toml
# local release / loopback smokes (release binary)
python3 docs/status/evidence/min29/lite-gateway-compat-smoke.py minimal/target/release/proxybot /tmp/min24-gateway-cli.txt
python3 docs/status/evidence/min49/lite-gateway-cli-smoke.py minimal/target/release/proxybot /tmp/min24-min49-cli.txt
python3 docs/status/evidence/min48/lite-runtime-smoke.py minimal/target/release/proxybot /tmp/min24-lite-runtime.txt
sh minimal/package.sh && sh minimal/rc-smoke-test.sh
# support gates
/tmp/proxybot-r10c-tools/bin/cargo-deny --offline --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources
python3 minimal/tools/generate_license_inventory.py --check
bash .github/scripts/test-release-assets-and-signing.sh
node minimal/web/ui-regression.test.cjs
adb devices -l
```

All outputs, exit codes and sanitized summaries are in `docs/status/evidence/min24/` with `MANIFEST.sha256`; no capture bodies, private keys, tokens, serial numbers or sensitive logs are committed.
