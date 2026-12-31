# T10 dependency evidence slots

`docs/status/evidence/t10/platform-coverage-matrix.json` is the single source
of truth for the FULLTEST-T10 / MIN-81 coverage matrix. The generated readable
document is `docs/status/2026-12-31-t10-platform-browser-coverage-matrix.md`.

While a dependency issue is `open`, the matrix keeps its affected cells
non-PASS (see `dependencies[].affects` in the ledger) and the checker rejects
any PASS cell that still lists the issue in `blockingIssues`.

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
3. Run:

   ```bash
   python3 scripts/t10_platform_matrix.py render --write
   python3 scripts/t10_platform_matrix.py check
   ```

`check` validates the schema/status enum, evidence paths exist, final
dependency evidence exists, no PASS row has a blocking issue, no final
dependency is still listed as a blocker, and the generated Markdown matches
the ledger. The `T10 platform matrix ledger` workflow runs `check` and
`self-test` on pull requests and pushes to main; the Deploy GitHub Pages
workflow runs the same check before MkDocs.

Do not modify Linear from this work tree; the supervisor records the issue
status after reviewing the PR.
