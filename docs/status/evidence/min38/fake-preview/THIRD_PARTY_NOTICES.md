# MIN-32 / MIN-43 Rune spike — third-party notices and license inventory

Scope: the throwaway `desktop/` spike only. This is an engineering inventory, not legal
advice, and it is not clearance for a distributable desktop application. Any
productization slice must run the repository dependency/license gate (`cargo-deny` +
THIRD_PARTY/NOTICE bundling) over the final transitive graph and ship full notices.

## Pinned Rune source

Upstream: `https://github.com/anomalyco/rune` at immutable commit
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (`2026-12-23`). Selected features:
`a11y-tree`, `cpu-boot`, `full-runtime`, `headless`, `json`, `metal-backend`, `png`,
`text-edit`, `text-full`, `tooling`, `virtual-list`. The active closure is 39 crates.
`desktop/rune-pin.json` records the full-closure source digest (7,594 git blobs) and
license hashes; `desktop/scripts/check_rune_pin.py` verifies them (including six verbatim
license/notice copies under `desktop/licenses/`).

| Component / asset | License / notice | Verified copy in `desktop/licenses/` |
| --- | --- | --- |
| Rune workspace and crates | MIT (`Copyright (c) 2026 Anomaly`) | `RUNE-LICENSE.txt` |
| Root Rune third-party notices | Chromium Windows cursor bitmaps (BSD-3-Clause), KaTeX math fonts (OFL 1.1), RaTeX/wasmi/unicode-normalization (MIT / Apache-2.0 / Unicode-3.0), minimal Win32 FFI derived from windows-rs (MIT) | `RUNE-THIRD_PARTY_NOTICES.md` |
| Inter font (`Inter-Regular/Medium/SemiBold.ttf`) | SIL Open Font License 1.1 (`Copyright (c) 2016 The Inter Project Authors`) | `Inter-LICENSE.txt` |
| IBM Plex Mono (`IBMPlexMono-Regular.ttf`) | SIL Open Font License 1.1 (`Copyright © 2017 IBM Corp.`, Reserved Font Name `Plex`) | `IBMPlexMono-LICENSE.txt` |
| `rune-a11y` | Portions derived from AccessKit (Apache-2.0 OR MIT), Chromium (BSD-style), kurbo (Apache-2.0 OR MIT) and others | `RUNE-A11Y-THIRD_PARTY_NOTICES.md` |
| `rune-svg` | BSD-3-Clause notices (Android Open Source Project, Google Inc., Yevhenii Reizner) | `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt` |
| Bundled WGSL shaders | Covered by the Rune MIT license (workspace source) | (pinned source; verified by blob check `crates/rune-paint/shaders/*.wgsl`) |

Notes:

- The selected features do not activate `rune-kit`/math, `rune-highlights` grammars,
  media, spellcheck or browser assets. The root Rune notices still document those
  optional components; re-audit before enabling extra features.
- Rune's workspace has no `[patch.crates-io]` entries at this rev. Optional companion
  `psychoscript` (`8e22e3f360341c831c7483b6fa3589da310fd180`) is not activated and is
  not in `Cargo.lock`.
- Chinese glyphs in screenshots come from system font fallback (bundled Inter/IBM Plex
  have no CJK glyphs); no system font file is copied or redistributed here.

## Direct spike dependency

| Component | License | Notes |
| --- | --- | --- |
| `tokio` (crates.io, locked in `Cargo.lock`) | MIT | Bounded event bridge (`rt-multi-thread`, `time`, `sync`, `macros`); license text comes from the crate package. |

Other transitive crates.io dependencies are locked in `Cargo.lock` but have not been
individually audited; productization requires the repository supply-chain gate and a
complete notice inventory.

## Repository artifacts

No generated executable, `.app` bundle, `draw.bin`, private key, CA or captured traffic
is committed. Evidence PNG/JSON/logs under `desktop/artifacts/` are local verification
outputs for MIN-32/MIN-43; they contain only the spike UI and synthetic test text.
The synthetic clipboard run writes synthetic draft text to the host pasteboard.
