# MIN-38 D6-K — Credential-gated Desktop stable signing/notarization orchestrator

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d6k-stable-signing` at
  `.agents/worktrees/claude-pb2-d6k-stable-signing`
- **Base:** `main@99b83073752a95b4325dd6bc7f69769a1f29f513` (D6-J accepted).
- **Status:** **D6-K credential-gated orchestration implemented, independently
  reviewed, hardened in `42570a0`, and merged into `main` at `a78e147`.
  NOT A RELEASE / NOT DONE.** Real Apple
  credentials, Developer ID signing, notarytool, stapling, Gatekeeper and clean
  external Mac validation remain **BLOCKED / UNKNOWN** and were not executed.
  Agent work did not change main, push, Linear, tag or Release; the supervisor
  merged the reviewed commits later (see §8).
- **Review follow-up:** initial commit `d6256c3` was reviewed and returned;
  three review findings
  were fixed in a new independent commit (see §7). The parent
  `docs/status/evidence/min38/MANIFEST.sha256` was intentionally not modified
  in this follow-up (supervisor handles d6i/d6k adjacency at merge).
- **Isolation / ownership:** changed
  `.github/scripts/desktop_stable_sign.py` (new),
  `.github/scripts/desktop_stable_sign_test.py` (new),
  `.github/workflows/desktop-stable-release.yml`, and minimal stable-workflow
  assertions in `.github/scripts/test-desktop-release-contract.sh`, plus this
  report and `docs/status/evidence/min38/d6k/`. `desktop-signing-preflight.sh`
  was retained as the names/tools readiness gate (not relaxed; its existing
  preview/stable tests still pass). No change to
  `desktop_release_inventory.py`, provenance/license evidence,
  `desktop_release_package.py`, `desktop/src/**`, `desktop/tests/**`,
  `desktop/scripts/**`, `minimal/`, or D5/D4 source/evidence. No package
  manifest/receipt path sync was required; the existing packager's stable
  rejection remains intact and tested.

## 1. K1 — Fail-closed without credentials/tools/valid artifact

- `desktop_stable_sign.py sign` requires all six Apple credential env names
  (`DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64`,
  `DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD`,
  `DESKTOP_MACOS_KEYCHAIN_PASSWORD`, `DESKTOP_APPLE_NOTARY_KEY_ID`,
  `DESKTOP_APPLE_NOTARY_ISSUER_ID`,
  `DESKTOP_APPLE_NOTARY_KEY_P8_BASE64`; optional signing identity) and tools
  (`codesign`, `security`, `xcrun`, `spctl`, `ditto`, `python3`); missing names
  or tools fail before any signing/output is created. Names only are reported;
  values are never printed.
- Input validation rejects Preview tags (`desktop-vX.Y.Z-preview.N`), invalid
  tags/versions/commits, non-arm64/non-Mach-O binaries, staged bundle/Info.plist
  identity/version/icon mismatches, missing/tampered inventory/license bundle,
  invalid base64 credentials, and invalid signing identity (must be
  `Developer ID Application:`).
- The workflow has no `vars.` or JSON/evidence boolean bypass; the existing
  packager `stable-gate`/`package`/`verify` stable paths remain unconditionally
  fail-closed and their all-true/other-receipt rejection tests still pass.
- Final stable verification re-runs bundle/archive/tag/version/commit/checksum/
  icon/license checks and rejects unsigned Preview artifacts as stable.

## 2. K2 — Credential-gated real tool orchestration

`desktop_stable_sign.py sign` (invoked only in the dedicated signing workflow
step with step-level secrets):

- Creates a temporary keychain and secret files under a temporary directory;
  secret files are mode 0600; cleanup is in `finally` plus signal handlers
  (`security delete-keychain`, remove temp directory). No keychain/temp file is
  left on success or failure. Secrets are never printed or written to
  receipt/evidence/output; captured tool output is scanned for all secret
  values and any leak fails closed before the output is exposed.
- Identity is the provided `DESKTOP_MACOS_SIGNING_IDENTITY` (must be a
  `Developer ID Application:` identity) or discovered from the temporary
  keychain via `security find-identity`; missing identity fails.
- Real tool commands:
  - `codesign --force --options runtime --timestamp --keychain <temp>
    --sign <Developer ID Application identity> <ProxyBot.app>`;
  - `codesign --verify --strict --verbose=2 <ProxyBot.app>` and
    `codesign -d --verbose=4 <ProxyBot.app>` parsed for
    `Authority=Developer ID Application:...`, TeamIdentifier (not `not set`),
    secure Timestamp, hardened-runtime flag and bundle Identifier;
  - `ditto -c -k --keepParent <ProxyBot.app> <zip>` then
    `xcrun notarytool submit <zip> --key <temp key> --key-id ... --issuer ...
    --wait --output-format json`, requiring exit 0, status `"Accepted"` and a
    non-empty submission id; configured timeout kills/rejects hung notarytool;
  - `xcrun stapler staple <ProxyBot.app>` and `xcrun stapler validate
    <ProxyBot.app>` (both exit 0, validate output confirms validation);
  - `codesign --verify --strict --verbose=2` again after stapling;
  - `spctl --assess --type execute --verbose=4 <ProxyBot.app>` exit 0 and
    `accepted` (not `rejected`).
- Receipt (`stable-signing-receipt.json`) is derived from real tool outputs and
  exit codes, not boolean declarations: it stores raw outputs + SHA-256 for
  codesign inspect/verify, notarytool JSON, stapler staple/validate and spctl,
  exit codes, parsed authority/team/timestamp/runtime/notary status/id, and
  binds final archive name/bytes/SHA-256 plus tag/version/commit. The manifest
  records receipt SHA-256 and tool exit codes/parsed authority/notary status.
- Workflow secrets are injected only at step level on the two necessary steps
  (preflight and signing); job-level env, cargo build, inventory, verify and
  upload steps receive no secrets. The build step has no secrets and no
  cargo/build.rs secret flow.
- `desktop_stable_sign.py verify` rechecks `codesign --verify`,
  `codesign -d`, `xcrun stapler validate` and `spctl --assess` on the extracted
  final app (no secrets needed), compares codesign authority/team/identifier
  with the receipt, validates raw-output hashes/parsed fields, and rejects
  forged/boolean-only/stale receipts.

## 3. K3 — Final signed/notarized/stapled stable artifact

- Produces final `proxybot-desktop-<version>-stable-macos-arm64.tar.gz` after
  signing/notarization/stapling from the final app bytes, plus `.sha256`,
  final `release-manifest.json` and `stable-signing-receipt.json`.
- Archive contains the signed `ProxyBot.app` (including
  `Contents/_CodeSignature/CodeResources`), root/top-level license/SBOM/notices/
  licenses bundle and final stable `RELEASE-STATUS.txt`; manifest file records
  and archive checksum/bytes are computed from final bytes after tools succeed.
- Channel is `stable` (`preview=false`), display name `ProxyBot`; no Preview
  unsigned archive is reused or relabelled; the app Resources status is a
  truthful stable-candidate pointer to the authoritative receipt, while the
  final top-level status records the verified tool outcome.

## 4. K4 — Fake-tool negative/positive test coverage

`desktop_stable_sign_test.py` (fake `security`/`codesign`/`xcrun`/`ditto`/
`spctl` only; no Apple contact, no real secrets, no real signing/notarization,
no publication) passed **46 cases** (original 40 plus review follow-up cases in
§7):

- success path: fake sign -> final stable archive/manifest/receipt ->
  `verify` PASS with recheck;
- missing credential and missing tool (`spctl`) rejected;
- codesign sign/verify failures, wrong authority, missing runtime flag, missing
  timestamp, missing TeamIdentifier rejected;
- notarytool Rejected, nonzero exit, invalid JSON, missing submission id and
  timeout rejected (timeout enforced promptly);
- stapler staple/validate failure and empty validate output rejected;
- spctl reject/nonzero rejected;
- secret leak injected into codesign/notarytool/stapler/spctl/security output
  rejected; no secret appeared in stdout/stderr/artifacts;
- invalid sign inputs (preview tag, version mismatch, bad commit, x86_64 binary)
  rejected;
- verify rejects tag/version/commit mismatch, expected checksum mismatch,
  bundle identity mismatch, archive/sidecar checksum tamper, icon manifest
  mismatch, file-record tamper, archive byte tamper;
- forged boolean-only receipt, stale receipt tag, forged notary raw output,
  forged codesign authority and unsigned Preview-as-stable are rejected;
- a real unsigned Preview artifact produced by the existing packager is
  rejected by stable `verify`;
- every fake failure/success check verified no leftover signing temp/staging/
  keychain (`delete-keychain` called; scratch clean);
- review-follow-up cases: direct unresolved-inventory sign rejection, direct
  `validate_inventory_dir` rejection, test-only fixture marker blocked in
  production mode, child env contains no `DESKTOP_*` credentials, fixed system
  tool paths ignore inherited PATH and markerless fake tool dir is rejected,
  decoded P8/decoded P12/PEM private-key marker leak outputs rejected.

## 5. K5 — Workflow dry-run and blockers

- `desktop-stable-release.yml` validates the stable tag/commit, builds the
  arm64 release binary and runs the `--require-clear` license gate **without
  secrets**, runs preflight with step-level secret env, runs the credential-gated
  signing step with step-level secret env, runs verification with tool recheck
  without secrets, and only uploads a **gated dry-run artifact**
  (`desktop-stable-dry-run-not-published`). It has `permissions: contents:
  read`, no `action-gh-release`, no `contents: write`, no `vars.`/evidence
  bypass and no auto publication of stable.
- **BLOCKED / UNKNOWN:** real Apple credentials, Developer ID signing,
  notarytool submission, stapling, Gatekeeper and clean external Mac
  validation were not executed; no real secrets were read. Current main has
  `rune-a11y@0.0.1` as UNKNOWN, so the workflow's `--require-clear` license gate
  **and the signer's own `require_cleared_inventory` check** keep a real
  credential run fail-closed until D6-I or other license clearance resolves it. Windows/物理设备/Gateway privileged validation and release/GA
  publication remain blocked. Fake tools validate orchestration only and are
  not a real signing/notarization/Gatekeeper receipt.

## 6. Verification and evidence

- Syntax: shell/Python syntax PASS (`syntax.txt`); contract suite
  `DESKTOP-RELEASE-CONTRACT RESULT: PASS=25` including updated stable workflow
  step-level-secret/dry-run/no-publish assertions (`contract-test.txt`).
- Preflight with credentials unset: `DESKTOP_SIGNING_STATUS: BLOCKED`,
  missing six secret names, `rc=1` (`preflight-no-credentials.txt`).
- Fake-tool suite: `D6K_STABLE_SIGN_FAKE_TOOLS_OK cases=46 fake_tools_only=true
  real_signing=false` (`fake-tool-tests.log`, `fake-tool-results.json`).
- Evidence: `docs/status/evidence/min38/d6k/` with `MANIFEST.sha256`;
  `docs/status/evidence/min38/MANIFEST.sha256` updated and verified.
- Reproduction:
  ```sh
  python3 .github/scripts/desktop_stable_sign_test.py \
    --json-out docs/status/evidence/min38/d6k/fake-tool-results.json
  bash .github/scripts/test-desktop-release-contract.sh
  # real workflow (requires real Apple credentials/tools; not run here):
  # python3 .github/scripts/desktop_stable_sign.py sign ... / verify ...
  ```
- Final commit SHA is reported in the handoff; worktree is clean after commit.


## 7. Supervisor review follow-up (new commit; d6256c3 not amended)

Three merge blockers were fixed without changing the earlier commit:

1. **License fail-closed inside the signer/verifier:** `desktop_stable_sign.py`
   now has `require_cleared_inventory()` which reuses
   `desktop_release_inventory.require_clear_failures()` and additionally rejects
   non-zero unknown package counts/lists, provenance errors/issues/stale entries,
   non-empty `unknowns`, and test-only cleared fixture markers when not in
   explicit test-only mode. It is called by `validate_inventory_dir()` (used by
   `sign`) and by `verify_command()` on the extracted final inventory. Direct
   signing with the current unresolved inventory fails closed before any
   tool/output; a direct `validate_inventory_dir()` unit check also fails.
   Positive fake-tool tests now use an explicitly marked
   `testOnlyClearedFixture` temp copy (not license evidence; production mode
   rejects that marker); the unresolved current inventory is only a negative
   fixture.
2. **Secret isolation / trusted tools:** `tool_run()` now spawns subprocesses
   with `sanitized_tool_env()` that removes every `DESKTOP_*` variable (raw
   credentials are passed only via explicit temp file paths/arguments where the
   real tools require them). Tool resolution no longer uses `shutil.which` or
   inherited PATH: production uses fixed trusted paths (`/usr/bin/codesign`,
   `/usr/bin/security`, `/usr/bin/xcrun`, `/usr/sbin/spctl`, `/usr/bin/ditto`,
   `/usr/bin/python3`). Fake tools require the explicit test-only CLI option
   `--test-only-fake-tool-dir` **and** a `TEST_ONLY_FAKE_TOOLS` marker file;
   inherited PATH cannot activate them. The fake-tool suite dumps every child
   environment and asserts no `DESKTOP_*` keys and no secret values are present;
   it also verifies fixed-path resolution ignores a fakebin PATH and rejects a
   markerless fake directory.
3. **Leak scanning expanded:** `sensitive_values()` now includes raw env secret
   values, decoded P12/P8 bytes/text/line forms and base64-derived text forms;
   `check_secret_leak()` also rejects PEM/private-key markers. Scans cover every
   tool stdout/stderr and all UTF-8 final outputs before publication of the
   staging directory. New tests reject decoded P8, decoded P12 and PEM
   private-key marker output from fake tools; all prior leak cases remain.

Verification after fixes: contract `PASS=25`, fake-tool suite `cases=46` PASS,
no-credential preflight `BLOCKED` rc=1, syntax PASS; evidence rebuilt under
`docs/status/evidence/min38/d6k/` including `review-fixes.txt` and
`summary.txt`; its own `MANIFEST.sha256` was regenerated/verified. The parent
`docs/status/evidence/min38/MANIFEST.sha256` was left untouched per the review
instruction. Real Apple credentials/signing/notarization/Gatekeeper/clean
external Mac remain BLOCKED/UNKNOWN; no publication occurred.

## 8. Supervisor verification and merge

- The supervisor independently reproduced the initial merge blockers on
  `d6256c3`: `validate_inventory_dir` accepted an inventory with
  `clear_for_release=false` and one UNKNOWN; a child tool inherited raw
  `DESKTOP_*` secrets; decoded P8 content was not caught by the leak scanner.
- After `42570a0`, the supervisor re-ran the same probes: unresolved inventory
  was rejected, the child environment contained no secret value, decoded P8
  leakage was caught, and production tool resolution returned only the fixed
  system paths even with an adversarial fakebin on inherited PATH.
- Independent checks on `42570a0`: contract `PASS=25`, fake-tool suite
  `46/46`, own evidence MANIFEST 10/10 OK. After merging D6-K with D6-I on
  `main`, the combined contract suite remained `PASS=26`, the merged fake-tool
  suite remained `46/46`, and all 26 parent MIN-38 evidence-manifest entries
  verified OK after updating the D6-K digest to
  `59550d376b31e136eb91f7e8a4ddaf1362b61e62700bbd2e4b09664d90c4880e`.
- D6-K (`d6256c3` + `42570a0`) was merged into `main` at `a78e147`.
  MIN-38 stays In Progress: real Apple credentials, signing, notarization,
  stapling, Gatekeeper on a clean external Mac, and publication remain
  BLOCKED; `rune-a11y` remains UNKNOWN and keeps the real signing workflow
  fail-closed. No tag, Release, signing claim or GA status was changed.
