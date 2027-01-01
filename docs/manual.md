# ProxyBot user manual

This is the short, task-oriented manual for ordinary users. Pick **Desktop or
Lite**, then pick **HTTP proxy or Gateway**. The device being tested does not
install ProxyBot, a VPN app, or an agent.

Client-side work is limited to **downloading/trusting the public CA** and
**changing native network/proxy settings**. Windows may expose the proxy under
Network & internet → Proxy, and Linux certificate trust may use the OS or
browser trust store; those are still built-in OS steps, not another app.

## 1. Choose one edition

Desktop and Lite are independent product editions. Either one provides the
complete ordinary workflow; neither requires the other to be installed.

| Edition | Choose it when | Current published host support |
| --- | --- | --- |
| **Lite** | You prefer a small CLI + browser UI | macOS arm64/x64, Windows x64 |
| **Desktop** | You prefer a native macOS app | macOS arm64 unsigned Preview |

Desktop includes its own engine and bundled Gateway control sidecar, so do not
install Lite separately to complete Desktop. Lite remains a standalone binary
and does not require Desktop. On macOS, either edition can run both ordinary
modes in this manual. Current published Desktop is an unsigned Preview, not a
signed stable release. There is no published Linux host package; Linux below
means a **client connected to a Lite or Desktop host**.

If both editions are installed, they may share the default profile. An
exclusive profile lock prevents simultaneous writers; close one before using
the other. This shared convenience does not create a dependency.

## 2. Start the host and find two values

1. Put the host computer and client device on the same Wi-Fi/LAN.
2. Start the chosen edition.
   - Lite HTTP proxy: `proxybot start`.
   - Desktop HTTP proxy: open **Traffic** and start the local proxy if it is not
     already running.
   - Gateway: start it from Lite `gateway start` or Desktop **Gateway**. The
     ordinary Wi-Fi-only Gateway currently requires a **macOS host**, administrator
     permission/TUN/pf, and an operator-installed, unmodified GPL-3.0 `sing-box`
     built with `with_gvisor`. ProxyBot does not bundle or elevate it.
3. Read the host values shown by the app:
   - **Host IP**, for example `192.168.1.20`.
   - **HTTP proxy port**, normally `8088`.

The public CA page is `http://<Host IP>:8090/`. Use only the public `ca.crt`;
never copy, share, or install `ca.key`.

## 3. Download and trust the public CA once

Both ordinary modes use the same CA step. Plain HTTP can work without it, but
HTTPS inspection requires the client to trust it and the app to allow user CAs.

| Client | Core steps |
| --- | --- |
| **Android** | Open `http://<Host IP>:8090/` → **Download CA certificate** → Settings → Security → Encryption & credentials → Install a certificate → CA certificate → choose the downloaded `proxybot-ca.crt`. MIUI labels usually live under Security → More security settings → Encryption & credentials. |
| **iOS** | In Safari open the CA page → Allow download → Settings → General → VPN & Device Management → install the downloaded profile → Settings → General → About → Certificate Trust Settings → enable full trust for **ProxyBot Local CA**. |
| **Windows** | Open the CA page → download `proxybot-ca.crt` → open it → **Install Certificate** → Current User (or Local Machine) → **Trusted Root Certification Authorities** → finish. |
| **macOS client** | Open the CA page → download `proxybot-ca.crt` → open it in Keychain Access → add it to the System or login keychain → open the certificate → Trust → **Always Trust**. |
| **Linux** | Open the CA page → download `proxybot-ca.crt` → import it with your distribution/desktop certificate manager. Debian/Ubuntu example: `sudo cp proxybot-ca.crt /usr/local/share/ca-certificates/proxybot.crt && sudo update-ca-certificates`. Fedora example: `sudo trust anchor --store proxybot-ca.crt`. Firefox/Chrome may also require importing it into their own trust store. |

Linux distributions do not share one built-in Wi-Fi/certificate UI. Certificate
commands or browser-store import may therefore be necessary; there is no
single universal “Wi-Fi settings only” path across every distribution.

## 4. Mode A — HTTP proxy

Use this for the simplest setup. Keep DHCP/automatic IP, gateway, and DNS. Only
set the proxy to `<Host IP>:8088` and configure the CA above for HTTPS.

| Client | Where to configure | Core steps |
| --- | --- | --- |
| **Android** | Wi-Fi network details | Wi-Fi → current network → Edit/Modify → Advanced/Proxy → Manual → Host `<Host IP>`, Port `8088` → Save. Leave IP settings on DHCP. |
| **iOS** | Wi-Fi network details | Settings → Wi-Fi → ⓘ beside the network → Configure Proxy → Manual → Server `<Host IP>`, Port `8088` → Save. Leave Configure IP on Automatic. |
| **Windows** | Settings network/proxy | Settings → Network & internet → Proxy → Manual proxy setup → On → Address `<Host IP>`, Port `8088` → Save. Keep the Wi-Fi adapter on automatic IP/DNS. Windows applies this as a user/system proxy, not necessarily only to one Wi-Fi profile. |
| **macOS client** | Wi-Fi/network details | System Settings → Network/Wi-Fi → Details → Proxies → enable **Web Proxy (HTTP)** and **Secure Web Proxy (HTTPS)** → Server `<Host IP>`, Port `8088` → OK. Keep TCP/IP automatic. |
| **Linux** | Desktop network settings | GNOME: Settings → Network/Wi-Fi → connection settings → Proxy → Manual → HTTP/HTTPS proxy `<Host IP>:8088`. KDE: System Settings → Network → Wi-Fi connection → Proxy → Manual. Some desktops expose this as a system-wide proxy instead of a per-Wi-Fi option; keep IP/DNS automatic. |

## 5. Mode B — Wi-Fi-only transparent Gateway

Use this when the device must send ordinary traffic to the host without a
per-app proxy. On the host, confirm **Gateway → WiFi-only/SingBox** is running
and healthy. On the client, turn the HTTP proxy off and make the host Mac the
client's IPv4 gateway. No ProxyBot app or VPN client is needed on the client.

Choose an unused client IPv4 address in the same subnet, for example
`192.168.1.50` when the router is `192.168.1.1` and the host is `192.168.1.20`.
Use the router's original DNS value. These settings route all IPv4 traffic from
that Wi-Fi connection through the host Gateway.

| Client | Core Wi-Fi/network steps |
| --- | --- |
| **Android** | Settings → Wi-Fi → current network → Edit/Modify → IP settings → **Static** → IP `<unused same-subnet client IP>`, Gateway/Router `<Host IP>`, DNS `<router DNS>` → Proxy **None/Off** → Save. VPN off. |
| **iOS** | Settings → Wi-Fi → ⓘ beside the network → Configure IP → **Manual** → IP Address `<unused same-subnet client IP>`, Subnet Mask `<same subnet mask>`, Router `<Host IP>`, DNS `<router DNS>` → Configure Proxy → **Off** → Save. VPN off. |
| **Windows** | Settings → Network & internet → Wi-Fi → Hardware properties/Adapter properties → Internet Protocol Version 4 (TCP/IPv4) → Properties → **Use the following IP address**: IP `<unused client IP>`, subnet mask `<same subnet mask>`, Default gateway `<Host IP>` → **Use the following DNS server addresses** `<router DNS>` → OK. Set Windows Manual proxy to Off. |
| **macOS client** | System Settings → Network/Wi-Fi → Details → TCP/IP → Configure IPv4 → **Manually** → IP Address `<unused client IP>`, Subnet Mask `<same subnet mask>`, Router `<Host IP>` → DNS `<router DNS>` → OK. In Proxies, turn Web/Secure proxy Off. |
| **Linux** | GNOME: Settings → Wi-Fi → connection settings → IPv4 → **Manual** → Address `<unused client IP>`, Netmask/prefix `<same subnet>`, Gateway `<Host IP>` → DNS `<router DNS>` → Apply. KDE: Network → Wi-Fi connection → IPv4 → Manual → Add address/gateway/DNS. Set the desktop proxy to Off/system disabled. Some distributions may not expose a per-Wi-Fi default gateway in their graphical editor; use that distribution's NetworkManager connection editor. |

## 6. Verify and restore

1. Open `https://example.com` on the client. With the CA trusted and no
   certificate pinning, the request should appear in Lite Web UI or Desktop
   Traffic. A TLS-only row does not prove HTTPS cleartext inspection.
2. Plain HTTP uses the explicit proxy or Gateway normally. UDP, QUIC, and DNS
   are not decrypted; pinned or untrusted apps may refuse HTTPS inspection.
3. Restore the client immediately after testing:
   - HTTP proxy mode: set proxy back to Off/None; IP/DNS were never changed.
   - Gateway mode: change IPv4 back to DHCP/Automatic, confirm Router/DNS are
     automatic and proxy/VPN are Off.
4. Remove **ProxyBot Local CA** and downloaded `proxybot-ca.crt` from the
   client unless you will keep testing. On MIUI, reboot once if an old proxy
   cache remains after setting the proxy to Off.
5. Stop the host proxy or Gateway. Gateway stop restores host TUN/PF/routing.

## 7. Common failures in one line each

- **No request appears:** confirm the client and host are on the same LAN, the
  host IP shown by the app is correct, and the host firewall allows ports
  `8088`/`8090` (HTTP proxy) or forwarded traffic (Gateway).
- **Yellow certificate warning:** the CA is not trusted on that client, or the
  app pins/ignores user CAs. Do not disable security checks or bypass warnings.
- **Gateway setting is missing:** current ordinary Gateway needs a macOS host
  with root/TUN/pf and external `sing-box`; unsupported host platforms should
  use HTTP proxy mode.
- **Device loses Internet:** in Gateway mode restore DHCP/Automatic and stop the
  Gateway; in HTTP mode turn the client proxy Off.

Advanced WireGuard VPN is a separate developer opt-in. It requires a WireGuard
client/VPN on the device and is intentionally outside this ordinary two-mode
manual.
