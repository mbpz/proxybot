# MIN-13 ingress adapter evaluation (2026-12-25)

## Scope

Evaluate whether ProxyBot needs an adapter that observes TUN ingress connections
and passes exact `connection_id`/identity metadata, including multiple devices
behind one source IP/NAT. This record accompanies ADR-0013; no runtime code was
changed.

## Confirmed facts

- Gateway routes TCP/443 by `source_ip_cidr` to static per-device HTTP
  outbounds. Headers carry `X-ProxyBot-Client-IP`,
  `X-ProxyBot-Identity-Source: tun_source_ip` and
  `X-ProxyBot-Confidence: inferred`; no per-connection ID is generated
  (`minimal/src/singbox_config.rs:133-203`). Overlapping CIDRs and duplicate
  device entries are rejected (`:80-121`), so same-source-IP devices cannot be
  represented separately.
- HTTP/80 goes to the single transparent adapter, which only adds
  `X-ProxyBot-Source: gateway` (`minimal/src/singbox_config.rs:226-233`,
  `minimal/src/transparent.rs:136-138`); HTTP/80 identity remains unknown.
- Hudsucker sees sing-box over loopback. Metadata is accepted only for a
  loopback CONNECT with the gateway source marker; headers are stripped from
  forwarded requests and `connection_id` falls back to the loopback socket
  address (`minimal/src/capture.rs:152-209`, `:322-325`).
- CONNECT metadata is connection-scoped, inherited by multiple tunneled
  requests, and released with the connection handler; address reuse does not
  inherit old metadata (`minimal/src/capture.rs:39-57`, `:86-96`, tests
  `:961-1114`).
- P4.3-B already recorded that exact ingress correlation requires a TUN ingress
  adapter and that timing/domain similarity must not be used
  (`docs/status/2026-10-26-p4.3-device-routing.md:86-92`, `:119-126`).

## Decision

**Defer the ingress adapter.** Keep source-IP static metadata for Gateway Beta
with `confidence=inferred`; keep unregistered and HTTP/80 rows `unknown`; keep
`connection_id` as a proxy-side diagnostic. Do not infer association from time,
host/domain similarity, User-Agent, source port or loopback peer address.

Full alternatives, costs, threat model and future authenticated-handoff options
(Unix socket peer credentials vs MAC/token vs Windows named pipe) are in
`docs/adr/0013-gateway-ingress-connection-identity.md`.

## Accepted limits

- Multiple physical devices behind one source IP/NAT cannot be distinguished.
- No end-to-end TUN ingress `connection_id` exists.
- HTTP/80 identity remains unknown.
- Any unprivileged local process can currently spoof loopback metadata,
  including `X-ProxyBot-Confidence: confirmed`; loopback is a transport
  boundary, not authentication. Future `confirmed` requires authenticated
  per-connection handoff.

## Revisit triggers

Implement a new ADR/runtime change only if product requirements need
shared-NAT device separation, per-connection ingress attribution, stable device
authentication, or Gateway leaves Beta. Exact connection IDs alone do not
attribute devices behind NAT without a per-device credential/authentication
mechanism.

## Verification

Documentation-only change; review ADR-0013 with the referenced capture,
sing-box-config, store, transparent-adapter and P4.3-B line ranges. No runtime
tests are applicable beyond the existing CONNECT inheritance/address-reuse tests
(`cargo test --locked --offline --manifest-path minimal/Cargo.toml`).

## Pending / not verified

- No ingress adapter/prototype was built or benchmarked.
- No authenticated handoff or `confirmed` path was implemented.
- Same-NAT multi-device behavior remains unsupported and unverified.
