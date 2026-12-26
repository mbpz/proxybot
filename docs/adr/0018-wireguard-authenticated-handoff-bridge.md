# ADR-0018: Authenticated WireGuard handoff bridge into capture

- **Status:** Proposed
- **Date:** 2026-12-26
- **Phase:** Gateway Release R10 (MIN-25 hardening)
- **Related:** ADR-0015, ADR-0016, ADR-0017, MIN-19 handoff, MIN-21 device registry

## Context

The native WireGuard data plane already produced a typed
`PeerContext { transport: WireGuard, transport_peer_id: public key,
tunnel_addr, identity: TransportConfirmed }`, but `LocalTransparentHandoff`
only connected to the transparent adapter and lost that context. The adapter
signed gateway/unknown tokens, so capture and the MIN-21 registry could not
create a transport-confirmed `device_id` for native WireGuard traffic. The
bridge must use the authenticated MIN-19 handoff primitive, must not trust
client-supplied headers, and must not log tokens or HMAC keys.

## Decision

1. **Per-stream signed peer token.** The WireGuard daemon creates a
   per-instance `HandoffSigner` and writes the instance key file (mode 0600,
   owner-only parent) at the shared handoff path. `LocalTransparentHandoff`
   signs exactly one `HandoffPeer::wireguard_peer(public_key, tunnel_addr,
   display_name)` token per TCP stream and sends a bounded preamble
   `PBWG1 <token>\r\n` before the original HTTP/TLS bytes. The token is
   short-lived as a bearer credential in memory only; it is never included in
   status, events, logs, or the database.
2. **Adapter verifies before forwarding.** The transparent adapter verifies
   the preamble with the existing `HandoffRuntime::verify_token` against the
   shared key file and requires `HandoffPeer::WireGuardPeer`. A forged token,
   a token for another transport, or a preamble without a verifier closes the
   connection and never reaches the Hudsucker proxy. Valid tokens are passed
   unchanged on the CONNECT header for TLS and as the one authenticated
   handoff header on rewritten HTTP/80 requests. Client-supplied
   `X-ProxyBot-*` headers are still stripped unconditionally.
3. **Capture remains the final verifier.** Capture (MIN-19) re-verifies the
   HMAC token and resolves it through the typed handoff path. A verified
   WireGuard peer establishes confirmed identity for CONNECT and also for
   plain HTTP/80; TUN/sing-box plain HTTP stays gateway/unknown. Registry
   observation then creates or updates the MIN-21 confirmed device keyed by
   public key, with tunnel address as mutable metadata.
4. **Key lifecycle and location.** Default key material moves from the
   predictable `/tmp/proxybot-gateway/handoff.json` to the user-private data
   directory (`platform::data_dir()/gateway-handoff.json`), still overridable
   by `PROXYBOT_HANDOFF_KEY_FILE`. The daemon tightens its parent to 0700,
   rejects symlinks/foreign owners, writes atomically with 0600, and removes
   the key only if its own instance id matches. Stop/restart or a new daemon
   instance invalidates previous tokens through the existing HMAC/key-file
   rotation checks.
5. **Bounded bridge exposure.** The transparent adapter caps concurrent tasks
   at 256 with a semaphore (connections over the cap are dropped), retains its
   16 KiB peek limit, and the preamble line is limited to 8 KiB. Existing
   WireGuard limits remain: bounded peer/TCP/DNS/pending queues.

## Consequences

- Native WireGuard capture now gets the same confirmed public-key/tunnel
  identity as the typed `PeerContext`, including real HTTPS MITM capture; no
  application-login identity is inferred and no tunnel peer is treated as an
  app user.
- The shared handoff file is a trust anchor between two same-user local
  processes. Anyone who can read the file or misuse the same UID can mint
  tokens; OS file permissions and same-user process isolation remain the
  boundary. Independent key-chain or process attestation is out of scope.
- The adapter still has no per-connection first-byte timeout for ordinary
  HTTP/TLS clients; the 256 connection cap bounds the denial-of-service
  surface but does not eliminate slowloris slot occupancy.
- The TLS test uses a local test CA and rustls upstream. It proves the
  Hudsucker MITM wiring, not public-CA interoperability or physical-device
  behavior.

## Evidence

- `minimal/src/wireguard_runtime.rs`:
  `wireguard_typed_handoff_reaches_real_hudsucker_capture_and_confirmed_registry_device`,
  `wireguard_typed_handoff_reaches_real_hudsucker_tls_mitm_with_confirmed_device`,
  `tcp_connection_limit_is_enforced_for_extra_connections`,
  `slow_handoff_sink_backpressures_wireguard_without_unbounded_queue_growth`,
  `malformed_packet_classifiers_are_boundary_safe`.
- `minimal/src/transparent.rs`:
  `wireguard_preamble_requires_verified_wireguard_peer_token`.
- `minimal/Cargo.toml` adds test-only `hyper-rustls` (already in `Cargo.lock`)
  to configure a local trusted upstream TLS connector.
- `cargo test --locked --manifest-path minimal/Cargo.toml` and strict clippy
  results are recorded in the R10 status report.
