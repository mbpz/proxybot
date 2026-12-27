# Third-party components and notices

ProxyBot's own source is MIT-licensed (see repository-root `LICENSE`). Release
archives include `LICENSE`, this notice guide, the generated
`THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json` and
`THIRD_PARTY_LICENSES.md`. The Gateway Release binary is Rust-first: the
Rust-native WireGuard Release Candidate opt-in path (`--transport wireguard`)
does not invoke sing-box and the archive contains no sing-box/GPL binary or
source. SingBox Beta compatibility remains an external, operator-supplied
GPL-3.0 process; it is **never bundled** by ProxyBot. The legacy `gateway
start` default selection remains SingBox Beta compatibility under the MIN-26
decision (ADR-0020: Beta/RC opt-in, no GA/default switch; see
`docs/gateway-compatibility-migration.md`). The Rust crates
pinned in `minimal/Cargo.lock` are compiled/statically linked into the
`proxybot` binary.

This file is an inventory and notice guide, not a legal opinion. The
machine-readable license expressions come from the locked crate metadata and
are enforced by `deny.toml` / `cargo-deny` (see "Supply-chain gate" below).
Generated deterministic artifacts (committed at this revision; `--check`
verified in CI):

- `THIRD_PARTY_INVENTORY.json` — every locked package/version, declared
  SPDX/license expression, checksum, source, direct/target membership, release
  graph membership, license-file status, policy allow-list and `UNKNOWN` list.
- `THIRD_PARTY_SBOM.cdx.json` — CycloneDX 1.5 JSON SBOM for the release graph
  components (cargo purls, declared licenses, cargo checksums, repository).
- `THIRD_PARTY_LICENSES.md` — collected upstream license/notice texts for the
  release graph (255 external crates); 6 crates whose packages ship no license
  file are explicitly marked **UNKNOWN** with declared expression/repository.

Regenerate/verify:

```bash
python3 minimal/tools/generate_license_inventory.py
python3 minimal/tools/generate_license_inventory.py --check
```

The generator uses only `minimal/Cargo.toml`, `minimal/Cargo.lock`,
`deny.toml`, Cargo metadata/tree for the three release targets and the
locked `.crate`/registry license files; no clock, network or host path is
written into the artifacts. `UNKNOWN` entries are preserved in the inventory
and must not be read as a completed legal review. A qualified licensing
review before external/commercial distribution remains required.

## sing-box (not distributed)

- License: GPL-3.0
- Tested validation baseline: v1.14.4, revision
  `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags include
  `with_gvisor` and `with_quic`, unmodified upstream source.
- ProxyBot does not bundle, redistribute or modify sing-box; the operator must
  install it separately and is responsible for its GPL compliance.
- The Rust-native WireGuard Release Candidate opt-in path (`--transport
  wireguard`) does not use sing-box. SingBox Beta compatibility is the only
  path that invokes it, as a separate process; the legacy `gateway start`
  default remains SingBox Beta compatibility until MIN-26.
- Runtime checks the binary path and runs `sing-box check`; exact version/
  revision/build tags are documented, not enforced by runtime code.
- If ProxyBot later bundles, modifies or commercially distributes sing-box,
  follow `docs/legal/sing-box.md` and ADR-0014 before release; qualified legal
  review is required.

## Rust dependencies (statically linked)

Inventory basis: `cargo metadata --locked --offline --format-version 1` for the
locked graph at this revision: **300 packages including the 3 workspace crates
(`proxybot-min`, `proxybot-core`, `proxybot-engine`), 297 external packages**
(including target-specific and non-release platform crates in the lockfile).
The generated `THIRD_PARTY_INVENTORY.json` records every one; the release graph
union via `cargo tree --target <release-target> --edges normal,build` is **258
packages (255 external + 3 workspace)**; the per-target unique counts are 250
(aarch64-apple-darwin), 252 (x86_64-apple-darwin), 245
(x86_64-pc-windows-msvc). The 42 locked external packages not reachable by
those release target graphs are marked `inReleaseGraph: false` (dev-only,
other-platform or optional/unreachable crates such as `r-efi`, `fiat-crypto`,
`wasm-bindgen`, `winapi`); they are not in the release binary inventory.
`cargo-deny 0.22.3` with `deny.toml` evaluates the three release target graphs;
its gate reports **259 crates** in that cargo-deny target/filter graph (the
small difference from the `cargo tree` union is cargo-deny's graph/feature
selection), all with declared license metadata and no GPL/AGPL-only expression
in the resolved release graph. The generated inventory records declared
license expressions and license-file coverage per package; missing license
metadata or missing license files are reported as `UNKNOWN`, never as success.

### Runtime vs dev-only / target scope

- `hyper-rustls 0.27.11` is declared as a direct **dev-dependency** for the
  local trusted TLS upstream test, but it is **not dev-only** in the actual
  locked graph: `hudsucker 0.25.0` depends on `hyper-rustls` as a normal
  runtime dependency (`cargo tree -i hyper-rustls` shows both paths). It is
  therefore included in the runtime license notice.
- No locked crate is reachable only through a dev edge for any of the three
  release targets. `libc`, `pcap`, and `tun` are macOS-target dependencies;
  `tun` (WTFPL) is not linked into the Windows build.
- Build-dependency crates such as `cc`, `aws-lc-sys`, `cmake`, and
  `zstd-sys` contribute native build code to the binary and remain in the
  license inventory.

### Direct runtime dependencies

| Crate | Version | Declared license (Cargo metadata) | Scope |
|---|---:|---|---|
| `anyhow` | 1.0.105 | `MIT OR Apache-2.0` | all release targets |
| `aws-lc-rs` | 1.20.0 | `ISC AND (Apache-2.0 OR ISC)` | all release targets |
| `axum` | 0.8.9 | `MIT` | all release targets |
| `base64` | 0.22.1 | `MIT OR Apache-2.0` | all release targets |
| `base64` | 0.23.1 | `MIT OR Apache-2.0` | all release targets |
| `boringtun` | 0.7.1 | `BSD-3-Clause` | all release targets |
| `brotli` | 8.0.4 | `BSD-3-Clause AND MIT` | all release targets |
| `brotli` | 9.1.6 | `BSD-3-Clause AND MIT` | all release targets |
| `bytes` | 1.12.2 | `MIT` | all release targets |
| `clap` | 4.6.10 | `MIT OR Apache-2.0` | all release targets |
| `flate2` | 1.1.11 | `MIT OR Apache-2.0` | all release targets |
| `http-body-util` | 0.1.5 | `MIT` | all release targets |
| `hudsucker` | 0.25.0 | `MIT OR Apache-2.0` | all release targets |
| `libc` | 0.2.192 | `MIT OR Apache-2.0` | macOS target |
| `pcap` | 2.5.0 | `MIT OR Apache-2.0` | macOS target |
| `qrcode` | 0.14.1 | `MIT OR Apache-2.0` | all release targets |
| `rusqlite` | 0.44.0 | `MIT` | all release targets |
| `serde` | 1.0.230 | `MIT OR Apache-2.0` | all release targets |
| `serde_json` | 1.0.157 | `MIT OR Apache-2.0` | all release targets |
| `serde_yaml` | 0.9.34+deprecated | `MIT OR Apache-2.0` | all release targets |
| `smoltcp` | 0.14.0 | `0BSD` | all release targets |
| `tokio` | 1.55.0 | `MIT` | all release targets |
| `tokio-stream` | 0.1.19 | `MIT` | all release targets |
| `tracing` | 0.1.45 | `MIT` | all release targets |
| `tracing-subscriber` | 0.3.24 | `MIT` | all release targets |
| `tun` | 0.5.5 | `WTFPL` | macOS target |
| `zeroize` | 1.9.2 | `Apache-2.0 OR MIT` | all release targets |

Direct dev-dependency (also transitive runtime via `hudsucker`): `hyper-rustls
0.27.11` — `Apache-2.0 OR ISC OR MIT`.

### Notable license/notice obligations

- **`tun 0.5.5` — WTFPL** (macOS-only target dependency). The crate manifest and
  upstream README declare WTFPL; it is permissive and imposes no attribution
  requirement, but is an unusual non-OSI license and is allowed explicitly in
  `deny.toml` after review. No WTFPL text is bundled in the crate source; see
  upstream `https://github.com/meh/rust-tun`.
- **`aws-lc-rs 1.20.0`** — `ISC AND (Apache-2.0 OR ISC)`; **`aws-lc-sys
  0.48.0`** — compound expression
  `ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND
  (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)`. The upstream
  `LICENSE` retains AWS-LC, BoringSSL, and OpenSSL-derived notices; retain the
  upstream license/notice file when redistributing the binary.
- **`boringtun 0.7.1`** — `BSD-3-Clause`; transitive WireGuard crypto path
  includes `x25519-dalek 2.0.1` and `curve25519-dalek 4.1.3` (both
  `BSD-3-Clause`). BSD notice/redistribution conditions apply; no endorsement
  may be implied.
- **`smoltcp 0.14.0`** — `0BSD`; `managed 0.8.0` is also `0BSD`. The 0BSD text
  requires retaining the copyright/permission notice in source distributions;
  it imposes no attribution condition on binary use.
- **`webpki-roots 0.26.11` / `1.0.12`** — `CDLA-Permissive-2.0` (root
  certificate data). The CDLA-Permissive-2.0 agreement says a recipient sharing
  the Data must make the agreement text available with the shared Data; review
  whether the embedded root data distribution triggers that notice step, and
  include the license text when distributing the data/binary externally.
- **`ring 0.17.14`** — `Apache-2.0 AND ISC`; upstream includes BoringSSL/other
  notices in `LICENSE`, `LICENSE-BoringSSL`, and `LICENSE-other-bits`; retain
  those notices on redistribution.
- Composite expressions are handled as written by SPDX: e.g. `brotli` /
  `brotli-decompressor` (`BSD-3-Clause AND MIT` / `BSD-3-Clause/MIT`),
  `matchit` (`MIT AND BSD-3-Clause`), `moka` (`(MIT OR Apache-2.0) AND
  Apache-2.0`), `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0`),
  `aws-lc-sys` (above), `r-efi` (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`;
  `deny.toml` accepts the MIT/Apache alternatives rather than the LGPL
  alternative), and `fiat-crypto` (`MIT OR Apache-2.0 OR BSD-1-Clause`, accepted
  through MIT/Apache). No GPL/AGPL-only crate is present in the locked graph.
- Other licenses in the graph are MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause,
  0BSD, ISC, Zlib, BSL-1.0, CC0-1.0, MIT-0, CDLA-Permissive-2.0, WTFPL,
  Unlicense, and Unicode-3.0; all accepted alternatives are covered by
  `deny.toml`'s explicit allow-list. Unknown registries and git sources are
  denied.

### Notice bundle and text coverage

`THIRD_PARTY_LICENSES.md` collects the `LICENSE*`, `COPYING*`, `NOTICE*` and
`UNLICENSE*` files shipped inside each locked `.crate` for the release graph
(458 files across 249 of the 255 external release-graph crates; 2,306,122 bytes
of collected text (LF-normalized) before Markdown wrapping). Six release-graph packages ship no
license/notice file in the crate package and are marked **UNKNOWN** in the
bundle and `THIRD_PARTY_INVENTORY.json`:
`alloc-stdlib 0.2.4`, `alloc-stdlib 0.3.0`, `asn1-rs-impl 0.2.0`,
`boringtun 0.7.1`, `ioctl-sys 0.6.0`, `tun 0.5.5` (their declared expressions
and repository URLs are listed, not fabricated text). This closes the MIN-42
"no upstream texts in archives" packaging gap for the crates that ship texts,
while keeping the remaining text gaps explicit as `UNKNOWN`; it is not a
substitute for qualified legal review, and upstream license files should be
checked if redistribution terms require a specific notice form. Release
archives include this bundle with `THIRD_PARTY.md`, `LICENSE`,
`THIRD_PARTY_INVENTORY.json` and `THIRD_PARTY_SBOM.cdx.json`; the release
manifest also records the inventory/SBOM digests.

### Supply-chain gate

From the repository root:

```bash
# Install pinned tool (once)
cargo install cargo-deny --locked --version 0.22.3

# Fetch the RustSec database once (or let cargo-deny fetch it)
cargo deny --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources
```

CI (`.github/workflows/minimal-ci.yml`) and the release preflight
(`.github/workflows/minimal-release.yml`) run the same checks with cargo-deny
0.22.3 and the release target list in `deny.toml`. The only advisory ignore is
`RUSTSEC-2026-0620` for `curve25519-dalek 4.1.3` with an explicit reason and
`expiry = "2027-06-30"`; no blanket allow is configured. See
`docs/status/2026-12-26-min42-supply-chain.md` for scan evidence, findings,
remediation, and residual risk.

### Locked package license inventory

Generated from `minimal/Cargo.lock` / `cargo metadata --locked --offline`
(297 external packages). Expressions are the values declared by each crate;
check upstream license files for full notice texts before redistribution.

| Crate | Version | License expression |
|---|---:|---|
| `adler2` | 2.0.1 | `0BSD OR MIT OR Apache-2.0` |
| `aead` | 0.5.2 | `MIT OR Apache-2.0` |
| `aho-corasick` | 1.1.5 | `Unlicense OR MIT` |
| `alloc-no-stdlib` | 2.0.4 | `BSD-3-Clause` |
| `alloc-no-stdlib` | 3.0.0 | `BSD-3-Clause` |
| `alloc-stdlib` | 0.2.4 | `BSD-3-Clause` |
| `alloc-stdlib` | 0.3.0 | `BSD-3-Clause` |
| `anstream` | 1.0.1 | `MIT OR Apache-2.0` |
| `anstyle` | 1.0.15 | `MIT OR Apache-2.0` |
| `anstyle-parse` | 1.0.1 | `MIT OR Apache-2.0` |
| `anstyle-query` | 1.1.6 | `MIT OR Apache-2.0` |
| `anstyle-wincon` | 3.0.12 | `MIT OR Apache-2.0` |
| `anyhow` | 1.0.105 | `MIT OR Apache-2.0` |
| `asn1-rs` | 0.7.2 | `MIT OR Apache-2.0` |
| `asn1-rs-derive` | 0.6.0 | `MIT OR Apache-2.0` |
| `asn1-rs-impl` | 0.2.0 | `MIT/Apache-2.0` |
| `async-compression` | 0.4.55 | `MIT OR Apache-2.0` |
| `async-lock` | 3.5.0 | `Apache-2.0 OR MIT` |
| `atomic-waker` | 1.1.2 | `Apache-2.0 OR MIT` |
| `autocfg` | 1.5.2 | `Apache-2.0 OR MIT` |
| `aws-lc-rs` | 1.20.0 | `ISC AND (Apache-2.0 OR ISC)` |
| `aws-lc-sys` | 0.48.0 | `ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)` |
| `axum` | 0.8.9 | `MIT` |
| `axum-core` | 0.5.6 | `MIT` |
| `axum-macros` | 0.5.1 | `MIT` |
| `base64` | 0.22.1 | `MIT OR Apache-2.0` |
| `base64` | 0.23.1 | `MIT OR Apache-2.0` |
| `bit-vec` | 0.9.1 | `Apache-2.0 OR MIT` |
| `bitflags` | 1.3.2 | `MIT/Apache-2.0` |
| `bitflags` | 2.13.2 | `MIT OR Apache-2.0` |
| `blake2` | 0.10.6 | `MIT OR Apache-2.0` |
| `block-buffer` | 0.10.4 | `MIT OR Apache-2.0` |
| `block-buffer` | 0.12.3 | `MIT OR Apache-2.0` |
| `boringtun` | 0.7.1 | `BSD-3-Clause` |
| `brotli` | 8.0.4 | `BSD-3-Clause AND MIT` |
| `brotli` | 9.1.6 | `BSD-3-Clause AND MIT` |
| `brotli-decompressor` | 5.0.3 | `BSD-3-Clause/MIT` |
| `brotli-decompressor` | 6.4.2 | `BSD-3-Clause/MIT` |
| `bstr` | 1.14.0 | `MIT OR Apache-2.0` |
| `bumpalo` | 3.20.4 | `MIT OR Apache-2.0` |
| `byteorder` | 1.5.1 | `Unlicense OR MIT` |
| `bytes` | 1.12.2 | `MIT` |
| `cc` | 1.16.0 | `MIT OR Apache-2.0` |
| `cfg-if` | 1.0.5 | `MIT OR Apache-2.0` |
| `cfg_aliases` | 0.2.2 | `MIT` |
| `chacha20` | 0.10.2 | `MIT OR Apache-2.0` |
| `chacha20` | 0.9.1 | `Apache-2.0 OR MIT` |
| `chacha20poly1305` | 0.10.1 | `Apache-2.0 OR MIT` |
| `cipher` | 0.4.4 | `MIT OR Apache-2.0` |
| `clap` | 4.6.10 | `MIT OR Apache-2.0` |
| `clap_builder` | 4.6.10 | `MIT OR Apache-2.0` |
| `clap_derive` | 4.6.9 | `MIT OR Apache-2.0` |
| `clap_lex` | 1.1.2 | `MIT OR Apache-2.0` |
| `cmake` | 0.1.58 | `MIT OR Apache-2.0` |
| `colorchoice` | 1.0.6 | `MIT OR Apache-2.0` |
| `compression-codecs` | 0.4.50 | `MIT OR Apache-2.0` |
| `compression-core` | 0.4.34 | `MIT OR Apache-2.0` |
| `const-oid` | 0.10.3 | `Apache-2.0 OR MIT` |
| `cpufeatures` | 0.2.17 | `MIT OR Apache-2.0` |
| `cpufeatures` | 0.3.2 | `MIT OR Apache-2.0` |
| `crc32fast` | 1.5.6 | `MIT OR Apache-2.0` |
| `crossbeam-channel` | 0.5.17 | `MIT OR Apache-2.0` |
| `crossbeam-epoch` | 0.9.21 | `MIT OR Apache-2.0` |
| `crossbeam-utils` | 0.8.23 | `MIT OR Apache-2.0` |
| `crypto-common` | 0.1.7 | `MIT OR Apache-2.0` |
| `crypto-common` | 0.2.2 | `MIT OR Apache-2.0` |
| `curve25519-dalek` | 4.1.3 | `BSD-3-Clause` |
| `curve25519-dalek-derive` | 0.1.1 | `MIT/Apache-2.0` |
| `data-encoding` | 2.11.1 | `MIT` |
| `defmt` | 1.2.0 | `MIT OR Apache-2.0` |
| `defmt-macros` | 1.2.0 | `MIT OR Apache-2.0` |
| `defmt-parser` | 1.1.0 | `MIT OR Apache-2.0` |
| `der-parser` | 10.0.0 | `MIT OR Apache-2.0` |
| `deranged` | 0.5.9 | `MIT OR Apache-2.0` |
| `digest` | 0.10.7 | `MIT OR Apache-2.0` |
| `digest` | 0.11.3 | `MIT OR Apache-2.0` |
| `displaydoc` | 0.2.7 | `MIT OR Apache-2.0` |
| `dunce` | 1.0.5 | `CC0-1.0 OR MIT-0 OR Apache-2.0` |
| `equivalent` | 1.0.3 | `Apache-2.0 OR MIT` |
| `errno` | 0.2.8 | `MIT/Apache-2.0` |
| `errno` | 0.3.15 | `MIT OR Apache-2.0` |
| `errno-dragonfly` | 0.1.2 | `MIT` |
| `event-listener` | 5.4.2 | `Apache-2.0 OR MIT` |
| `event-listener-strategy` | 0.5.4 | `Apache-2.0 OR MIT` |
| `fallible-iterator` | 0.3.0 | `MIT/Apache-2.0` |
| `fallible-streaming-iterator` | 0.1.9 | `MIT/Apache-2.0` |
| `fiat-crypto` | 0.2.9 | `MIT OR Apache-2.0 OR BSD-1-Clause` |
| `find-msvc-tools` | 0.1.18 | `MIT OR Apache-2.0` |
| `flate2` | 1.1.11 | `MIT OR Apache-2.0` |
| `foldhash` | 0.2.0 | `Zlib` |
| `form_urlencoded` | 1.2.3 | `MIT OR Apache-2.0` |
| `futures` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-channel` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-core` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-executor` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-io` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-macro` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-sink` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-task` | 0.3.34 | `MIT OR Apache-2.0` |
| `futures-util` | 0.3.34 | `MIT OR Apache-2.0` |
| `generator` | 0.8.17 | `MIT/Apache-2.0` |
| `generic-array` | 0.14.7 | `MIT` |
| `getrandom` | 0.2.17 | `MIT OR Apache-2.0` |
| `getrandom` | 0.4.4 | `MIT OR Apache-2.0` |
| `hash32` | 0.3.1 | `MIT OR Apache-2.0` |
| `hashbrown` | 0.17.2 | `MIT OR Apache-2.0` |
| `hashlink` | 0.12.3 | `MIT OR Apache-2.0` |
| `heapless` | 0.9.4 | `MIT OR Apache-2.0` |
| `heck` | 0.5.0 | `MIT OR Apache-2.0` |
| `hex` | 0.4.3 | `MIT OR Apache-2.0` |
| `hmac` | 0.12.1 | `MIT OR Apache-2.0` |
| `http` | 1.6.0 | `MIT OR Apache-2.0` |
| `http-body` | 1.1.0 | `MIT` |
| `http-body-util` | 0.1.5 | `MIT` |
| `httparse` | 1.10.1 | `MIT OR Apache-2.0` |
| `httpdate` | 1.0.4 | `MIT OR Apache-2.0` |
| `hudsucker` | 0.25.0 | `MIT OR Apache-2.0` |
| `hybrid-array` | 0.4.16 | `MIT OR Apache-2.0` |
| `hyper` | 1.13.1 | `MIT` |
| `hyper-rustls` | 0.27.11 | `Apache-2.0 OR ISC OR MIT` |
| `hyper-tungstenite` | 0.30.0 | `BSD-2-Clause` |
| `hyper-util` | 0.1.22 | `MIT` |
| `indexmap` | 2.15.0 | `Apache-2.0 OR MIT` |
| `inout` | 0.1.4 | `MIT OR Apache-2.0` |
| `ioctl-sys` | 0.6.0 | `MIT OR Apache-2.0` |
| `ip_network` | 0.4.1 | `BSD-2-Clause` |
| `ip_network_table` | 0.2.0 | `BSD-2-Clause` |
| `ip_network_table-deps-treebitmap` | 0.5.0 | `MIT` |
| `is_terminal_polyfill` | 1.70.2 | `MIT OR Apache-2.0` |
| `itoa` | 1.0.19 | `MIT OR Apache-2.0` |
| `jobserver` | 0.1.36 | `MIT OR Apache-2.0` |
| `js-sys` | 0.3.108 | `MIT OR Apache-2.0` |
| `lazy_static` | 1.5.1 | `MIT OR Apache-2.0` |
| `libc` | 0.2.192 | `MIT OR Apache-2.0` |
| `libloading` | 0.8.9 | `ISC` |
| `libsqlite3-sys` | 0.41.0 | `MIT` |
| `lock_api` | 0.4.14 | `MIT OR Apache-2.0` |
| `log` | 0.4.35 | `MIT OR Apache-2.0` |
| `loom` | 0.7.3 | `MIT` |
| `managed` | 0.8.0 | `0BSD` |
| `matchers` | 0.2.0 | `MIT` |
| `matchit` | 0.8.4 | `MIT AND BSD-3-Clause` |
| `memchr` | 2.8.4 | `Unlicense OR MIT` |
| `mime` | 0.3.18 | `MIT OR Apache-2.0` |
| `minimal-lexical` | 0.2.1 | `MIT/Apache-2.0` |
| `miniz_oxide` | 0.9.1 | `MIT OR Zlib OR Apache-2.0` |
| `mio` | 1.2.6 | `MIT` |
| `moka` | 0.12.16 | `(MIT OR Apache-2.0) AND Apache-2.0` |
| `nix` | 0.31.4 | `MIT` |
| `nom` | 7.1.3 | `MIT` |
| `nu-ansi-term` | 0.50.3 | `MIT` |
| `num-bigint` | 0.4.8 | `MIT OR Apache-2.0` |
| `num-conv` | 0.2.2 | `MIT OR Apache-2.0` |
| `num-integer` | 0.1.47 | `MIT OR Apache-2.0` |
| `num-traits` | 0.2.19 | `MIT OR Apache-2.0` |
| `oid-registry` | 0.8.1 | `MIT OR Apache-2.0` |
| `once_cell` | 1.21.4 | `MIT OR Apache-2.0` |
| `once_cell_polyfill` | 1.70.2 | `MIT OR Apache-2.0` |
| `opaque-debug` | 0.3.1 | `MIT OR Apache-2.0` |
| `parking` | 2.2.1 | `Apache-2.0 OR MIT` |
| `parking_lot` | 0.12.5 | `MIT OR Apache-2.0` |
| `parking_lot_core` | 0.9.12 | `MIT OR Apache-2.0` |
| `pcap` | 2.5.0 | `MIT OR Apache-2.0` |
| `pem` | 4.0.1 | `MIT` |
| `percent-encoding` | 2.3.2 | `MIT OR Apache-2.0` |
| `pin-project-lite` | 0.2.19 | `Apache-2.0 OR MIT` |
| `pkg-config` | 0.3.34 | `MIT OR Apache-2.0` |
| `poly1305` | 0.8.0 | `Apache-2.0 OR MIT` |
| `portable-atomic` | 1.15.0 | `Apache-2.0 OR MIT` |
| `powerfmt` | 0.2.1 | `MIT OR Apache-2.0` |
| `proc-macro2` | 1.0.109 | `MIT OR Apache-2.0` |
| `qrcode` | 0.14.1 | `MIT OR Apache-2.0` |
| `quote` | 1.0.47 | `MIT OR Apache-2.0` |
| `r-efi` | 7.2.0 | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` |
| `rand` | 0.10.5 | `MIT OR Apache-2.0` |
| `rand_core` | 0.10.1 | `MIT OR Apache-2.0` |
| `rand_core` | 0.6.4 | `MIT OR Apache-2.0` |
| `rcgen` | 0.14.12 | `MIT OR Apache-2.0` |
| `redox_syscall` | 0.5.18 | `MIT` |
| `regex` | 1.13.2 | `MIT OR Apache-2.0` |
| `regex-automata` | 0.4.19 | `MIT OR Apache-2.0` |
| `regex-syntax` | 0.8.12 | `MIT OR Apache-2.0` |
| `ring` | 0.17.14 | `Apache-2.0 AND ISC` |
| `rsqlite-vfs` | 0.2.0 | `MIT` |
| `rusqlite` | 0.44.0 | `MIT` |
| `rustc_version` | 0.4.1 | `MIT OR Apache-2.0` |
| `rusticata-macros` | 4.1.0 | `MIT/Apache-2.0` |
| `rustls` | 0.23.49 | `Apache-2.0 OR ISC OR MIT` |
| `rustls-pki-types` | 1.16.0 | `MIT OR Apache-2.0` |
| `rustls-webpki` | 0.103.17 | `ISC` |
| `rustversion` | 1.0.23 | `MIT OR Apache-2.0` |
| `ryu` | 1.0.23 | `Apache-2.0 OR BSL-1.0` |
| `scoped-tls` | 1.0.1 | `MIT/Apache-2.0` |
| `scopeguard` | 1.2.0 | `MIT OR Apache-2.0` |
| `semver` | 1.0.28 | `MIT OR Apache-2.0` |
| `serde` | 1.0.230 | `MIT OR Apache-2.0` |
| `serde_core` | 1.0.230 | `MIT OR Apache-2.0` |
| `serde_derive` | 1.0.230 | `MIT OR Apache-2.0` |
| `serde_json` | 1.0.157 | `MIT OR Apache-2.0` |
| `serde_path_to_error` | 0.1.20 | `MIT OR Apache-2.0` |
| `serde_urlencoded` | 0.7.1 | `MIT/Apache-2.0` |
| `serde_yaml` | 0.9.34+deprecated | `MIT OR Apache-2.0` |
| `sha1` | 0.11.0 | `MIT OR Apache-2.0` |
| `sharded-slab` | 0.1.7 | `MIT` |
| `shlex` | 2.0.1 | `MIT OR Apache-2.0` |
| `signal-hook-registry` | 1.4.9 | `MIT OR Apache-2.0` |
| `simd-adler32` | 0.3.10 | `MIT` |
| `slab` | 0.4.12 | `MIT` |
| `smallvec` | 1.16.7 | `MIT OR Apache-2.0` |
| `smoltcp` | 0.14.0 | `0BSD` |
| `socket2` | 0.6.7 | `MIT OR Apache-2.0` |
| `sqlite-wasm-rs` | 0.7.1 | `MIT` |
| `stable_deref_trait` | 1.2.1 | `MIT OR Apache-2.0` |
| `strsim` | 0.11.1 | `MIT` |
| `subtle` | 2.6.1 | `BSD-3-Clause` |
| `syn` | 2.0.119 | `MIT OR Apache-2.0` |
| `syn` | 3.0.10 | `MIT OR Apache-2.0` |
| `sync_wrapper` | 1.0.3 | `Apache-2.0` |
| `synstructure` | 0.13.2 | `MIT` |
| `tagptr` | 0.2.0 | `MIT/Apache-2.0` |
| `thiserror` | 1.0.69 | `MIT OR Apache-2.0` |
| `thiserror` | 2.0.24 | `MIT OR Apache-2.0` |
| `thiserror-impl` | 1.0.69 | `MIT OR Apache-2.0` |
| `thiserror-impl` | 2.0.24 | `MIT OR Apache-2.0` |
| `thread_local` | 1.1.10 | `MIT OR Apache-2.0` |
| `time` | 0.3.55 | `MIT OR Apache-2.0` |
| `time-core` | 0.1.9 | `MIT OR Apache-2.0` |
| `time-macros` | 0.2.32 | `MIT OR Apache-2.0` |
| `tokio` | 1.55.0 | `MIT` |
| `tokio-graceful` | 0.2.2 | `MIT OR Apache-2.0` |
| `tokio-macros` | 2.7.2 | `MIT` |
| `tokio-rustls` | 0.26.6 | `MIT OR Apache-2.0` |
| `tokio-stream` | 0.1.19 | `MIT` |
| `tokio-tungstenite` | 0.30.0 | `MIT` |
| `tokio-util` | 0.7.20 | `MIT` |
| `tower` | 0.5.3 | `MIT` |
| `tower-layer` | 0.3.3 | `MIT` |
| `tower-service` | 0.3.3 | `MIT` |
| `tracing` | 0.1.45 | `MIT` |
| `tracing-attributes` | 0.1.32 | `MIT` |
| `tracing-core` | 0.1.37 | `MIT` |
| `tracing-log` | 0.2.0 | `MIT` |
| `tracing-subscriber` | 0.3.24 | `MIT` |
| `try-lock` | 0.2.5 | `MIT` |
| `tun` | 0.5.5 | `WTFPL` |
| `tungstenite` | 0.30.0 | `MIT OR Apache-2.0` |
| `typenum` | 1.20.1 | `MIT OR Apache-2.0` |
| `unicode-ident` | 1.0.27 | `(MIT OR Apache-2.0) AND Unicode-3.0` |
| `universal-hash` | 0.5.1 | `MIT OR Apache-2.0` |
| `unsafe-libyaml` | 0.2.11 | `MIT` |
| `untrusted` | 0.9.0 | `ISC` |
| `utf8parse` | 0.2.2 | `Apache-2.0 OR MIT` |
| `uuid` | 1.30.0 | `Apache-2.0 OR MIT` |
| `valuable` | 0.1.1 | `MIT` |
| `vcpkg` | 0.2.15 | `MIT/Apache-2.0` |
| `version_check` | 0.9.5 | `MIT/Apache-2.0` |
| `want` | 0.3.2 | `MIT` |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` |
| `wasm-bindgen` | 0.2.131 | `MIT OR Apache-2.0` |
| `wasm-bindgen-macro` | 0.2.131 | `MIT OR Apache-2.0` |
| `wasm-bindgen-macro-support` | 0.2.131 | `MIT OR Apache-2.0` |
| `wasm-bindgen-shared` | 0.2.131 | `MIT OR Apache-2.0` |
| `webpki-roots` | 0.26.11 | `CDLA-Permissive-2.0` |
| `webpki-roots` | 1.0.12 | `CDLA-Permissive-2.0` |
| `winapi` | 0.3.9 | `MIT/Apache-2.0` |
| `winapi-i686-pc-windows-gnu` | 0.4.0 | `MIT/Apache-2.0` |
| `winapi-x86_64-pc-windows-gnu` | 0.4.0 | `MIT/Apache-2.0` |
| `windows-link` | 0.101.0 | `MIT OR Apache-2.0` |
| `windows-link` | 0.2.1 | `MIT OR Apache-2.0` |
| `windows-sys` | 0.101.0 | `MIT OR Apache-2.0` |
| `windows-sys` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows-sys` | 0.52.0 | `MIT OR Apache-2.0` |
| `windows-sys` | 0.61.2 | `MIT OR Apache-2.0` |
| `windows-targets` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_aarch64_gnullvm` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_aarch64_msvc` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows_aarch64_msvc` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_i686_gnu` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows_i686_gnu` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_i686_gnullvm` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_i686_msvc` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows_i686_msvc` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_x86_64_gnu` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows_x86_64_gnu` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_x86_64_gnullvm` | 0.52.6 | `MIT OR Apache-2.0` |
| `windows_x86_64_msvc` | 0.36.1 | `MIT OR Apache-2.0` |
| `windows_x86_64_msvc` | 0.52.6 | `MIT OR Apache-2.0` |
| `x25519-dalek` | 2.0.1 | `BSD-3-Clause` |
| `x509-parser` | 0.18.1 | `MIT OR Apache-2.0` |
| `yasna` | 0.6.0 | `MIT OR Apache-2.0` |
| `zeroize` | 1.9.2 | `Apache-2.0 OR MIT` |
| `zeroize_derive` | 1.5.0 | `Apache-2.0 OR MIT` |
| `zlib-rs` | 0.6.10 | `Zlib` |
| `zmij` | 1.0.23 | `MIT` |
| `zstd` | 0.14.6 | `BSD-3-Clause` |
| `zstd-safe` | 8.5.0 | `BSD-3-Clause` |
| `zstd-sys` | 2.2.1+zstd.1.6.0 | `BSD-3-Clause AND BSD-2-Clause` |
