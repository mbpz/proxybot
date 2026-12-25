# Gateway/ProxyBot release checklist

Gateway is Beta until every blocking item below passes. This list is the release
gate, not a wish list.

## Documentation and support boundary

- [x] README says explicit proxy is Core; Gateway is Beta.
- [x] Legacy pf gateway marked legacy and hidden from help/UI.
- [x] `docs/status.md` reflects verified vs unverified behavior.
- [x] Gateway guide includes start/stop/recovery and known limitations.
- [x] ADR-0010 remains the boundary record.

## Licensing and dependencies

- [x] ProxyBot release archives do not contain sing-box; package scripts copy
  only the ProxyBot binary/notices and the CI macOS manifest check rejects
  `sing-box` entries (ADR-0014).
- [x] Tested sing-box version/revision/build tags recorded in
  `docs/legal/sing-box.md` as validation evidence; runtime only checks the path
  and runs `sing-box check` (no exact version gate).
- [x] User-supplied dependency documented; missing binary or wrong build/config
  fails clearly.
- [x] `LICENSE` and `THIRD_PARTY.md` included for distributed ProxyBot
  components; `THIRD_PARTY.md` states sing-box is not distributed.
- [ ] If bundling, modifying, linking/embedding or commercially distributing
  sing-box: complete GPL-3.0 source/license/notice/build-info obligations and
  obtain qualified legal review (ADR-0014, `docs/legal/sing-box.md`).
- [ ] Explicit sing-box version/revision/build-tag validation before any bundled
  or modified distribution.

## Lifecycle gates (blocking)

Lifecycle test matrix: `docs/status/2026-10-lifecycle-reliability.md`; launchd
evidence: `docs/status/2026-10-launchd.md`. The current supervisor has no
automatic sleep/Wi-Fi reconfiguration; recorded service/lifecycle tests cover
detection, explicit stop/restart and cleanup, not automatic network repair.

Earlier 2.0.0 lifecycle runs are historical evidence, not a 2.0.1 sign-off.
PB-02 showed the 2.0.0 stop/uninstall failure path could still return success,
so these gates must be rerun on an isolated root macOS host for the 2.0.1
candidate. Local fake-system fault injection for MIN-3 is recorded in
`docs/status/2026-12-25-min3-gateway-recovery.md`; it does not touch real
pf/TUN/forwarding/launchd state.

- [ ] launchd: service lifecycle (install/start/stop/crash/no-restart/uninstall)
  and service-mode sleep/wake/Wi-Fi/manual-stop regression passed.
- [ ] Sleep/wake: no stale TUN or pf after wake; state/status accurate.
- [ ] Wi-Fi switch/IP change: gateway reports stale/unknown and requires explicit
  recovery (no automatic reconfiguration).
- [ ] Recovery failure is visible/retryable; never reports clean stopped.
- [ ] Uninstall removes ProxyBot resources and restores system network settings
  (service/temporary-prefix tests).
- [ ] Repeated/concurrent start is safe.
- [ ] Mac and phone network recovery verified after tested failure paths.

## Gateway data behavior

- [ ] HTTPS MITM works with trusted CA.
- [ ] HTTP/80 works and remains `identity_source=unknown`.
- [ ] UDP/QUIC/DNS are visibly direct, not falsely captured.
- [ ] Known/unknown device identity semantics preserved; `inferred` not shown as
  confirmed.
- [ ] External metadata spoof from LAN does not establish identity.
- [ ] Per-device routing tested with at least two devices; same-domain concurrent
  requests do not cross.
- [ ] Static metadata/local loopback spoof limitations documented.

## Build/release

Windows x64 release evidence (2.0.0 published; physical-device support claim
not yet accepted):

- [x] Windows x64 ZIP and `.sha256` published in `minimal-v2.0.0` (release run `41451429010`).
- [x] Windows CI builds, tests and opens the web UI and CA endpoint (run `41450530110`).
- [x] Windows ZIP checksum and archive manifest verified on a hosted Windows runner (run `41450530110`).
- [x] Hosted Windows CI smoke covers explicit HTTP proxy capture (run `41450530110`); this is not physical-device acceptance.
- [ ] A physical test device reaches the Windows proxy and CA page and records
  an HTTPS request after trusting the CA.
- [ ] Windows Firewall/private-network and uninstall instructions checked on a
  physical device.

macOS distribution and signing (current 2.0.0 assets are unsigned and not
notarized):

- [x] Release workflow builds checksum-verified macOS arm64/x64 archives (CI
  run `41450530110`; release run `41451429010`).
- [x] Current support/docs label the published macOS assets as unsigned and not
  notarized (ADR-0014, `docs/legal/sing-box.md`).
- [ ] Developer ID Application signing with hardened runtime configured in the
  release workflow.
- [ ] Notarization and verification (`notarytool`, `codesign`, `spctl`,
  `stapler` as applicable) configured and verified in CI.
- [ ] Gatekeeper install/launch verified on a clean external macOS machine;
  support statement updated.
- [ ] Qualified GPL-3.0/sing-box licensing review completed before
  external/commercial distribution or any bundling/modification.

- [x] Version bumped in the one source of truth; changelog updated.
- [x] Fresh-prefix install and fresh-data-directory smoke test pass.
- [x] Upgrade 0.1.11 → 0.1.13 data migration verified locally; external clean Mac
  still pending.
- [x] Release archive checksum and local install script verified.
- [x] Minimal CLI CI (`41450530110`) and release workflow (`41451429010`) passed
  (macOS arm64/x64 + Windows x64 GitHub assets).
- [x] Release notes/changelog label Gateway Beta and list limits.
