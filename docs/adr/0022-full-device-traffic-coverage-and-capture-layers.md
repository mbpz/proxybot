# ADR-0022: Full-device traffic coverage, capture layers, and convergence

- **Status:** Accepted — product owner accepted option **M1** (layered
  metadata + conditional plaintext) on 2026-12-31. WP0 is resolved. WP2 has
  its payload-free L3/L4 schema and native WireGuard packet collector wired
  into runtime/daemon status, and a root-supervisor TUN pcap/BPF observer that
  persists aggregate-only L3/L4 evidence after `wait_tun` and before
  `install_pf`. A GitHub-hosted macOS arm64 root smoke verified real `utun`
  capture (`DLT_NULL`) and prompt stop/Drop/unavailable cleanup; the aggregate
  summary is projected into typed Gateway UI/CLI/Web/Desktop state with an
  explicit L3/L4-metadata-only, no-application-plaintext scope. Full
  root/TUN/Xiaomi 9 validation, IPv6 routing, routing outcomes, durable
  query/storage and all-traffic acceptance remain pending. No all-traffic
  capture claim is made.
- **Date:** 2026-12-31
- **Issues:** MIN-86 (parent), FULLTEST-T15
- **Related:** ADR-0002 (explicit proxy first), ADR-0010 (Gateway Beta),
  ADR-0013 (ingress identity), ADR-0015 (transport boundary), ADR-0016
  (WireGuard data plane), ADR-0020 (community/Beta decision), ADR-0021
  (Wi-Fi-only gateway and public CA onboarding)
- **Baseline:** `main@7e74494d8de6d96845b159913a8520c9f4c80861`; current
  documentation baseline `main@5dc8389` (includes WP1 policy DTO and PR #55–#60)
- **Historical behavior references:** `docs/gateway-beta.md`,
  `docs/status/2026-12-26-min20-gateway-policy.md`

## Context

The owner's selected option A for MIN-86/T15 is to preserve the literal
product goal: all phone traffic should go through ProxyBot and capture should
complete. That selection keeps the goal; it does **not** authorize redefining
“capture” as packet/flow metadata or as anything narrower than the owner
intends. The current implementation does not meet that goal as an all-traffic
capture product. In the Wi-Fi-only path, pf sends
IPv4 traffic entering the Mac to the sing-box TUN, but only TCP/80 is
redirected to the transparent adapter and TCP/443 to the HTTP MITM. WireGuard
accepts only IPv4 TCP/80, IPv4 TCP/443 and UDP/53 addressed to the tunnel DNS
address; other traffic is dropped. The existing policy DTO describes six broad
classes and did not name other IPv4 TCP ports or non-TCP/UDP IPv4 protocols at
all.

There are two independent questions that must not be collapsed:

1. **Routing coverage:** does traffic the phone sends to the ProxyBot Wi-Fi
   gateway actually traverse ProxyBot, instead of bypassing it?
2. **Observation coverage:** at which layer is that traffic observable? A
   packet counter is not a TCP stream, a TCP stream is not decrypted HTTP, and
   decrypted HTTP is not decrypted application content.

“All phone traffic” also has to be scoped. A Mac can only observe traffic the
phone sends to the configured Wi-Fi gateway. Cellular data, cellular fallback,
traffic sent to a VPN endpoint before reaching the gateway, same-LAN traffic,
and multicast/broadcast are outside that path unless device management controls
them. For ordinary users the product must not require root/ADB on the phone,
system-CA installation, app modification, or disabling TLS warnings. The macOS
transparent gateway still requires the existing operator root/TUN/pf and
external sing-box prerequisites; WireGuard remains an advanced opt-in that
needs a phone VPN client and peer import.

## Terminology and evidence layers

| Layer | Evidence | Does not imply |
| --- | --- | --- |
| L3 packet metadata | IP version, source/destination, protocol, packet/byte counts, drop reason | Port, hostname, or payload |
| L4 flow / TCP stream | 5-tuple, TCP handshake/close, byte/timing counts; stream bytes before TLS | HTTP semantics or decrypted TLS |
| TLS/HTTP application | HTTP method, host, path, headers/body after ProxyBot terminates TLS with a trusted CA | Application-layer end-to-end content |
| Application E2E content | Plaintext inside an application's own end-to-end encryption | Achievable by TLS MITM |

Certificate validity and client trust are conditions on the third layer, not a
property of the route. The existing `captured/inspected` values mean that the
stream entered the capture path (and, for HTTPS, that a CA-trusting client
completed the TLS path). They do not prove that every TLS connection completed,
that the request was HTTP, or that a pinned application accepted the CA.

## Effective traffic matrix

`SB` is the default Wi-Fi-only sing-box/TUN/pf path. `WG` is the explicit
native WireGuard opt-in. “Today” describes what is actually exposed by
ProxyBot, not what a host packet capture could theoretically see.

| Traffic category | Current SB path | Current WG path | Observable today | Feasible with ordinary-user constraints |
| --- | --- | --- | --- | --- |
| IPv4 TCP/80, HTTP | pf route-to TUN → sing-box rule 80 → transparent adapter → explicit proxy → Hudsucker | Accepted → transparent adapter → HTTP branch → Hudsucker | HTTP request records; `http_captured` handoff counter | Packet/flow; TCP stream; HTTP plaintext |
| IPv4 TCP/443, HTTPS | pf route-to TUN → sing-box rule 443 → HTTP MITM outbound with signed handoff | Accepted → transparent adapter → TLS branch → CONNECT/MITM | HTTP-over-TLS records only when TLS succeeds; `https_captured` handoff counter | Packet/flow; TLS metadata; HTTP plaintext only if client trusts the CA and does not pin |
| IPv4 TCP/80 or 443, non-HTTP protocol | Same 80/443 branches, then HTTP parser rejects or TLS termination expects HTTP | Same branches | No application record for non-HTTP; the handoff counter may still move | Packet/flow; decrypted transport only with CA trust/no pinning and a protocol handler |
| IPv4 TCP, other ports | pf route-to TUN → `final=direct` | Fail-closed dropped and counted in `other_dropped` | SB: no record/counter; WG: aggregate drop count only | Packet/flow; unencrypted protocol parser; TLS content only with CA trust/no pinning |
| IPv4 UDP/53, DNS | TUN → `final=direct` | Only UDP/53 to the tunnel DNS address is relayed to the configured upstream | SB: none; WG: query/relay/failure counters, no query content | Packet/flow and plaintext DNS parsing if a collector is added; DoH/DoT need their TLS/QUIC layer |
| IPv4 UDP/443, QUIC/HTTP3 | TUN → `final=direct`; optional `--block-quic` rejects at the route rule | Always dropped; counted in UDP/QUIC drop counters | SB: none; WG: aggregate drop counters | Packet/flow metadata. Full QUIC decryption needs a QUIC MITM, client CA trust and no pinning; blocking is not capture and can break apps |
| IPv4 UDP, other ports | TUN → `final=direct` | Fail-closed dropped and counted | SB: none; WG: aggregate drop counters | Packet/flow metadata with a real forwarding/NAT path; payload only for unencrypted protocols or with an explicit protocol handler |
| IPv4 non-TCP/UDP (for example ICMP) | No explicit rule; final outbound handling is not proven | Fail-closed dropped and counted | SB: unknown; WG: `other_dropped` | L3 packet metadata if a TUN/packet collector is added; no application-layer claim |
| IPv6 TCP | pf `inet6` route-to → TUN only when a usable LAN IPv6 prefix is detected and the isolated IPv6 TUN is active; otherwise no IPv6 rule is emitted | Dropped and counted | SB: aggregate L3/L4 metadata only (`ipv6=unknown`, no records/endpoints); WG: aggregate IPv6 drop counter | Root smoke proves the synthetic `inet6 route-to` path reaches the TUN observer; real LAN IPv6, phone-level gateway/RA, sing-box IPv6 outbound, and IPv6-only/dual-stack device tests remain required; application layers inherit the same TLS/CA/pinning limits |
| IPv6 UDP/53 or UDP/443 | Same IPv6 `inet6` route-to path; no DNS/QUIC IPv6 handler is proven | Dropped and counted, with overlapping UDP/QUIC counters | SB: aggregate L3/L4 metadata only (`ipv6=unknown`); WG: aggregate drop counters | Same IPv6 prerequisites; DNS/QUIC limits as above |
| Other IPv6 | Same IPv6 `inet6` route-to path | Dropped and counted | SB: aggregate L3/L4 metadata only (`ipv6=unknown`); WG: aggregate IPv6 drop counter | Requires IPv6-only/dual-stack evidence and ICMPv6/other-protocol counters; packet metadata only unless a protocol handler exists |
| Same-LAN, multicast, broadcast | Deliberately excluded by the pf route-to rules | Not part of the tunnel unless routed by the client | Not captured | Not an internet-gateway capture target; changing this needs explicit LAN policy |
| Cellular, VPN-before-gateway, traffic not sent to the Mac | Never reaches ProxyBot | Not reachable by the tunnel | No ProxyBot evidence | Cannot be enforced from the Mac under ordinary-user constraints; must be an explicit scope exclusion or device-management requirement |

### What the current status does and does not say

- `SB`/`WG` HTTP and HTTPS `captured/inspected` describe the capture route.
  Pinning, untrusted user CAs, missing SNI, malformed/partial TLS and non-HTTP
  protocols on 80/443 can prevent an application record.
- `WG` counts handoffs (`http_captured`, `https_captured`) rather than proven
  decrypted requests. `other_dropped`, `udp_blocked`, `quic_blocked` and
  `ipv6_dropped` are overlapping aggregate dimensions, not a complete flow
  inventory.
- `SB` counters are `unknown` because the external process does not expose
  trustworthy per-class counters to ProxyBot. The policy is a description of
  the generated route rules; an operator-modified config can differ.
- Ping/packet counters or a host capture tool are not a product capture record.
  A new collector and persistence/privacy contract are required before calling
  them capture.
- IPv6 is now routed into the isolated TUN when a usable LAN IPv6 prefix is
  detected, but the truthful policy remains `unknown`: aggregate L3/L4
  metadata from the TUN observer does not prove phone-level IPv6 gateway/RA
  reachability, forwarding/relaying by sing-box, complete bypass coverage or
  application capture.

## Pinning, end-to-end encryption, and the logical conflict

If ProxyBot terminates TLS, it presents a certificate signed by the ProxyBot
CA. A client accepts it only when the relevant trust store accepts that CA and
the application does not require a specific pinned CA, leaf, SPKI or
certificate-chain property. Android 7+ applications do not trust user CAs by
default unless their network-security configuration allows it; browsers and
OEM browsers differ, and MIUI's built-in browser has a documented rejection.
iOS requires manual full trust. A pinned application can fail the handshake or
pin the ProxyBot CA itself. Bypassing a pin requires root/ADB, a system CA,
patching or instrumenting the app, or disabling TLS security; those are outside
the ordinary-user constraint.

Even a successful MITM only decrypts the transport envelope. End-to-end
application encryption remains ciphertext inside that envelope; ProxyBot has
no endpoint keys. Therefore:

- packet/flow metadata is available for encrypted traffic only if it actually
  traverses the collector;
- TLS SNI may be visible at the ClientHello, but ECH can hide the hostname;
- plaintext HTTP, DNS and other unencrypted protocols can be parsed without a
  CA;
- HTTPS/HTTP plaintext is conditional on CA trust and no pinning;
- pinned applications and E2E application content cannot be promised as
  plaintext by any ordinary-user configuration.

A requirement that **all** phone traffic, including pinned and E2E content, be
captured in plaintext is therefore logically incompatible with the
ordinary-user constraint. It is not a missing parser or a tuning issue. The
product owner had to explicitly choose one of the following options; the
selected outcome is recorded below.

- **Option M1 (layered metadata + conditional plaintext):** routing plus L3/L4
  metadata for all
  in-scope traffic; application plaintext only for client-trusted, unpinned
  HTTP/HTTPS; pinned/E2E traffic is explicitly metadata-only.
- **Option M2 (metadata only):** routing plus L3/L4 metadata only.
  HTTP/TLS plaintext is a
  separate best-effort feature, not part of all-traffic acceptance.
- **Option P (plaintext for all):** require plaintext for all traffic,
  including pinned/E2E.
  This is technically infeasible under the ordinary-user constraint. If the
  owner maintains this requirement, the product scope or the technical
  constraints must be renegotiated explicitly; it must not be silently
  replaced with M1 or M2.

## Owner decision (2026-12-31): M1

The product owner explicitly confirmed the capture layer with “按照这个继续”
in response to the layered acceptance recommendation. The recorded decision is
**option M1**:

- all in-scope internet-bound traffic sent to the ProxyBot Wi-Fi-only gateway
  must have at least L3/L4 packet/flow metadata;
- application-layer plaintext for HTTP/HTTPS is provided only when the client
  trusts the user CA and does not pin;
- pinned/E2E traffic is explicitly metadata-only.

The scope exclusions remain as stated in the effective matrix: cellular,
same-LAN, multicast/broadcast, traffic sent to a VPN endpoint before reaching
the gateway, and traffic that never reaches the gateway are excluded unless a
separate device-management requirement is accepted. IPv6 bypass is still a
gap to close, not an exclusion. M1 is **not** a full-plaintext authorization and
**not** a claim that “HTTP 443 succeeded” means all traffic passed.

M2 and P were not selected. P remains technically infeasible under the
ordinary-user constraint and must not be silently substituted. This decision
resolves WP0, but it does not authorize changes to pf/TUN/NAT routing, does
not create a collector by itself, and does not close MIN-86/T15.

## Decision

1. Acceptance is two-dimensional: **routing coverage** and **observation
   coverage at an owner-selected layer**. A packet counter, stream capture,
   TLS handoff and HTTP record are distinct evidence and must be labelled as
   such.
2. Scope the goal to internet-bound traffic the phone sends to the ProxyBot
   Wi-Fi gateway. Cellular, same-LAN/multicast and traffic that never reaches
   the Mac are explicit exclusions unless a separate device-management
   requirement is accepted. IPv6 bypass is not an exclusion: it is a current
   gap to close.
3. Do not claim full-device capture from IPv4 TCP/80+443 tests. Keep the
   existing explicit HTTP proxy, Gateway Beta and advanced WireGuard
   boundaries. WireGuard is not the ordinary Wi-Fi-only path.
4. Add the previously unrepresented classes to the truthful policy model now:
   `tcp_other` (IPv4 TCP other than 80/443) and `ipv4_other` (IPv4 protocols
   other than TCP/UDP). Existing six-field meanings and `None=unknown` counter
   semantics remain. Old policy JSON without the new fields decodes as
   `unknown/unknown`, never as captured, direct or zero.
5. The owner selected M1. Implement data-plane work in the dependency order
   below, but do not claim that the selected layer is implemented until real
   collectors and routing evidence exist. Do not treat M1 as authorization for
   full plaintext, pinning bypass, or changes outside the accepted scope.
6. Data-plane work must land in the order below, with each change proving both
   routing coverage and the selected observation layer. Blocking a protocol is
   a failure/fallback policy, not capture and not evidence of decryption.

## Dependencies and minimal work packages

```text
WP0 (owner layer choice)
  └─ WP2 (flow/packet evidence contract + collectors)
       ├─ WP3 (IPv4 routing/class completeness)
       │    └─ WP4 (DNS/QUIC policy and counters)
       ├─ WP5 (IPv6 data plane)
       └─ WP6 (TLS/HTTP conditional plaintext, only for option M1)
            └─ WP7 (root/TUN/pf + physical-device acceptance)
WP1 (truthful policy classes; no data-plane change) — landed
```

### WP0 — Owner contract (resolved 2026-12-31, no code)

The owner selected option **M1** and confirmed the internet-bound scope and
exclusions above. The acceptance criterion is met by the M1 section and the
effective traffic matrix; pinned/E2E rows are metadata-only under M1. This
resolution starts WP2 but does not itself change runtime behavior or authorize
pf/TUN/NAT route changes.

### WP1 — Truthful policy taxonomy (landed)

Code entry points: `crates/proxybot-core/src/traffic.rs`,
`crates/proxybot-core/src/gateway.rs`, engine UI mapping and the Lite status
line. Add `tcp_other` and `ipv4_other` with `#[serde(default)]`; keep the six
existing fields and all existing `captured` meanings unchanged. SB reports
`tcp_other=direct/uninspected`, `ipv4_other=unknown/unknown`; WG reports both
`blocked/uninspected`. Criterion: unit tests cover both backends, JSON
round-trip/legacy default, no `captured`/`inspected` claim for these classes,
and no data-plane/root/WireGuard socket tests are required. This closes the
policy omission only; it does not implement routing or collection.

### WP2 — Flow/packet evidence contract and collectors (depends WP0)

Code entry points: the gateway transport boundary, native WireGuard runtime,
the sing-box adapter/status seam, and a new flow-evidence module/DTO. Define a
bounded flow record (transport, device identity and confidence, 3-tuple/5-tuple
class, direction, packets/bytes, start/last-seen, drop/relay/forward outcome)
and expose per-class counters as `Option<u64>`. Collect from the native
WireGuard loop and, for the external sing-box path, evaluate a host-level TUN
observer or the sing-box connection API; the external binary alone does not
provide trustworthy counters. No payload storage in this package. Acceptance:
fake-backend unit/integration tests prove classification, bounded retention,
freshness and `None` for unavailable data; no counter is fabricated as zero.

**Current status (2026-12-31): native WireGuard collector, a root-supervisor
TUN pcap observer slice verified by a real macOS arm64 root utun smoke, and an
aggregate-only flow evidence UI projection; full Xiaomi 9 validation, durable
per-flow product projection and routing completeness remain pending.**
`crates/proxybot-core/src/flow.rs` now defines the payload-free L3/L4 evidence
schema: `EvidenceLayer` (`l3_packet`/`l4_flow`/`unknown`), `FlowTuple`
(IP version, protocol, optional endpoints/ports and derived 3-/5-tuple class),
`FlowRecord` (backend, optional device identity/confidence, direction,
forwarding/relay/drop outcome, optional packets/bytes and timestamps),
`FlowEvidenceCounters` (all `Option<u64>`), `FlowEvidenceSnapshot` with
`EvidenceFreshness`, and a bounded in-memory `FlowEvidenceBuffer` that evicts
the oldest record. It has no payload, header, certificate or credential field.
Every serde field defaults to unknown/`None` when absent. The native WireGuard
worker now owns a 256-record `FlowEvidenceBuffer` fed from every decrypted
tunnel packet it actually observes, in both device-to-remote and
remote-to-device directions. TCP/UDP packets with a complete tuple aggregate
as L4 flows; fragments, ICMP, other protocols and malformed packets remain
honest L3/unknown evidence. Records carry verified peer identity, direction,
packet/byte counts and timestamps, and never carry payload bytes. Known policy
drops say `dropped`; accepted ingress and unconfirmed outcomes stay `unknown`
until a later layer proves what happened; an encapsulated response says
`relayed` only when every resulting UDP datagram was sent in full. TCP/UDP
ports require declared IP lengths that agree with the packet and a complete
valid transport header; fragments never invent ports. `l4_flows` counts L4
records retained in the bounded table, keyed by direction and outcome. It is
not a canonical bidirectional-flow or cumulative open-flow total. The full
record snapshot is published only through in-memory `WireGuardRuntimeStatus`.
`DaemonState.flow_evidence` strips `records` before its periodic disk write and
persists aggregate counters/freshness/timestamp only; older daemon JSON
defaults to the unavailable snapshot.

The Wi-Fi-only SingBox supervisor now opens a BPF/pcap source on its TUN
interface after `wait_tun`/`ifconfig` succeed and before `install_pf` routes
phone traffic, strips the actual link layer (`DLT_NULL`/`DLT_RAW`/loopback/
Ethernet, rejecting unknown types), and feeds a bounded header prefix into
`TunFlowCollector`. The pcap snaplen is 256 bytes with a 256 KiB kernel buffer
and an `ip or ip6` filter; `ingest_captured` uses the declared IP length plus
capture wire length so a truncated payload prefix still yields honest L3/L4
metadata without storing payload. Direction and identity come only from the
existing LAN/device/client context (`tun_source_ip` inferred identity where
present); unknown remains unknown. The aggregate-only `flow_evidence`
freshness/counters and a capture error string are persisted in supervisor
state; full records are never written to `state.json`. Stop, child crash and
PF failure signal the source to stop before child/interface teardown and mark
evidence `stale` while retaining the last aggregate; open or unrequested
read/worker failures mark it `unavailable` and clear counters. A GitHub-hosted
macOS arm64 root workflow smoke created a real `utun`, opened the production
`PcapTunSource` with observed link type `DLT_NULL`, injected a >snaplen packet
and verified aggregate L3/L4 counters without records/payload, prompt idle
stop/Drop and honest unavailable open failure. That run also surfaced the
teardown ordering issue (interface disappeared before observer close), fixed
by requesting stop before child/network teardown.
Evidence outcome stays `unknown` (entering the TUN never proves forwarded/
relayed). The supervisor slice is exercised by injectable-source and
fault-injection tests; real root evidence comes only from the manual
GitHub-hosted workflow artifact, not local root.

The collector changes no pf/TUN/NAT/WireGuard policy and does not make blocked
or dropped traffic into captured traffic. Its aggregate-only summary is now
projected through `GatewaySnapshot`/`GatewayUiStatus`/CLI/Web/Desktop with
fixed `scope=l3_l4_metadata_only` and `application_plaintext=false`, without
records/endpoints/payload; it is not written to SQLite and is not backed by a
Xiaomi 9 per-class root capture matrix.

Remaining WP2 work before full acceptance: verify the supervisor BPF/pcap
observer against all in-scope IPv4 traffic and the Xiaomi 9 matrix, add
IPv6/inet6 routing and observation, add routing outcome evidence, decide
durable retention/query policy, and add explicit separation of “route
configured”, “flow observed”, “TLS handshake completed” and “HTTP record
stored”. The native WireGuard and supervisor collector slices do not claim any
of those items or full-device coverage.

### WP3 — IPv4 routing and classification completeness (depends WP2)

Code entry points: `gateway/singbox_config.rs`, `gateway/run.rs`/pf rules,
transparent adapter and WireGuard runtime. For SB, expose and count all IPv4
TCP/UDP/non-TCP classes that the TUN forwards, including other TCP ports and
non-DNS UDP, and make the final/direct behavior explicit. For WG, replace
fail-closed drops for classes required by the selected goal with a real
forwarding/NAT path and evidence (or keep them explicitly blocked and exclude
them from the “captured” claim). Acceptance: loopback/native tests cover TCP
other ports, DNS, UDP/443 and non-TCP/UDP classification; root TUN/pf and
physical-device evidence proves no internet-bound IPv4 bypass. No packet is
labelled captured merely because it reached the TUN.

### WP4 — DNS and QUIC policy (depends WP3)

Code entry points: WireGuard DNS relay/packet loop, sing-box route rules and
the new flow/evidence model. Add truthful DNS query visibility (not just
relay counters) if selected; classify DoH/DoT by their actual TLS/QUIC
transport. Record QUIC 5-tuple/bytes/drop reasons and make `--block-quic`
report both policy and observed fallback/failure; do not describe blocking as
capture. QUIC plaintext requires a separate QUIC MITM, CA trust and no pinning;
if not approved, pinning/QUIC rows remain metadata-only. Acceptance: synthetic
DNS and QUIC tests plus Mi10 checks cover plaintext UDP/53, UDP/443, TCP
fallback if offered, and failures when an app does not fall back.

### WP5 — IPv6 data plane (depends WP2; coordinate with WP3)

Code entry points: pf rules (`inet6`), sing-box TUN IPv6, native WireGuard
AllowedIPs/netstack and the gateway doctor/status model. Either forward IPv6
through a real IPv6 path with evidence or fail closed and report the leak
honestly; do not leave “unsupported” while the phone can bypass the Mac.
Acceptance: IPv6-only Wi-Fi/phone test, IPv4+IPv6 dual-stack test, counters for
TCP/UDP/ICMPv6, and proof that no in-scope IPv6 bypasses ProxyBot. Root/TUN/pf
and physical-device validation is mandatory.

Current status (2026-12-31): the isolated IPv6 TUN (`fd50:726f:7879::/126`),
LAN IPv6 prefix detection, `pf inet6 route-to` rule generation and
forwarding/PF lifecycle/recovery are implemented, with unit/fault-injection
tests and a real GitHub-hosted macOS root smoke (`52961631111`, final code
HEAD `fe703ae`; PR #87 merged as `236fb43`). That smoke proved a synthetic
`inet6 route-to` rule hit and delivery into the target TUN pcap aggregate
(L3/L4 metadata only), and production Gateway injection into `utun6` increased
aggregate flow counters. It did not cover a real IPv6 LAN
prefix on the Gateway `en0` path, IPv6-only/dual-stack phone tests, TCP/UDP/
ICMPv6 class completeness, sing-box IPv6 outbound behavior, or Xiaomi 9
device validation; the Sing-box policy remains `ipv6=unknown`.

### WP6 — Conditional TLS/HTTP application coverage (only option M1; depends WP2)

Code entry points: transparent adapter TLS/SNI branch, Hudsucker handoff,
CA onboarding/status and capture records. Classify TLS failures separately
from policy: client does not trust the user CA, pinning/verification failure,
no SNI, non-HTTP protocol, or upstream failure. Show `captured` as conditional
on CA trust/no pinning and retain the flow record when plaintext is not
available. Do not add certificate-pinning bypass, root, system-CA or app
patching paths. Acceptance: an unpinned browser with a trusted user CA yields
HTTP records; a known pinned app and an untrusted-CA client yield flow/drop
evidence but no plaintext record; the UI never labels those as decrypted.

### WP7 — Acceptance and release evidence (depends WP2–WP6)

Use CI-built artifacts only. Run the authorized root macOS VM/TUN/pf lane and
an authorized Mi 10 physical-device matrix: Wi-Fi-only setup, IPv4 and IPv6,
TCP 80/443 and other ports, UDP/53, UDP/443, non-TCP/UDP where supported,
pinned and unpinned apps, CA untrusted/trusted, reboot/cleanup. Record PASS,
BLOCKED and UNEXECUTED separately; no local release build/package/tag/publish.
Acceptance: every matrix row has routing and observation evidence at the
selected layer, or is explicitly excluded/blocked with a reason.

## Data model and compatibility rules

- Keep the existing six policy fields and their current meanings. New classes
  are additive and default to `unknown/unknown`; old binaries ignore unknown
  JSON fields, and old state lacking the fields must never decode as captured
  or direct.
- `TrafficHandling` describes the route/drop/relay outcome;
  `TrafficInspection` is not a substitute for a packet/stream/application
  evidence field. WP2 must add explicit evidence semantics rather than
  reusing `inspected` to mean “decrypted.”
- Counters stay `Option<u64>`; an unavailable collector is `None`, not zero.
  Overlapping counters (`udp_blocked`, `quic_blocked`, `ipv6_dropped`) must be
  documented or replaced by non-overlapping evidence before acceptance.
- The WP2 flow schema keeps every counter/timestamp optional and labels the
  evidence layer; partial/legacy JSON defaults to `unknown`/`None`, never
  L3/L4, forwarded, captured or zero. `FlowOutcome` is a routing outcome, not
  an application-inspection result. L3 and L4 counters describe different
  layers and are not summed into one packet total. Flow records contain no
  payloads; a separate retention/privacy decision is still required before
  persistence.
- `IdentitySource` serialization now emits the documented persisted
  `wireguard_peer` spelling (instead of `wire_guard_peer`) so flow identity
  labels stay compatible with the device registry; the WP1/DTO meanings are
  unchanged.
- No SQLite schema migration is required by WP1. Future flow/packet records
  need a separate bounded retention/privacy policy and must not silently store
  payloads, credentials or captured certificates.
- Status/UI must distinguish “route configured”, “flow observed”, “TLS
  handshake completed” and “HTTP record stored”. Missing/unavailable values
  render as unknown/unavailable.

## Consequences

- The product stops hiding gaps behind six policy classes; other IPv4 TCP and
  non-TCP/UDP traffic are visible as direct/unknown/blocked rather than
  implicitly captured.
- The all-traffic goal remains open: the owner selected the M1 layer, but real
  data-plane and collector work is still required. Tests of HTTP/HTTPS alone
  cannot close MIN-86/T15.
- Pinned and E2E traffic cannot be promised as plaintext under the
  ordinary-user constraint. Under the owner’s M1 decision those classes are
  explicitly metadata-only; plaintext coverage would require root/ADB/system
  CA or app modification and remains outside ordinary-user support.
- IPv6 and non-HTTP/non-TLS traffic are the highest-risk gaps because they can
  bypass or be dropped without application evidence; they must not be hidden
  with “unsupported” or an aggregate counter.
- The current Beta boundaries and explicit proxy fallback remain unchanged.

## Evidence

- Current routes: `crates/proxybot-engine/src/gateway/run.rs::install_pf`,
  `crates/proxybot-engine/src/gateway/singbox_config.rs::push_common_rules`,
  `crates/proxybot-engine/src/gateway/wireguard_runtime.rs` IPv4/IPv6
  classification and TCP handoff.
- Current capture seam: `crates/proxybot-engine/src/runtime/transparent.rs`
  protocol/SNI/HTTP detection and CONNECT rewrite; HTTP record persistence in
  `crates/proxybot-engine/src/runtime/capture.rs`.
- Current policy/counters: `crates/proxybot-core/src/traffic.rs`,
  `crates/proxybot-engine/src/gateway/transport.rs`,
  `crates/proxybot-engine/src/gateway/ui.rs`,
  `crates/proxybot-engine/src/gateway/wireguard_runtime.rs`.
- Current documented limits: `docs/gateway-beta.md`,
  `docs/status/2026-12-26-min20-gateway-policy.md`, `docs/roadmap.md`
  (certificate-pinned apps, UDP/QUIC/DNS decryption, full DNS policy).
- WP1 verification (run in this worktree, no release build):
  `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core` and
  the targeted `proxybot-engine`/`minimal` traffic-policy tests; exact results
  are recorded in the accompanying pull-request description and commit. Root/
  TUN/pf, WireGuard sockets and physical Mi 10 validation are not run or
  claimed.
- WP2 schema-slice verification (2026-12-31, no collector, no release build):
  `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core`
  passed 13 unit tests and 18 contract tests, including flow defaults,
  partial-JSON compatibility, tuple classification, bounded retention,
  freshness, `None` counters and a fake backend emitting L3/L4 records without
  application/capture claims. Affected `proxybot-engine` tests also passed:
  `gateway::ui` 7, `engine_contract` 5, `gateway_compat_contract` 1.
  `rustfmt --check` passed on the changed core files. No engine/status wiring,
  root/TUN/pf, WireGuard socket or Mi 10 validation is claimed.
