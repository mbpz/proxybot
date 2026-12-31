# MIN-84 / T13 final evidence slot

- **State:** OPEN — manual subset outside current acceptance（不作为当前发布阻塞）
- **Affects:** `mac-arm64-desktop-t13-manual` (UNEXECUTED,
  acceptanceClass=outside-acceptance)
- **Current status:** In Progress. Automated error/recovery/narrow-window/
  doctor/modal gates and the MIN-88/89/90/91 defects are fixed and passed;
  MIN-70/91 document consistency is fixed（自动化子集见
  `mac-arm64-desktop-t13-auto` PASS）。按监督 2026-12-31 20:12 指示，
  不要求长时人工 GUI/键盘焦点/中文 IME/VoiceOver/读屏遍历来收口；
  这些人工项归入当前验收范围外/BLOCKED，`mac-arm64-desktop-t13-manual`
  保持 UNEXECUTED，不写 PASS。headless/AX tree 不能代替真实 OS 输入、
  IME 与读屏。

## Required final evidence (if manual a11y is ever resumed)

- [ ] Real physical keyboard Tab/Shift+Tab/Return/Space/Esc, focus,
      copy/paste, Chinese IME and VoiceOver/screen-reader manual records with
      the final CI artifact.
- [ ] Final-candidate automated error/recovery/narrow-window/documentation
      revalidation.
- [ ] Manual documentation matrix recheck.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
