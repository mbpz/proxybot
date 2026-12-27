# MIN-24 (GW-R9) — Rust WireGuard Gateway Release acceptance matrix and physical-device evidence

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-gw-r9-acceptance` at
  `.agents/worktrees/dsh-pb2-gw-r9-acceptance`
- **Base:** `main@02f9467f5809ca566b396f11c9e58f54aa9bec44` (MIN-23 review fix
  merged).
- **Status:** R9-A matrix and R9-B automated acceptance evidence complete;
  R9-C device probe executed with **no authorized physical device**; R9-D
  physical matrix is **BLOCKED/UNEXECUTED**. MIN-24 remains **In Progress**,
  not Done, and no Release/GA claim is made. This worktree does not modify
  main, push, Linear, tags/releases or the cmux MIN-34 worktree.

## 0. Deliverables

- Human-readable matrix: `docs/gateway-release-acceptance-matrix.md`
- Machine-readable matrix:
  `docs/status/evidence/min24/acceptance-matrix.json` (18 entries covering
  R1–R12, MIN-15/MIN-16–29, MIN-23/MIN-25/MIN-26, MIN-40/41/42, MIN-27/28)
- Physical-device matrix:
  `docs/status/evidence/min24/physical-matrix.json` (3 required device classes
  × 9 required checks, all `BLOCKED`)
- Sanitized automated evidence and `MANIFEST.sha256`:
  `docs/status/evidence/min24/`
- Updated, evidence-only state statements:
  `docs/release-checklist.md`, `docs/gateway-beta.md`, `docs/status.md`,
  `docs/roadmap.md`

## 1. R9-A — Acceptance matrix

The matrix maps each Gateway Release row to its issue, automated contract,
local release smoke, physical-device status, commands, evidence paths and gaps.
It distinguishes:

- **automated contract** (unit/integration/local engine/CLI tests),
- **local release smoke** (release binary/package/loopback smoke),
- **hosted CI/VM** (prior evidence; not physical), and
- **physical device** (only a real iPhone + real Android + standard desktop
  WireGuard client can satisfy R9-D).

Summary of statuses (see the matrix for full evidence links):

| Row | Issue | Automated | Physical | Overall |
| --- | --- | --- | --- | --- |
| GW-RELEASE | MIN-15 | PARTIAL | BLOCKED | NOT_RELEASE |
| R1/GW-R1 | MIN-16 | PASS | NOT_APPLICABLE | AUTOMATED_PASS_NOT_RELEASE |
| R2/GW-R2 | MIN-17 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R3/GW-R3 | MIN-18 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R4/GW-R4 | MIN-19 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R5/GW-R5 | MIN-20 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R6/GW-R6 | MIN-21 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R7/GW-R7 | MIN-22 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R8/GW-R8 | MIN-23 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R9/GW-R9 | MIN-24 | PASS | BLOCKED | AUTOMATED_PASS_PHYSICAL_BLOCKED |
| R10/GW-R10 | MIN-25 | PARTIAL | BLOCKED | PARTIAL_AUTOMATED_PHYSICAL_BLOCKED |
| R10a/GW-R10a | MIN-40 | PASS | NOT_APPLICABLE | AUTOMATED_PASS |
| R10b/GW-R10b | MIN-41 | PARTIAL | BLOCKED | PARTIAL_AUTOMATED_PHYSICAL_BLOCKED |
| R10c/GW-R10c | MIN-42 | PASS | NOT_APPLICABLE | AUTOMATED_PASS_LEGAL_UNKNOWN |
| R11/GW-R11 | MIN-26 | NOT_EXECUTED | BLOCKED | NOT_EXECUTED_BLOCKED |
| R12/GW-R12 | MIN-29 | PASS | NOT_APPLICABLE | AUTOMATED_PASS_NOT_RELEASE |
| MIN-27 | MIN-27 | NOT_EXECUTED | NOT_APPLICABLE | POST_GA_NOT_APPLICABLE |
| MIN-28 | MIN-28 | CANCELED | NOT_APPLICABLE | CANCELED_NOT_APPLICABLE |

Key matrix conclusions:

- R1/R12 automated boundaries and the legacy default (`SingBox` Beta
  compatibility; WireGuard only explicit `--transport wireguard`) are verified;
  MIN-26 is **not** executed and no GA switch is made.
- R2–R7 and R10 have local/engine/release-smoke evidence but **no physical
  WireGuard client evidence**. Unit/integration/loopback/VM results are not
  whole-device or phone acceptance.
- R8 (MIN-23) automated license/package/signing-dry-run checks pass, but real
  Apple Developer ID signing/notarization/Gatekeeper/clean external Mac and
  qualified legal review remain BLOCKED/UNKNOWN (as recorded in the MIN-23
  evidence). The local package/release smoke on this baseline also passed.
- R10a timeout tests are covered in `minimal-test.txt`; R10b ignored soak
  gates were not rerun in this R9-B batch and retain only prior short/moderate
  evidence; R10c cargo-deny and deterministic inventory/SBOM/notice checks
  pass. R10's Go/No-Go technical verdict is not made here.
- MIN-27 is a post-GA enhancement (not a Release gate); MIN-28 is canceled.

## 2. R9-B — Independent automated acceptance on main@02f9467

Environment: macOS 27.3.1 arm64, rustc/cargo 1.100.1, ProxyBot 2.1.1 release
binary SHA-256 `af102573bf6cdc750b72b91fbd13c883586542e593707ead97a845627da7f3ad`,
adb 1.0.41, cargo-deny 0.22.3. All commands were run from the isolated
worktree; no system proxy/keychain/Gateway/LaunchDaemon changes were made.

| Gate | Command | Result | Evidence |
| --- | --- | --- | --- |
| crates unit/integration | `cargo test --locked --manifest-path crates/Cargo.toml` | exit 0: core 3+18; engine unit **174 passed / 6 ignored**; engine integration suites (engine_contract, gateway_compat, gateway_lease, gateway_runtime, min50_review, min51_review, runtime_contract) all passed | `crates-test.txt`, `crates-test-summary.txt` |
| gateway runtime/compat/lease contracts | `cargo test --locked --manifest-path crates/Cargo.toml --test gateway_runtime_contract --test gateway_compat_contract --test gateway_lease_contract` | exit 0: runtime 3, compat 1, lease 1 passed + 1 helper ignored | `gateway-contracts-test.txt`, `gateway-contracts-summary.txt` |
| minimal tests | `cargo test --locked --manifest-path minimal/Cargo.toml` | exit 0: main **43 passed**, `tests/min39_profile` **8 passed** | `minimal-test.txt`, `minimal-test-summary.txt` |
| release build | `cargo build --release --locked --manifest-path minimal/Cargo.toml` | exit 0 | `release-build.txt`, `environment.txt` |
| Gateway CLI compat smoke | `python3 docs/status/evidence/min29/lite-gateway-compat-smoke.py <release binary> …` | exit 0: **58 PASS**, `MIN29_GATEWAY_COMPAT_SMOKE_PASS` (labels, doctor, no user-path execution, no key leak, lease exclusivity, explicit WireGuard start/stop, default remains SingBox) | `gateway-cli-compat-smoke.txt` |
| MIN-49 CLI regression | `python3 docs/status/evidence/min49/lite-gateway-cli-smoke.py <release binary> …` | exit 0: **27 PASS**, `MIN49_GATEWAY_CLI_SMOKE_PASS` (peer CLI, WireGuard daemon lifecycle) | `min49-gateway-cli-smoke.txt` |
| Lite runtime smoke | `python3 docs/status/evidence/min48/lite-runtime-smoke.py <release binary> …` | exit 0: **27 PASS**, `LITE_RUNTIME_SMOKE_PASS` | `lite-runtime-smoke.txt` |
| rc-smoke | `sh minimal/package.sh && sh minimal/rc-smoke-test.sh` | exit 0: **PASS=25 FAIL=0** (controlled local loopback ports 18088/18089/18899/18090; package checksum/install/HTTP/HTTPS/uninstall) | `package.txt`, `rc-smoke.txt` |
| support: cargo-deny | `cargo-deny --offline --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources` | exit 0: `advisories ok, licenses ok, sources ok` | `cargo-deny.txt` |
| support: license inventory/SBOM | `python3 minimal/tools/generate_license_inventory.py --check` | exit 0: `LICENSE_INVENTORY_CHECK: OK`, `locked=300 external=297 release_union=258 release_external=255 missing_text=6` | `license-inventory-check.txt` |
| support: MIN-23 release assets/signing regression | `bash .github/scripts/test-release-assets-and-signing.sh` | exit 0: **PASS=9** (YAML step-scoped secrets, manifest/tamper/sing-box rejection, fake-tool signing dry-run) | `min23-release-assets-test.txt` |
| support: UI regression | `node minimal/web/ui-regression.test.cjs` | exit 0: **9 passed** | `ui-regression.txt` |

No capture bodies, private keys, handoff tokens or sensitive logs were copied
into evidence; outputs are test names/results, PASS summaries, hashes/versions
and sanitized command output. `MANIFEST.sha256` covers all evidence files.

## 3. R9-C — Device capability probe and physical execution

Commands and observed results are in `docs/status/evidence/min24/device-probe.txt`:

```text
$ adb devices -l
List of devices attached
(no devices)
$ xcrun devicectl list devices
xcrun: error: unable to find utility "devicectl", not a developer tool or in PATH
$ ls /Applications | grep -iE 'wireguard|tailscale|tunnelblick|openvpn'
(none)
$ command -v wg
(none)
$ system_profiler SPUSBDataType | grep -iE 'iPhone|Android|Pixel|Xiaomi|Samsung|Google|USB'
(no matching phone/Android/iPhone USB device lines)
```

Therefore:

- **No authorized Android device** is attached (`adb devices -l` empty).
- **No iPhone** is available to this host; `devicectl` is unavailable and no
  iPhone USB/pairing device was observed.
- **No standard desktop WireGuard client** was found on this host (no
  `/Applications` WireGuard/Tailscale/Tunnelblick/OpenVPN app and no `wg`
  CLI), and no other desktop host is available.
- No unknown software was installed; no phone or desktop network/VPN/proxy/
  trust settings were modified; no physical test was attempted. R9-C is
  **BLOCKED** with required environment recorded in `physical-matrix.json`.
- Prior Xiaomi Mi 10 Android 13 evidence in
  `docs/status/2026-12-26-physical-android-phone-validation.md` is **explicit
  LAN HTTP proxy only** (not Gateway/WireGuard); it is explicitly not counted
  as R9-D evidence. The hosted macOS VM root run and the local loopback soak
  are also not physical-device evidence.

## 4. R9-D — Physical matrix and uncovered checks

`docs/status/evidence/min24/physical-matrix.json` defines the required matrix:

| Device class | Required | Status | Gap |
| --- | --- | --- | --- |
| Physical iPhone | yes | **BLOCKED** | No iPhone/pairing; no iOS WireGuard client; no physical Gatekeeper/phone test |
| Physical Android phone | yes | **BLOCKED** | `adb devices -l` empty; no authorized device/app/browser; no unknown software installed |
| Standard desktop WireGuard client | yes | **BLOCKED** | No WireGuard app or `wg` CLI; no desktop host/client available |

For each device class, every required check is `BLOCKED`/`UNEXECUTED`:
`first_unpinned_https_decrypt_capture`, `ipv4_capture`, `ipv6_policy`,
`udp_quic_policy`, `disconnect_reconnect`, `host_ip_network_change`,
`stop_restart`, `delete_device_cleanup`, `failure_recovery`. Required
environment: an authorized real iPhone, a real Android phone with authorized
USB debugging, and a standard desktop WireGuard client on a controlled test
network; ability to install/trust the ProxyBot CA where applicable and restore
network/VPN/proxy/CA state after each test.

Required evidence is still missing for:

- first unpinned HTTPS decrypt/capture on real iPhone/Android/desktop;
- physical IPv4 capture and IPv6/UDP/QUIC policy/no-leak checks;
- physical disconnect/reconnect, host IP/network change, stop/restart;
- physical peer delete/cleanup and failure recovery;
- physical Gatekeeper/Apple signing (MIN-23) and clean external macOS host.

**MIN-24 may be marked Done only when all P0/physical gates are satisfied.**
This matrix and automated evidence do not satisfy them; MIN-24 remains In
Progress pending supervisor review and physical execution in an authorized
environment.

## 5. Documentation updates (evidence-only)

- `docs/gateway-release-acceptance-matrix.md` — new human matrix.
- `docs/release-checklist.md` — new MIN-24 section checks only the executed
  matrix/automated gates; leaves all physical R9-D and MIN-26 items unchecked/
  BLOCKED.
- `docs/gateway-beta.md` — new Release acceptance status section (automated
  pass on main@02f9467; physical BLOCKED; no Release claim).
- `docs/status.md`, `docs/roadmap.md` — current status notes/link to matrix,
  explicitly no physical/Release/GA claim.
- Historical 2.1.1/release notes and all existing tags are unchanged.

## 6. Scope / non-claims

- No `main` change, push, Linear state, tag or GitHub Release was created.
- No cmux MIN-34 worktree change; no desktop/Rune change.
- No MIN-26 default switch: `LEGACY_DEFAULT_TRANSPORT=SingBox`, `gateway start`
  default remains SingBox Beta compatibility; WireGuard is explicit
  `--transport wireguard` RC opt-in.
- No physical-device, iPhone, Android, desktop WireGuard client, Apple
  signing/notarization or Gatekeeper acceptance is claimed.
- Automated tests/CI/VM/loopback smokes are supporting evidence only; they
  are not whole-device or phone acceptance.

Wait for supervisor review/merge decision after delivery.
