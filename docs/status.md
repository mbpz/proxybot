# ProxyBot status

Last updated: 2026-12-25 (2.0.0 release evidence; 2.1 quality work is local
and unreleased)

This is the single status overview. Phase records live under `docs/status/`.

## Status vocabulary

- **Published release** — assets attached to GitHub release `minimal-v2.0.0`
  (2026-11-02; release run `41451429010`): macOS arm64/x64 archives, Windows x64
  ZIP, SHA-256 files, `install.sh` and `uninstall.sh`.
- **Hosted CI passed** — GitHub Actions on hosted runners (run `41450530110`):
  macOS and Windows tests, package build/manifest/checksum checks, and Windows
  server startup, web UI/CA delivery and explicit HTTP proxy capture smoke.
  Hosted CI is not physical-device acceptance.
- **Physical-device accepted** — exercised on real hardware/device with recorded
  evidence (see the entries and `docs/status/` records below). Windows x64
  physical-device acceptance is still pending.

Local macOS ARM64 package smoke evidence for 2.0.0 (18/18) is recorded in
`HANDOFF.md`; clean external Mac, macOS Intel real-machine install and the
0.1.13 → 2.0.0 upgrade acceptance are not recorded as passed.

## Capture modes

| Mode | Status | Notes |
| --- | --- | --- |
| Explicit HTTP proxy (macOS) | **Supported / default; published + hosted CI + physical-device verified** | iPhone Safari/WeChat verified; no admin |
| Explicit HTTP proxy (Windows x64) | **Published release + hosted CI passed; physical-device acceptance pending** | 2.0.0 ZIP published; CI passed tests, package, web UI/CA startup and explicit HTTP proxy smoke; real-device proxy/CA trust/HTTPS/firewall/uninstall checks remain open |
| Gateway (TUN + sing-box) | **macOS Beta** | Not a Core support claim; see limitations |
| Passive sniff | Experimental / macOS only | Metadata only; no decryption |
| Legacy pf `rdr` gateway | **Legacy / unsupported** | Historical research only; not the gateway implementation |

## Gateway beta verified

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
- Gateway stop restored pf/forwarding and Mac networking in tested runs.
- Source/device UI: source dropdown grouping by `client_ip`, unknown-identity
  filter, identity labels, detail navigation and pagination; 2.0 browser
  interaction verified for offset pagination. Unreleased 2.1 cursor pagination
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

- Automatic network reconfiguration on Wi-Fi/IP change; launchd does not repair
  network state. `gateway status` reports stale/unknown and requires explicit
  restart.
- Windows x64 physical-device acceptance (proxy, CA page/trust, trusted-CA
  HTTPS, firewall/private-network prompt and uninstall instructions). The
  published ZIP and hosted CI do not constitute device acceptance.
- macOS Intel physical-device install, clean external Mac and 0.1.13 → 2.0.0
  upgrade acceptance for the published 2.0.0 assets.
- Multiple devices behind one source IP/NAT and exact TUN ingress
  `connection_id` / connection correlation. Adapter deferred in ADR-0013
  (`connection_id` is proxy-side diagnostic only; static source-IP metadata is
  `inferred` and must not be associated by time/domain/port similarity).
- Full DNS policy/leak verification.
- Certificate-pinned apps; UDP/QUIC decryption.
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
  Release archives are checksum-verified only; macOS 2.0.0 assets are unsigned
  and not notarized (ADR-0014).
- `confidence` is an association-strength label, not device authentication.

## Roadmap gates

Before a public Gateway release:

1. Documentation/Beta boundary (this change).
2. sing-box GPL-3.0 distribution decision: current user-supplied Beta boundary
   and signing gates are recorded in `docs/legal/sing-box.md` and ADR-0014;
   qualified legal review and signing/notarization remain required before
   bundling, modification or commercial/external distribution.
3. Device list/filter UI (P4.4), preserving unknown/inferred semantics.
4. launchd/sleep/Wi-Fi lifecycle gates (recorded tests above; automatic network
   reconfiguration still out of scope).
5. Release/package/clean-environment checklist.
