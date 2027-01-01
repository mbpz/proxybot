<p align="center">
  <img src="../../brand/ProxyBot.svg" width="104" height="104" alt="ProxyBot logo">
</p>

# proxybot-core

UI-free ProxyBot domain types and Lite behavior contracts (PB2-D1a / MIN-44; hardened by PB2-D1a-R / MIN-46).

This crate is the shared vocabulary for the current Lite CLI/embedded Web app and the
future Rune desktop / engine consumers. It depends only on `serde`; it must never depend
on Rune, axum/Web types, SQLite/connection types, Tokio, sockets, or the filesystem.

- DTOs / errors / command-query-event contract: `src/{api,error,contract}.rs`
- Gateway snapshot + `/api/gateway/status` read model: `src/gateway.rs`, `src/traffic.rs`
- Identity/confidence + device registry DTOs: `src/identity.rs`
- Request filter/pagination, WS/TLS observability, schema baseline: `src/{request,observability,schema}.rs`
- Rules classification (`RulesDocument::classify`): `src/api.rs`
- Lite behavior baseline: `docs/status/2026-12-27-min44-proxybot-core-baseline.md`
- MIN-46 drift audit, differential matrix and residual risks: `docs/status/2026-12-27-min46-proxybot-core-drift-audit.md`

Run from the repository root:

```sh
cargo fmt --manifest-path crates/Cargo.toml --check
cargo test --locked --manifest-path crates/Cargo.toml
cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
sh crates/proxybot-core/scripts/check-boundary.sh
```

As of PB2-D1b (MIN-45 / `crates/proxybot-engine`), `minimal/` wires `proxybot-core` and
`proxybot-engine` on its normal/release edge through thin adapters while keeping CLI/Web
behavior, SQLite compatibility and the release line unchanged. The MIN-46 differential
harness (`minimal/src/core_parity_tests.rs`, plus `#[cfg(test)]` modules in
`gateway_ui.rs`/`web.rs`) now runs against those shared types/engine-backed handlers.
The golden `tests/fixtures/lite-api-*.json` files are responses captured from a real
local `proxybot start` smoke at main `ee6f963` (`minimal/` identical to `51204db`).

The MIN-46 parity tests feed the same input to the real Lite SQLite/predicate/handler
code and to this crate and compare the results (JSON field order, filter SQL/live
behavior, cursor/limit semantics, identity keys and validation/error wording, Gateway
freshness/counters, rules classification, WS/TLS limits and schema columns). See the
MIN-46 report for the matrix and the two confirmed error-contract fixes
(`request not found`, `invalid rules: …`).
