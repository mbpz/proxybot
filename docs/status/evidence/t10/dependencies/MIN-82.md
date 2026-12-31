# MIN-82 / T11 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-desktop-t11-soak`, `mac-arm64-lite-t11-r10b-long`
- **Current status:** In Progress. Release-perf candidate subset on
  main@80426e7 is 4/4 PASS, while main@5dc8389 is 2/4 intermittent FAIL
  (historical distinction retained) and Preview.5 also had historical FAIL;
  no candidate PASS is the final overall PASS. 100k history/40 continuous
  requests and r10b short/medium soak (4 passed, 51.83s) passed on
  main@80426e7. The pre-fix 1800-round soak FAILED; fix 14ff55e (PR #73) is
  merged in main@954b49d (contained in e6abdf2) and e6abdf2 Minimal trial
  52929765528 produced a rebuilt arm64 artifact, but the 1800+ round rerun
  has not been executed/recorded. Hour-level/high-load continuous soak and
  joint concurrency matrix are UNEXECUTED.

## Required final evidence

- [ ] Rebuilt CI Lite artifact after 14ff55e (e6abdf2 Minimal trial
      52929765528) rerun of r10b 1800+ rounds with resource/cleanup logs.
- [ ] Hour-level/high-load continuous real proxy/capture with periodic
      start/stop sampling.
- [ ] Concurrent HTTPS/WSS/TLS/multi-capture and real capture with
      Gateway/WireGuard joint matrix.
- [ ] Final-candidate CI artifact release-perf revalidation (budgets not
      relaxed); keep main@5dc8389 2/4 intermittent FAIL history and do not
      turn main@80426e7 candidate 4/4 PASS into a final overall PASS.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
