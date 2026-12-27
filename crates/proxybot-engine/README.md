# proxybot-engine

Shared UI-free ProxyBot runtime (PB2-D1b / MIN-45). Owns the Lite-compatible SQLite
store/schema/migrations, device identity registry, app classification rules, capture event
bus and the typed command/query API with cooperative cancel/shutdown/join lifecycle.

It depends on `proxybot-core` for domain DTOs/contracts and on runtime-only crates
(`rusqlite`, Tokio sync primitives, `aws-lc-rs`, YAML/JSON/base64/tracing). It must never
depend on Rune, axum/Web UI types, Hudsucker, or the embedded Lite frontend.

`minimal/` consumes this crate through thin adapters (`store.rs`, `device_registry.rs`,
`rules.rs`, `capture.rs`, `web.rs`, `gateway_*.rs`). See
`docs/status/2026-12-27-min45-proxybot-engine.md` for the owned slice, remaining MIN-45
runtime assets and verification evidence.

```sh
cargo fmt --manifest-path crates/Cargo.toml --check
cargo test --locked --manifest-path crates/Cargo.toml
cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
sh crates/proxybot-engine/scripts/check-boundary.sh
sh crates/proxybot-core/scripts/check-boundary.sh
```
