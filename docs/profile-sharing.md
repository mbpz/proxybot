# Shared Lite / Desktop product profile and CA (MIN-92)

ProxyBot Lite (`proxybot`) and ProxyBot Desktop (Rune shell) are two front-ends
of one product data plane. With default settings they use the **same official
product profile** and therefore the same root CA, history SQLite database,
rules, passthrough list, devices and Gateway/WireGuard state.

## Canonical default profile

| Platform | Default shared profile directory |
| --- | --- |
| macOS | `~/Library/Application Support/ProxyBot` |
| Windows | `%LOCALAPPDATA%\ProxyBot` |

The path is resolved by `proxybot_engine::platform::data_dir()`. Neither client
has a separate product default. A phone that trusted `ProxyBot Local CA` once
continues to trust the same CA when the user stops one client and starts the
other; neither client regenerates or copies the CA.

### Explicitly isolated profiles (tests / development)

Explicit overrides continue to select an isolated profile and are intentionally
not the shared product profile:

- Lite: `proxybot start --data-dir <dir>` or `PROXYBOT_DATA_DIR=<dir>`.
- Desktop: `PB2_DATA_DIR=<dir>` (takes precedence over
  `PROXYBOT_DATA_DIR=<dir>`).

Automated tests and CI gates must pass a temporary directory and reserved
ports; they must not use the real user profile. Lists of the isolated entry
points are in `minimal/tests/min39_profile.rs`,
`minimal/tests/min92_shared_profile.rs`, `crates/proxybot-engine/tests/`,
`desktop/src/tests.rs` and the Desktop gate scripts (`PB2_DATA_DIR=<tmp>`).
The profile protocol details are in
[profile-lease-protocol.md](profile-lease-protocol.md).

## What is shared

Inside the profile directory both clients read and write the same files while
one of them owns the profile:

| Path | Shared meaning |
| --- | --- |
| `ca.pem`, `ca.key` | One local root CA. `ca.key` stays `0600` on Unix and is never copied between profiles or exposed in discovery/UI/diagnostics. |
| `history.sqlite` | One SQLite history/database negotiated through the shared schema generation contract. |
| `rules/apps.yaml` | Canonical shared classification rules for both clients (Lite Web/CLI and Desktop). |
| `rules/passthrough.txt` | Shared passthrough host suffix list. |
| `wireguard/`, Gateway state | Shared profile-local Gateway/WireGuard state. |
| `profile.lock` | Stable OS advisory lock file (never unlinked while in use). |
| `profile.json` | Atomically published, non-sensitive discovery metadata for the current owner. |

### Rules filename migration

Lite has always used `rules/apps.yaml`; an earlier Desktop shell used
`rules/rules.yaml` inside isolated Desktop profiles. Both clients now use the
canonical shared `rules/apps.yaml`. When a profile has only the legacy
`rules/rules.yaml`, startup renames that non-secret file to `rules/apps.yaml`
and reports a notice. If both files exist, `rules/apps.yaml` stays active and
the legacy file is left untouched and reported for manual merge/removal; rules
are never silently merged or overwritten.

## Ownership and concurrency policy

**Policy chosen for this delivery: exclusive single-writer ownership; no
simultaneous read-only attach and no automatic ownership takeover.**

- The OS advisory lock on `profile.lock` is the sole ownership authority.
  Lite and Desktop both acquire it before port probes, SQLite open/migration,
  CA generation/loading, rules/passthrough writes, listener binding or
  discovery publication.
- If one client is already running, the second client (Lite or Desktop) fails
  with a typed `ProfileError::Busy` before any profile/DB/CA/listener side
  effect. It does not open SQLite read-only, steal ports, kill the owner or
  transfer ownership automatically. This prevents two SQLite writers and
  conflicting CA generation.
- Validated discovery tells the refused client which client owns the profile
  (`lite` or `desktop`), its version/PID/instance id, and the public CA
  SHA-256 fingerprint. Lite owner discovery also reports its loopback Web UI
  URL. Desktop, which has no local Web UI listener, publishes `web: 0`,
  `ui_url: ""` and does not advertise a fake UI URL.
- Switching clients is sequential: stop the current owner (clean shutdown
  removes `profile.json` and drops the lock; a crash releases the OS lock and
  leaves stale discovery that the next owner validates and replaces), then
  start the other client on the same profile. Desktop's Reconnect action
  retries the same configured profile after the owner exits; it never silently
  switches profiles or falls back to a mock.
- Same-user processes that ignore OS locks are outside this safety boundary;
  network filesystems with unreliable advisory locking are unsupported.

## Discovery metadata v2

`profile.json` remains a strict, non-sensitive, atomically published document.
Version 2 adds:

- `client`: `lite` or `desktop`.
- `ca_fingerprint_sha256`: SHA-256 of the DER-encoded public `ca.pem`
  certificate (public material only; never `ca.key`), so the other client can
  verify it will use the same CA.

Version 2 permits `ports.web = 0` with an empty `ui_url` for Desktop (no Web
UI listener); `ports.ca = 0` is allowed when no public CA page listener is
bound. `proxy` and `transparent` ports remain non-zero. Readers still accept
version 1 metadata for busy-owner diagnostics (v1 was published only by Lite
and defaults to `client: lite`, no CA fingerprint).

Older binaries that predate v2 reject the newer document as invalid discovery
and never trust or echo its fields; they still fail Busy because the OS lock is
authoritative. They cannot retroactively enforce schema negotiation; see the
downgrade caveat in [profile-lease-protocol.md](profile-lease-protocol.md).

## First-run and sequential-switch semantics

1. Fresh install: whichever client starts first creates the shared profile
   (`ca.pem`/`ca.key`, `history.sqlite`, `rules/apps.yaml`, etc.) and publishes
   discovery with its client id and public CA fingerprint.
2. The other client starts on the same default directory; it validates the
   same profile/CA (same certificate fingerprint) and opens the same schema,
   history and rules without copying `ca.key` or regenerating the CA.
3. Stop the owner, start the other client: same profile, same CA fingerprint,
   same history and rules. The phone keeps its single CA trust installation.
4. Concurrent start: exactly one owner wins; the loser is rejected non-zero
   with the occupied client's identity and no partial initialization.
5. Crash (`SIGKILL`/abnormal exit): the kernel releases the lock; the next
   start discards stale discovery after validation and reuses the same CA,
   history and rules.

Both Lite CLI and Desktop Setup report the active profile path and the public
CA SHA-256 fingerprint (Lite prints `CA SHA-256` on `start`; Desktop shows
`profile path=... · CA SHA-256=...` in Setup).

## Schema compatibility and upgrade migration

The existing schema generation contract (`proxybot_schema_meta` with
`generation` / `min_reader` / `max_writer`, transactional forward migration
and pre-write rejection) is unchanged and shared across both clients. A newer
incompatible schema is rejected before any write, CA creation, listener bind
or discovery publication; a failed legacy migration rolls back and preserves
existing rows/columns. See
[profile-lease-protocol.md](profile-lease-protocol.md) §4 for limits and
old-binary caveats.

## Legacy / old independent profiles

Old isolated profiles are **not** imported, merged or trusted automatically:

- Explicit directories selected with `--data-dir`, `PROXYBOT_DATA_DIR` or
  `PB2_DATA_DIR` remain isolated and keep working; the product default does
  not merge them.
- Retired historical profile locations (`~/.proxybot`,
  `~/Library/Application Support/com.proxybot.app` on macOS,
  `%APPDATA%\com.proxybot.app` on Windows) are only inspected for existing
  ProxyBot data. If found, startup emits an honest non-destructive warning
  (Lite stderr, Desktop Setup profile notice): the active profile remains the
  canonical shared one, the old directory is untouched, and its CA is neither
  copied nor trusted.
- `ca.key` is never copied between profiles. Therefore silent promotion of an
  old independent profile into the shared default is intentionally unsupported;
  to use old data explicitly, select that directory as an isolated profile
  (for example Lite `--data-dir <legacy>`, Desktop `PB2_DATA_DIR=<legacy>`), or
  move/back up the profile manually after stopping both clients and review the
  CA trust implications yourself. No automatic migration code performs this.
- A profile created by old Desktop with `rules/rules.yaml` is handled by the
  non-secret rename/ignore policy above.

## Uninstall / cleanup retention

- **Lite** `proxybot uninstall` keeps the shared profile, CA files and trusted
  CA by default. `--purge`/`--yes` is the explicit user choice to delete
  product data and matching trusted CA entries. With this change, `--purge`
  first verifies the OS profile lease is free: if Lite or Desktop is still
  running (including a Desktop-owned profile), purge fails with the owner's
  identity and removes nothing.
- **Desktop** Preview uninstall (`desktop/scripts/d6j-preview-install.py
  uninstall`) removes only `ProxyBot.app`; it never touches the profile, CA,
  capture data or sibling files (covered by the existing D6-J gate).
- Removing the app binary on either side never deletes the other client's
  needed shared profile. Deleting product data remains an explicit user action
  after stopping both clients.

## Automated verification map

- Engine: `crates/proxybot-engine/src/profile.rs` (v2 discovery, Desktop owner,
  busy client display), `runtime/ca.rs` (public certificate fingerprint),
  `rules.rs` (legacy `rules.yaml` rename/ignore), `platform.rs` (non-destructive
  legacy warning), and
  `crates/proxybot-engine/tests/min92_shared_profile.rs` (sequential
  Lite/Desktop-like owners share CA/history/rules; legacy DB migration shared
  across owners; incompatible schema rejected before writes).
- Lite: `minimal/tests/min92_shared_profile.rs` spawns the real `proxybot`
  binary for v2 discovery/CA fingerprint reporting, crash recovery/restart
  reuse, Desktop-owner busy rejection with no side effects, and the honest
  default-profile warning for a legacy directory. Existing
  `minimal/tests/min39_profile.rs` covers concurrent launches, SIGKILL/graceful
  restart, occupied ports, corrupt/symlink discovery and incompatible schema.
- Desktop: `desktop/src/tests.rs` covers publishing Desktop v2 discovery,
  sharing a Lite-created CA/history/rules profile, sequential switch back,
  Lite-owner busy identity/UI URL, and legacy rules migration/Setup notices.
  The existing Desktop D6-J gate verifies uninstall preserves profile data.
- Commands must remain debug/unit/check/fmt/clippy only; release packaging and
  tagging stay CI-only.
