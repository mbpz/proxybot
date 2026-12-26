# MIN-4 / PB-03 release tag binding evidence (2026-12-25)

> Historical note: this evidence was gathered while the **2.0.1 candidate** was
> being prepared. That candidate was never published and is superseded by the
> 2.1.x release line (the 2.1.0 tag produced no Release; 2.1.1 is the current
> recovery candidate); the fixes and verification summarized here remain part
> of 2.1.x. Current release status is tracked in
> `docs/status/2026-12-26-release-2.1.1.md`.

Scope: make a `minimal-vX.Y.Z` tag push the only publishing entry point for the
minimal CLI and bind validation, builds, and publication to one resolved and
verified tag commit. Manual trial builds live in a separate workflow that
cannot publish. No existing release tag is rewritten.

## Workflow changes

- `.github/workflows/minimal-release.yml`
  - Trigger: only `push.tags: ['minimal-v*']`; `workflow_dispatch` removed.
  - `validate` checks `github.ref_type == tag`, resolves the tag object to its
    commit with `.github/scripts/validate-release-tag.sh`, checks the checkout
    HEAD equals that commit, and checks `minimal/Cargo.toml`,
    `minimal/Cargo.lock` (`proxybot-min`), and the tag version agree.
  - `build`, `build-windows`, and `publish` check out the exact
    `needs.validate.outputs.commit` SHA and fail if `git rev-parse HEAD` differs.
  - `publish` re-fetches the tag and refuses to publish if it no longer points
    at the validated commit; only the publish job has `contents: write`.
- `.github/workflows/minimal-trial-build.yml` (new)
  - Manual `workflow_dispatch` only; resolves its input ref to one commit,
    validates Cargo.toml/Cargo.lock (and the release-tag validator when the
    input is a `minimal-v*` tag), builds macOS arm64/x64 and Windows x64, and
    uploads workflow artifacts only. `permissions: contents: read`; no release
    action, tag, or push step.
- `.github/scripts/validate-release-tag.sh` (new): reusable tag/commit/version
  validator used by both workflows.
- `.github/scripts/test-validate-release-tag.sh` (new): local temporary-repo
  regression tests plus static workflow-entry assertions; wired into
  `minimal-ci.yml`.

## Local verification (macOS 27.3.1 arm64)

```text
bash .github/scripts/test-validate-release-tag.sh
=> RELEASE-VALIDATION RESULT: PASS=10
   - matching annotated tag resolves to commit and version
   - branch commit differing from tag commit rejected before build
   - tag version differing from Cargo.toml rejected
   - missing tag/malformed tag rejected
   - Cargo.lock version mismatch rejected
   - missing Cargo.lock rejected
   - lightweight tag rejected (annotated release tag required)
   - tag-only release + separate non-publishing trial workflow assertions

python3 (PyYAML 6.0.3) parse of minimal-release.yml, minimal-trial-build.yml,
minimal-ci.yml => all parse; jobs present (release: validate/build/build-windows/
publish; trial: prepare/build/build-windows; CI: test/windows)
```

Existing release history is unchanged:

```text
git rev-parse minimal-v2.0.0        => 249e5a5757c1fc87a22eb0b59dc7ac774da534e1 (annotated tag object)
git rev-parse minimal-v2.0.0^{commit} => 1fa466efb6fde588f4eef7f0fcf3c6e606b0e183
```

No tag was created, moved, pushed, and no GitHub Release was published by this
work. Candidate source `1b13a9b` was pushed to `origin/main`; hosted Minimal CLI
CI run `51883317657` passed both macOS and Windows jobs, including tests,
packaging and smoke checks. This exercises CI validation of the candidate, not
the tag-triggered publish path itself; that path remains to be verified when a
maintainer creates the annotated release tag.

## Required before/around the actual 2.1.1 release

- Hosted Minimal CLI CI has passed on pushed candidate `1b13a9b`; if the release
  commit changes, wait for CI on that exact new commit (hosted CI is separate
  from local/physical-device evidence).
- Push `minimal-v2.1.1` at the tested commit; confirm the validate job's
  resolved commit SHA equals that commit and all build jobs checked it out.
- Confirm the published release assets' SHA-256 files match the downloaded
  artifacts, and record the tag commit, run URLs, asset hashes, and the fact
  that platform/device acceptance is separate evidence in `docs/status/`.
- Do not rewrite `minimal-v2.0.0` or publish from a manual trial build.

## Hardening follow-up (2026-12-26)

- The macOS CI test job now pins `actions/setup-python@v6` Python 3.12 before
  running the tag-validator regression tests, so `tomllib` availability does
  not depend on the runner's default `python3`.
- Tag immutability/protected tags/rulesets are GitHub repository/platform
  settings and cannot be reliably enforced from this workflow alone. The
  workflow re-resolves and verifies the tag immediately before publish, but
  maintainers still need to enable protected/immutable tags or a repository
  ruleset as an external release gate. This document does not claim the
  workflow can prevent a force-moved tag by an authorized actor.
- The validator regression test also guards the Windows smoke's paginated
  `/api/requests` contract (`$page.items` with `RequestPage.items` in store),
  so a future API/workflow mismatch fails locally before push.
