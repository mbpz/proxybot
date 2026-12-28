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

## Local checks

```bash
cargo test --locked --manifest-path minimal/Cargo.toml
```

Release builds and packaging are CI-only (see mandatory agent memory above).

Do not commit generated binaries, captured traffic, local CAs, private keys,
or downloaded dependencies. Documentation must distinguish platform support
and local verification from published releases. Historical design records under
`docs/history/` and accepted ADRs describe past decisions, not current code.
