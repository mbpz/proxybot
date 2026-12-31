# MIN-82 / T11 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-desktop-t11-soak`, `mac-arm64-lite-t11-r10b-long`
- **Current status:** In Progress. Release-perf budgets (4/4 PASS on
  main@80426e7), 100k history/40 continuous requests and r10b short/medium
  soak (4 passed, 51.83s) passed. The pre-fix 1800-round soak FAILED; fix
  14ff55e (PR #73) is merged in main@954b49d and needs a rebuilt CI artifact
  rerun. Hour-level/high-load continuous soak and joint concurrency matrix
  are UNEXECUTED.

## Required final evidence

- [ ] Rebuilt CI Lite artifact after 14ff55e; r10b 1800+ rounds pass with
      resource/cleanup logs.
- [ ] Hour-level/high-load continuous real proxy/capture with periodic
      start/stop sampling.
- [ ] Concurrent HTTPS/WSS/TLS/multi-capture and real capture with
      Gateway/WireGuard joint matrix.
- [ ] Final-candidate CI artifact release-perf revalidation (budgets not
      relaxed).

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
