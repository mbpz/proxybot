# ADR-0016: Rust-native WireGuard transport data plane (GW-R2)

- **Status:** Proposed
- **Date:** 2026-12-26
- **Phase:** Gateway Release R2 (MIN-17)
- **Related:** MIN-15 plan, ADR-0015, MIN-18 peer store, MIN-19 capture
  identity handoff, MIN-20 policy, MIN-26 default switch

## Context

GW-R1 established `GatewayTransport` and a real sing-box compatibility
adapter. The Release target is a Rust-native WireGuard data plane that does
not require root, TUN, pf, sing-box, or a Python/Node bridge. MIN-17 must
produce a working core rather than another unavailable stub, while keeping
the default backend on sing-box until MIN-26 and leaving final authenticated
capture identity to MIN-19.

## Decision

1. **Protocol and crypto are dependency-backed.** `minimal/src/wireguard_runtime.rs`
   uses `boringtun 0.7.1` (BSD-3-Clause) for Noise_IKpsk2 handshakes,
   encryption/decryption, sessions and timers; it uses the already-present
   `aws-lc-rs`/peer-store keys rather than implementing cryptography.
   `smoltcp 0.14.0` (0BSD) provides the userspace IPv4/TCP/UDP stack. No
   external `wg`, `wg-quick`, `wireguard-go`, sing-box, Python or Node process
   is invoked. `Cargo.lock` is updated with both crates.
2. **Authorization follows the persisted peer store.** The runtime opens
   `wireguard_peer::WireGuardPeerManager` state, takes
   `runtime_material()` (server key, listen port, server tunnel address,
   active peer public keys/tunnel IPs/AllowedIPs), and creates one boringtun
   `Tunn` per active peer. Unknown handshake public keys are rejected before
   decapsulation. The runtime reloads the peer file every 250 ms: revoked or
   reissued peers are removed and their streams aborted, newly active peers
   are added, and total peers/connections/buffers/events are bounded. Server
   key rotation requires a runtime restart; it is detected and reported.
3. **Typed transport-confirmed identity.** Decrypted packets are accepted only
   when their IPv4 source is in that peer's allowed IPs. TCP streams are
   handed to `PeerHandoff` as a `HandoffRequest` containing
   `PeerContext { transport: WireGuard, transport_peer_id: public key,
   tunnel_addr, identity: TransportConfirmed }` plus destination. `PeerContext`
   also carries recent handshake timestamp, rx/tx byte counters and last
   session error. Sing-box peers remain `InferredSourceIp`/`Unknown`.
4. **TCP/MITM handoff is explicit and not overclaimed.** The default
   `LocalTransparentHandoff` connects to the existing local transparent
   adapter (`127.0.0.1:8089`), which hands off to the Hudsucker explicit proxy.
   R2 does not add spoofable capture headers or claim their identity is
   authenticated; the typed context reaches the handoff seam only. MIN-19 owns
   final authenticated local IPC/capture ingress and defense against local
   forgery. An in-memory `RecordingHandoff` test proves the typed peer context
   and bidirectional TCP loop through boringtun/smoltcp to a local target; a
   separate integration test drives the real `minimal::transparent::serve`
   adapter (plain HTTP fake proxy path) from the WireGuard TCP stream.
5. **IPv4-first, fail-closed boundaries.** The netstack accepts IPv4 TCP to
   ports 80/443 (AnyIP destination, so the client can keep normal
   `AllowedIPs = 0.0.0.0/0`), and UDP/53 to the server tunnel address.
   `wireguard_peer` already defaults device DNS to `10.7.0.1`; the runtime
   relays UDP/53 to a configurable connected upstream (default `1.1.1.1:53`)
   as a non-blocking main-loop pipeline with a bounded pending map (64 entries,
   3s expiry), rewritten txids and connected-socket source filtering; the
   worker never waits for DNS network I/O. IPv6 payloads, TCP other than
   80/443, UDP other than port 53 at the server address, and non-TCP/UDP IPv4
   payloads are dropped and counted. No IPv6 no-leak, QUIC blocking, DNS
   policy or complete UDP policy claim is made; MIN-20 owns those.
6. **Lifecycle and default remain explicit.** `WireGuardTransport` implements
   the full `GatewayTransport` contract (preflight/start/stop/status/snapshot),
   requires no root/TUN/pf and reports `Stopped`/`Running`/`RecoveryFailed`.
   `gateway start --transport wireguard` is opt-in and launches a detached
   `gateway wireguard-daemon` process with sanitized status (no private keys)
   under the user-private `<data-dir>/wireguard-daemon/` directory (0700 owner
   check, symlink refusal, state/log 0600); SIGTERM cleanup and
   `gateway stop/status` awareness use canonical `ps` command + start-time
   ownership revalidation before any signal. The default `gateway start`
   remains `SingBoxTransport`; `LEGACY_DEFAULT_TRANSPORT` is still `SingBox`
   until MIN-26. Both preflight paths reject a second active backend where
   observable; stopping releases the UDP port and joins the worker thread.

## Consequences

- Real encrypted WireGuard handshakes and TCP traffic can be tested in Rust
  without root or external binaries, including unknown/revoked peer rejection,
  multi-peer sessions, non-blocking DNS relay (with slow/wrong-source/wrong-
  txid rejection tests), real transparent adapter handoff and restart/port
  cleanup.
- The existing sing-box/TUN/pf Supervisor, recovery semantics, state schema,
  PID ownership and default CLI remain unchanged and keep their Beta limits.
- Final authenticated capture identity, IPv6/DNS/QUIC policy, public endpoint
  reconfiguration on Wi-Fi change, server-key hot rotation, physical-device
  interoperability and performance/soak evidence remain open. R2's local
  target test is not a claim of physical iOS/Android/desktop validation or
  full Release readiness.
- `WireGuardTransport` requires peer state initialized by the `gateway peer`
  CLI/manager; preflight refuses to create a fresh secret state implicitly.
  DNS forwarding default depends on reachable upstream UDP/53.

## Evidence

- `minimal/src/wireguard_runtime.rs`: real `boringtun::noise::Tunn` handshake,
  `smoltcp` TCP/80 AnyIP -> `PeerHandoff` -> local TCP target loop, unknown and
  dynamically revoked peer rejection, multi-peer handshake, restart/UDP port
  release, minimal UDP/53 DNS relay, local transparent handoff.
- `minimal/src/gateway_transport.rs`, `minimal/src/wireguard_daemon.rs`: typed
  lifecycle, opt-in CLI/daemon, sanitized status.
- `minimal/Cargo.toml` / `minimal/Cargo.lock`: `boringtun 0.7.1` and
  `smoltcp 0.14.0` locked; dependency licenses are listed in Cargo metadata.
- Commands: `cargo test --locked --manifest-path minimal/Cargo.toml`,
  `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`,
  and `rustfmt --edition 2021 --check minimal/src/gateway_transport.rs minimal/src/wireguard_runtime.rs minimal/src/wireguard_daemon.rs`.
