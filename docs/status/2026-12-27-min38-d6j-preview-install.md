# MIN-38 D6-J — Preview unsigned arm64 .app install / uninstall / LaunchServices verification

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d6j-preview-install` at
  `.agents/worktrees/claude-pb2-d6j-preview-install`
- **Base:** `main@abd2c5197562303ab98c55ffba0d41aefd37db02` (D6-F/D6-H accepted).
- **Status:** **D6-J installer/uninstaller and local LaunchServices validation
  implemented, independently verified and merged into `main` at `eb23e7d`.
  NOT A RELEASE / MIN-38 NOT DONE.**
  No Developer ID signing, hardened runtime, notarization, stapling, Gatekeeper,
  clean external Mac installation, Windows runtime or release publication is
  claimed.
- **Isolation:** only new scripts (`desktop/scripts/d6j-preview-install.py`,
  `desktop/scripts/d6j-preview-install-gate.py`), this report and
  `docs/status/evidence/min38/d6j/` were added (plus parent evidence MANIFEST
  line). No change to `desktop_release_inventory.py`, D6-F provenance/license
  evidence, `desktop_release_package.py`, `desktop/assets/**`, `desktop/src/**`,
  `desktop/tests/**`, `minimal/`, or D5/D4 source/evidence; the implementation
  made no main/push/Linear/tag/Release change; the supervisor merged the
  reviewed installer verification.

## 1. Installer behavior

`desktop/scripts/d6j-preview-install.py` (`verify` / `install` / `uninstall`):

- **No sudo / no subprocess**: pure Python standard library; no
  `subprocess`, `os.system`, sudo, network or data-directory argument. It operates
  only on the user-specified applications directory and creates it without
  privilege escalation.
- **Artifact verification before install** (`verify_artifact`): requires the
  verified unsigned Preview artifact directory (archive + `.sha256` sidecar +
  `release-manifest.json` + `ProxyBot.app` produced by the current packager);
  validates Preview tag format/channel/preview number, internal tag/version/
  commit/source mapping, unsigned-preview-not-notarized signing flags,
  Windows compile-boundary entry, bundle identity (`ProxyBot.app`,
  `com.proxybot.desktop`, `ProxyBot`, version), archive name/sidecar/manifest
  SHA-256 and bytes, complete manifest file set + per-file bytes/SHA-256 after
  tar extraction (regular files only, no traversal/symlinks/extra/missing files),
  top-level/Resources license-notice-inventory-SBOM copy consistency, Info.plist
  identity/version/icon fields, real ICNS magic/length, ad-hoc arm64 Mach-O
  executable header, and `RELEASE-STATUS.txt` unsigned markers.
  Supports optional `--expected-tag`, `--expected-version`,
  `--expected-sha256` assertions.
- **Atomic install/repair**: verifies the artifact into a hidden same-filesystem
  staging directory under the applications directory, validates the staged
  bundle, then uses `os.rename` for same-directory atomic swaps. Same-version
  existing valid `ProxyBot.app` is replaced as an idempotent atomic repair;
  a corrupt/partial same-version bundle (valid Info.plist identity) is repaired.
- **Conflict/illegal-overwrite protection**: refuses symlink targets,
  non-directory targets, non-ProxyBot directories (missing/wrong Info.plist),
  wrong bundle ID/executable, and different-version existing apps by default.
  A valid existing different-version target is refused unless explicit
  `--allow-upgrade` is supplied with a verified strictly newer artifact.
- **Rollback**: moves an existing target to a same-directory hidden backup,
  renames staged app into place, independently re-verifies the installed bundle
  file set/hashes against the manifest and identity; on any swap/verification
  failure removes a partial/new target, restores the previous bundle via atomic
  rename and cleans staging/backup. No hidden staging/backup remains on
  success or failure.
- **Uninstall**: validates that `<applications-dir>/ProxyBot.app` is a real
  directory (not symlink) with `ProxyBot`/`com.proxybot.desktop` Info.plist,
  then removes only that `.app` tree. Missing app is idempotent
  `already-absent`; symlink/non-ProxyBot targets are refused. There is no
  profile/CA/capture-data argument and no code touches user data paths.

## 2. Real unsigned arm64 artifact and evidence result

- **Real arm64 binary:** fresh temporary `CARGO_TARGET_DIR` build
  (`cargo build --release --locked --target aarch64-apple-darwin --manifest-path
  desktop/Cargo.toml`), native macOS 27.3.1 arm64/Homebrew Rust 1.100.1, 1m57s,
  exit 0:
  - SHA-256 `066a1953b3d79bb85b9fcc39f03cc2509af7e810023d7a9a939a94661737dd3d`
  - 58,409,696 bytes; `file`: Mach-O 64-bit executable arm64; thin
    `MH_MAGIC_64`/`ARM64`/`MH_EXECUTE`.
- **Verified unsigned Preview artifact (temp dir, not committed):** current
  packager `package` + `verify` PASS; tag `desktop-v0.0.1-preview.1`, version
  `0.0.1`, recorded commit `abd2c5197562303ab98c55ffba0d41aefd37db02`, archive
  `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`, **24,384,885 bytes**,
  **SHA-256 `34649009c0e35bc7894568e3106c89c119d0cd63f28af19a9cafbd65110b9044`**;
  manifest 431 files; icon hash matches D6-H (`5ef92a67...`); signing status
  `unsigned-preview-not-notarized` (`unsigned=true`).
- **Inventory context (read-only, current main D6-F):** 307 lock packages,
  306 traceable, **1 UNKNOWN (`rune-a11y@0.0.1`)**; 7 pinned provenance entries
  verified with 0 errors; `clear_for_release=false`. The gate did **not** use
  `--require-clear` and did not publish; local verification only. No inventory/
  provenance/license evidence was modified.
- **Installer verification/install:** `verify` PASS; fresh install action
  `installed` into a temporary user applications directory; installed tree hash
  equals verified artifact source tree hash
  `2e246755aa101748538745ef2ba79ee689341098333ebef62502431002203706`;
  no hidden leftovers; `sudoUsed=false`, `profileDataTouched=false`.
- **Same-version idempotent repair:** second install action `repaired` with
  identical tree hash and no leftovers; overwriting installed `ProxyBot.icns`
  with corrupt bytes then reinstalling action `repaired` restored the exact
  verified tree hash and left no leftovers.
- **LaunchServices real launch/exit:** installed app was launched from the
  temporary applications directory via LaunchServices
  `open -W -n -a <installed ProxyBot.app> --env ... --args --snap ... --tree ...
  --at 0.8 --settle` (`open -n -a` / `open -na` semantics, `-W` waits for exit;
  `--env` injects temporary `PB2_DATA_DIR`/loopback ports; no host profile env).
  Result: open return code 0; valid `launch.png`; tree no warnings and Traffic
  ready; status `backend=proxybot-engine`, `backend_error_kind=null`,
  `phase=stopped`, `bridge_joined=true`, `tasks_stopped=true`,
  `bridge_closed=true`, `quit_cleanup_count=1`, `tasks_started=1`,
  `route=traffic`, `setup_ms=20`, `first_poll_ms=36`, window 920x720; temp
  profile contained `ca.key`, `ca.pem`, `history.sqlite`, `profile.lock`,
  `rules` (discovery not published); profile lock released after exit and both
  loopback ports re-bindable; installed app tree unchanged after launch. This is
  a **local temp LaunchServices launch**, not a clean external Mac install or
  Gatekeeper acceptance.
- **Uninstall:** removed only `<apps>/ProxyBot.app`; all profile/CA/capture
  files (real `ca.key`/`ca.pem`/`history.sqlite`/`profile.lock`/rules plus
  sentinel `captures/body.bin`, `rules/custom.json`, `user-note.txt`) were
  byte-for-byte identical before/after (recorded by name/bytes/SHA-256 only; no
  CA/private/capture contents committed); sibling `unrelated.txt` and
  `Other.app/Contents/keep.txt` unchanged; second uninstall returned
  `already-absent` idempotently; no hidden leftovers.
- **Rollback:** simulated atomic swap rename failure and simulated post-swap
  verification failure each restored the previous valid bundle tree hash
  `2e246755...` with no hidden staging/backup leftovers.

## 3. Negative coverage

All rejected with rc 1, explicit `D6J_INSTALL_BLOCKED:` diagnostics, no
staging/backup leftovers, and existing installed target trees preserved:

- archive byte corruption / sidecar+manifest checksum mismatch;
- `--expected-sha256` mismatch on valid artifact;
- wrong expected tag (`desktop-v0.0.1-preview.99`);
- wrong expected version (`9.9.9`) and internally inconsistent manifest version;
- manifest wrong bundle identity (`com.example.wrong`);
- illegal overwrite: target symlink, non-ProxyBot directory without Info.plist,
  existing directory with wrong bundle ID;
- conflict protection: existing different-version ProxyBot.app refused by
  default. **Note:** this existing target was a copy of the valid app with
  Info.plist version edited to `9.9.9` solely as a rejection fixture—it was not
  a second-version artifact and no upgrade was claimed;
- uninstall protection: symlink target and non-ProxyBot bundle refused and
  preserved.

## 4. Cross-version upgrade boundary (framework tested / real upgrade UNTESTED)

The installer implements an explicit `--allow-upgrade` path that requires both
a valid existing ProxyBot.app and a real, fully verified artifact whose version
is strictly newer (semver) before applying the same atomic backup/swap/rollback
discipline. **Only one real version artifact exists (`0.0.1` from the current
locked project); no fake/fabricated second-version artifact was created or used
to impersonate an upgrade.** Therefore default conflict protection is tested,
but **real cross-version upgrade remains UNTESTED** and is listed as BLOCKED/
not claimed in `blockers.txt`.

## 5. Blockers and non-claims

- **BLOCKED/not claimed:** real cross-version upgrade (no real second version
  artifact); Developer ID signing/hardened runtime/notarization/stapling/
  Gatekeeper (ad-hoc linker signature may exist; no signing claim); clean
  external Mac install/launch/upgrade/uninstall; Windows runtime/Preview/
  signing; physical device WireGuard onboarding; real privileged Gateway
  start/stop; release tag/Release/GA/publication.
- **License boundary:** current main has `rune-a11y@0.0.1` as the only UNKNOWN
  (`clear_for_release=false`); `--require-clear`/Preview publication remain
  fail-closed. This task is an engineering verification, not legal advice.
- **Data boundary:** uninstall has no default or option to remove user profile,
  CA or capture data; test proves preservation.

## 6. Reproduction and evidence

```sh
# Real arm64 build into a temporary target (never formal artifacts):
CARGO_TARGET_DIR=<temp-target> cargo build --release --locked \
  --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml

# Full gate (creates a temp artifact, installs/uninstalls in temp dirs, open -na launch):
python3 desktop/scripts/d6j-preview-install-gate.py \
  --binary <temp-target>/aarch64-apple-darwin/release/proxybot-desktop-spike \
  --commit abd2c5197562303ab98c55ffba0d41aefd37db02 \
  --output-dir docs/status/evidence/min38/d6j

# Direct CLI:
python3 desktop/scripts/d6j-preview-install.py verify --artifact-dir <artifact-dir>
python3 desktop/scripts/d6j-preview-install.py install --artifact-dir <artifact-dir> \
  --applications-dir <temp-applications-dir>
python3 desktop/scripts/d6j-preview-install.py uninstall --applications-dir <temp-applications-dir>
```

- Evidence: `docs/status/evidence/min38/d6j/` (44 listed files + `MANIFEST.sha256`;
  gate-generated and hash-verified; no host absolute paths; no profile/CA/capture
  contents, binary, archive or signing receipt committed).
- Parent `docs/status/evidence/min38/MANIFEST.sha256` updated with
  `d6j/MANIFEST.sha256` and verified.
- Final commit SHA is reported in the handoff; worktree is clean after commit.
