# Architecture

ProxyBot's active implementation is the minimal CLI + local web UI under
`minimal/`. The old Tauri desktop implementation has been removed from the
active source tree; its design history remains under `docs/history/`.

## Runtime

```text
device --Wi-Fi HTTP proxy--> Mac/Windows :8088 ─┐
device --Wi-Fi-only gateway--> Mac TUN (macOS Beta) ─┴─> Hudsucker (MITM)
                                        ├─ SQLite history
                                        ├─ app/source classification
                                        ├─ CA page :8090
                                        └─ web UI 127.0.0.1:8899
```

Components:

- `minimal/src/main.rs` — CLI entry point and HTTP proxy/web composition.
- `minimal/src/platform.rs` — data path, LAN address and browser launch.
- `minimal/src/capture.rs` — Hudsucker handler, request persistence, identity.
- `minimal/src/transparent.rs` — plain HTTP/80 adapter.
- `minimal/src/gateway.rs`, `gateway_run.rs` — macOS pf/route-to and supervisor.
- `minimal/src/launchd.rs` — explicit LaunchDaemon lifecycle.
- `minimal/src/singbox_config.rs` — TUN/sniff/per-device config generation.
- `minimal/src/store.rs` — SQLite schema and queries.
- `minimal/web/` — embedded Live/Setup/TLS/Rules UI.

Windows packages contain the same explicit proxy, CA page and web UI. Gateway,
passive sniffing and launchd modules are compiled on macOS only. Windows ZIP
assets are built and tested on `windows-latest` in the minimal CI and release
workflows; hosted CI smoke is not physical-device acceptance, and Windows
physical-device checks remain pending.

## Gateway Beta

Ordinary Wi-Fi-only gateway mode is only the transparent SingBox/TUN/pf path
(on tested Xiaomi/MIUI Android 13: Wi-Fi details → IP settings → Static with an
unused same-subnet phone IP, Router/Gateway = Mac LAN IP, DNS = router/DHCP
value, HTTP proxy = Off and VPN = Off; restore DHCP/Automatic after testing;
macOS root/TUN/pf + operator-supplied GPL-3.0 sing-box not bundled). The
explicit HTTP proxy needs only a manual HTTP proxy and keeps DHCP/Automatic.
WireGuard is a separate
advanced/developer VPN opt-in: it requires a WireGuard client/config/VPN tunnel
on the phone and is not a Wi-Fi-only gateway (ADR-0021).

```text
phone Wi-Fi-only gateway -> pf route-to -> sing-box TUN -> sniff
                                      ├─ TCP/443 -> HTTP CONNECT -> Hudsucker
                                      ├─ TCP/80  -> transparent adapter -> Hudsucker
                                      └─ UDP/DNS -> direct
```

- Supervisor owns sing-box, startup health, exit diagnostics and network
  restoration.
- launchd manages process existence only; it does not auto-start, auto-restart or
  reapply network rules.
- sing-box is an operator-supplied, unmodified GPL-3.0 process; ProxyBot
  generates JSON config and launches it as a child process, and does not bundle
  or modify it.
- Device identity uses loopback CONNECT metadata; static source routing is
  `confidence=inferred`, not cryptographic device authentication. Metadata is
  connection-scoped and inherited by all requests in one CONNECT; exact ingress
  connection identity and shared-NAT attribution are deferred in ADR-0013.
- CA fingerprints are used for uninstall-time certificate matching.

## Decisions

- [ADR-0002](adr/0002-explicit-proxy-first.md) — explicit proxy first.
- [ADR-0009](adr/0009-gateway-device-identity.md) — identity model.
- [ADR-0010](adr/0010-gateway-beta-boundary.md) — Gateway Beta boundary.
- [ADR-0011](adr/0011-launchd-gateway-boundary.md) — launchd boundary.
- [ADR-0021](adr/0021-wifi-only-gateway-and-ca-onboarding.md) — Wi-Fi-only gateway and public CA onboarding boundary (decision on MIN-64 branch).
