# ProxyBot agent instructions

All coding agents must read and follow `CLAUDE.md` in this repository. It is the
shared repository memory for DeepSeek Harness, Codex/ChatGPT, Claude, and other
agents.

## Mandatory agent memory — release packaging policy (2026-12-28)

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

See `CLAUDE.md` for the source map, platform boundaries, and local-check rules.
