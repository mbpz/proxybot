# ProxyBot status

Last updated: 2026-12-26 (published source version **2.1.1**, tag
`minimal-v2.1.1`; the 2.0.1 candidate was never published, and the pushed
`minimal-v2.1.0` tag produced no GitHub Release; both are superseded by 2.1.1)

This is the single status overview. Phase records live under `docs/status/`.
Evidence levels stay separate: published assets, hosted CI results, local
verification, and physical-device/root-isolated acceptance. Hosted CI is not
physical-device evidence.

## Status vocabulary

- **Published release** — current assets attached to GitHub release
  `minimal-v2.1.1` (2026-12-26; release run `51890630390`): macOS arm64/x64
  archives, Windows x64 ZIP, SHA-256 files, `install.sh` and `uninstall.sh`.
  The previous `minimal-v2.0.0` release remains published/unchanged; the pushed
  `minimal-v2.1.0` tag has no GitHub Release.
- **Hosted CI passed** — GitHub Actions on hosted runners: 2.1.1 run
  `51889312128` on `5eba36e` passed macOS and Windows jobs; Pages run
  `51889312113` succeeded. Historical 2.0.0 run `41450530110` passed
  macOS/Windows tests, package build/manifest/checksum and Windows web
  UI/CA/HTTP proxy smoke; pre-bump 2.1.x run `51883317657` on `1b13a9b` also
  passed. Hosted CI is not physical-device acceptance.
- **Physical-device accepted** — exercised on real hardware/device with recorded
  evidence (see the entries and `docs/status/` records below). Windows x64
  physical-device acceptance is still pending.
- **Local verification** — this worktree's non-root macOS ARM64 checks (see the
  2.1.1 section). It is distinct from hosted CI, root-isolated macOS
  acceptance and physical-device acceptance.

Local macOS ARM64 package smoke evidence for 2.0.0 (18/18) is recorded in
`HANDOFF.md`. The published 2.0.0 assets also have an isolated local arm64
validation record in `docs/status/device-validation-2026-12-25.md`: clean
install/explicit proxy/uninstall data retention passed 60/60 checks and the
0.1.13 → 2.0.0 upgrade passed 66/66 checks (PARTIAL PASS, non-root, temporary
HOME/data directory). It does not close the separate external-Mac, real-phone,
system-keychain or root/Gateway gates. macOS Intel real-hardware acceptance also
remains pending. The 2.1.1 local evidence below is retained as release-prep
evidence; 2.1.1 is now published as `minimal-v2.1.1`.

## Release status

| CLI version | State | Evidence |
| --- | --- | --- |
| 2.1.1 | **Published** as `minimal-v2.1.1` at tag commit `5eba36e8d6875162e2dd4b2a7c78db3be9f474fe` (tag object `11f20e0a3e3f3075d87e547ce17b2e450b8c5398`) | Hosted CI run `51889312128` passed macOS/Windows; Pages `51889312113`; release run `51890630390` succeeded (arm64 first queue cancelled, same-job rerun succeeded), 10 assets verified. Hosted ephemeral root validation run `51898438567` passed `PASS=54 FAIL=0` (non-interactive launchd/pf/TUN/recovery/crash subset; not physical Mac/phone/Beta promotion). Local `cargo test` 55/55, clippy, cURL 12/12, TLS 5/5, UI 3/3, validator PASS=11, local package smoke 18/18. See `docs/status/2026-12-26-release-2.1.1.md`. |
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

## Capture modes

| Mode | Status | Notes |
| --- | --- | --- |
| Explicit HTTP proxy (macOS) | **Supported / default; published + hosted CI + physical-device verified** | iPhone Safari/WeChat verified; no admin. 2.1.1 is published; it has not been rerun on a physical device. |
| Explicit HTTP proxy (Windows x64) | **Published release + hosted CI passed; physical-device acceptance pending** | 2.1.1 ZIP is published and 2.0.0 remains published; CI passed tests, package, web UI/CA startup and explicit HTTP proxy smoke; real-device proxy/CA trust/HTTPS/firewall/uninstall checks remain open. Copy-as-cURL is hidden on Windows until PowerShell quoting is verified. |
| Gateway (TUN + sing-box) | **macOS Beta** | Not a Core support claim; see limitations. 2.1.1 local fault-injection tests pass; GitHub-hosted ephemeral macOS root run `51898438567` passed the non-interactive launchd/TUN/pf/recovery/crash-after-uninstall subset (`PASS=54 FAIL=0`). Interactive sleep/Wi-Fi/CIDR/phone and physical-Mac validation remain pending; this does not promote Gateway Beta. |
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
  verification; plus the non-interactive GitHub-hosted ephemeral macOS root
  validation run `51898438567` (see below). **Not executed for 2.1.1:** physical
  macOS ARM64 clean/upgrade, Intel, Windows and phone acceptance; interactive
  sleep/Wi-Fi/CIDR/phone Gateway phases. See the release checklist and the
  MIN-3 status record.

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

- Physical-device acceptance for 2.1.1 remains outstanding (macOS ARM64
  clean/upgrade, macOS Intel, Windows x64, physical phone). The hosted ephemeral
  root run `51898438567` covers only the non-interactive launchd/pf/TUN/
  forwarding/recovery/crash-after-uninstall subset, not physical devices.
- Interactive Gateway phases still require an isolated interactive root host:
  sleep/wake, Wi-Fi/CIDR switch, real-phone browsing, automatic network
  reconfiguration; these were not covered by the ephemeral workflow. See
  `docs/status/2026-12-25-min3-gateway-recovery.md`.
- 2.1.1 physical-device acceptance: macOS ARM64 clean/upgrade, macOS Intel,
  Windows x64 (proxy, CA page/trust, trusted-CA HTTPS, firewall/private-network
  prompt and uninstall), and physical phone HTTP/HTTPS. Hosted CI is not device
  evidence.
- Automatic network reconfiguration on Wi-Fi/IP change; launchd does not repair
  network state. `gateway status` reports stale/unknown and requires explicit
  restart.
- Windows x64 physical-device acceptance (proxy, CA page/trust, trusted-CA
  HTTPS, firewall/private-network prompt and uninstall instructions). The
  published ZIP and hosted CI do not constitute device acceptance.
- macOS Intel physical-device install, separate external clean Mac and
  real-phone/remote-LAN/system-keychain acceptance for the published 2.0.0
  assets. The isolated local arm64 2.0.0 validation in
  `docs/status/device-validation-2026-12-25.md` is PARTIAL PASS only and does
  not close these gates.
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
- Signed/notarized macOS distribution and clean external Mac Gatekeeper
  acceptance; current 2.0.0 macOS assets are checksum-verified but unsigned and
  unnotarized (ADR-0014).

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
  Release archives are checksum-verified only; the published 2.0.0 and 2.1.1
  macOS assets are unsigned and not notarized (ADR-0014).
- `confidence` is an association-strength label, not device authentication.

## Roadmap gates

Before a public Gateway release:

1. Documentation/Beta boundary (this change).
2. sing-box GPL-3.0 distribution decision: current user-supplied Beta boundary
   and signing gates are recorded in `docs/legal/sing-box.md` and ADR-0014;
   qualified legal review and signing/notarization remain required before
   bundling, modification or commercial/external distribution.
3. Device list/filter UI (P4.4), preserving unknown/inferred semantics.
4. Interactive launchd/sleep/Wi-Fi lifecycle gates (automatic network
   reconfiguration still out of scope); the automated noninteractive root
   subset passed run `51898438567`, while interactive/physical checks remain.
5. Release/package/clean-environment checklist.
