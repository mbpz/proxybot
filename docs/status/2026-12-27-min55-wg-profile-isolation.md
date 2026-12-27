# MIN-55 — WireGuard daemon profile isolation and packaged-App verification

- **Parent task:** MIN-55 (Linear).
- **Children:** MIN-58 production fix and MIN-59 independent verification.
- **Branch / worktree:** `dsh/min55-wg-profile` at
  `.agents/worktrees/dsh-min55-wg-profile`.
- **Base:** clean `main@aa06882ae030a4e8996b655e4acf01bb87cb9846`.
- **Status:** **MIN-58 production fix complete; MIN-59 verification pending in
  this report.** No direct main/push/Linear/tag/Release change; worktree is
  committed clean and handed to the supervisor for review/merge.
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
  targets all passed (7, 5, 1, 3, 7, 8, 2 plus contract targets). Targeted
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

Raw logs are retained in the MIN-59 evidence directory once the independent
verification pass is recorded below.

## 4. MIN-59 independent verification

**PENDING** in this MIN-58 commit. Required next pass (timebox ≤45 minutes):
real packaged arm64 App using only `PB2_DATA_DIR=A`, A/B/default isolation,
actual UI `running`→`stopped`, state/handoff/UDP/process cleanup, cross-profile
mis-stop negative and default regression or explicit UNKNOWN; preserve MIN-53
gate assertions and sanitize evidence.

## 5. Non-claims / remaining coverage

- No real default-profile destructive test was performed by MIN-58; default
  regression is a MIN-59 verification item (or must be marked UNKNOWN if it
  cannot be safely isolated).
- No root/TUN/pf, SingBox end-to-end, physical device, Developer ID signing,
  notarization, Gatekeeper, stable/GA or release claim is made.
- No main/push/Linear/tag/Release change; no existing tag moved; no package or
  workflow change in MIN-58.
