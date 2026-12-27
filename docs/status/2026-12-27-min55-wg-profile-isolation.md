# MIN-55 — WireGuard daemon profile isolation and packaged-App verification

- **Parent task:** MIN-55 (Linear).
- **Children:** MIN-58 production fix and MIN-59 independent verification.
- **Branch / worktree:** `dsh/min55-wg-profile` at
  `.agents/worktrees/dsh-min55-wg-profile`.
- **Base:** clean `main@aa06882ae030a4e8996b655e4acf01bb87cb9846`.
- **Status:** **MIN-58 production fix committed at
  `02871b61ee87c913bd83b25edbbe8c5b4d83970a`; MIN-59 independent verification
  complete in the follow-up commit.** No direct main/push/Linear/tag/Release
  change; worktree is committed clean and handed to the supervisor for
  review/merge. The final MIN-59 commit SHA is reported in the handoff.
- **Ownership:** `desktop/src/engine_backend.rs`,
  `crates/proxybot-engine/src/gateway/wireguard_daemon.rs`, targeted Rust tests
  and this MIN-55 report (plus MIN-59 evidence when added). No cmux LAN/guide
  files, `desktop/src/app.rs`/`components.rs`, stable signing, package scripts
  or release workflow changes.

## 1. Root cause (confirmed from Preview 4 acceptance)

Desktop resolves its profile as `PB2_DATA_DIR` → `PROXYBOT_DATA_DIR` → engine
platform data directory and passes that resolved directory to
`EngineBackendOptions`/`gateway_control_provider`. Starting WireGuard only set
`WireGuardOptions.state_path` to `<resolved-profile>/wireguard/peers.json`.
The sidecar daemon in `crates/proxybot-engine/src/gateway/wireguard_daemon.rs`
still derived its `wireguard-daemon/state.json`, daemon log and
`gateway-handoff.json` from the sidecar's own `platform::data_dir()`
(`PROXYBOT_DATA_DIR` or the default `~/Library/Application Support/ProxyBot`).

When only `PB2_DATA_DIR=<temp profile>` was set, the bundled daemon therefore
started and listened, but wrote state/handoff to the default profile while
Desktop queried the temp profile, producing `health=stopped`/source none. The
same mismatch affected stop ownership lookup and could control the wrong
profile.

## 2. MIN-58 production fix

### Engine daemon API (`crates/proxybot-engine/src/gateway/wireguard_daemon.rs`)

- Added explicit per-profile path helpers:
  - `state_dir_for(profile) = <profile>/wireguard-daemon`
  - `handoff_file_for(profile) = <profile>/gateway-handoff.json`
- Added explicit profile APIs:
  - `start_detached_in_profile(..., profile_data_dir)` — state dir/log and
    child `PROXYBOT_DATA_DIR` + `PROXYBOT_HANDOFF_KEY_FILE` are explicitly set
    from the caller-resolved profile; it never uses ambient default paths.
  - `stop_detached_in_profile(profile_data_dir)` — only reads/signals the state
    file inside that profile's `wireguard-daemon/` directory.
  - `is_running_in_profile` and `status_if_present_in_profile` — profile-scoped
    read/status helpers.
- Kept legacy `start_detached`/`stop_detached`/`is_running`/
  `status_if_present`/`daemon_command` behavior for the Lite CLI: they still
  use the sidecar's platform data directory and do not inject extra env.
- The daemon child still runs the existing `run_daemon` implementation and
  existing ownership checks (canonical `ps` command + start time are unchanged),
  private 0700/0600 permissions, sanitized state and no secret logging.
- No minimal CLI source/argument change was needed; the Desktop host explicitly
  passes the profile through the child environment for the same single source
  of truth.

### Desktop provider (`desktop/src/engine_backend.rs`)

- Added `wireguard_options_for_profile(data_dir)` so the peer state path is
  rooted at the Desktop-resolved profile.
- WireGuard Start now calls `start_detached_in_profile(..., &data_dir)`; Stop
  calls `stop_detached_in_profile(&data_dir)`.
- Desktop Gateway status already queries
  `gateway::ui::current_status(&gateway_dir)` → `web_state(data_dir)`; with the
  daemon state now written to that same resolved directory, the UI converges
  to the real running/stopped state.
- Handoff key path is explicitly `<resolved-profile>/gateway-handoff.json` in
  the daemon child, matching its state/cleanup directory; a parent
  `PROXYBOT_HANDOFF_KEY_FILE` cannot redirect it.
- The engine's host-wide backend lease remains authoritative: a second profile
  cannot silently start a second active transport; its real typed lease
  conflict is propagated, and its Stop only sees its own state directory (no
  cross-profile signal/delete).

## 3. Targeted Rust tests

Added in `wireguard_daemon.rs`:

1. `explicit_profile_daemon_command_propagates_paths_and_keeps_legacy_command_unchanged`
   — verifies explicit profile env (`PROXYBOT_DATA_DIR`,
   `PROXYBOT_HANDOFF_KEY_FILE`), profile state/handoff path helpers and that
   the legacy `daemon_command` does not inject those env overrides.
2. `profile_stop_and_status_are_confined_and_never_signal_other_profiles` —
   creates independent A/B state records, verifies each status read sees only
   its own state, and verifies stopping B leaves A's record and a foreign live
   `sleep` PID untouched; stopping A never signals the foreign PID either.
3. `start_in_profile_without_peer_state_fails_before_creating_profile_state_or_handoff`
   — no peer state returns the real preflight error before creating
   `wireguard-daemon/` or `gateway-handoff.json`.

Added in `desktop/src/engine_backend.rs`:

4. `wireguard_options_use_the_resolved_profile_state_path` — confirms the
   Desktop peer state path follows the resolved profile, not an ambient
   default.

Raw verification on the final working tree:

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine`:
  lib unit tests **186 total: 180 passed, 0 failed, 6 ignored**; integration
  and contract targets all passed, 0 failed (including one existing ignored
  test). Targeted
  `gateway::wireguard_daemon::tests` **11 passed, 0 failed**.
- `cargo test --locked --manifest-path desktop/Cargo.toml`: **50 bin tests +
  4 d5_model_harness tests passed, 0 failed**.
- `cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-engine
  --all-targets -- -D warnings`: PASS.
- `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings`:
  PASS.
- `cargo fmt --manifest-path crates/Cargo.toml -- --check` and desktop fmt
  check: PASS.
- `cargo check --locked --target aarch64-apple-darwin --manifest-path
  minimal/Cargo.toml`: PASS.

Raw logs are retained in `docs/status/evidence/min55/` (`min58-engine-tests.txt`,
`min58-desktop-tests.txt`, clippy/fmt/minimal logs and release build log).

## 4. MIN-59 independent verification

**PASS** with the real arm64 packaged App on the MIN-58 code
(`02871b61ee87c913bd83b25edbbe8c5b4d83970a`), using the current
`desktop/scripts/min55-wg-profile-gate.py` and the real
inventory/packager/verify/community policy with **no fake ad-hoc mode**.
Directed verification completed inside the 45-minute timebox.

- **Real package:** evidence-only tag string `desktop-v0.0.1-preview.5` (no tag
  or Release created); archive `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`,
  29,171,361 bytes, SHA-256
  `a8f784ed09be5aa59b31368ff20eda1651643ba29fed4e27d98c507cd7e5ab42`;
  bundled sidecar SHA-256
  `de7cee0714c50ca2ac9b1db798d02d6082c3e7ac6a117b658a3c6fa25ab9c1fe`.
  Packager verify, community policy and `codesign --verify --deep --strict`
  PASS; production signing remains ad-hoc/unsigned/not notarized.
- **A only `PB2_DATA_DIR=A` (`PROXYBOT_DATA_DIR` absent):** real
  LaunchServices/Rune clicks return `started: instance=wg-… launchd=false`;
  UI tree converges to `WireGuard (Release Candidate, opt-in) · health=running ·
  source=wireguard_daemon · endpoint=UDP 0.0.0.0:51820 · block_quic=false`,
  with `peer MIN-55 A Peer` and timeline `Instance wg-… started`. The daemon
  state pid/instance/listen endpoint/peer count match the real process and
  UDP 51820 listener; `ps` shows the bundled App sidecar command with A's
  `--state <profile-A>/wireguard/peers.json`. A's `wireguard-daemon/state.json`,
  `daemon.log` and `gateway-handoff.json` exist with private 0700/0600 modes;
  default profile and B WireGuard metadata have no new state/handoff/key.
- **B while A is running:** a real B App (only `PB2_DATA_DIR=B`, with B's own
  peer) reports its own `health=stopped · source=none` and no peer rows. B Stop
  returns `stopped: already_stopped=true stale_recovery=false`, leaves A's pid,
  UDP listener, state and handoff intact. B Start returns the real host-wide
  lease conflict (no fabricated outcome, no second daemon, A/B state unchanged
  apart from no B state/handoff). This is the intended single-active-transport
  behavior, not a mis-stop.
- **A stop/cleanup:** `stopped: already_stopped=false stale_recovery=false`;
  daemon pid exits, A `wireguard-daemon/state.json` and
  `gateway-handoff.json` are removed, UDP 51820 is bindable again, profile lock
  and loopback ports are released after App exit; a fresh A App shows
  `health=stopped · source=none`; a repeated Stop returns
  `already_stopped=true` and leaves no state/handoff.
- **Dual env priority:** App launched with `PB2_DATA_DIR=A` and
  `PROXYBOT_DATA_DIR=B` resolves A, writes daemon state/handoff/peer state only
  in A, and the real daemon command uses A's peer state; B has no
  `wireguard-daemon`/handoff state. Stop with the same dual env cleans A and
  leaves B metadata unchanged.
- **Default profile:** metadata-only snapshot (names/size/mtime/mode of
  WireGuard state/handoff/peers paths, never file contents) is identical before
  and after the matrix. Real default-profile start/stop was deliberately **not**
  executed (no fake HOME, no user default-profile modification) and is recorded
  as **UNKNOWN**; legacy default APIs are unchanged and unit-tested.
- **MIN-53 regression:** existing
  `desktop/scripts/min53-gateway-sidecar-gate.py` on the same MIN-58 release
  binaries PASS (`MIN53_GATEWAY_SIDECAR_GATE: PASS`), preserving its
  sidecar/no-env/WireGuard/SingBox assertions.

Evidence: `docs/status/evidence/min55/` contains the
`real-package-evidence.json`, `summary.txt`, nine LaunchServices scenario
directories (Rune scripts, screenshots, sanitized trees/status, gateway
elements and launch-services records), MIN-58 raw test/clippy/fmt/minimal/build
logs, MIN-59 gate run and MIN-53 regression logs plus `MANIFEST.sha256`.
Temporary profiles (including WireGuard private state/handoff keys) were never
copied into evidence and were removed; no MIN-59 daemon/app remains. The
separate pre-existing `/Applications/ProxyBot.app` process was not touched.

**Known observation (not fixed in MIN-59):** the B lease-conflict error toast
at 920x720 overflows horizontally (`treeWarnings` records 505/552pt), while
the full typed conflict is present in `launch-status.json`/`launch-tree.json`.
This does not affect the profile isolation or no-mis-stop result; a UI wording/
wrap change would belong to a separate bounded UI task.

**Disk/ENOSPC note:** an earlier interrupted attempt to print the large UI
source diff hit ENOSPC while writing tool output. The cause was the 7.1G
debug/build cache under our `/private/tmp/min53-target` (disk reached 100%);
the debug cache was removed, the release binaries were retained, and the
proof above ran with bounded logs on the recovered 12–15GiB free space. No code
or test failure caused the interruption.

## 5. Non-claims / remaining coverage

- Real default-profile start/stop remains **UNKNOWN** (not executed to avoid
  touching the user's real default profile; metadata snapshot unchanged, no
  fake HOME used). Legacy default CLI/API behavior is unchanged and
  unit-tested.
- B lease-conflict toast horizontal overflow is recorded as a UX observation;
  no MIN-59 production/UI code change was made for it.
- No root/TUN/pf, SingBox end-to-end, physical device, Developer ID signing,
  notarization, Gatekeeper, stable/GA or release claim is made.
- No main/push/Linear/tag/Release change; no existing tag moved; no package or
  workflow change in MIN-58/MIN-59 (MIN-59 adds only the verification script,
  evidence and this report update).
