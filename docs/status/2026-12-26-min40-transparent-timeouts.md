# MIN-40 (GW-R10a) Transparent adapter bootstrap timeouts and slowloris bounds

Date: 2026-12-26
Branch: `claude/gateway-r10a-timeouts`
Status: implemented locally; full Rust tests and clippy were run. No root/TUN/pf,
launchd, physical-Mac, or physical-device validation was performed.

## Problem

`minimal/src/transparent.rs` bounded concurrent connections at 256 with a
single Tokio semaphore, but ordinary HTTP/TLS connections had no deadline for:
- sending the first protocol bytes (idle/partial prefix),
- completing plain HTTP request headers,
- completing a TLS ClientHello record after its five-byte record header,
- completing the WireGuard preamble line,
- connecting/handshaking to the local proxy.

A slowloris-style client could therefore hold a concurrency slot indefinitely.
MIN-40 adds bounded bootstrap deadlines, per-phase timeout/limit/cleanup
counters, and RAII task cleanup while leaving established HTTP bodies, HTTP
keepalive streams, and TLS tunnels untimed.

## Behavior

`TransparentConfig` provides production defaults (tests can override with
short durations and a small connection limit):

| Phase | Default timeout | Timeout counter |
|---|---:|---|
| Initial 5-byte protocol discriminator (first byte / partial prefix) | 10 s | `timeouts_first_byte` |
| WireGuard `PBWG1 <token>\r\n` preamble line | 5 s | `timeouts_preamble` |
| Complete plain HTTP request headers (max 16 KiB) | 10 s | `timeouts_http_header` |
| Complete TLS record/ClientHello body after 5-byte header | 10 s | `timeouts_tls_record` |
| Local proxy TCP connect + CONNECT/HTTP prelude | 5 s | `timeouts_proxy_handshake` |

- Each phase is wrapped in `tokio::time::timeout`; a timeout returns
  `TimedOut`, drops the client stream, and ends the spawned task.
- Initial protocol peek, post-WireGuard-preamble peek, preamble line read,
  HTTP header read, TLS `read_exact`, and local proxy connect/CONNECT/header
  write are bounded. Each phase can independently add a bounded amount of
  time; there is intentionally no single whole-connection deadline.
- After HTTP headers are complete and forwarded, or after the TLS CONNECT
  handshake + ClientHello are forwarded, `copy_bidirectional` has **no idle
  timeout**: slow request-body uploads, delayed application data, HTTP
  keepalive, and long-lived TLS tunnels are not killed by the bootstrap limits.
- The WireGuard preamble authentication logic is unchanged: it still requires
  one bounded line prefixed `PBWG1 `, UTF-8, a configured verifier, a valid HMAC
  `WireGuardPeer` handoff token, and never falls back to unauthenticated
  identity. The new preamble timeout only bounds how long a client may take to
  deliver that line; forged/non-WireGuard/malformed preambles are still
  rejected and counted as `protocol_rejected_total`.

## Slot accounting and cleanup

`TransparentStats` (in-memory atomics, serializable snapshot for tests) exposes:

- `accepted_total` — TCP connections accepted by the listener;
- `limit_rejected_total` — accepted sockets dropped because all
  `max_connections` slots were busy (default 256);
- `active_connections` / `peak_active_connections` — current and high-water
  mark of spawned handlers holding a permit;
- `finished_total` — spawned handler tasks that have ended (normal, error,
  timeout, cancellation, or unwind);
- per-phase timeout counters listed above;
- `protocol_rejected_total` — malformed/unrecognized protocol, oversized TLS
  record, no SNI, malformed/forged/non-WireGuard preamble.

A `ConnectionGuard` is entered before spawning and moved into the Tokio task;
its `Drop` increments `finished_total` and decrements `active_connections` even
on early return or panic. The semaphore `OwnedSemaphorePermit` is also moved
into the task, so returning from `handle` (including timeout) or aborting the
task releases the slot. Limit rejections are accepted and immediately closed
without spawning a handler and are counted.

## Tests added

`minimal/src/transparent.rs` tests use a pre-bound listener (`serve_on_listener`)
and short timeout config to avoid real-time waits:

- `slow_first_byte_connections_time_out_release_slots_and_count_limit`:
  3 idle clients fill `max_connections=3`, a 4th is rejected and counted
  (`limit_rejected_total=1`, `peak_active_connections=3`), all 3 time out
  (`timeouts_first_byte=3`, active=0, finished=3), then a normal HTTP request
  succeeds through the released slot and finishes; verifies
  `accepted_total == limit_rejected + finished` and task cleanup.
- `partial_http_header_times_out_then_slot_is_reusable`: half HTTP headers time
  out with `timeouts_http_header=1`, slot released, next HTTP request succeeds.
- `partial_tls_record_times_out_then_slot_is_reusable`: TLS record header with
  missing body times out with `timeouts_tls_record=1`, slot released, next
  request succeeds.
- `partial_wireguard_preamble_times_out_without_weakening_authentication`:
  `PBWG1 ` without line times out (`timeouts_preamble=1`); a forged preamble
  still never reaches the proxy and increments `protocol_rejected_total`;
  subsequent normal HTTP succeeds.
- `slow_upload_and_keepalive_after_headers_are_not_killed`: request body is
  delayed past all bootstrap timeouts, then a second request is delayed and
  sent on the same connection; both succeed with zero timeout counters.
- `established_tls_tunnel_survives_idle_longer_than_bootstrap_timeouts`: valid
  ClientHello with SNI, CONNECT 200, delayed application bytes after > TLS
  bootstrap timeout, response returns, zero timeout counters.
- Existing `wireguard_preamble_requires_verified_wireguard_peer_token`,
  handoff rewriting, and WireGuard-to-transparent integration tests remain
  green.

## Verification run locally

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`
- `rustfmt --edition 2021 --check minimal/src/transparent.rs`

## Limits and non-claims

- Bootstrap slot occupancy is bounded by the sum of the phase deadlines rather
  than a single end-to-end handshake deadline: up to about 25 s for ordinary
  HTTP/TLS bootstrap (10 s first byte + 10 s header/TLS record + 5 s proxy
  handshake), and up to about 40 s when the WireGuard preamble path is used
  (an additional 5 s preamble and post-preamble 10 s first-byte phase).
- Established streams (including slow uploads, slow responses, keepalive, and
  TLS tunnels) remain intentionally untimed and can occupy a slot until the
  stream closes; this preserves legitimate long-lived traffic.
- Counters are process-local in memory and reset on restart; no metric export
  endpoint is added here.
- The existing 16 KiB header/peek cap, 8 KiB preamble line cap, 256 default
  slot cap, TLS SNI parser, WireGuard auth preamble, and handoff token
  verification are unchanged in semantics.
- No root/TUN/pf/launchd run or physical device validation was performed.
