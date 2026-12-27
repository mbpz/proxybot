# MIN-53 — Bundled Gateway CLI sidecar for packaged Desktop

- **Task:** MIN-53 (Linear issue assigned to DeepSeek Harness).
- **Branch / worktree:** `dsh/min53-gateway-host` at
  `.agents/worktrees/dsh-min53-gateway-host`.
- **Base:** clean `main@13a4f9ce8cebbaaec56de245d24c3c4b703db7e8`.
- **Status:** **independently reviewed and merged into `main` at `3d13717`.**
  The supervisor reran the combined Desktop release contract (`PASS=34`) and
  verified all 44 evidence-manifest entries. No Preview.4 tag or Release was
  created by this task; publication is a separate step.
- **Ownership:** `desktop/src/engine_backend.rs`,
  `desktop/src/d5_runtime_tests.rs`, `.github/scripts/desktop_release_package.py`,
  `.github/scripts/desktop_community_release_policy.py`, the community/release
  contract test, `.github/workflows/desktop-preview-release.yml`, Desktop
  release docs/checklist, the MIN-53 gate script and MIN-53 report/evidence.
  No change to `desktop/src/app.rs`, `components.rs` or other MIN-54 UI guide
  files; no change to D6-K stable signing scripts/workflow, `desktop/src/**`
  UI except the two owned runtime/test files, Lite source/package scripts, or
  any existing D6-L evidence/parent manifest.

## 1. Root cause and fix

The published `desktop-v0.0.1-preview.3` App contained no injected minimal CLI
sidecar and Finder launches had no `PROXYBOT_GATEWAY_HOST_PROGRAM`. The desktop
`gateway_control_provider` only read that environment variable, so all four
Gateway buttons failed with
`storage_error: unsupported by core: gateway_control: gateway host program is not configured`.
The existing D5 runtime test only covered that development no-config error.

MIN-53 makes the preview bundle self-contained:

1. **Build:** `.github/workflows/desktop-preview-release.yml` builds the arm64
   minimal CLI (`minimal/Cargo.toml`, target `aarch64-apple-darwin`,
   `--target-dir desktop/target`) and passes
   `desktop/target/aarch64-apple-darwin/release/proxybot` to the packager.
   The single secret-free fetch step now prefetches both desktop and minimal
   locked manifests; the cargo cache key covers `desktop/Cargo.lock` and
   `minimal/Cargo.lock` while retaining the existing restore prefix.
2. **Bundle:** `.github/scripts/desktop_release_package.py` requires the
   explicit arm64 sidecar for production packaging and embeds it at
   `ProxyBot.app/Contents/Resources/bin/proxybot`. The deterministic tar keeps
   mode `0755`. `release-manifest.json` records
   `bundle.gatewayHostProgram = {path, kind="bundled-lite-cli-sidecar", bytes,
   sha256, executable=true}` and the sidecar is in `files`. Ad-hoc bundle
   signing runs after the sidecar copy; `codesign --verify --deep --strict`
   covers it. A tampered sidecar fails verification (recorded rc 1).
   Production packing without `--gateway-host-program` fails; the synthetic
   fixture is allowed only when the existing contract-test fake mode
   (`D6H_ALLOW_FAKE_ADHOC=1`) is explicitly set, which the Preview workflow
   never sets.
3. **Community policy:** `.github/scripts/desktop_community_release_policy.py`
   independently verifies the sidecar manifest path/kind/bytes/SHA-256/
   executable, the manifest `files` record, tar executable mode, app bytes/hash
   and arm64 Mach-O header. Missing, non-executable, x86_64, hash/bytes/
   wrong-kind/metadata/files-record and production-fixture cases fail closed.
4. **Resolver:** `desktop/src/engine_backend.rs` resolves a usable explicit
   `PROXYBOT_GATEWAY_HOST_PROGRAM` first, otherwise
   `ProxyBot.app/Contents/Resources/bin/proxybot` derived from the current App
   executable's `Contents/MacOS/ProxyBot` location. "Usable" requires a regular
   executable file. Missing/invalid override falls back to a usable bundle
   sidecar; only a development build with neither returns the diagnostic typed
   `Unsupported` host-not-configured error, which names both the override and
   the bundled path. Actual command failures use `CoreError::Internal` with
   concise, user-facing guidance rather than the old "unsupported by core"
   wrapper.
5. **Gateway behavior:** WireGuard RC opt-in Start/Stop invoke the bundled CLI
   through the existing engine lease/daemon paths. SingBox Beta root/sing-box
   failures are mapped to concise actionable messages naming the root
   requirement, external sing-box configuration (`PROXYBOT_SINGBOX_PROGRAM`)
   and the required sudo CLI path context; they never claim a host program is
   missing or that SingBox works without root/external sing-box. The D5 runtime
   test now asserts the development diagnostic includes the override and
   bundled path; resolver/error mapping tests cover priority and invalid
   fallbacks.

## 2. Real packaged arm64 App evidence

The gate `desktop/scripts/min53-gateway-sidecar-gate.py` built a real unsigned
Preview artifact from arm64 release binaries into a temporary directory, ran
the real packager `verify` and community artifact policy with **no fake-ad-hoc
mode**, extracted/copied `ProxyBot.app` to a temporary Applications directory,
and launched it via LaunchServices `open -W -n -a` with a temporary profile.
`PROXYBOT_GATEWAY_HOST_PROGRAM` (and `PROXYBOT_SINGBOX_PROGRAM`/
`PROXYBOT_SINGBOX_BIN`/`D6H_ALLOW_FAKE_ADHOC`) were absent from the App launch
environment; only temporary profile/loopback isolation env was set. The Rune
`--script` clicked the real Gateway/Start/Stop/Confirm controls and waited for
typed outcomes/errors; screenshots/trees/status are committed.

- Artifact tag string (evidence only, **not created/published**):
  `desktop-v0.0.1-preview.4`; package recorded base commit
  `13a4f9ce8cebbaaec56de245d24c3c4b703db7e8`.
- Archive: `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`, 29,154,267
  bytes, SHA-256
  `ea1747e8e26184a1827d725c04360a2db6bd1055e98e079e7482f7257688e3a0`.
- Bundled sidecar: 10,126,912 bytes, SHA-256
  `76b6fe3fb1d9c639d741bbe4d438cb3488aba8067614150a5c2a346d2ff03655`,
  tar mode `0o755`, manifest kind `bundled-lite-cli-sidecar`, arm64 Mach-O.
- Signing: real credential-free ad-hoc bundle signature (`Identifier=
  com.proxybot.desktop`, `Signature=adhoc`, `TeamIdentifier=not set`);
  `codesign --verify --deep --strict` PASS rc 0; tampered sidecar rc 1. This is
  not Developer ID/notarization/Gatekeeper/Apple trust.

| Real App scenario | Observed result |
| --- | --- |
| WireGuard RC opt-in Start (no host env, peer initialized via bundled CLI in temp profile) | Real typed `started: instance=wg-… launchd=false`; daemon `health=running`, transport `wireguard`, 1 peer, listen `0.0.0.0:51820`; `ps` command uses `<bundled-sidecar> gateway wireguard-daemon` at the installed `ProxyBot.app/Contents/Resources/bin/proxybot` path, not an env override. |
| WireGuard Stop (second LaunchServices launch using same temp profile) | Real typed `stopped: already_stopped=false stale_recovery=false`; daemon pid no longer alive, `wireguard-daemon/state.json` absent, `gateway-handoff.json` absent, UDP port 51820 bindable again. |
| WireGuard Start without peer state (fresh temp profile) | Real error: `WireGuard peer state not initialized; add a peer in Setup (or run bundled CLI gateway peer add).` No fabricated outcome and no host-not-configured error. |
| SingBox Beta Start (non-root, external sing-box absent) | Real error: `SingBox root + sing-box: set PROXYBOT_SINGBOX_PROGRAM; sudo run bundled CLI gateway start.` No fabricated outcome, no host-not-configured error, no "unsupported by core"; no supervisor started. |
| App lifecycle each launch | `backend=proxybot-engine`, `backend_error_kind=null`, `phase=stopped`, `route=gateway`, bridge joined/closed, tasks stopped, `quit_cleanup_count=1`, profile lock released, loopback ports bindable after exit. |

**Detached-daemon note:** the WireGuard daemon is a detached process by design
(the engine's existing `start_detached` path). After the Start App exits, the
daemon remains alive and serving (recorded); the Stop App then stops it through
the bundled sidecar. The final evidence sequence leaves no daemon/app running,
no daemon state or handoff key, and the temporary profile (including WireGuard
private state) is removed and never copied into evidence. No real root/TUN/pf,
sing-box installation, root Start, physical device or clean external Mac
validation is claimed or performed.

## 3. Verification

- Full Desktop release contract: **`DESKTOP-RELEASE-CONTRACT RESULT: PASS=34`**
  (was 30; new pass lines cover explicit production sidecar requirement,
  contract-test fixture isolation, negative sidecar mutations and workflow
  minimal build/package/cache assertions).
- Rust: desktop bin tests **42 passed** + `d5_model_harness` **4 passed**;
  resolver/error mapping tests are included; `cargo fmt --check` PASS;
  `cargo clippy --manifest-path desktop/Cargo.toml --all-targets -- -D warnings`
  PASS; `cargo check --locked --target aarch64-apple-darwin --manifest-path
  minimal/Cargo.toml` PASS.
- Negative packager/policy contract cases: missing sidecar, non-executable,
  x86_64 sidecar, hash mismatch, bytes mismatch, wrong kind, missing metadata,
  files-record mismatch; production package without sidecar; production
  verify/policy reject the test fixture; existing stable/community negatives
  unchanged.
- Real gate command (reproducible from worktree; binaries built with the
  workflow-equivalent arm64 release commands):
  `python3 desktop/scripts/min53-gateway-sidecar-gate.py --desktop-binary
  <arm64 desktop release binary> --gateway-host-program <arm64 minimal CLI>
  --base-commit 13a4f9ce8cebbaaec56de245d24c3c4b703db7e8 --output-dir
  docs/status/evidence/min53`
- Evidence: `docs/status/evidence/min53/` — 45 files including
  `real-package-evidence.json`, per-scenario `launch-services.json`/tree/status/
  PNG/logs/Rune scripts, `summary.txt`, `contract-test.txt`, final
  `desktop-tests.txt`/`desktop-clippy.txt`/`desktop-fmt-check.txt`/
  `minimal-check.txt`, `gate-run.txt`, `test-summary.txt`, `environment.txt`,
  `scope.txt` and `MANIFEST.sha256`; **44 manifest entries verified OK**.

## 4. Blockers / non-claims

- No Developer ID signing, hardened runtime, notarization, stapler, Gatekeeper
  acceptance, App Store submission or Apple trust.
- No stable/GA release, no stable tag/artifact; stable and D6-K remain
  fail-closed and unchanged.
- No root TUN/pf/launchd or real SingBox Beta start/stop acceptance; no
  self-elevation; SingBox Beta requires root and external sing-box and is not
  claimed usable without them.
- No physical device, phone WireGuard interop, Windows Preview artifact,
  Windows runtime, clean external Mac or release publication.
- `desktop-v0.0.1-preview.4` is the published combined release containing
  MIN-53 and MIN-54. Historical `preview.3` predates the fix and still has no
  bundled sidecar. The agent task itself created no tag/Release; the supervisor
  built and published `preview.4` after review.
- No `rune-a11y` license-clearance change; the D6-L community policy remains
  notice-preserved (UNKNOWN retained), and no legal advice is claimed.

## 5. Ownership / file list

Modified: `.github/workflows/desktop-preview-release.yml`,
`.github/scripts/desktop_release_package.py`,
`.github/scripts/desktop_community_release_policy.py`,
`.github/scripts/test-desktop-release-contract.sh`,
`desktop/src/engine_backend.rs`, `desktop/src/d5_runtime_tests.rs`,
`desktop/README.md`, `docs/desktop-release-contract.md`,
`docs/desktop-release-notes.md`, `docs/release-checklist.md`.
Added: `desktop/scripts/min53-gateway-sidecar-gate.py`, this report and
`docs/status/evidence/min53/`. Existing `d6l/**`, parent MIN-38 evidence
manifest, D6-K/stable scripts, package/icon scripts, `minimal/**`, UI guide
files (`app.rs`, `components.rs`, etc.) are untouched.
