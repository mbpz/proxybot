# T10 dependency evidence slots

`docs/status/evidence/t10/platform-coverage-matrix.json` is the single source
of truth for the FULLTEST-T10 / MIN-81 coverage matrix. The generated readable
document is `docs/status/2026-12-31-t10-platform-browser-coverage-matrix.md`.

Each of the 50 rows also carries `acceptanceClass` (one of `release-blocking`,
`auto-covered`, `outside-acceptance`), rendered as a `验收分类` summary with
counts plus a per-row column. The classification is the supervisor's
2026-12-31 20:12 instruction: only currently supported commitments that still
lack evidence (`release-blocking`) block release; `outside-acceptance` rows
(long manual GUI/browser traversal, unavailable iOS/Windows/OEM hardware,
known client limitations, canceled physical lanes) stay non-PASS with their
original status/reason and must not be rewritten to PASS. Acceptance class
does not change status truth. M1 is active scope per ADR-0022 (Accepted,
owner 2026-12-31); MIN-86/T15 stays product-blocking because WP3–WP7 and
real-device evidence are incomplete, not because scope is unresolved.

While a dependency issue is `open`, a PASS row must not list it in
`blockingIssues` (it may only list it in `relatedIssues`, e.g. the now-green
root CI subset row); affected rows still blocked by it stay non-PASS.

When a dependency issue supplies final evidence:

1. Fill in the corresponding template in this directory (`MIN-77.md`,
   `MIN-78.md`, `MIN-82.md`, `MIN-84.md`, `MIN-85.md`, `MIN-86.md`) with the
   final commit, CI artifact SHA-256, commands/exit codes, evidence paths/URLs
   and remaining limitations. Do not add secrets, private keys or raw user
   traffic.
2. In the JSON ledger, set that issue's `dependencies[].state` to `final`,
   fill `finalCommit` and `finalEvidence`, and update every affected row's
   `status`, `artifact`, `environment`, `evidence` and `limitations`; remove
   the issue from the row's `blockingIssues`. Rows that still have another
   blocker or missing hardware stay BLOCKED/UNEXECUTED with the reason kept.
   Only mark `final` when concrete committed evidence paths exist (MIN-82 and
   MIN-84 are final; MIN-77/78/85/86 remain open).
3. Run:

   ```bash
   python3 scripts/t10_platform_matrix.py render --write
   python3 scripts/t10_platform_matrix.py check
   python3 scripts/t10_platform_matrix.py self-test
   ```

`check` validates the schema/status enum, `acceptanceClass` enum, PASS row
not release-blocking and without blocking issues, evidence paths exist,
final dependency evidence exists, no final dependency is still listed as a
blocker, and the generated Markdown matches the ledger. The `T10 platform
matrix ledger` workflow runs `check` and `self-test` on pull requests and
pushes to main; the Deploy GitHub Pages workflow runs the same check before
MkDocs.

Do not modify Linear from this work tree; the supervisor records the issue
status after reviewing the PR.
