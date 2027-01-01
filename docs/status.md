# ProxyBot status

Last updated: 2027-01-01. The latest published Lite CLI is **2.3.1** at
`minimal-v2.3.1` (GitHub Release `ProxyBot CLI v2.3.1`, published
2027-01-01T09:38:38Z, annotated tag commit
`8b198bfe64dd522fab857a9bf60aa1d65d67a693`, run `53118834055`). The current
Desktop is the unsigned community prerelease `desktop-v0.0.2-preview.3`,
published 2027-01-01T09:44:47Z from the same commit by run `53118833962` and
bundling the Lite 2.3.1 Gateway sidecar. Both public Releases contain
installation archives only: three Lite packages and one Desktop package.
Checksums, manifests, SBOM/license reports and signing reports stay internal to
CI. Gateways remain Beta: WireGuard RC is opt-in and SingBox Beta remains the
default/fallback. Community macOS artifacts remain unsigned / not Developer ID
signed / not notarized; Desktop Preview is not a stable/GA claim.

**Published release evidence (2027-01-01):**
[`docs/release-2.3.1-preview3.md`](release-2.3.1-preview3.md) records exact
tags, runs, asset names, sizes and SHA-256 values. All four downloaded
installation archives matched the GitHub Release API digests; the Lite binary
and Desktop-bundled sidecar both reported `proxybot 2.3.1`, and the Desktop GUI
reported bundle version `0.0.2`. Historical 2.3.0, Preview 2, 2.2.0 and earlier
releases remain immutable.

**FULLTEST final closure (2027-01-01):** MIN-85 / T14 passed the owner-attested root
gate with exit 0, 12/12 checks PASS and `BLOCKERS=0`; shared-storage `proxybot-*` residue
found during final review was deleted and the gate coverage fix merged in PR #114
(`0411e8a`). MIN-85 and parent MIN-71 are Done; the Mini team has no active Linear issues.
Evidence: `docs/status/2027-01-01-t14-final-signoff.md`.

This is the single status overview. Phase records live under `docs/status/`.
Evidence levels stay separate: published assets, hosted CI results, local
verification, and physical-device/root-isolated acceptance. Hosted CI is not
physical-device evidence.

**FULLTEST-T10 / MIN-81 platform and browser coverage matrix (2026-12-31,
audit baseline `main@3c63d5f` — `9a8ada3` code/CI baseline + docs-only PR #93
handoff, including merged PR #90 PF token fix, PR #91 flow-class L3/L4
observation counters and PR #92 T15 docs; T01 acceptance baseline
`main@7e74494`):**
`docs/status/2026-12-31-t10-platform-browser-coverage-matrix.md`
(machine-readable ledger `docs/status/evidence/t10/platform-coverage-matrix.json`,
generated/checked by `scripts/t10_platform_matrix.py`; 50 cells:
25 PASS / 0 FAIL / 8 BLOCKED / 4 NOT_APPLICABLE / 3 CANCELED /
10 UNEXECUTED; acceptance classification for current closeout — 5
`release-blocking` / 24 `auto-covered` / 21 `outside-acceptance`). Non-PASS
cells keep their reasons; the per-row `acceptanceClass` column and `验收分类`
summary record the supervisor's 2026-12-31 20:12 classification. **Current
recommendation: MIN-81/T10 Done for the classification-ledger deliverable**
(release-blocking cells remain tracked by MIN-77/78/85/86). M1 is active
scope per ADR-0022 (Accepted, owner 2026-12-31), and MIN-86/T15 stays
product-blocking because remaining M1 WP3–WP7 collection/routing-outcome/
DNS/QUIC/IPv6/conditional-plaintext and real-device evidence are incomplete,
not because scope is unresolved. PR #91's flow-class TUN L3/L4 observation
counter slice is merged on main@9a8ada3 (15 FlowClass aggregate packet/byte
counts only; no endpoints/ports/payload/per-flow records; does not provide
routing outcome, DNS/QUIC plaintext, conditional plaintext logic or real
IPv6 LAN/phone IPv6 evidence), which does not make T15 Done. MIN-82 and
MIN-84 are Done (`final` dependencies); MIN-68 onboarding closeout is merged
(PR #89); MIN-77 / 78 / 85 / 86 remain `open` and their evidence slots list
what is still missing. MIN-84/T13 is Done with its automated evidence
covered (`954b49d` CI-only Desktop/Lite artifacts; documentation consistency
on long-lived main `236fb43`); physical keyboard/focus/IME/VoiceOver/TCC
remains outside-default-gate/UNEXECUTED (not PASS). Root Gateway CI is green
on fixed code: run `52966066778` (PR #90 head `dbee407`/`c4e99c9`) SUCCESS
(PASS=241 FAIL=0, TEST COMPLETE PASS=22 FAIL=0, Section E all PASS) and run
`52968324435` (PR #91 head `fec6fb9`, code/workflow equivalent to main
`9a8ada3`) SUCCESS (PASS=241 FAIL=0, TEST COMPLETE PASS=22 FAIL=0, peer
46/46, Section E all PASS); main@9a8ada3 root run `52969406498` was
pending/queued at closeout and is not claimed as PASS. Historical
main@236fb43 root run `52964317326` FAILED (PASS=239 FAIL=2, Section E
external PF reference ownership) was fixed by PR #90 and retained as
history; e6abdf2 root failure is retained as history. main@9a8ada3 Pages
`52969369751` success; main@3c63d5f Pages `52969530464` success; main@9a8ada3
Minimal CI `52969369822` and main@618f500 Minimal trial `52969319604` were
in progress at closeout; main@236fb43 Minimal CI `52964030073`, Minimal trial
`52964473601`, Desktop trial `52964482642` and Pages `52964030084` succeeded.

**Historical published 2.2.0 (2026-12-27):** `minimal-v2.2.0` remains an unsigned
community release (GitHub Release `ProxyBot CLI v2.2.0`, published
2026-12-27T13:31:49Z; tag `minimal-v2.2.0`), with `minimal/Cargo.toml`/
`Cargo.lock`/CHANGELOG at **2.2.0** and the Rust WireGuard Gateway RC opt-in
(`--transport wireguard`); Gateway remains Beta with legacy SingBox Beta
compatibility default/fallback; physical iPhone/Android/desktop matrix is not
complete; no Apple Developer ID/notarization/stapling/Gatekeeper claim is made.
Historical 2.1.1 assets/records remain unchanged and predate Gateway.

## Status vocabulary

- **Published release** — current assets attached to GitHub release
  `minimal-v2.3.0` (2027-01-01T06:58:33Z; annotated tag `minimal-v2.3.0`):
  macOS arm64/x64 archives, Windows x64 ZIP, SHA-256 files, `install.sh`,
  `uninstall.sh`, `release-manifest.json` and unsigned community signing
  reports. The current Desktop is unsigned prerelease
  `desktop-v0.0.2-preview.2` from the same commit. Historical `minimal-v2.2.0`
  and `minimal-v2.1.1` remain published/unchanged; 2.1.1 (release run
  `51890630390`) predates Gateway; `minimal-v2.0.0` remains
  published; the pushed `minimal-v2.1.0` tag has no GitHub Release.
- **Hosted CI passed** — GitHub Actions on hosted runners: 2.3.0 release run
  `53102427040` and Desktop Preview 2 run `53102427158` succeeded from commit
  `b2e2b32`; Minimal CI passed macOS/Windows tests, package and supply-chain
  checks before tagging. Historical 2.1.1 run
  `51889312128` on `5eba36e` passed macOS and Windows jobs; Pages run
  `51889312113` succeeded. Historical 2.0.0 run `41450530110` passed
  macOS/Windows tests, package build/manifest/checksum and Windows web
  UI/CA/HTTP proxy smoke; pre-bump 2.1.x run `51883317657` on `1b13a9b` also
  passed. Hosted CI is not physical-device acceptance.
- **Physical-device accepted** — exercised on real hardware/device with recorded
  evidence (see the entries and `docs/status/` records below). The Windows x64
  physical-device lane (MIN-9) and macOS Intel lane (MIN-10) were canceled by
  the user because that hardware is unavailable; neither is passed or pending.
- **Local verification** — this worktree's non-root macOS ARM64 checks (see the
  2.1.1 section). It is distinct from hosted CI, root-isolated macOS
  acceptance and physical-device acceptance.

Local macOS ARM64 package smoke evidence for 2.0.0 (18/18) is recorded in
`HANDOFF.md`. The published 2.0.0 assets also have an isolated local arm64
validation record in `docs/status/device-validation-2026-12-25.md`: clean
install/explicit proxy/uninstall data retention passed 60/60 checks and the
0.1.13 → 2.0.0 upgrade passed 66/66 checks (PARTIAL PASS, non-root, temporary
HOME/data directory). It does not close the separate external-Mac, real-phone,
system-keychain or root/Gateway gates. The macOS Intel physical lane (MIN-10)
and Windows x64 physical lane (MIN-9) were canceled due unavailable hardware,
not passed. The 2.1.1 local evidence below is retained as release-prep
evidence; 2.1.1 is now published as `minimal-v2.1.1`.

## Release status

| CLI version | State | Evidence |
| --- | --- | --- |
| 2.1.1 | **Published** as `minimal-v2.1.1` at tag commit `5eba36e8d6875162e2dd4b2a7c78db3be9f474fe` (tag object `11f20e0a3e3f3075d87e547ce17b2e450b8c5398`) | Hosted CI run `51889312128` passed macOS/Windows; Pages `51889312113`; release run `51890630390` succeeded (arm64 first queue cancelled, same-job rerun succeeded), 10 assets verified. Hosted ephemeral root validation run `51898438567` passed `PASS=54 FAIL=0` (non-interactive launchd/pf/TUN/recovery/crash subset; not physical Mac/phone/Beta promotion). Isolated 0.1.13→2.1.1 upgrade PASS=100/100 + fresh 2.1.1+purge 32/32 (temp HOME/CA, non-root); real Mi 10 explicit-proxy HTTP/HTTPS evidence with Chrome user-CA success and MIUI limitation. Local `cargo test` 55/55, clippy, cURL 12/12, TLS 5/5, UI 3/3, validator PASS=11, local package smoke 18/18. See `docs/status/2026-12-26-release-2.1.1.md`. |
| 2.1.0 | **Tag `minimal-v2.1.0` pushed and preserved, but NO GitHub Release; release run `51887485377` passed validate/Windows x64/macOS x64, arm64 `macos-14` build cancelled twice before runner allocation, publish skipped; superseded by 2.1.1** | GitHub Release/assets not created; see `docs/status/2026-12-26-release-2.1.0.md` failure audit. |
| 2.0.0 | **Published** as `minimal-v2.0.0` at tag commit `1fa466efb6fde588f4eef7f0fcf3c6e606b0e183` | Hosted Minimal CLI CI run `41450530110`, tag CI run `41451429358`, tag release run `41451429010`; published macOS arm64/x64 tarballs and Windows x64 ZIP with SHA-256 files. Physical Windows/Intel/clean-Mac acceptance was not completed. |

2.1.1 is **published** (GitHub Release `ProxyBot CLI v2.1.1`, draft false,
prerelease false, published 2026-12-26T03:49:54Z). It is the recovery release:
functional behavior is the same as 2.1.0, with the macOS arm64 release runner
fixed from the cancelled `macos-14` label to supported `macos-latest` (macOS x64
keeps `macos-15-intel`). The pushed **`minimal-v2.1.0`** tag is preserved and
not moved/deleted; release run `51887485377` passed validate, Windows x64 and
macOS x64 but arm64 was cancelled twice before runner allocation and publish
was skipped, so no GitHub Release exists for 2.1.0. The earlier 2.0.1 candidate
was never tagged or published. For 2.1.1, Minimal CLI CI run `51889312128` on
`5eba36e` passed macOS/Windows, Pages `51889312113` succeeded, and release run
`51890630390` validated and published all assets (arm64 queued once for 15 min
and was cancelled due to macOS capacity; the same job rerun succeeded). All 10
downloaded assets matched their `.sha256` files and GitHub API digests; see
`docs/status/2026-12-26-release-2.1.1.md` for the table. Hosted CI is still not
physical-device evidence. `minimal-v2.0.0` was not modified.

**MIN-24 / GW-R9 acceptance matrix (2026-12-27, main@02f9467, NOT a Release):**
`docs/gateway-release-acceptance-matrix.md` and
`docs/status/evidence/min24/acceptance-matrix.json` map R1–R12/MIN-15–29/
MIN-23/MIN-25/MIN-26 with evidence/gaps. Automated local evidence passed
(crates tests including engine 174 passed/6 ignored, gateway runtime/compat/
lease contracts, minimal 43+8 tests, release build, Gateway CLI compat smoke
58 PASS, MIN-49 CLI smoke 27 PASS, Lite runtime smoke 27 PASS, rc-smoke
PASS=25 FAIL=0, cargo-deny/inventory/UI gates). Device probe was executed:
`adb devices -l` empty, no `devicectl`/iPhone, no desktop WireGuard app/`wg`;
physical iPhone/Android/desktop WG matrix is **BLOCKED/UNEXECUTED** (no
physical Gateway acceptance; prior Mi 10 is explicit proxy only). Under
ADR-0020 MIN-24 physical acceptance is recommended Canceled/non-blocking for
community Preview; MIN-26 decision keeps Beta/RC opt-in and SingBox default;
no default switch or Release claim. Evidence:
`docs/status/evidence/min24/` with `MANIFEST.sha256`.

## Capture modes

| Mode | Status | Notes |
| --- | --- | --- |
| Explicit HTTP proxy (macOS) | **Supported / default; published + hosted CI + physical-device evidence** | iPhone Safari/WeChat verified on 2.0.0; 2.1.1 additionally tested with a real Mi 10 over same-LAN explicit proxy (Chrome HTTPS with Android user CA; MIUI HTTPS limitation). Hosted clean ARM64 VM run `51904935024` verified published 2.1.1 assets, real macOS System-keychain trust, captured HTTPS, and uninstall cleanup (**PASS=87 FAIL=0**); it is not a physical Mac. No admin for explicit proxy. |
| Explicit HTTP proxy (Windows x64) | **Published + hosted CI passed; physical-device lane Canceled (MIN-9, not passed)** | 2.1.1 ZIP is published and 2.0.0 remains published; CI passed tests, package, web UI/CA startup and explicit HTTP proxy smoke. Physical Windows x64 hardware was confirmed unavailable; the lane is Canceled, not passed and not pending. Copy-as-cURL is hidden on Windows until PowerShell quoting is verified. |
| Gateway (Rust WireGuard-first; SingBox Beta compatibility) | **macOS Beta** | Current source binary ships the Rust-native WireGuard Release Candidate opt-in path (`--transport wireguard`; no root/TUN/pf/sing-box) and the explicit SingBox Beta compatibility path (root/TUN/pf + separately installed external GPL-3.0 sing-box, never bundled). MIN-26 decision (ADR-0020): Gateway stays Beta; WireGuard RC opt-in; legacy `gateway start` default remains SingBox Beta compatibility; explicit `--transport singbox` fallback/rollback; no GA/default switch/Release. Published 2.1.1 predates Rust WireGuard Gateway code. Not a Core support claim. 2.1.1 local fault-injection tests pass; GitHub-hosted ephemeral macOS root run `51898438567` passed non-interactive launchd/TUN/pf/recovery/crash subset (`PASS=54 FAIL=0`). MIN-24 acceptance matrix/automated evidence recorded; physical iPhone/Android/desktop WG **BLOCKED/UNEXECUTED** (`docs/gateway-release-acceptance-matrix.md`), recommended Canceled/non-blocking for community Preview; no physical acceptance claimed. Mi 10 evidence is explicit proxy only. |
| Passive sniff | Experimental / macOS only | Metadata only; no decryption |
| Legacy pf `rdr` gateway | **Legacy / unsupported** | Historical research only; not the gateway implementation |

## 2.1.1 local verification / release preparation (2026-12-26, non-root macOS ARM64)

- **MIN-2 / PB-01:** per-argument POSIX `sh`/`zsh` quoting with explicit shell
  selection; real-shell argv tests cover quotes, newlines, `$()`, backticks,
  backslashes and glob characters; unencodable/incomplete bodies fail closed;
  Windows copy hidden. Node tests 12/12.
- **MIN-3 / PB-02:** `gateway stop`/supervisor/`uninstall-service` preserve
  `recovery_failed` + aggregated diagnostics, return non-zero, continue
  remaining cleanup and only mark `stopped` after successful retry; fake-system
  fault-injection tests included in the Rust suite. These tests did not touch
  real pf, TUN, forwarding or launchd.
- **MIN-4 / PB-03:** tag-push-only release workflow binds validate/build/publish
  to one resolved annotated-tag commit and re-checks the tag before publish;
  separate read-only trial-build workflow. Validator tests PASS=11 (including arm64 runner-label guard).
- **Integration on 2.1 base:** 2.1.1 includes the 2.1
  quality work integrated from (`11966dc`): connection-scoped metadata, filtered SSE + stable cursor
  pagination, streaming full-window/exact-host HAR and UI/TLS fixes are retained
  and covered by the merged Rust suite (55/55) and frontend tests (TLS hints
  5/5, UI regression 3/3). The 2.1 work is consolidated into the
  `[2.1.0]`/`[2.1.1]` changelog history; 2.0.0 tag/release history is untouched.
- **Packaging:** local `sh minimal/package.sh` builds a 2.1.1 macOS arm64 archive and
  `proxybot --version` reports `proxybot 2.1.1`; `sh minimal/rc-smoke-test.sh`
  covers local archive checksum/install/HTTP/HTTPS/uninstall (18/18). The local
  archive SHA-256 is
  `d9836bf7c7f695cdc3dd00cc4cac21de1ce0baafc4164c82355d5d96876bccd8`
  (not a published asset).
- **Completed for 2.1.1:** hosted CI, tag/release workflow and 10-asset SHA-256
  verification; isolated local 0.1.13→2.1.1 upgrade and fresh-install evidence
  (below); real Mi 10 explicit-proxy evidence (below); and the non-interactive
  GitHub-hosted ephemeral macOS root validation run `51898438567` (below).
  The external clean ARM64 published-install and macOS System-keychain trust
  gap was then exercised on a disposable hosted VM by run `51904935024`
  (**PASS=87 FAIL=0**; `docs/status/2026-12-26-min11-clean-host-validation.md`).
  **Still open outside that VM scope:** interactive sleep/wake/Wi-Fi/CIDR/
  phone Gateway phases, physical-Mac Gateway validation, and physical external
  Mac signing/Gatekeeper acceptance. Windows x64 (MIN-9) and macOS Intel
  (MIN-10) physical
  lanes are Canceled due unavailable hardware, not passed. See the release
  checklist and the MIN-3 status record.

## Isolated 0.1.13→2.1.1 upgrade and physical Mi 10 evidence (2026-12-26)

- **Upgrade (`docs/status/2026-12-26-upgrade-0.1.13-to-2.1.1.md`):** local
  isolated macOS 27.3.1 arm64 Apple M4 host, uid 501 non-root, temporary
  HOME/prefix/data-dir and loopback ports. Published 0.1.13 and 2.1.1 assets
  verified; 0.1.13→2.1.1 upgrade **PASS=100 FAIL=0**; fresh 2.1.1 install+purge
  **PASS=32 FAIL=0**. Old history/rules/passthrough and CA PEM/key hashes,
  fingerprint and mode 600 preserved; new HTTP/HTTPS, HAR, SQLite integrity and
  uninstall data retention passed. This is **not** an independent external clean
  Mac and does not test macOS system-keychain/system trust (only temporary CA
  files and `curl --cacert`).
- **Physical phone (`docs/status/2026-12-26-physical-android-phone-validation.md`):**
  real Xiaomi Mi 10, Android 13, non-emulator, same LAN explicit proxy to
  ProxyBot 2.1.1; MIUI built-in HTTP capture worked, its HTTPS path rejected the
  Android user CA (documented compatibility limitation); temporary Chrome with
  Android user CA completed HTTPS `example.com` MITM/decryption. This is
  explicit-proxy evidence only: it is **not** the macOS Gateway/TUN phone path
  and **not** macOS system trust. Cleanup and data-retention checks are recorded.
- **Canceled hardware lanes:** MIN-9 (Windows x64 physical device) and MIN-10
  (macOS Intel real machine) were canceled by the user because hardware is
  unavailable — not product failures, not passed, and no longer pending.

## Hosted clean-host and macOS System-trust validation (2026-12-26)

- **`docs/status/2026-12-26-min11-clean-host-validation.md`:** GitHub-hosted
  ephemeral macOS 26.7.3 build 25G342 ARM64 VM, uid 501, run `51904935024` on
  `main@c40bde2`, completed **success**; inspected artifact
  `m11-clean-host-validation-51904935024-1` reports **PASS=87 FAIL=0** and
  `VALIDATION_RESULT: PASS`.
- Downloaded published 2.1.1 arm64 tar/install/uninstall assets and matched
  both `.sha256` sidecars and GitHub Release API digests; installed into a
  fresh temporary HOME/prefix/data directory with published `install.sh`.
  Explicit HTTP and HTTPS were captured; dashboard/API/CA download passed.
- `/usr/bin/curl` (SecureTransport) failed with rc 60 before trust, then after
  `sudo security add-trusted-cert -d -r trustRoot -k
  /Library/Keychains/System.keychain` returned 200 with `Example Domain` over
  the explicit proxy and ProxyBot captured/decrypted the HTTPS request.
  `security verify-cert` changed untrusted→trusted; the generated CA was unique.
- Default uninstall kept history/rules/CA/key (`ca.key` mode 600) and the
  trusted CA. Product `uninstall.sh --purge --yes` removed binary/share/data,
  removed the exact CA fingerprint, left admin trust-settings count 0, and the
  leaf was no longer trusted. All 5 pre-existing System-keychain certificates
  remained; harness cleanup did not need to remove the CA/trust.
- **Boundary:** this is an external disposable macOS ARM64 VM, not a physical
  Mac. It closes the published clean-host install and macOS System-keychain
  trust gap for 2.1.1; it does not cover interactive Gateway network phases,
  physical-Mac/phone Gateway routing, or Gatekeeper/signing acceptance.

## Hosted ephemeral root Gateway validation (2026-12-26)

- Run **`51898438567`** (`workflow_dispatch`, head
  `88ed0adb18adb4c9b45419fd8f6956ff43767be9`) completed/success; artifact
  **`gateway-root-validation-51898438567-1`** inspected at
  `/private/tmp/gateway-root-validation-88ed`.
- Environment: GitHub-hosted ephemeral Apple VM (macOS 26.7.3 build 25G342,
  ARM64 `RELEASE_ARM64_VMAPPLE`), uid 0 after sudo; ProxyBot 2.1.1; test-only
  sing-box v1.14.4 revision `c005f353...`, Go 1.26.10, tags
  `with_gvisor,with_quic`.
- `CAPABILITY_RESULT: PASS` (pf/anchor, launchd, tun-probe, route, API, initial
  forwarding=0). Section A `gateway-launchd-test.sh` `PASS=22 FAIL=0`; Section
  B injected recovery first stop non-zero 1 → `recovery_failed` + error/retry
  hint → retry stop 0/`stopped`/errors empty; repeated stop idempotent; Section
  C kill -9 supervisor/stale state → injected uninstall non-zero 1 but
  plist/job removed and diagnostics retained → retry uninstall 0. Overall
  `PASS=54 FAIL=0`, `VALIDATION_RESULT: PASS`; final state `stopped`/recovery
  success/errors empty, anchors empty, utun6 gone, forwarding 0, Mac HTTPS 200.
- First harness attempt run `51897575052` failed in Section B because stale
  owned state from Section A consumed the injected env before a new supervisor
  started; this was test-orchestration only, fixed by archiving/removing the
  verified-idle owned state (`88ed0ad`), and is not a product/Gateway failure.
- **Not equivalent to physical Mac/phone acceptance or Gateway Beta promotion.**
  Sleep/wake, Wi-Fi/CIDR switching, real-phone browsing and physical Mac
  validation remain manual/unchecked.

## Gateway beta verified

Recorded behavior from 2.0.0/earlier acceptance runs plus local automated tests
and the hosted ephemeral root run above (non-interactive lifecycle/recovery only;
interactive sleep/Wi-Fi/phone and physical-Mac checks remain pending).

- TUN ingress and sing-box sniff/routing.
- HTTPS MITM through Hudsucker, including upstream SNI rewrite.
- HTTP/80 through the transparent adapter; HTTP/80 identity remains unknown.
- UDP/DNS direct; optional UDP/443 reject for QUIC fallback testing.
- Supervisor lifecycle: start/stop/status, startup mutex, exit code/signal/reason,
  stale/orphan cleanup, recovery injection, log rotation.
- Per-device source-IP routing with two devices; same-domain concurrent requests
  did not cross identities.
- Device metadata: `client_ip` and `identity_source=tun_source_ip` with
  `confidence=inferred`; `device_id` remains NULL; `connection_id` is proxy-side.
- Gateway stop restored pf/forwarding and Mac networking in recorded 2.0.0 test
  runs; 2.1.1 local fault-injection tests verify failure/retry state transitions
  without touching real system state.
- Source/device UI: source dropdown grouping by `client_ip`, unknown-identity
  filter, identity labels, detail navigation and pagination; 2.0 browser
  interaction verified for offset pagination. 2.1 cursor pagination
  and filtered live updates are covered by local automated tests, not a new
  browser acceptance pass.
- Lifecycle baseline: sleep/wake, Wi-Fi loss/reconnect, different-Wi-Fi stale
  detection, manual-stop sleep/wake and recovery passed in recorded runs; phone
  browsing after each network event is a manual check recorded in those runs.
- launchd service: process lifecycle (PASS=22) and service-mode sleep/Wi-Fi/
  manual-stop/kill/uninstall regression (PASS=23, manual checks confirmed)
  passed in the recorded test runs. launchd manages process existence only; it
  does not auto-restart or repair network state. Automatic IP-change
  reconfiguration remains out of scope.

## Not verified / not supported

- Physical-Mac interactive Gateway phases and physical external-Mac
  Gatekeeper/signing acceptance remain unverified. The external clean ARM64
  published-install and macOS System-keychain trust path is covered on a
  disposable hosted VM by run `51904935024` (**PASS=87/0**); that VM is not a
  physical Mac or a Gateway Beta promotion.
- Interactive Gateway phases still require an isolated interactive root host:
  sleep/wake, Wi-Fi/CIDR switch, real-phone Gateway routing/browsing, automatic
  network reconfiguration; these were not covered by the ephemeral workflow.
  The Mi 10 evidence is explicit proxy only. See
  `docs/status/2026-12-25-min3-gateway-recovery.md`.
- 2.1.1 physical-device acceptance: physical phone explicit-proxy HTTP/HTTPS is
  covered by the Mi 10 record (MIUI HTTPS limitation). External clean ARM64
  published install and macOS System-keychain trust are covered by hosted VM
  run `51904935024` (**PASS=87/0**), not by a physical Mac. Windows x64 (MIN-9)
  and macOS Intel (MIN-10) physical-device lanes are Canceled due unavailable
  hardware, not passed.
- Automatic network reconfiguration on Wi-Fi/IP change; launchd does not repair
  network state. `gateway status` reports stale/unknown and requires explicit
  restart.
- Windows x64 physical-device lane (MIN-9) was Canceled by the user because
  hardware is unavailable; it was not passed and the published ZIP/hosted CI
  remain non-device evidence only.
- macOS Intel physical-device lane (MIN-10) was Canceled by the user because
  hardware is unavailable; it was not passed. External clean ARM64 and macOS
  System-keychain trust are covered on the disposable hosted VM above; local
  isolated arm64 and real Mi 10 records remain separate evidence.
- Multiple devices behind one source IP/NAT and exact TUN ingress
  `connection_id` / connection correlation. Adapter deferred in ADR-0013
  (`connection_id` is proxy-side diagnostic only; static source-IP metadata is
  `inferred` and must not be associated by time/domain/port similarity).
- Full DNS policy/leak verification.
- Certificate-pinned apps; UDP/QUIC decryption.
- Browser UI clipboard interaction was not manually exercised for 2.1.1; the
  serializer/argv behavior is covered by local Node real-shell tests.
- Bundling, redistributing or modifying sing-box, or commercial/external
  distribution requiring GPL review. Current Beta keeps sing-box user-supplied
  and unmodified (ADR-0014); qualified legal review is not complete.
- **Unsigned community distribution (ADR-0020):** published 2.0.0/2.1.1 and
  future community macOS artifacts are checksum-verified **unsigned / not
  Developer ID signed / not notarized**; Apple credentials/signing/notarization/
  stapling/Gatekeeper are no longer release blockers or claimed. The release
  workflow has no Apple secrets/signing gate and emits unsigned-community status
  reports (forged signed claims rejected). Arm64 linker ad-hoc signature is
  toolchain behavior, not Apple signing; clean external-Mac Gatekeeper
  acceptance remains unclaimed/no receipt.

## Known behavior

- HTTPS interception requires installing/trusting the ProxyBot CA; pinned apps can
  fail. `CertificateUnknown` or a handshake EOF is a clue, not proof of
  certificate pinning: confirm CA trust and test an unpinned site first. The TLS
  tab lists possible causes and shows the active `rules/passthrough.txt` path for
  the runtime data directory (macOS default `~/Library/Application Support/ProxyBot`,
  Windows default `%LOCALAPPDATA%\ProxyBot`, or a custom `--data-dir`).
- HTTP/80 is MITM'd but identity is unknown.
- UDP/QUIC and DNS are not MITM'd.
- Gateway requests under static device metadata are `inferred`, not `confirmed`.
  CONNECT metadata is connection-scoped: all requests inside one CONNECT inherit
  it, and it is released on connection close (no address-reuse inheritance).
- Exact ingress `connection_id` and shared-NAT multi-device attribution are
  deferred (ADR-0013). `connection_id` is proxy-side diagnostic only; HTTP/80
  remains unknown.
- A local process can spoof loopback metadata; stronger process auth is deferred
  (future authenticated handoff requirements in ADR-0013).
- sing-box is a separate user-supplied GPL-3.0 process; ProxyBot does not bundle,
  redistribute or modify it. Gateway checks binary path and runs `sing-box check`;
  the documented v1.14.4 baseline is not enforced as an exact runtime version.
  Release archives are checksum-verified and include the generated license
  inventory, CycloneDX SBOM and collected third-party license texts (6
  package-text gaps marked `UNKNOWN`, engineering bundle not legal clearance);
  published and future community macOS assets are unsigned / not Developer ID
  signed / not notarized (ADR-0020); no Apple signing/notarization/Gatekeeper
  claim.
- `confidence` is an association-strength label, not device authentication.

## Roadmap gates

Before a public Gateway release:

1. Documentation/Beta boundary (this change).
2. sing-box GPL-3.0 distribution decision: current user-supplied Beta boundary
   is recorded in `docs/legal/sing-box.md` and ADR-0014; qualified legal review
   remains recommended before bundling, modification or commercial/external
   distribution (unsigned open-source community distribution no longer requires
   Apple signing/notarization/Gatekeeper; ADR-0020).
3. Device list/filter UI (P4.4), preserving unknown/inferred semantics.
4. Interactive launchd/sleep/Wi-Fi lifecycle gates (automatic network
   reconfiguration still out of scope); the automated noninteractive root
   subset passed run `51898438567`, while interactive/physical checks remain.
5. Release/package/clean-environment checklist.


## Gateway open-source closure decision (2026-12-27, ADR-0020)

- **Distribution:** open-source community edition, no App Store; macOS artifacts
  are unsigned / not Developer ID signed / not notarized; no Apple signing,
  notarization, stapling or Gatekeeper claim. Release workflow has no Apple
  credentials/secrets; unsigned-community status reports are required and
  forged signed/notarized claims rejected. Arm64 linker ad-hoc signature is
  toolchain behavior, not Apple signing.
- **MIN-23:** engineering license/SBOM/notice/no-sing-box/checksum/package/
  manifest checks pass on current main; Apple signing gate removed as blocker;
  six license-text `UNKNOWN` crates remain disclosed (not legal advice/
  clearance). Recommended Done under open-source closure.
- **MIN-26:** Gateway Beta + WireGuard RC opt-in + legacy SingBox Beta default
  + explicit fallback/rollback; no GA/default switch/Release. Recommended Done
  as explicit Beta/RC decision.
- **MIN-24:** existing automated evidence retained; physical iPhone/Android/
  desktop WireGuard matrix remains BLOCKED/UNEXECUTED; recommended Canceled/
  non-blocking for community Preview, evidence retained; future GA must complete.
- **MIN-15:** MIN-23 closure + MIN-26 decision retire the "must switch to GA"
  umbrella expectation; recommended Done/Canceled cleanup (no open GA-required
  parent).
- **Current published assets:** `minimal-v2.1.1` (unsigned community CLI,
  explicit proxy) predates the Rust WireGuard Gateway code; no new tag/Release
  was created by this closure. Build/install current source for Gateway RC.
- Evidence: `docs/status/2026-12-27-gateway-opensource-closure.md`,
  `docs/status/evidence/gateway-opensource-closure/` (MANIFEST.sha256),
  ADR-0020.
