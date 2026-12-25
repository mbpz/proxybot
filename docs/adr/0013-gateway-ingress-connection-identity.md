# ADR-0013: Gateway ingress connection identity and adapter decision

- **Status:** Accepted (decision: defer adapter)
- **Date:** 2026-12-25
- **Issue:** MIN-13
- **Scope:** exact TUN ingress `connection_id`, multiple devices behind one
  source IP/NAT, same-CONNECT metadata inheritance and local metadata trust
- **Related:** ADR-0009 (gateway device identity), ADR-0010 (gateway Beta
  boundary), ADR-0014 (distribution/signing boundary)

## Context

Gateway Beta currently labels HTTPS requests from registered devices by routing
each TUN source CIDR to a static per-device HTTP outbound whose headers carry
`X-ProxyBot-Client-IP`. That association is intentionally `inferred`: it proves
the configured source-IP route, not the identity of a specific TUN ingress
connection. `connection_id` in stored rows is a proxy-side diagnostic
(`127.0.0.1:<ephemeral>`), not a TUN ingress connection identifier.

This ADR evaluates whether ProxyBot needs an ingress adapter that can observe
TUN connections and pass a reliable `connection_id`/metadata, especially when
several physical devices share one source IP (for example behind a router or
NAT). It also records the current runtime rules for CONNECT metadata inheritance
and cleanup, and the threat model for trusting local metadata.

This ADR does not change runtime code. It records the decision to defer the
adapter for the current Beta scope and the conditions that would require
revisiting it.

## Confirmed facts (current code)

1. **Per-device identity is static config, not per connection.**
   `minimal/src/singbox_config.rs:133-147` and `:161-203` generate HTTP outbounds
   whose headers are fixed to `X-ProxyBot-Client-IP`,
   `X-ProxyBot-Identity-Source: tun_source_ip` and
   `X-ProxyBot-Confidence: inferred`. No per-connection `connection_id` or
   `device_key` is generated or sent by the config.
2. **Routing is by source CIDR only.**
   `minimal/src/singbox_config.rs:193-200` routes TCP/443 `source_ip_cidr` to a
   device outbound; unregistered sources fall through to the generic `mitm`
   outbound (`:172-176`, `:234`). The device validator rejects overlapping
   CIDRs and duplicate `client_key`/`client_ip` entries (`:80-121`), so two
   devices with the same source IP/CIDR cannot be represented as separate
   routes.
3. **HTTP/80 has no device association.**
   TCP/80 is routed to the single transparent adapter (`:226-233`), which adds
   only `X-ProxyBot-Source: gateway` (`minimal/src/transparent.rs:136-138`).
   HTTP/80 identity remains unknown by design.
4. **Hudsucker only sees sing-box's loopback connection.**
   `minimal/src/capture.rs:145-151` reads `ctx.client_addr` (loopback for
   gateway) and `:152-171` reads optional proxy metadata headers; `:174-182`
   strips all `X-ProxyBot-*` headers before forwarding. Identity is accepted
   only for a loopback CONNECT carrying `X-ProxyBot-Source: gateway`
   (`:187-209`). `identity_source` is hardcoded to `tun_source_ip` (`:201`),
   `connection_id` falls back to the loopback `ctx.client_addr` (`:198-200`),
   and `confidence` is `confirmed` only when the marker says so (`:195-206`);
   the current static sing-box config sends `inferred`.
5. **Missing metadata degrades to unknown.**
   Gateway rows without trusted identity have `client_ip = NULL`
   (`minimal/src/capture.rs:309-318`), `identity_source = unknown`,
   `confidence = unknown` (`:326-333`), and a proxy-side diagnostic
   `connection_id` (`:322-325`). `peer_ip` is always the Hudsucker TCP peer,
   never copied into `client_ip` (`:320`). Schema fields and additive migration
   are in `minimal/src/store.rs:497-506` and `:557-563`.
6. **Same-CONNECT requests inherit one metadata association.**
   CONNECT metadata lives on the connection-scoped `ConnectionMetadata`
   (`minimal/src/capture.rs:39-57`) and is copied when Hudsucker clones the
   handler for tunneled requests (`:86-96`). It is not stored in a
   process-wide `SocketAddr` table; connection teardown drops the handler and
   metadata, and a reused client address cannot inherit old SNI/source/identity
   (tests in `minimal/src/capture.rs:961-1114`). Multiple HTTP requests inside
   one CONNECT therefore share the same association.
7. **Existing decision boundary.**
   P4.3-B accepted source-IP routing for the tested two-device topology and
   stated that a TUN ingress adapter is needed for multiple devices behind one
   source IP/NAT (`docs/status/2026-10-26-p4.3-device-routing.md:86-92`);
   `connection_id` is documented as proxy-side (`:119-126`). ADR-0009 rejects
   ephemeral port mapping and time-window correlation
   (`docs/adr/0009-gateway-device-identity.md:56-60`, `:84-92`).

## Options and costs

| Option | What it would provide | Cost / risk | Decision |
| --- | --- | --- | --- |
| **A. Keep current source-CIDR metadata (defer adapter)** | `inferred` device mapping for distinct source IPs; `unknown` for unregistered/HTTP/80 | Cannot distinguish devices sharing one source IP/NAT; no ingress `connection_id`; local loopback spoof remains possible | **Chosen for current Beta** |
| **B. Modified sing-box/fork or plugin injecting per-connection metadata** | A unique `connection_id` (and possibly source IP) per CONNECT/TUN flow | Must modify or integrate sing-box, track builds/versions and upstream churn; modified sing-box triggers GPL source/notice obligations (ADR-0014); HTTP/80 still needs separate adapter work; still cannot attribute devices behind shared NAT without per-device credentials | Defer; revisit only if sing-box exposes a supported plugin/handoff |
| **C. ProxyBot-controlled TUN ingress / Network Extension adapter** | Owns ingress connection observation and can attach verified per-connection metadata | Highest implementation and lifecycle cost (packet/flow stack, root, Network Extension entitlements, signing/notarization per ADR-0014); still sees one source IP behind NAT | Defer; not justified for Beta scope |
| **D. Per-device loopback listeners / listener-ownership mapping** | Listener identity could prove which device mapping received a connection | Requires per-device listeners/config; does not solve same-source-IP routing because sing-box cannot select a device outbound without distinct source criteria; more moving parts | Not selected |
| **E. Per-device credential/authentication (proxy auth, per-device port or certificate)** | Distinguishes devices even when source IP collides | Provisioning/rotation UX; must not leak credentials; orthogonal to ingress observation | Future trigger if shared-NAT attribution is required |

## Decision

1. **Do not implement an ingress adapter now.** Keep the current source-IP
   static metadata path for Gateway Beta. Treat `client_ip` from static routing
   as `inferred`, never `confirmed`; keep unregistered/HTTP/80 as `unknown`.
2. **Do not use timing, host/domain similarity, User-Agent, `Host`, source port
   or other indirect signals to associate requests.** Missing or conflicting
   metadata must degrade to `unknown`; no backfilling historical rows.
3. **`connection_id` remains a proxy-side diagnostic only** for now
   (`127.0.0.1:<ephemeral>` fallback). It must not be presented as proof of
   TUN ingress connection identity.
4. **Accept these limits for Beta:** multiple devices behind one source IP/NAT
   are unsupported; exact ingress-to-request correlation is unavailable;
   HTTP/80 identity is unknown; a local process can spoof loopback metadata
   until an authenticated handoff exists (see threat model below).
5. **Revisit only when a trigger is met:** a product requirement to separate
   devices behind the same source IP/NAT, per-connection ingress attribution,
   stable device authentication, or moving Gateway out of Beta. A future ADR
   must define the adapter, authenticated handoff, version/build validation and
   tests before runtime code changes.

## Same-CONNECT inheritance and lifecycle rules (binding for future adapters)

- One CONNECT establishes one association. Every request tunneled through that
  CONNECT inherits the same `client_ip`, `device_id` (if any), `connection_id`,
  `identity_source` and `confidence`; identity must not be re-derived per
  request or changed mid-connection.
- `connection_id`, if introduced, must be unique per ingress connection and
  stable for its lifetime. It must not be reused for a later connection that
  happens to reuse a loopback address or port.
- Connection teardown must release metadata with the connection object. No
  process-wide table keyed only by `SocketAddr`, no unbounded growth, and no
  stale lookup after address reuse (existing behavior and tests:
  `minimal/src/capture.rs:39-57`, `:86-96`, `:961-1114`).
- Missing, malformed, conflicting or duplicate metadata on a CONNECT must not
  upgrade identity; record `unknown`/`inferred` as appropriate and keep the
  request visible.
- HTTP/80 (and other non-CONNECT paths) must remain `unknown` until an adapter
  delivers verified per-connection metadata for them too.

## Local metadata trust and threat model

Current loopback acceptance is a transport boundary, not a security boundary
(`minimal/src/capture.rs:172-209`; `docs/adr/0009-gateway-device-identity.md:56-60`).

| Actor | Current capability / risk | Required future posture |
| --- | --- | --- |
| External LAN client | `X-ProxyBot-*` headers are stripped (`capture.rs:174-182`); identity requires loopback CONNECT + gateway marker. `source_type` is only a marker and must not be treated as authentication (`:184-186`) | Keep rejecting/ignoring identity markers from non-controlled paths |
| Unprivileged local process (same user) | Can connect to `127.0.0.1:8088` and spoof `X-ProxyBot-*`, including `X-ProxyBot-Confidence: confirmed` (`:187-206`) | Authenticate handoff before allowing `confirmed`; keep static config as `inferred` |
| Local root / compromised host | Can read data/config, inject traffic or alter sing-box config | Out of scope for a local-only scheme; document trust assumption |
| Misconfigured/stale sing-box config | Can send wrong static headers (still `inferred`) | Version/config validation and explicit unknown on mismatch/conflict |

If a future adapter is accepted, local handoff authentication must be designed
explicitly; plaintext loopback headers alone are insufficient for `confirmed`:

- **Preferred on macOS:** a Unix domain socket owned by ProxyBot with explicit
  filesystem permissions and peer-credential checks (e.g. peer PID/UID/audit
  token via platform APIs), carrying the connection metadata envelope; the
  adapter must be the expected process/UID and must not expose the socket to
  other local users.
- **Alternative over loopback TCP:** per-install shared secret/token or MAC
  (HMAC over `connection_id`, source metadata and a short validity window) with
  file permissions restricting the secret; rotate on install/restart; reject
  missing/invalid MAC and replay/mismatch; never derive `confirmed` from a
  bare header. A static token alone does not bind per-connection fields.
- **Windows equivalent if ever needed:** named pipe with explicit ACLs instead
  of a world-accessible loopback listener.
- **Regardless of scheme:** metadata is immutable per CONNECT; conflicts and
  invalid signatures degrade to `unknown`; `confirmed` is reserved for a
  verified per-connection adapter and must not be inferred from a single error,
  timing, domain or loopback peer address.

## Consequences

Easier:

- Gateway Beta stays honest about `inferred`/`unknown` and does not add a
  GPL-sensitive sing-box fork or a large ingress stack for an unrequested
  shared-NAT case.
- Existing same-CONNECT inheritance and cleanup semantics stay simple and
  testable.

Harder / accepted limits:

- Two devices behind one source IP/NAT remain indistinguishable; there is no
  end-to-end ingress connection ID.
- HTTP/80 remains unknown.
- Local process spoofing of loopback metadata remains possible on a trusted
  single-user host until an authenticated handoff is implemented.
- Future ingress work has a higher prerequisite bar: authenticated handoff,
  version/build validation and tests must be designed together (and reviewed
  under ADR-0014 if sing-box integration changes).

## Evidence

- `minimal/src/capture.rs:39-57`, `:86-96`, `:152-209`, `:309-333`, `:961-1114`
- `minimal/src/singbox_config.rs:80-121`, `:133-203`, `:219-238`
- `minimal/src/transparent.rs:136-138`
- `minimal/src/store.rs:497-506`, `:557-563`
- `docs/adr/0009-gateway-device-identity.md:56-60`, `:84-110`
- `docs/status/2026-10-26-p4.3-device-routing.md:86-92`, `:119-126`
- `docs/status/2026-12-25-min-13-ingress-adapter-evaluation.md`

## Pending validation / open items

- No adapter prototype, sing-box plugin/API evaluation or Network Extension
  probe was implemented or tested; those remain future work if triggered.
- The authenticated handoff scheme (Unix socket peer credentials vs MAC/token)
  is a design requirement, not implemented; runtime code still accepts the
  loopback gateway marker and a `confirmed` marker without such authentication.
- Multi-device shared-NAT tests and exact `connection_id` behavior are not
  applicable until an adapter exists.
