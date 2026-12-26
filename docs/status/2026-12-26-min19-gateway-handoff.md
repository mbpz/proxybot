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
  id, identity source, confidence, network, instance id, generation, and a
  validity window.
- Typed `VerifiedHandoff` / `PeerContext` accept only legal combinations:
  - `Unknown`: gateway provenance, no peer identity.
  - `TunSourceIp`: sing-box TUN inferred source IP only.
  - `WireGuardPeer`: transport-confirmed public key + tunnel address.
  There is no application-user/account field. Capture leaves `device_id`
  unset for all of these paths.
- Tokens use `v1.<base64url payload>.<base64url HMAC tag>`. Verification rejects
  missing/malformed/oversized tokens, tag or payload tampering, wrong key,
  wrong instance id/generation/network, expired/not-yet-valid windows, and
  illegal claim combinations.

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
   expired entries. If R2 fails to deliver a valid entry, capture degrades to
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
- Tokens are bearer replayable until the key file validity window expires
  (default 24 hours) or the gateway restarts and rotates the key. Tokens are
  not one-time per request.
- The default token/key window is 24 hours; a gateway running longer without a
  restart will downgrade new metadata to unknown/local proxy after expiry until
  restarted. No live token refresh is implemented.
- A forcibly killed (`SIGKILL`) supervisor cannot run cleanup; the key file may
  remain until the next gateway start overwrites it or the window expires.
  Normal stop/exit removes it.
- sing-box debug logging is still enabled in generated config; although the key
  never enters the config, root-readable instance logs could contain a
  precomputed handoff token header. The instance directory/logs are `0700`
  root-only.
- Unix file mode checks/ownership apply on macOS; the handoff key file ACL is
  not enforced on Windows (Gateway itself is macOS-only).
- No WireGuard data-plane transport is implemented here; the R2 typed interface
  is exercised by unit/in-memory tests only.

## Local verification

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`
- Not run: root `gateway start`/launchd/pf/TUN validation, real devices, or
  system proxy/CA/pf/LaunchDaemon changes.
