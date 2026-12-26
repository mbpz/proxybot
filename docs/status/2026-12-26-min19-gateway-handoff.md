# MIN-19 gateway authenticated handoff and typed peer metadata

Date: 2026-12-26
Status: implemented locally on branch `claude/gateway-r4-handoff`; no root,
launchd, pf/TUN, or physical-device validation was run for this change.

## Problem

The original gateway prototype trusted raw `X-ProxyBot-*` headers on loopback
CONNECT requests. Any local process could claim `gateway` provenance and even
`X-ProxyBot-Confidence: confirmed`. MIN-19 replaces that prototype with an
authenticated handoff while keeping the explicit HTTP proxy behavior unchanged.

## Design

- `minimal/src/gateway_handoff.rs` defines a per-instance 256-bit key from the
  OS RNG (`aws-lc-rs`) and HMAC-SHA256 tokens verified with
  `aws_lc_rs::hmac::verify` (constant-time compare).
- Normalized claims contain source (`gateway`), transport (`singbox` /
  `wireguard`), typed peer kind, client IP or tunnel address, transport peer
  id, identity source, confidence, network, instance id, generation, and an
  optional validity window.
- Production credentials are **instance-lifetime**:
  `generate_instance_lifetime` emits no wall-clock expiry. A token remains
  valid while the matching instance key file is present, and is invalidated by
  a successful stop, restart/key rotation, or key-file removal. A gateway
  running longer than 24 hours keeps its metadata; it does not silently
  downgrade on a timer.
- Explicit-TTL credentials remain available only through
  `HandoffSigner::generate_with_ttl` for ephemeral/unit-test use; expired and
  future-dated TTL tokens are still rejected and covered by tests.
- Typed `VerifiedHandoff` / `PeerContext` accept only legal combinations:
  - `Unknown`: gateway provenance, no peer identity.
  - `TunSourceIp`: sing-box TUN inferred source IP only.
  - `WireGuardPeer`: transport-confirmed public key + tunnel address.
  There is no application-user/account field. Capture leaves `device_id`
  unset for all of these paths.
- Tokens use `v1.<base64url payload>.<base64url HMAC tag>`. Verification rejects
  missing/malformed/oversized tokens, tag or payload tampering, wrong key,
  wrong instance id/generation/network, expired/not-yet-valid explicit-TTL
  windows, and illegal claim combinations.

## Gateway integration

- `gateway start` -> `gateway supervise` (and launchd `gateway service`)
  generates a new key for each instance. The key is written atomically to
  `/tmp/proxybot-gateway/handoff.json` with mode `0600` (unless
  `PROXYBOT_HANDOFF_KEY_FILE` overrides the path). When running as root, the
  file is chowned to `SUDO_UID` or, for launchd, the uid of the process
  listening on `127.0.0.1:8088`, so the unprivileged capture process can read
  it.
- The instance config is written mode `0600` in a `0700` instance directory.
  sing-box receives only precomputed `X-ProxyBot-Handoff` values for its
  generic/device outbounds; it never receives the signing key and cannot derive
  arbitrary metadata. No legacy `X-ProxyBot-Source` / `Client-IP` /
  `Identity-Source` / `Confidence` headers are emitted.
- The transparent HTTP/80 adapter strips every client-supplied `X-ProxyBot-*`
  header and attaches only a signed gateway/unknown handoff.
- The capture layer verifies the handoff on loopback only. CONNECT applies the
  typed inferred/confirmed identity; non-CONNECT gateway HTTP/80 remains
  `source_type=gateway`, identity unknown. Missing, invalid, tampered, wrong
  instance/key, or legacy unauthenticated headers never elevate provenance or
  identity: the request downgrades to the normal `local_proxy`/unknown path.
- Generated sing-box config uses `log.level = "warn"` by default (never
  `debug`/`trace`), so normal runs do not enable verbose HTTP outbound header
  logging. Gateway start/launchd error paths run log tails through
  `redact_handoff_tokens` so handoff header values/tokens are not printed to
  the UI or ordinary application output. No code path prints the whole
  generated config or a handoff token. Tests cover the generated config log
  level and that tokens stay out of log/route/inbound sections and CLI/UI
  summaries.
- Old `state.json` files without `handoff_generation` / `handoff_file` remain
  readable. An old running sing-box instance that still emits raw headers is
  downgraded to unknown/local proxy until the gateway is restarted with the
  new config. Key files are removed on graceful supervisor exit/stop when the
  recorded instance matches.

## WireGuard / R2 interface assumptions

The native WireGuard transport (GW-R2) must only use a trusted in-process or
trusted-IPC path; none of this interface is exposed over the network or an
untrusted socket.

1. Build typed metadata with
   `HandoffSigner::issue_verified(HandoffPeer::wireguard_peer(public_key, tunnel_ip, display_name), now_ms)`
   (or verify an equivalent signed token through `HandoffVerifier`).
2. Deliver it to capture without HTTP headers by either:
   - `CaptureState::handoff.register_in_memory(loopback_client_addr_string, verified)`
     before the transport connects to the proxy from that loopback client
     address; capture consumes the entry once, keyed by
     `ctx.client_addr.to_string()`, re-checks expiry, and stores the typed
     identity on that connection; or
   - `CaptureHandler::with_verified_handoff(state, verified)` when R2 owns the
     capture handler for a connection directly.
3. Capture maps WireGuard metadata to the existing audit columns as
   `source_type=gateway`, `client_ip=<tunnel address>`,
   `identity_source=wireguard_peer`, `confidence=confirmed`; `transport_peer_id`
   (public key) remains in the typed `PeerContext` and `device_id` stays NULL.
   A later storage/schema change can persist the public key explicitly; it
   must not be treated as an application user identity.
4. The in-memory registry is bounded (1024 entries), one-shot, and discards
   expired explicit-TTL entries (instance-lifetime entries remain valid until
   consumed). If R2 fails to deliver a valid entry, capture degrades to
   `local_proxy`/unknown; it never trusts raw headers as a fallback.
5. R2 must not add signing keys to argv, logs, or external transport configs.
   If it uses signed tokens over a trusted channel, it must follow the same
   precomputed-token and `0600` key-file rules.

## Residual threats and limitations

- Same-UID processes can read a `0600` key file owned by their own user and
  inspect process memory; this design does not defend against same-UID
  compromise. Other OS users cannot read the key file.
- Root and the gateway supervisor are trusted. Root can read/modify the key
  file and proxy memory.
- Production instance-lifetime tokens are bearer replayable indefinitely while
  the key file remains present and matching. They are not one-time per request
  and do not expire by wall clock; invalidation requires a successful stop,
  restart/key rotation, or key-file removal.
- A forcibly killed (`SIGKILL`) supervisor cannot run cleanup; the key file
  remains valid until a normal `gateway stop`/restart removes or rotates it (or
  an operator removes the file). Normal stop/exit removes it. There is no
  automatic rotation/refresh loop.
- Explicit-TTL tokens are intended for ephemeral/unit tests; production must
  use `generate_instance_lifetime`. If a future caller opts into TTL, expiry is
  explicit and rejected by verification rather than silent.
- Generated sing-box config defaults to `log.level = "warn"`; the precomputed
  handoff token still exists in the `0600` config file inside the `0700`
  root-only instance directory (and may be logged by an externally replaced
  sing-box binary if an operator manually raises log verbosity). The signing
  key never enters the config/log. Gateway-visible log tails are token-redacted
  as defense in depth.
- Unix file mode checks/ownership apply on macOS; the handoff key file ACL is
  not enforced on Windows (Gateway itself is macOS-only).
- No WireGuard data-plane transport is implemented here; the R2 typed interface
  is exercised by unit/in-memory tests only.

## Local verification

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml` (includes
  instance-lifetime validity beyond 24 hours, stop/rotation rejection, explicit
  TTL expiry, token redaction, and config log-level/token-placement tests)
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`
- Not run: root `gateway start`/launchd/pf/TUN validation, real devices, or
  system proxy/CA/pf/LaunchDaemon changes.
