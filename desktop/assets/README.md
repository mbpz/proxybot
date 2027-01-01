# ProxyBot Desktop app icon

- **Shared source SVG:** `brand/ProxyBot.svg`
  - SHA-256: `661bdaed6070092ea4f442a36ba02c24a5eb983c2a97eb83dc6ee8cc56c79aae`
  - 631 bytes, 1024 x 1024 viewBox.
  - One continuous rounded route folds back into a central passage and turns
    outward: the uninterrupted loop is the active Bot, and the pass-through is
    Proxy routing. Ink `#0b1324` and signal mint `#2de2c4`, with no gradients,
    glow or shadows.
  - Project-owned artwork licensed under the repository `LICENSE` (MIT,
    Copyright (c) 2024-2026 ProxyBot Contributors).
- **Desktop copy:** `desktop/assets/ProxyBot.svg` must remain byte-identical to
  the shared source. The former D6-H three-circle packet-flow artwork is
  historical and no longer ships as the ProxyBot logo.
- **Generated ICNS:** `desktop/assets/ProxyBot.icns`
  - SHA-256: `e6975df2a3dd8b31de7e84fcc6aee520194ce4c035a9c0a135078f81ae346dde`
  - 173,468 bytes; magic `icns`; 11 well-formed chunks containing
    16/32/64/128/256/512/1024 px representations, including Retina chunks.
  - Regenerated from the checked-in SVG through a temporary iconset with native
    macOS `sips` and `iconutil`; no `.iconset` is committed.
- **Validation and regeneration:**

  ```sh
  python3 desktop/scripts/d6h-app-icon.py --check
  python3 desktop/scripts/d6h-app-icon.py --regenerate
  ```

The script refuses a Desktop SVG that differs from `brand/ProxyBot.svg` and
validates ICNS structure and all required pixel sizes. Historical D6-H reports
and evidence retain the retired icon hashes as dated snapshots.
