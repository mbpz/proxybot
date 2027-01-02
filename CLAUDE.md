# ProxyBot repository guide

The active application is `minimal/`: a Rust CLI with an embedded local web UI.
The explicit HTTP proxy works on macOS and Windows x64. Gateway Beta, pf,
launchd, passive sniffing, and the maintenance commands are macOS only.

## Mandatory agent memory — release packaging policy (2026-12-28)

This rule is repository memory for **all** agents (DeepSeek Harness, Codex/ChatGPT,
Claude, and others) and must be followed across sessions and worktrees:

- **Never build or package release artifacts locally.** Do not run
  `cargo build --release` for `minimal/`, `crates/`, or `desktop/`; do not run
  `minimal/package.sh`, `./minimal/package.ps1`, Desktop preview/packaging/tarball/ZIP
  scripts, or local release packaging gates, unless the user explicitly requests a
  local build in the current task.
- **GitHub Actions CI is the only packaging/release-build path.** Release binaries,
  tarballs, ZIPs, App/Preview bundles, assets, checksums, and release manifests must
  be produced by CI workflows under `.github/workflows/`, then downloaded and
  verified read-only by agents.
- Local work is limited to source inspection, lightweight debug/unit tests,
  formatting/lint, read-only artifact verification, and real-device tests using
  already-published CI artifacts. Do not create duplicate `target/` or
  `/private/tmp/*-target` release build directories, and never run concurrent
  release builds.
- If CI has no suitable artifact, report `BLOCKED` and ask the user; do not fall back
  to local release packaging. Rationale: local release builds previously exhausted
  RAM and SSD space and slowed every agent and host task.

## Source map

- `minimal/src/main.rs`: CLI and server composition.
- `minimal/src/platform.rs`: operating system paths, LAN address, browser launch.
- `minimal/src/capture.rs`, `ca.rs`, `store.rs`, `rules.rs`: capture, CA, persistence, classification.
- `minimal/src/web.rs` and `minimal/web/`: HTTP API and embedded UI.
- `minimal/src/gateway*.rs`, `launchd.rs`, `sniff.rs`, `tun_probe.rs`: macOS-only paths.
- `.github/workflows/minimal-ci.yml`: macOS and Windows checks.
- `.github/workflows/minimal-release.yml`: tag-push macOS tarball and Windows ZIP release.
- `.github/workflows/minimal-trial-build.yml`: manual read-only trial builds that never publish.

## Public documentation structure

Keep the user-facing product model consistent across README, GitHub Pages and
the manuals:

- **Two traffic modes** are the top level: HTTP proxy mode is the recommended
  supported core; Gateway mode is the macOS Beta fallback. WireGuard is an
  advanced experimental transport inside Gateway, not a third user-facing mode.
- **Two product forms** are separate from the modes: Lite is the CLI plus
  browser UI, and Desktop is the macOS Preview. Do not present them as modes.
- `README.md` and `README.zh-CN.md` are product entry pages. `docs/index.md` and
  `docs/zh/index.md` are the GitHub Pages entry pages. Keep both at the same
  product level: mode choice, product-form choice, user value, short first-test
  path, then links to detailed procedures.
- `docs/manual.md` and `docs/zh/manual.md` are the canonical beginner manuals.
  Organize each around choosing a mode first, then give each mode one complete
  procedure with prerequisites, verification and recovery. The
  `getting-started` pages are short pointers to the manual; do not duplicate
  another set of steps there.
- `docs/roadmap.md` and `docs/zh/roadmap.md` describe user-facing product state,
  Beta/Preview boundaries and uncommitted direction. Put release evidence,
  internal item IDs and exact verification ledgers in `docs/status.md`,
  `docs/status/`, release reports or the release checklist.
- `docs/gateway-beta.md` is the detailed Gateway reference, not onboarding.
  User pages should link to the manual for normal setup and use the Gateway
  reference only for prerequisites, compatibility, coverage and recovery.
- Update the English and Chinese entry pages, manual and roadmap together when
  the product model or published support boundary changes.

## Local checks

```bash
cargo test --locked --manifest-path minimal/Cargo.toml
```

Release builds and packaging are CI-only (see mandatory agent memory above).

Do not commit generated binaries, captured traffic, local CAs, private keys,
or downloaded dependencies. Documentation must distinguish platform support
and local verification from published releases. Historical design records under
`docs/history/` and accepted ADRs describe past decisions, not current code.
