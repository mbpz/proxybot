# ProxyBot user manual

ProxyBot is installed on one **host computer**. Phones, tablets and other computers are clients and do not install ProxyBot.

This manual helps you choose the right mode first, then follows one complete procedure for that mode. **Try HTTP proxy mode first. Use Gateway mode only when the target app does not appear in HTTP proxy capture.**

## 1. Choose a mode

| What you need | Choose | What changes on the client |
| --- | --- | --- |
| Debug a website, API, mobile app or WebSocket that follows its HTTP proxy setting | **HTTP proxy mode**, the default choice | Set only the proxy; keep IP, gateway and DNS automatic |
| An app is completely absent from HTTP proxy capture, a device has no proxy option, or several apps on one test device must follow the host route | **Gateway mode**, a macOS Beta fallback | Make the host the IPv4 gateway and turn the proxy and VPN off |

!!! warning "Gateway is not the stronger default"
    Gateway currently requires a macOS host plus administrator rights, TUN/pf and external `sing-box`. It does not decrypt UDP, QUIC or DNS, and it does not bypass certificate pinning. Stay with HTTP proxy whenever that works.

Do not configure HTTP proxy and Gateway on the same client at the same time. The Gateway steps below explicitly require the proxy and ordinary VPN to be off.

## 2. Install one form on the host

Choose either Lite or Desktop; they do not need to be installed together. They share the same CA, history, rules and profile, but only one can own that profile at a time.

| Host computer | Recommended form |
| --- | --- |
| macOS Apple Silicon and you prefer an app UI | **Desktop Preview**, an unsigned community preview |
| macOS and you prefer the terminal or need the Gateway administrator command | **Lite** |
| Windows x64 | **Lite**; currently an HTTP proxy host only |
| Linux | No host package is needed; Linux can join as a client |

### Desktop on macOS Apple Silicon

1. Open the [current Desktop release](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.3-preview.1) and download `proxybot-desktop-0.0.3-preview-macos-arm64.tar.gz`.
2. Extract it and move `ProxyBot.app` to Applications.
3. Open the app. This Preview is unsigned. If macOS blocks it because of the download quarantine, and you have confirmed the file came from that Release, apply this only to that app:

   ~~~bash
   xattr -dr com.apple.quarantine /Applications/ProxyBot.app
   open /Applications/ProxyBot.app
   ~~~

   Do not disable Gatekeeper for the whole system.

### Lite on macOS

From the [current Lite release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1), download `proxybot-min-aarch64-apple-darwin.tar.gz` for Apple Silicon or `proxybot-min-x86_64-apple-darwin.tar.gz` for Intel. Then run:

~~~bash
cd ~/Downloads
tar -xzf proxybot-min-aarch64-apple-darwin.tar.gz
./proxybot --version
~~~

On Intel, substitute the x86_64 archive name. This only installs the program; the mode sections below tell you how to start it.

### Lite on Windows x64

Download `proxybot-min-x86_64-pc-windows-msvc.zip` from the [current Lite release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1), then run this in PowerShell:

~~~powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
~~~

If Windows Firewall asks, allow **private networks** only.

## 3. HTTP proxy mode: the recommended path

HTTP proxy changes only the client's proxy setting. It is the quickest mode to start, restore and support.

### 3.1 Start the host

Put the host and client on the same Wi-Fi or local network.

- **Desktop:** open **Traffic** in the sidebar. If the local proxy is stopped, start it.
- **Lite on macOS:** from the extracted directory run `./proxybot start` and keep the terminal open.
- **Lite on Windows:** run this in PowerShell:

  ~~~powershell
  & "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
  ~~~

Note the **Host IP** shown by the app or terminal, for example `192.168.1.20`. The HTTP proxy port is normally `8088`, and the public CA page is `http://<Host IP>:8090/`. Do not give the client a VPN, TUN or `198.18.x.x` address.

### 3.2 Install and trust the public CA on the client

Plain HTTP tests can skip this. To inspect HTTPS cleartext, do this once on each client:

1. Keep the client on the same network as the host.
2. Scan the public CA QR code from the host's **Setup** page, or on a computer open `http://<Host IP>:8090/` directly.
3. Download the public `proxybot-ca.crt`. **Never copy, share or install `ca.key` or another private key.**
4. Install and trust it:

| Client | Install and trust the public CA |
| --- | --- |
| **Android** | Open the downloaded certificate and install it as a **CA certificate**. MIUI: Settings → Security → More security settings → Encryption & credentials → Install a certificate → CA certificate. Some systems and browsers trust only system CAs; the MIUI browser may still reject a user CA. |
| **iPhone / iPad** | Open the CA page in Safari and allow the download → Settings → General → VPN & Device Management → install the profile → Settings → General → About → Certificate Trust Settings → enable full trust for **ProxyBot Local CA**. |
| **Windows** | Open `proxybot-ca.crt` → Install Certificate → Current User → place it in **Trusted Root Certification Authorities**. |
| **macOS client** | Open `proxybot-ca.crt` and add it to the login keychain → open the certificate → Trust → **Always Trust**. |
| **Linux** | Debian/Ubuntu: `sudo cp proxybot-ca.crt /usr/local/share/ca-certificates/proxybot.crt && sudo update-ca-certificates`; Fedora: `sudo trust anchor --store proxybot-ca.crt`. If Firefox or Chrome uses its own trust store, import it there too. |

Apps that pin certificates, trust only system CAs or reject user CAs may still refuse HTTPS inspection after these steps. Do not disable TLS security checks to capture traffic.

### 3.3 Set the HTTP proxy on the client

**Change only the proxy. Leave IP, subnet mask, router and DNS automatic.** Enter `<Host IP>` as the host and usually `8088` as the port.

| Client | Where to configure it | Values |
| --- | --- | --- |
| **Android** | Current Wi-Fi → Modify network → Advanced → Proxy → Manual | Host `<Host IP>`, port `8088`; save and keep IP settings on DHCP. |
| **iPhone / iPad** | Settings → Wi-Fi → current network ⓘ → Configure Proxy → Manual | Server `<Host IP>`, port `8088`; keep Configure IP on Automatic. |
| **Windows** | Settings → Network & internet → Proxy → Manual proxy setup | Address `<Host IP>`, port `8088`, turn Use a proxy server on; keep the adapter on automatic IP and DNS. |
| **macOS client** | System Settings → Network → Wi-Fi → Details → Proxies | Enable both Web Proxy and Secure Web Proxy; server `<Host IP>`, port `8088`. Keep TCP/IP automatic. |
| **Linux** | Proxy settings for the current GNOME/KDE network connection | HTTP and HTTPS proxy `<Host IP>:8088`; keep IP and DNS automatic. |

Turn off the VPN on that Android or iPhone Wi-Fi connection. Windows applies this as a user/system proxy that can affect other networks, so be sure to turn it off after testing.

### 3.4 Verify

1. Open `https://example.com` on the client.
2. Find `example.com` in Desktop **Traffic** or the Lite browser control page.
3. Seeing that request proves the proxy path works. A TLS-only row does not prove HTTPS cleartext is visible. To inspect decrypted headers and bodies, return to section 3.2 and check CA trust and app restrictions.

### 3.5 Stop and restore

Restore the client before stopping the host:

1. Set the client's HTTP proxy back to Off or None.
2. Stop HTTP proxy in Desktop or Lite; Lite's terminal can then close.
3. Remove **ProxyBot Local CA** and the downloaded `proxybot-ca.crt` from the client unless you still need HTTPS inspection.

## 4. Gateway mode: only when HTTP proxy misses the target app

Gateway makes the host the client's IPv4 default gateway. Use it for an app that ignores proxy settings but follows its default gateway, or for a test device with no proxy option.

!!! warning "Check the prerequisites first"
    Ordinary Wi-Fi Gateway is currently a **macOS host Beta** requiring administrator rights, TUN/pf and an operator-installed, unmodified external GPL-3.0 `sing-box`. ProxyBot does not bundle it, and Desktop does not self-elevate. If you do not know what `sing-box` is, stay with HTTP proxy or ask an authorized operator to prepare the host.

An ordinary client installs no ProxyBot app, needs no root/ADB and installs no VPN. **WireGuard is an experimental advanced transport inside Gateway, not part of this beginner procedure.**

### 4.1 Check and start Gateway on the host

After the operator prepares a trusted `sing-box`, run the compatibility check on the host:

~~~bash
proxybot gateway doctor
proxybot gateway status
~~~

Continue only when the result explicitly says it is ready. `BLOCKED`, `WARN`, `UNKNOWN` or a missing component is not ready; use HTTP proxy in section 3 instead.

The operator starts ordinary Wi-Fi Gateway with:

~~~bash
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
~~~

Desktop **Gateway** shows the same read-only compatibility results and status. Because Desktop does not self-elevate, run a privileged start action with the bundled command shown by that page.

Once Gateway is running, note the host's LAN IP address and the original router's DNS address.

### 4.2 Install and trust the public CA on the client

Follow section 3.2: open `http://<Host IP>:8090/`, download `proxybot-ca.crt`, then install and trust it in the client OS. Install only the public certificate; never copy `ca.key`.

### 4.3 Make the host the client's IPv4 gateway

**Turn off the client's HTTP proxy and VPN first.** Choose an unused IPv4 address in the same subnet as the host. Set Router/Default gateway to `<Host IP>` and keep the DNS value originally provided by the router over DHCP.

Example: if the router is `192.168.1.1` and the host is `192.168.1.20`, the client may temporarily use `192.168.1.50`; keep the existing subnet mask. Do not reuse the host's or router's address.

| Client | Gateway settings |
| --- | --- |
| **Android** | Settings → Wi-Fi → current network → Modify → IP settings **Static** → IP `<unused same-subnet address>`, Gateway/Router `<Host IP>`, DNS `<router DNS>`; turn proxy and VPN off. Reconnect if prompted. |
| **iPhone / iPad** | Settings → Wi-Fi → current network ⓘ → Configure IP → **Manual** → IP `<unused address>`, Subnet Mask `<existing mask>`, Router `<Host IP>`, DNS `<router DNS>`; turn Configure Proxy and VPN off. |
| **Windows** | Properties for the current Wi-Fi adapter → IPv4 → **Use the following IP address** → IP `<unused address>`, subnet mask `<existing mask>`, default gateway `<Host IP>` → DNS `<router DNS>`; turn the Windows manual proxy and VPN off. |
| **macOS client** | Wi-Fi Details → TCP/IP → Configure IPv4 **Manually** → IP `<unused address>`, subnet mask `<existing mask>`, router `<Host IP>`; DNS `<router DNS>`. Turn Web Proxy and Secure Web Proxy off, and disconnect an ordinary VPN. |
| **Linux** | GNOME settings for the current Wi-Fi connection → IPv4 → **Manual** → address `<unused address>`, mask/prefix `<existing value>`, gateway `<Host IP>`, DNS `<router DNS>`. In KDE use Network → current Wi-Fi → IPv4 → Manual. Turn the system proxy and VPN off. Some desktops do not expose a per-Wi-Fi default gateway, so use that distribution's NetworkManager connection editor. |

### 4.4 Verify actual coverage

1. Open `https://example.com` on the client and find it in Traffic or the Lite browser control page.
2. Gateway currently inspects only **IPv4 TCP 80/443 HTTP/HTTPS** forwarded through the host. UDP, QUIC, DNS and other ports are forwarded without decryption and do not have to appear in the capture list.
3. A TLS row does not prove HTTPS cleartext is visible. The client still has to trust the public CA, and the app must not pin certificates or reject user CAs.
4. If the host's Wi-Fi or IP changes, Gateway does not reconfigure the client automatically. After a stop or restart, confirm status and repeat this setup if needed.

### 4.5 Stop and restore

Restore the client before stopping the host:

1. Set the client's IPv4 configuration back to **DHCP/Automatic** and confirm proxy and VPN are off.
2. Confirm the client can reach the network normally.
3. Stop Gateway on the macOS host:

   ~~~bash
   sudo proxybot gateway stop
   proxybot gateway status
   ~~~

4. Remove the ProxyBot CA from the client unless you still need HTTPS inspection.

If the client cannot reach the network after the host stops, first restore DHCP/Automatic IPv4, then check for a leftover manual proxy or VPN.

## 5. Common problems

| Symptom | Check first | Recovery |
| --- | --- | --- |
| No request appears in HTTP proxy capture | Are host and client on the same network? Is the client using the host's LAN IP? Does the host firewall allow `8088`/`8090`? Does the app follow its proxy setting? | Correct the address or firewall and retry. If the app never follows a proxy, evaluate Gateway. |
| The page reports an untrusted certificate | Did the client install and explicitly trust the public CA, rather than only download it? Does the app trust only system CAs or pin certificates? | Return to section 3.2. Do not disable TLS checks. Use passthrough or a test build that accepts user CAs for pinned apps. |
| Gateway reports not ready | Check macOS administrator/TUN/pf support, external `sing-box`, and whether another Gateway or the profile is busy. | Return to HTTP proxy or have the operator follow the Gateway reference. `WARN` and `UNKNOWN` are not ready. |
| The client suddenly loses Internet access | In HTTP mode, check whether the proxy or host is off. In Gateway mode, check whether the host Gateway stopped while the client still uses it as its gateway. | Turn HTTP proxy off, or restore DHCP/Automatic in Gateway mode, then stop the host Gateway. |
| MIUI still has no connectivity after proxy Off | The old proxy setting may be cached. | Confirm the proxy is off and restart the phone once. |

## 6. More detail

- Gateway compatibility, traffic coverage, recovery and administrator operations: [Gateway Beta reference](gateway-beta.md) and [compatibility, migration and rollback](gateway-compatibility-migration.md).
- WireGuard is an advanced experimental transport inside Gateway. It requires a WireGuard client and VPN on the client and is outside the ordinary procedure in this manual.
- How Desktop and Lite share a profile, CA, history and rules: [shared profile](profile-sharing.md).
- Exact evidence and known limits: [roadmap](roadmap.md) and [status](status.md).

Use ProxyBot only on devices, applications and networks you own or are authorized to test. Captured traffic, `ca.key`, access tokens and advanced connection configuration are sensitive and must not be shared publicly.
