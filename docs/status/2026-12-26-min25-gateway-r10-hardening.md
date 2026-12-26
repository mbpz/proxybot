# MIN-25 / GW-R10 WireGuard hardening report

- **Date:** 2026-12-26
- **Branch:** `dsh/gateway-r10-hardening`
- **Base:** `origin/main` `8cc7a56`
- **First E2E increment commit:** `bd6fc32`
- **Environment:** Darwin 27.3.0 arm64, rustc 1.100.1, cargo 1.100.1
- **Scope:** native WireGuard authenticated handoff into capture, release
  hardening, real Hudsucker TLS MITM loop, resource/DoS bounds, panic-boundary
  audit, compatibility matrix and dependency license/security notes.

## 1. Delivered: authenticated WireGuard typed handoff to capture

Previously `LocalTransparentHandoff` only connected a native WireGuard TCP
stream to the transparent adapter. The adapter generated a gateway/unknown
token, so capture saw `gateway/unknown` and never created a MIN-21 confirmed
device.

Now:

1. `gateway wireguard-daemon` creates a per-instance `HandoffSigner` and writes
   the HMAC key file (0600) only in the owner-private data directory by default
   (`PROXYBOT_HANDOFF_KEY_FILE` still overrides). The key file parent must be a
   real 0700 directory owned by the current user; daemon stop/failed start
   removes the file only if its own instance id matches.
2. Each native WireGuard TCP stream signs one
   `HandoffPeer::wireguard_peer(public_key, tunnel_addr, display_name)` token.
   `LocalTransparentHandoff` sends a bounded preamble
   `PBWG1 <token>\r\n` before the original HTTP/TLS payload.
3. The transparent adapter verifies the token with the same shared
   `HandoffRuntime`/key file and requires a typed `WireGuardPeer`. Forged
   tokens, valid tokens for another transport kind (e.g. TUN), and preambles
   without a verifier close the connection before the proxy. It forwards the
   verified token on TLS CONNECT and rewritten HTTP/80 requests; raw client
   `X-ProxyBot-*` headers remain stripped.
4. Capture re-verifies the token (MIN-19) and resolves the typed WireGuard
   peer through the MIN-21 registry: `identity_source=wireguard_peer`,
   `confidence=confirmed`, stable `device_id` keyed by public key with tunnel
   address as metadata. Verified WireGuard identity applies to both CONNECT
   and plain HTTP/80; legacy TUN/sing-box HTTP/80 stays unknown.
5. Tokens and HMAC keys are never put in status, events, logs, or SQLite.
   `HandoffSigner` debug output is redacted; token redaction remains covered by
   the existing redaction tests.

### Real end-to-end evidence

- `wireguard_typed_handoff_reaches_real_hudsucker_capture_and_confirmed_registry_device`:
  real WireGuard encrypted/TCP data plane (`boringtun` + `smoltcp` client and
  server) → signed preamble → transparent adapter → real Hudsucker proxy with
  `CaptureHandler` → SQLite `requests` + `devices`. Asserts gateway /
  `wireguard_peer` / `confirmed`, registry public key, tunnel address, display
  name and assigned `device_id`.
- `wireguard_typed_handoff_reaches_real_hudsucker_tls_mitm_with_confirmed_device`:
  real WireGuard TCP stream → transparent TLS SNI → Hudsucker `RcgenAuthority`
  TLS MITM → rustls client over `smoltcp` → local HTTPS upstream signed by the
  test CA → captured decrypted `/wireguard-tls` request with the same confirmed
  registry device. No physical device or external network is simulated.
- `wireguard_preamble_requires_verified_wireguard_peer_token`: rejects forged
  preamble and valid non-WireGuard token without connecting to the proxy;
  verifies a genuine WireGuard token is forwarded once and spoofed provenance
  headers are stripped.
- Both Hudsucker E2E tests were repeated 5 times in release mode:
  each round `2 passed; 0 failed`.

## 2. Hardening additions

- **Slow sink / queue bound:** `slow_handoff_sink_backpressures_wireguard_without_unbounded_queue_growth`
  uses a never-draining handoff stream; after pumping for 3 s the client has
  sent `< 2 MiB`, runtime remains active with `tcp_dropped=0`. Existing
  per-connection `MAX_PENDING_PROXY=256 KiB` queues (both directions) and
  `MAX_TCP_RX/TX=64 KiB` socket buffers provide the bound.
- **Connection cap:** `tcp_connection_limit_is_enforced_for_extra_connections`
  sets `max_tcp_connections=1`; with two simultaneous client sockets,
  `tcp_active` stays 1, `tcp_accepted=1`, and exactly one socket becomes
  Established while the second cannot raise the cap.
- **Transparent adapter cap:** new semaphore limit
  `MAX_TRANSPARENT_CONNECTIONS=256`; excess local connections are dropped
  immediately. Existing `MAX_PEEK=16 KiB`, preamble line cap `8 KiB`, and token
  limit `4096` remain.
- **Packet boundary safety:** `malformed_packet_classifiers_are_boundary_safe`
  fuzzes truncated/mismatched IPv4 IHL lengths, short IPv6/UDP packets and
  truncated TLS ClientHello/SNI records without panic.
- **Panic/expect audit (target modules):** production paths in
  `wireguard_runtime.rs`, `wireguard_daemon.rs`, `transparent.rs`,
  `gateway_transport.rs`, `gateway_handoff.rs`, `wireguard_peer.rs` were
  scanned for `.unwrap()`, `.expect()`, `panic!`, `unreachable!`, `todo!`,
  `unimplemented!`. The two remaining production expects were removed:
  smoltcp server-address insertion now returns a `Result`, and handoff
  redaction uses a non-panicking `let Some(ch) = ... else { break }`.
  The target production scan now reports zero such calls. Tests still use
  unwrap/expect intentionally.
- **Key lifecycle:** existing tests still pass for instance-lifetime token
  rotation/removal, peer reissue/rotate/revoke, server-key rotation requiring
  restart, and WireGuard restart releasing the UDP port
  (`multi_peer_handshakes_and_restart_releases_udp_port`,
  `real_handshake_rejects_unknown_and_dynamically_revoked_peer`,
  `instance_lifetime_tokens_survive_24h_until_stop_or_rotation`,
  `reissue_and_rotate_peer_key_invalidate_old_public_key`,
  `rotate_server_key_changes_server_material_and_requires_peer_reissue`).

### Resource limits in the native WireGuard runtime

| Resource | Bound |
|---|---|
| WireGuard peers | `max_peers=128` daemon policy; truncation reported; test config lower |
| TCP connections | `max_tcp_connections=64` daemon policy; extra accepted sockets aborted/blocked |
| TCP socket RX/TX | `64 KiB` each per direction |
| Pending to/from proxy | `256 KiB` each direction per TCP connection |
| Ephemeral events | `64` (oldest dropped) |
| DNS pending | `64` queries, `3 s` timeout, query payload `< 4096` bytes |
| UDP packet buffer | `65,535` bytes; WireGuard MTU `1420` |
| Poll/reload cadence | `5 ms` main poll; peer reload `250 ms` |
| Transparent connections | `256` concurrent tasks; over-cap clients dropped |
| Handoff sizes | token `<= 4096` bytes; preamble line `<= 8 KiB`; key file `<= 8 KiB` |

## 3. Performance baseline (release, loopback, not a saturation claim)

Run with:

```text
cargo test --release --locked --manifest-path minimal/Cargo.toml -- --ignored --nocapture r10_
```

Observed on Darwin 27.3.0 arm64 / rustc 1.100.1:

| Benchmark | Result |
|---|---|
| Handoff sign+verify microbenchmark (2000 WireGuard tokens, key file read per verify) | total `30.39 ms`, avg `15.2 µs/op`, `65,801 ops/s` |
| WireGuard 24 concurrently open TCP connections through real encrypted tunnel to local fake HTTP target | `20.3 ms`, `1,180.2 connections/s`; `tcp_accepted=24`, `tcp_active=24`, `tcp_dropped=0` |

Limits of these numbers: loopback, in-process fake target, release build,
single run; no long-duration soak, no real disk/network/capture workload, no
CPU/RSS profiling, no independent WireGuard implementation. They are a
repeatable regression baseline, not a production capacity claim.

## 4. Validation on final code

- `cargo test --locked --manifest-path minimal/Cargo.toml`:
  `137 passed; 0 failed; 2 ignored` (the two ignored tests are the manual R10
  benchmarks).
- `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`:
  passed.
- `cargo test --release --locked --manifest-path minimal/Cargo.toml -- --ignored --nocapture r10_`:
  2 passed (numbers above).
- Both WireGuard→Hudsucker HTTP and TLS E2E tests repeated 5× in release mode:
  10/10 test executions passed.
- `cargo metadata --locked --offline`/`cargo tree --locked --offline` used for
  dependency inventory; no new crate versions were added.

## 5. Compatibility matrix (truthful scope)

| Path | R10 status |
|---|---|
| macOS arm64 explicit proxy + UI + local store | existing suite passes; R10 changes touch shared capture/transparent handoff |
| macOS arm64 native WireGuard + transparent adapter + Hudsucker capture | verified locally with real `boringtun`/`smoltcp` runtime and `CaptureHandler` |
| macOS arm64 WireGuard → Hudsucker TLS MITM → local rustls upstream | verified locally; local test CA, no public CA / browser / physical phone |
| WireGuard peer key rotate/revoke/reissue, server key rotation, restart/port cleanup | existing unit/integration tests pass; handoff key file rotated on daemon start and removed on stop |
| Windows x64 explicit proxy/UI | not re-run in this workspace; WireGuard runtime/daemon modules remain macOS-gated (`#[cfg(target_os = "macos")]`) |
| Linux | Gateway Beta not supported; no claim |
| Independent WireGuard client implementation (wireguard-tools/go/OS apps) | not tested; test client uses `boringtun::noise::Tunn` (same library, not independent interop) |
| IPv4 TCP/80 and TCP/443 capture | verified; TLS ClientHello SNI / HTTP host parsing as existing |
| UDP/53 relay | existing minimal DNS relay tests pass; only server tunnel address, bounded pending map |
| IPv6 / QUIC / arbitrary UDP | explicitly unsupported: dropped and counted, no NAT or decryption claim |
| HTTP/2, WebSocket native WireGuard | not added/verified in R10; existing Hudsucker default paths only |

Known residual gaps:

- Transparent adapter has a 256 connection cap but no per-connection first-byte
  timeout for ordinary HTTP/TLS clients; slowloris can occupy slots.
- No live detached-daemon end-to-end test was added for the new key-file
  lifecycle; daemon state/ownership tests pass and the handoff path is covered
  in-process.
- No independent implementation/physical-device WireGuard interop, no full
  IPv6/QUIC, no long soak or RSS measurement, and no production traffic
  benchmark.
- Public-CA/browser TLS interoperability beyond the existing Hudsucker path
  and local test CA was not exercised.

## 6. Dependency license / security notes

Offline `cargo metadata --locked --offline` (test dev dependency included):
307 resolved packages, 29 distinct license expressions, **0 packages without
declared license metadata**. Dominant expressions: `MIT OR Apache-2.0` (176),
`MIT` (48), `Apache-2.0 OR MIT` (19), `MIT/Apache-2.0` (17), `BSD-3-Clause`
(11), plus BSD-2, ISC, 0BSD, Zlib, Unlicense/MIT, CDLA-Permissive-2.0,
WTFPL and a few compound expressions; no GPL-only expression was reported.

Critical direct components:

| Component | License (declared in Cargo metadata) |
|---|---|
| `hudsucker 0.25.0` | `MIT OR Apache-2.0` |
| `boringtun 0.7.1` | `BSD-3-Clause` |
| `smoltcp 0.14.0` | `0BSD` |
| `rustls 0.23.46` | `Apache-2.0 OR ISC OR MIT` |
| `aws-lc-rs 1.18.2` | `ISC AND (Apache-2.0 OR ISC)` |
| `rusqlite 0.37.0` / `libsqlite3-sys 0.35.0` | `MIT` |
| `tokio 1.54.1` | `MIT` |
| `zeroize 1.9.1` | `Apache-2.0 OR MIT` |
| `tun 0.5.5` | `WTFPL` (macOS-only optional dependency) |

`hyper-rustls 0.27.10` was added as a **dev-dependency** for the local trusted
TLS upstream test; it was already present in `Cargo.lock` via Hudsucker, so no
new crate version was downloaded or locked. License expressions are
declarations from crate metadata, not a legal review; verify notices for any
distribution. `cargo-audit` is not installed in this environment, so no
advisory-database vulnerability scan was run and no “no known vulns” claim is
made. Recommended CI follow-up: `cargo deny check licenses advisories` and pin
review of the `tun` (WTFPL) optional dependency and `aws-lc-rs` native build.

## 7. Commit boundary

- `bd6fc32` — `feat(gateway): carry authenticated WireGuard identity into capture`
  (first E2E increment).
- Hardening follow-up commit on this branch contains ADR-0018, this report,
  preamble/security tests, TLS MITM loop, resource caps/tests, benchmark and
  dependency notes. No push, main, Linear, tag or Release update.
