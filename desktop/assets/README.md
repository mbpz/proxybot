# ProxyBot Desktop app icon provenance

- **Source SVG:** `desktop/assets/ProxyBot.svg`
  - SHA-256: `c4e4163ff27bd2a9f9b624e1a9b1897d09a51eee1ab6c47968948665890e2fa0`
  - Recovered byte-for-byte from ProxyBot git history commit
    `819ec87518261b79835a2f607935d5268203f72e`
    (`feat: add app icon SVG with cyber neon style`) at historical path
    `icons/icon.svg`.
  - Project-owned ProxyBot artwork (packet-flow / cyber-neon design specified in
    `docs/history/superpowers/specs/2026-05-14-proxybot-update-icon-design.md`).
    Licensed under the repository `LICENSE` (MIT, Copyright (c) 2024-2026
    ProxyBot Contributors). No third-party image, font, logo or binary asset is
    embedded; the SVG contains only inline shapes, colors and its glow filter.
- **Generated ICNS:** `desktop/assets/ProxyBot.icns`
  - SHA-256: `5ef92a678ba2a2ced2c6764d29efceb07d73dbc8f900fcd07cf4125d7bad16f2`
  - 133,914 bytes, real `icns` container, 11 chunks, containing 16/32/64/128/256/512/1024
    pixel representations (including @2x items).
  - Regenerated only from the checked-in SVG using native macOS `sips` and
    `iconutil` into a temporary iconset; no `.iconset` directory or absolute
    path is committed.
  - Regenerate/validate:
    `python3 desktop/scripts/d6h-app-icon.py --regenerate` and
    `python3 desktop/scripts/d6h-app-icon.py --check`.
- **Historical legacy icon rejected:** commit
  `692c6c2f5404f1e16200ecf38f8f589d3238de30` (`src-tauri/icons/icon.icns`,
  98,451 bytes) was inspected. It is the yellow/cyan Tauri starter-template logo
  (third-party template branding), contains only one `ic09` 512px chunk, and
  does not meet the required 16/32/128/256/512 + @2x size set. It is **not**
  used, copied or modified by D6-H.
- **Design spec:** `docs/history/superpowers/specs/2026-05-14-proxybot-update-icon-design.md`
  (cyber-neon packet-flow palette and sizes; historical self-review noted the old
  Tauri assets pre-dated the ProxyBot SVG direction).
