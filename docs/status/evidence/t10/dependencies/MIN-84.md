# MIN-84 / T13 final evidence slot

- **State:** FINAL — MIN-84/T13 Done (PR #88 merged 02842e5; baseline
  dc9d228)，证据已回填
- **Final commit:** `02842e58496eb941c4314a8a6bb549a39dc437d1`
  (PR #88 merge; closeout commit 79c1cef).
- **Affects:** `mac-arm64-desktop-t13-auto` (PASS, auto-covered),
  `mac-arm64-desktop-t13-manual` (UNEXECUTED, outside-acceptance)
- **Current status:** Done under the supervisor's 2026-12-31 20:12 updated
  default release gate. Retained automated evidence: final-main `954b49d`
  CI-only Desktop/Lite artifacts (error/recovery/narrow-window/long-feedback/
  bad-sidecar/doctor/CA-page gates; MANIFEST 204/204 OK read-only recheck);
  documentation version consistency verified on long-lived main `236fb43`
  (Desktop Preview `desktop-v0.0.2-preview.1`, Lite `2.2.0`); defects
  MIN-88/89/90/91 fixed and Done; MIN-70/91 document consistency fixed.
  Physical keyboard Tab/Shift+Tab/Return/Space/Esc, focus order/visibility,
  clipboard, Chinese IME composition/commit, VoiceOver/screen-reader
  traversal and real-window screenshot/TCC remain **outside-default-gate /
  UNEXECUTED** — not executed, not PASS, not a default gate blocker
  (`mac-arm64-desktop-t13-manual` stays UNEXECUTED/outside-acceptance).
  Headless/AX tree does not replace real OS input/IME/screen-reader a11y.

## Final evidence

- docs/status/2026-12-31-min84-t13-closeout.md
- docs/status/2026-12-31-t13-final-main-954b49d.md
- docs/status/2026-12-31-min70-doc-consistency.md
- https://github.com/mbpz/proxybot/actions/runs/52929467440
- https://github.com/mbpz/proxybot/actions/runs/52927942138
- https://linear.app/mini4ai/issue/MIN-84

## Preserved boundaries

- Physical a11y/focus/IME/VoiceOver/TCC records are still UNEXECUTED and
  must not be written as PASS.
- No local release build/package; evidence is CI-only artifacts and
  read-only/static checks. MIN-84/T13 does not replace other platforms or
  the final candidate revalidation.
