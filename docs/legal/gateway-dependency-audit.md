# Gateway Release dependency, license and notice audit (MIN-23 / GW-R8)

- **Date:** 2026-12-27
- **Baseline:** `main@3562649` (includes MIN-29 GW-R12 Gateway backend boundary)
- **Issue:** MIN-23 / GW-R8 — Rust Gateway Release packaging, signing/notarization
  and license compliance.
- **Scope of audit:** the locked Rust dependencies of `minimal/Cargo.lock` and
  the release target graph (`aarch64-apple-darwin`, `x86_64-apple-darwin`,
  `x86_64-pc-windows-msvc`) reachable through normal/build edges, with
  emphasis on the Rust-native WireGuard-first Gateway data plane.
- **Status:** engineering audit complete for the locked graph; qualified legal
  review and physical-device acceptance remain **not completed/UNKNOWN**
  (see §6). Under the owner's open-source community decision (ADR-0020,
  2026-12-27), Apple Developer ID credentials/notarization/stapling/Gatekeeper
  are **no longer release blockers or claimed**; community artifacts are
  unsigned / not Developer ID signed / not notarized; published 2.2.0 release
  includes the Rust WireGuard Gateway RC (arm64 linker ad-hoc
  signature may exist and is not Apple signing). This is not legal advice.

## 1. What is actually shipped (default vs compatibility)

`proxybot` is a single Rust binary built from `minimal/` plus the path crates
`crates/proxybot-core` and `crates/proxybot-engine`. The Gateway Release binary
is **Rust-WireGuard-first**:

- The Rust-native WireGuard Release Candidate opt-in path
  (`gateway start --transport wireguard`) is implemented in
  `proxybot-engine` (`gateway/wireguard_runtime.rs`, `wireguard_peer.rs`,
  `gateway/transport.rs`, `gateway/wireguard_daemon.rs`) using
  `boringtun`, `smoltcp`, `zeroize`, `aws-lc-rs` and the existing capture stack.
  It does not invoke or link sing-box, and it requires no root/TUN/pf/sing-box.
- The SingBox Beta compatibility path is a separate process integration:
  ProxyBot generates JSON config and invokes an operator-supplied, unmodified
  **GPL-3.0 `sing-box`** binary (`sing-box check` / `sing-box run`). The binary
  is **not bundled, linked, redistributed or modified** and is not in any
  release archive. Under the MIN-26 decision (ADR-0020) the legacy `gateway
  start` default selection remains SingBox Beta compatibility with WireGuard as
  explicit RC opt-in (no default switch/GA); the release artifact nevertheless
  ships the Rust WireGuard-first path in the same binary and never contains
  sing-box/GPL code. See
  `docs/gateway-compatibility-migration.md` and `docs/legal/sing-box.md`.
- Packaging copies only `proxybot`, `LICENSE`, `THIRD_PARTY.md`,
  `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`,
  `THIRD_PARTY_LICENSES.md`, and `uninstall.sh` (Windows: `proxybot.exe` plus
  the notice/inventory/SBOM/license files). CI rejects `sing-box` archive
  entries; the release manifest script independently rejects any forbidden
  sing-box/GPL entry name in the tarball/ZIP before publishing.

The release artifact has **no GPL/AGPL-only Rust dependency** in its resolved
release graph. `r-efi` and `fiat-crypto` have an `LGPL-2.1-or-later`/
`BSD-1-Clause` alternative in their expressions but are **not reachable** by
the three release target graphs (they are dev/other-platform lock packages and
are marked `inReleaseGraph: false` in the inventory); `deny.toml` accepts only
the permissive alternatives. `tun 0.5.5` is WTFPL (macOS-target-only, not
Windows); `webpki-roots` is CDLA-Permissive-2.0; neither is GPL.

## 2. Actual inventory and provenance

Generated, deterministic artifacts checked in at this revision:

- `minimal/THIRD_PARTY_INVENTORY.json` — 300 locked packages (3 workspace +
  297 external), declared license expression, checksum, source, repository,
  direct flag, release-target membership, in-release-graph flag, license-file
  status, `deny.toml` allow-list/advisory policy, and explicit `UNKNOWN` list.
- `minimal/THIRD_PARTY_SBOM.cdx.json` — CycloneDX 1.5 JSON SBOM for the
  release graph (255 external crate components; cargo purls, declared licenses,
  cargo checksums, repository references, target properties; no timestamp or
  host path so regeneration is deterministic).
- `minimal/THIRD_PARTY_LICENSES.md` — collected `LICENSE*`/`COPYING*`/
  `NOTICE*`/`UNLICENSE*` texts from the locked `.crate` packages (458 files
  across 249 of 255 external release-graph crates, 2,306,122 bytes of
  LF-normalized source text before Markdown formatting); 6 crates without a shipped license file are
  explicitly listed as **UNKNOWN** (see §3).
- `minimal/THIRD_PARTY.md` — human notice guide and all-package license table.
- `minimal/tools/generate_license_inventory.py` — generator with `--check`
  mode used in CI/release supply-chain jobs. It reads only Cargo metadata/tree,
  `minimal/Cargo.toml`, `minimal/Cargo.lock`, `deny.toml` and locked `.crate`
  license files; no clock/network/host path is embedded.

Counts (verified by the generator at `main@3562649` + MIN-23 working tree):

| Measure | Value |
| --- | ---: |
| Locked packages (`minimal/Cargo.lock`) | 300 (3 workspace + 297 external) |
| Release graph union (`cargo tree --target T --edges normal,build`) | 258 (255 external + 3 workspace) |
| Unique packages per release target | aarch64 macOS 250; x86_64 macOS 252; Windows x64 245 |
| Locked external packages not in any release graph | 42 (dev/other-platform/optional; `inReleaseGraph: false`) |
| Distinct declared license expressions across lock | 30 |
| Missing license metadata in lock | 0 |
| Release-graph external crates with bundled license/notice files | 249 |
| Release-graph external crates with license text `UNKNOWN` | 6 |
| Cargo purls in generated CycloneDX SBOM | 255 external components |

Lockfile SHA-256 is recorded in `THIRD_PARTY_INVENTORY.json`; the generated
files themselves are checked by `python3 minimal/tools/generate_license_inventory.py --check`.
`cargo-deny 0.22.3` (pinned) with `deny.toml` reported `advisories ok,
licenses ok, sources ok` for the three release targets at advisory database
commit `bc59f0e1a3b483937cc168f612e1fee83e0216ec` (2026-12-24T13:07:25+01:00).
The only advisory ignore remains the time-boxed `RUSTSEC-2026-0620` for
`curve25519-dalek 4.1.3` (AVX-512-only; expiry 2027-06-30; see
`docs/status/2026-12-26-min42-supply-chain.md`). Advisory scanning is against
the RustSec revision named here; it is not a guarantee against future
advisories or non-Rust/native CVEs.

## 3. Direct dependencies and key transitive paths

Direct non-dev dependencies of `proxybot-min` (normal/build, as locked;
`pcap`, `tun`, `libc` macOS-target-only; `hyper-rustls` is a direct
dev-dependency and also a normal runtime dependency of `hudsucker`):

`anyhow`, `aws-lc-rs`, `axum`, `base64` (0.22), `boringtun`, `brotli`, `bytes`,
`clap`, `flate2`, `http-body-util`, `hudsucker`, `proxybot-core`,
`proxybot-engine`, `qrcode`, `rusqlite`, `serde`, `serde_json`, `serde_yaml`,
`smoltcp`, `tokio`, `tokio-stream`, `tracing`, `tracing-subscriber`, `zeroize`,
plus macOS-target `libc`, `pcap`, `tun`.

Key WebAssembly-free Rust WireGuard-first paths (from `cargo tree --target
aarch64-apple-darwin --edges normal,build -i <crate>`):

- `boringtun 0.7.1` (`BSD-3-Clause`) → `x25519-dalek 2.0.1` →
  `curve25519-dalek 4.1.3` (`BSD-3-Clause`), `ring 0.17.14`
  (`Apache-2.0 AND ISC`, includes BoringSSL/other notices), `zeroize 1.9.2`,
  and `chacha20`/`chacha20poly1305`/`aead`/`poly1305` (MIT/Apache-2.0 or
  Apache-2.0/MIT); `boringtun` is used by `proxybot-engine` (WireGuard data
  plane) and `proxybot-min`.
- `smoltcp 0.14.0` (`0BSD`) → `managed 0.8.0` (`0BSD`), `hash32`, `heapless`,
  `byteorder`, `defmt`/`embedded`-style optional graph; `smoltcp` is used by
  `proxybot-engine`'s user-space IPv4/TCP/UDP stack. All 0BSD notices are
  retained in the generated license bundle (binary attribution is not
  required by 0BSD, but the notice is kept).
- `hudsucker 0.25.0` (`MIT OR Apache-2.0`) → `hyper`, `hyper-rustls 0.27.11`
  (`Apache-2.0 OR ISC OR MIT`), `rustls 0.23.49`
  (`Apache-2.0 OR ISC OR MIT`), `tokio-rustls 0.26.6`, `tokio-tungstenite`,
  `moka`, `rcgen`, `x509-parser`, `brotli`/`zstd`/`flate2`, `webpki-roots`
  and the capture/MITM stack. `rustls`/`hyper-rustls`/`hudsucker` use
  `aws-lc-rs 1.20.0` (`ISC AND (Apache-2.0 OR ISC)`) and `aws-lc-sys 0.48.0`
  (compound ISC/Apache/MIT/BSD expression) in the resolved release graph.
- `aws-lc-sys 0.48.0`/`ring 0.17.14` contain native AWS-LC/BoringSSL/OpenSSL-
  derived code; their upstream license/notice files are included in
  `THIRD_PARTY_LICENSES.md` and their notice obligations are the most
  significant non-MIT obligation in this graph.
- `rusqlite 0.44.0` (`MIT`) → `libsqlite3-sys 0.41.0` (`MIT`; bundled SQLite);
  `qrcode 0.14.1` (`MIT OR Apache-2.0`) for one-time WireGuard config/QR;
  `zeroize 1.9.2` (`Apache-2.0 OR MIT`) for secret wiping; `pcap 2.5.0`,
  `tun 0.5.5` (`WTFPL`) and `libc 0.2.192` are macOS-target dependencies.

The generated inventory has the complete per-package license expression,
source/checksum, repository, direct flag and release-target membership; the
table in `minimal/THIRD_PARTY.md` lists all 297 locked external packages.

## 4. License expressions and notice obligations

All 297 locked external packages have declared license metadata; no missing
license expression was found. The 30 distinct expressions are combinations
of MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, 0BSD, ISC, BSL-1.0, CC0-1.0,
CDLA-Permissive-2.0, Unlicense, Unicode-3.0, MIT-0, WTFPL, Zlib, and the
AWS-LC/ring compound expressions. `deny.toml`'s explicit allow-list contains
those 14 license identifiers; no GPL/AGPL-only expression is in the release
graph. Engineering obligations:

- **MIT / Apache-2.0 / BSD-2-Clause / BSD-3-Clause / ISC / Zlib / BSL-1.0 /
  Unicode-3.0**: retain copyright and license/permission notices; BSD-3
  adds no-endorsement; Apache-2.0 may require NOTICE propagation where the
  package provides one. The generated bundle collects each package's
  license/notice files (and `THIRD_PARTY.md` records the declared SPDX
  expressions). Do not strip these notices when repackaging or redistributing.
- **0BSD** (`smoltcp`, `managed`): permissive, no attribution condition for
  binary use; the 0BSD text is retained in the notice bundle.
- **CDLA-Permissive-2.0** (`webpki-roots 0.26.11` and `1.0.12`): the
  agreement text is included in the bundle; the agreement's “make agreement
  text available with shared Data” obligation should be reviewed for any
  redistribution of the embedded root data.
- **WTFPL** (`tun 0.5.5`, macOS target only): permissive/non-OSI; no
  attribution condition, but no license file is shipped in the crate package
  (marked `UNKNOWN` below). `tun` is not in the Windows build.
- **ring/aws-lc-rs/aws-lc-sys**: retain the upstream AWS-LC/BoringSSL/OpenSSL
  notice and license files included in their packages; these are collected in
  the bundle and called out in `THIRD_PARTY.md`.
- **Unlicense/MIT-0/CC0-1.0** alternatives are permissive; `r-efi` and
  `fiat-crypto` (not release-reachable) include LGPL/BSD-1 alternatives, but
  `deny.toml` does not select them and the release graph excludes them.
- **UNKNOWN license texts (6):** `alloc-stdlib 0.2.4/0.3.0`,
  `asn1-rs-impl 0.2.0`, `boringtun 0.7.1`, `ioctl-sys 0.6.0`, `tun 0.5.5`
  ship no license/notice file in their `.crate` package. Their declared
  expressions and repository URLs are recorded, and the generated bundle
  marks the actual text **UNKNOWN** rather than inventing or silently
  omitting it. In particular `boringtun` is a key WireGuard dependency; its
  BSD-3-Clause text should be obtained from the upstream repository before
  external/commercial distribution. This is a notice-completeness gap, not a
  finding that the crate is non-permissive.

No legal opinion is made here; a qualified open-source licensing professional
must review the final artifact and these `UNKNOWN` notice gaps before
external/commercial distribution.

## 5. SBOM/inventory reproducibility

```bash
# regenerate/verify (local; cargo registry cache or extracted sources required)
python3 minimal/tools/generate_license_inventory.py
python3 minimal/tools/generate_license_inventory.py --check

# full supply-chain gate (pinned cargo-deny 0.22.3; RustSec DB revision recorded above)
cargo deny --offline --manifest-path minimal/Cargo.toml --config deny.toml \
  check advisories licenses sources

# regression test (inventory, SBOM, signing dry-run, release manifest, no secrets)
bash .github/scripts/test-release-assets-and-signing.sh
```

CI `.github/workflows/minimal-ci.yml` and the release supply-chain job run
`generate_license_inventory.py --check` after `cargo fetch`; `deny.toml` and
the three release targets are unchanged from MIN-42 except for the generated
inventory/SBOM/notice bundle and packaging integration. The generated SBOM is
CycloneDX 1.5 JSON, not an SPDX tag/value document; it intentionally omits a
serial number/timestamp for deterministic regeneration. Components reflect the
union of the three release target graphs through normal/build edges, not
dev-only or non-release lock packages (flagged in the inventory).

## 6. UNKNOWN / BLOCKED conclusions

- **Legal review:** `UNKNOWN` — no qualified counsel review has been performed.
- **Complete license-text coverage:** `UNKNOWN` for the 6 packages above whose
  crate packages do not include license files (declared expressions recorded).
- **Apple signing/notarization:** **not required and not claimed** under the
  open-source community policy (ADR-0020). The release workflow no longer
  references Apple credentials or signing/notarization tools; community
  artifacts (including published 2.2.0) are labeled unsigned / not Developer ID
  signed / not notarized (`unsigned-community-not-notarized`). On arm64 macOS the linker may embed an
  ad-hoc signature that is not Apple signing/notarization/Gatekeeper acceptance.
  No real Apple signature/notarization/receipt exists or is claimed.
- **Stapling / Gatekeeper:** not performed or claimed; raw Mach-O CLI tarball is
  not staplable (no `.app`/DMG/pkg). Gatekeeper may warn/block unsigned
  downloads depending on path/quarantine/host policy; no clean external-Mac
  Gatekeeper acceptance is claimed.
- **Physical external Mac / iPhone / Android / desktop WireGuard client:**
  `BLOCKED/UNEXECUTED` in the existing MIN-24 matrix; no physical evidence is
  claimed. Under community Preview scope this is recommended
  Canceled/non-blocking; any future GA claim requires completing it.
- **Windows Authenticode/SmartScreen:** not configured (`unsigned`); no claim
  is made for Windows signing. Physical Windows/Intel/phone lanes remain
  canceled/not passed from prior release evidence.
- **MIN-26 decision (2026-12-27, ADR-0020):** Gateway remains Beta; WireGuard
  remains RC opt-in; default `gateway start` remains SingBox Beta compatibility;
  explicit `--transport singbox` is fallback/rollback; no GA/default switch
  claimed.

See `docs/status/2026-12-27-min23-gw-r8-release-license.md` for the delivery
report, evidence paths and the gate checklist.
