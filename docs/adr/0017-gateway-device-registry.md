# ADR-0017: Gateway device registry and confirmed/inferred identities

- **Status:** Proposed
- **Date:** 2026-12-26
- **Phase:** Gateway Release R6 (MIN-21)
- **Related:** ADR-0009, ADR-0015, ADR-0016, MIN-18 peer store, MIN-19
  authenticated handoff, MIN-20 policy

## Context

Gateway traffic can now arrive through two transports with different identity
strength: WireGuard has a transport-confirmed public key and tunnel address;
sing-box/TUN only has an inferred source IP. Capture rows already had
`device_id`, `identity_source` and `confidence` columns, but nothing populated
`device_id` or maintained a durable, user-manageable device record. A stable
identity must not be guessed from time, domain, port, display name, tunnel
address or reused source IP, and must never be presented as an application
login identity.

## Decision

1. **Registry storage.** `minimal/src/device_registry.rs` adds an additive
   SQLite `devices` table to the same history database used by `Store`.
   `Store::open` runs the migration for new and legacy databases without
   rewriting existing `requests` rows. Each record has a random stable
   `device_id`, transport, typed identity source/confidence, public key/tunnel
   address or TUN source IP, display name, notes, status (`active`/`revoked`),
   network/generation/instance metadata, first/last seen, last session,
   session count and revocation timestamps.
2. **Identity rules.**
   - WireGuard is keyed **only** by its transport-confirmed public key. Tunnel
     address is mutable metadata and never the key; a different public key with
     the same tunnel address is a new device.
   - TUN is `inferred` from source IP and scoped to the authenticated handoff's
     network + instance + generation + source IP. A later generation/instance
     reusing that IP creates a new observation instead of merging identities.
     These rows are explicitly `identity_source=tun_source_ip`,
     `confidence=inferred`, never transport-confirmed.
   - Unknown handoffs get no `device_id`. Revoked keys stay reserved and
     resolving them returns `Revoked`; capture demotes revoked handoffs to
     gateway/unknown with no device_id, client IP or confirmed marker. Hard
     delete removes the registry row and unlinks historical `requests.device_id`
     references; revocation preserves attribution history.
   - Display names are editable labels, not identity. Duplicate labels are
     disambiguated on automatic registration and rename conflicts are rejected;
     two same-name/same-host peers remain distinct by `device_id`.
3. **Capture/handoff integration.** The registry consumes the typed
   `VerifiedHandoff` (MIN-19) rather than raw headers. On CONNECT or trusted
   `with_verified_handoff`, `CaptureHandler` resolves an active device and
   stores its `device_id` with the existing `identity_source`/`confidence`
   values. `Store::sources` now returns the actual `device_id`. No
   `application_user`/login identity is introduced or inferred.
4. **API/UI.** Loopback APIs expose registry records and explicit operations:
   `GET /api/registry/devices`, `GET /api/registry/devices/{id}`,
   `POST .../{id}/rename` (display name + optional notes),
   `POST .../{id}/revoke`, and `POST .../{id}/delete`. The web detail view maps
   `device_id` to the registry display name (falling back to the stable id);
   identity/confidence remain shown separately. Existing `/api/devices`
   source summaries remain compatible and now carry `device_id`.
5. **Compatibility.** `PeerContext` identity semantics, `HandoffTransport`
   values, `identity_source` and `confidence` strings remain unchanged.
   MIN-20 can use the stored network/generation/session metadata for later
   policies without deriving identity from policy observation. The registry
   does not add an application-user column or assume transport peer equals
   logged-in account.

## Consequences

- WireGuard device IDs survive restart, address changes and network generation
  changes; TUN inferred observations remain deliberately generation-scoped.
- Revoked devices can remain in audit history while new capture associations
  are blocked; delete is a privacy-oriented irreversible unlink and should be
  chosen explicitly.
- The registry records a TUN observation per gateway instance/generation; the
  same physical device may therefore appear as new inferred rows after restart.
  That is intentional: source IP is not proof of identity.
- No physical multi-device or browser UI automation was added in this change;
  local Rust integration tests cover real authenticated capture handoffs and
  the SQLite/API data contract.

## Evidence

- `minimal/src/device_registry.rs` tests: confirmed public-key stability and
  restart persistence, address reuse separation, duplicate-name handling,
  TUN inferred generation-scoped IP reuse, revocation/delete/unknown,
  legacy DB migration.
- `minimal/src/capture.rs` tests: two WireGuard peers on the same host keep
  distinct device IDs; revoked peer is demoted to gateway/unknown with no
  device; inferred/confirmed fields match registry rows.
- Commands: `cargo test --locked --manifest-path minimal/Cargo.toml`,
  `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`.
