# MIN-42 (GW-R10c) delivery dependency vulnerability and license gate

Date: 2026-12-26
Branch: `claude/gateway-r10c-supply-chain`
Status: real RustSec advisory scan performed locally with cargo-deny 0.22.3;
full Rust tests and clippy passed locally. No root/TUN/pf/launchd or physical
device validation was performed.

## 1. Tool and advisory database provenance

- `cargo-deny 0.22.3` (installed from crates.io into an isolated temporary
  root; sha/tool install log in local evidence).
- `cargo 1.100.1` / `rustc 1.100.1` (homebrew, macOS arm64 host).
- Advisory database source: `https://github.com/rustsec/advisory-db`, cloned
  at commit **`bc59f0e1a3b483937cc168f612e1fee83e0216ec`** (commit date
  **`2026-12-24T13:07:25+01:00`**).
- Scan command (after config is checked into the repo):

```bash
# local offline verification against the exact cloned commit above:
CARGO_HOME="$HOME/.cargo" cargo-deny --offline \
  --manifest-path minimal/Cargo.toml --config deny.toml \
  check advisories licenses sources

# CI/release form (fetches/updates the RustSec DB, then runs the same gate):
cargo deny --manifest-path minimal/Cargo.toml --config deny.toml \
  check advisories licenses sources
```

The local offline run used a cloned `advisory-db` cache; `cargo-deny` itself
fetches the latest RustSec DB in CI and applies the same `deny.toml` policy.
No `cargo-audit` or OSV scan was run; this report only claims what was actually
scanned by cargo-deny against the RustSec revision above.

## 2. Pre-remediation scan (raw findings)

Initial graph: `minimal/Cargo.lock` at main `5ee9147` (before upgrades).
`cargo-deny --format json ... check advisories licenses sources` exited 1 with
the following advisory/yanked diagnostics (raw JSON captured locally in
`/tmp/r10c-deny-scan.err` during the run):

### Vulnerabilities / unmaintained advisories (errors)

| Advisory | Package/version | Finding | Impact path | Remediation |
|---|---|---|---|---|
| `RUSTSEC-2026-0459` (CVE-2026-119375, GHSA-72w2-rjgg-q729) | `libsqlite3-sys 0.35.0` | Bundled SQLite uninitialized page-cache/WAL memory exposure; patched `>=0.39.0` | `proxybot-min -> rusqlite 0.37.0 -> libsqlite3-sys 0.35.0` | Upgraded `rusqlite` to `0.44.0` and `libsqlite3-sys` to `0.41.0`; no ignore. |
| `RUSTSEC-2026-0620` | `curve25519-dalek 4.1.3` | AVX-512 backend scalar-multiplication arithmetic bug; patched `>=5.1.0` | `proxybot-min -> boringtun 0.7.1 -> x25519-dalek 2.0.1 -> curve25519-dalek 4.1.3` | Not upgradable in current graph: `x25519-dalek 2.0.1` requires `curve25519-dalek ^4` and `boringtun 0.7.1` is latest. Stable release builds use the default backend; advisory applies only when nightly AVX-512 backend is enabled; x-only X25519 multiplication is unaffected. Minimal ignore with expiry `2027-06-30` and explicit reason in `deny.toml`; residual risk below. |
| `RUSTSEC-2026-0543` | `chrono 0.4.45` | Unmaintained crate (all versions), no vulnerability/CVE | `proxybot-min -> chrono` (direct) | Removed dependency: replaced only used RFC3339/HH:MM:SS formatting with dependency-free `minimal/src/clock.rs`; no ignore. |
| `RUSTSEC-2026-0649` | `serde_json 1.0.154` | `RawValue` deserialization from `Map` skips JSON validation; patched `>=1.0.157` | `proxybot-min -> serde_json` (direct), `proxybot-min -> axum 0.8.9 -> serde_json` | Upgraded to `serde_json 1.0.157`; no ignore. |
| `RUSTSEC-2026-0650` | `serde_json 1.0.154` | Parsing crafted `Value` can overflow stack (DoS); patched `>=1.0.157` | same as above | Upgraded to `serde_json 1.0.157`; no ignore. |
| `RUSTSEC-2026-0659` | `serde_json 1.0.154` | Non-UTF-8 bool map-key error can trigger UB; patched `>=1.0.156` | same as above | Upgraded to `serde_json 1.0.157`; no ignore. |

### Yanked-crate warnings (not advisories, but gate warnings)

`pin-project-lite 0.2.17` (via axum/hudsucker/etc.), `serde 1.0.229`,
`serde_core 1.0.229`, `serde_derive 1.0.229` were reported yanked by cargo-deny.
Upgraded to `pin-project-lite 0.2.19` and `serde`/`serde_core`/`serde_derive
1.0.230`; final scan has no yanked warnings.

### License/source scan

The first run used a temporary broad allow-list only to inspect the graph and
emitted three unused-allowance warnings; no unlicensed crate or disallowed
GPL-only crate was found. The committed `deny.toml` now uses the minimal
explicit allow-list matching the final graph and produces no license warnings
or errors.

## 3. Final post-remediation scan evidence

`minimal/Cargo.lock` was updated with `cargo update` after the targeted
upgrades (also updating compatible transitive crates; see lockfile diff).
Final real scan against the advisory DB commit above:

```text
$ /tmp/proxybot-r10c-tools/bin/cargo-deny --version
cargo-deny 0.22.3

$ /tmp/proxybot-r10c-tools/bin/cargo-deny --offline --manifest-path minimal/Cargo.toml \
    --config deny.toml check advisories licenses sources
advisories ok, licenses ok, sources ok
```

Human run exit code 0; JSON summary from the same run:

```json
{"fields":{"advisories":{"errors":0,"helps":0,"notes":2,"warnings":0},
"licenses":{"errors":0,"helps":259,"notes":0,"warnings":0},
"sources":{"errors":0,"helps":0,"notes":0,"warnings":0}},"type":"summary"}
```

The two advisory **notes** are the explicit ignored-advisory note for
`RUSTSEC-2026-0620` (with inclusion path `curve25519-dalek 4.1.3 -> x25519-dalek
2.0.1 -> boringtun 0.7.1 -> proxybot-min`) and its explanatory note. This is
not a claim of zero advisories: the one ignored AVX-512-only advisory remains
in the graph under the expiring, reasoned policy below.

`cargo-deny` gathered **259 crates** for the three configured release target
graphs. The full lockfile metadata has 298 packages including `proxybot-min`
(297 external packages, including target-specific/non-release platform crates
in the lockfile).

## 4. License conclusions and notice obligations

Full inventory and notice guide: `minimal/THIRD_PARTY.md` (regenerated from
`cargo metadata --locked --offline`; includes every locked package/version
license expression).

- **Runtime vs dev-only:** `hyper-rustls 0.27.11` is declared direct dev-only
  in `minimal/Cargo.toml` but is also a **normal runtime dependency of
  `hudsucker 0.25.0`** (`cargo tree -i hyper-rustls` shows both edges). It is
  therefore part of runtime distribution, not a dev-only exclusion. For all
  three release targets, the filtered dependency graph has no crate reachable
  only via a dev edge. `libc`, `pcap`, and `tun` are macOS-target dependencies;
  `tun` (WTFPL) is not in the Windows build.
- **`tun 0.5.5` — WTFPL** (macOS target): permissive, no attribution condition,
  but unusual/non-OSI; explicitly allowed in `deny.toml` only for this
  reviewed graph. No WTFPL text ships in the crate; see upstream
  `https://github.com/meh/rust-tun`.
- **`aws-lc-rs 1.20.0` / `aws-lc-sys 0.48.0`**: `ISC AND (Apache-2.0 OR ISC)`
  plus the compound `aws-lc-sys` expression. Upstream `LICENSE` includes
  AWS-LC, BoringSSL, and OpenSSL-derived notices; those notices must be
  retained when redistributing the binary.
- **`boringtun 0.7.1`** `BSD-3-Clause` (with `x25519-dalek`/
  `curve25519-dalek` also BSD-3-Clause): retain copyright, conditions, and
  disclaimer; no endorsement. **`smoltcp 0.14.0`** and `managed` are `0BSD`
  (retain notice in source distributions; permissive for binaries).
- **`webpki-roots`** `CDLA-Permissive-2.0` (root certificate data): review the
  agreement's “make agreement text available with shared Data” obligation when
  distributing the embedded root data/binary.
- **`ring 0.17.14`** (`Apache-2.0 AND ISC`, includes `LICENSE-BoringSSL` and
  `LICENSE-other-bits`), `moka`, `unicode-ident`, `brotli`,
  `brotli-decompressor`, `matchit`, and other compound expressions are accepted
  as declared in `THIRD_PARTY.md`; no GPL/AGPL-only crate is present.
  `r-efi` and `fiat-crypto` OR expressions are satisfied via MIT/Apache
  alternatives (not via LGPL/BSD-1-Clause alternatives).
- Release archives include `LICENSE` and `minimal/THIRD_PARTY.md`; they do not
  bundle full upstream license-text bundles. That is a residual notice gap for
  external/commercial redistribution (see below), not a license compatibility
  claim.

## 5. Reproducible gate and CI/release integration

- Repository gate config: `deny.toml` at repository root.
  - `[graph] targets`: `aarch64-apple-darwin`, `x86_64-apple-darwin`,
    `x86_64-pc-windows-msvc`; `all-features = false`.
  - `[advisories]`: RustSec DB; exactly one ignore entry:
    `RUSTSEC-2026-0620` with `expiry = "2027-06-30"` and an explicit reason.
    No blanket advisory allow; unused ignored advisories warn by cargo-deny
    default.
  - `[licenses]`: minimal explicit allow-list: `0BSD`, `Apache-2.0`,
    `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CC0-1.0`,
    `CDLA-Permissive-2.0`, `ISC`, `MIT`, `MIT-0`, `Unicode-3.0`, `Unlicense`,
    `WTFPL`, `Zlib`.
  - `[sources]`: crates.io only; unknown registries/git denied.
- `.github/workflows/minimal-ci.yml`: new `supply-chain` job installs pinned
  `cargo-deny 0.22.3`, fetches locked crates, and runs
  `cargo deny --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources`;
  `deny.toml` added to path triggers.
- `.github/workflows/minimal-release.yml`: same pinned gate runs as a
  `supply-chain` job after tag/version validation; `build`, `build-windows`,
  and `publish` depend on it, so a failing advisory/license/source check blocks
  release publication.
- Local reproduction command (requires cargo-deny 0.22.3 and network for the
  advisory DB, or a cached clone):

```bash
cargo install cargo-deny --locked --version 0.22.3
cargo fetch --locked --manifest-path minimal/Cargo.toml
cargo deny --manifest-path minimal/Cargo.toml --config deny.toml \
  check advisories licenses sources
```

## 6. Verification run locally

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`:
  **150 passed, 0 failed, 2 ignored** (2 existing manual release-benchmark
  tests ignored by test annotation).
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`:
  passed.
- `cargo-deny 0.22.3` final gate: `advisories ok, licenses ok, sources ok`
  (exit 0; JSON summary above).
- `bash .github/scripts/test-validate-release-tag.sh`: passed (workflow
  structure/runner/release invariants).
- YAML parse of edited CI/release workflows and `git diff --check`: passed.

## 7. Residual risks and follow-up

- **`RUSTSEC-2026-0620` ignore is time-boxed to 2027-06-30.** It applies only
  when the AVX-512 backend is enabled (nightly/rustc cfg or target features on
  x86_64); the current standard stable release toolchain does not enable it,
  and X25519 x-only multiplication is unaffected. However, the crate version
  remains vulnerable if release builds change to nightly/AVX-512 or if a new
  dependent enables that backend. Upgrade when `boringtun`/`x25519-dalek`
  supports `curve25519-dalek >=5.1.0`; cargo-deny will fail the gate after the
  expiry if the ignore is not renewed or removed with evidence.
- Audit scope is RustSec crates advisories at the DB revision above; it is not
  a guarantee against future advisories or non-Rust/native code CVEs. CI will
  fetch the latest RustSec DB; offline/local runs use the recorded clone.
- License metadata is declared SPDX from crate manifests; cargo-deny checks
  it, but this is not legal advice. Release packaging currently includes only
  `LICENSE` and `THIRD_PARTY.md`, not a complete bundle of upstream copyright
  notices/license texts (notably CDLA-Permissive-2.0 agreement text, BSD/ISC
  notice texts, BoringSSL/OpenSSL notices in `aws-lc-sys`/`ring`, and WTFPL
  text reference). Before external/commercial redistribution, generate/attach
  the complete third-party notice bundle and obtain legal review.
- `cargo update` advanced compatible transitive crates to resolve yanked
  versions/advisories; full test suite/clippy passed locally, but no release
  binary was rebuilt or uploaded, and no physical/device/root validation was
  performed.
