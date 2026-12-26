# MIN-32 Rune spike — third-party notices and license inventory

Scope: the throwaway `desktop/` spike only. This file is an engineering inventory, not
legal advice, and does not claim that a distributable ProxyBot desktop application has
been cleared. A productization slice must run the repository's dependency/license gate
(`cargo-deny` + THIRD_PARTY/NOTICE bundling) over the final graph and ship the full
license texts.

## Pinned Rune source

Upstream: `https://github.com/anomalyco/rune` at
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (`2026-12-23`). Selected closure: 39 crates
with features `full-runtime`, `headless`, `tooling`, `text-edit`, `text-full`,
`virtual-list`, `png`, `json`, `cpu-boot`, `a11y-tree`, `metal-backend`. Exact file
hashes are in [`rune-pin.json`](rune-pin.json).

| Component / asset | License / notice | Source path (pinned Rune tree) |
| --- | --- | --- |
| Rune workspace and crates | MIT (`Copyright (c) 2026 Anomaly`) | `LICENSE` |
| Root third-party notices | See file: Chromium Windows cursor bitmaps (BSD-3-Clause), KaTeX math fonts (SIL OFL 1.1), RaTeX/wasmi/unicode-normalization (MIT / Apache-2.0 / Unicode-3.0), minimal Win32 FFI derived from windows-rs (MIT) | `THIRD_PARTY_NOTICES.md` |
| Inter font (`Inter-Regular/Medium/SemiBold.ttf`) | SIL Open Font License 1.1 (`Copyright (c) 2016 The Inter Project Authors`) | `crates/rune/assets/Inter-LICENSE.txt`, `crates/rune-text-fonts/assets/Inter-LICENSE.txt` |
| IBM Plex Mono (`IBMPlexMono-Regular.ttf`) | SIL Open Font License 1.1 (`Copyright © 2017 IBM Corp.`, Reserved Font Name `Plex`) | `crates/rune/assets/IBMPlexMono-LICENSE.txt`, `crates/rune-text-fonts/assets/IBMPlexMono-LICENSE.txt` |
| `rune-a11y` | Portions derived from AccessKit (Apache-2.0 OR MIT), Chromium (BSD-style), kurbo (Apache-2.0 OR MIT) and others; full list in file | `crates/rune-a11y/THIRD_PARTY_NOTICES.md` |
| `rune-svg` | BSD-3-Clause notices (Android Open Source Project, Google Inc., Yevhenii Reizner) | `crates/rune-svg/LICENSE-BSD-3-CLAUSE` |
| Bundled WGSL shaders | Covered by the Rune MIT license (workspace source) | `crates/rune-paint/shaders/*.wgsl` |

Notes:

- The selected features do not activate `rune-kit`/math, `rune-highlights` grammars,
  media, spellcheck or browser assets. The root `THIRD_PARTY_NOTICES.md` still records
  those optional components; re-audit when enabling any additional feature.
- Rune's workspace has no `[patch.crates-io]` entries at this rev (recorded as an empty
  patch list in `rune-pin.json`). The optional `psychoscript` companion
  (`8e22e3f360341c831c7483b6fa3589da310fd180`) is not activated by these features and is
  not in `Cargo.lock`.
- Chinese glyphs in the screenshots come from system font fallback (Rune's bundled
  Inter/IBM Plex do not contain CJK glyphs); no system font file or OS asset is copied or
  redistributed by this repository.

## Direct spike dependency

| Component | License | Notes |
| --- | --- | --- |
| `tokio` (crates.io, resolved in `Cargo.lock`) | MIT | Used for the bounded event bridge (`rt-multi-thread`, `time`, `sync`, `macros`); full text comes from the crate package. |

Transitive crates.io dependencies are locked in `Cargo.lock` but have not been
individually audited here. This is acceptable only for the disposable spike; production
use requires the repository's supply-chain gate and a complete notice inventory.

## Repository artifacts

No generated executable, `.app` bundle, `draw.bin`, private key, CA or captured traffic
is committed. Evidence PNG/JSON/logs under `desktop/artifacts/` are local verification
outputs for MIN-32; they contain only the spike UI and synthetic test text.
