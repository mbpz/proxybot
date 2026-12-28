# MIN-68 physical Android recheck (2026-12-28, partial)

Scope: real Xiaomi Mi 10, Android 13 / API 33, same Wi-Fi as the Mac
(`192.168.3.208/24` -> `192.168.3.207/24`), authorized over USB ADB and
unlocked. No emulator or simulated phone was used. Target main was
`a31f0a5` (MIN-63 child work through MIN-69); Lite and Desktop release
binaries were built from that tree. All test profiles, ports and phone
changes were isolated and restored after testing.

## Results

| Check | Result | Evidence |
| --- | --- | --- |
| Device reachability | PASS | Phone `ping` to `192.168.3.207` succeeded; Android Wi-Fi validation passed after stale proxy cleanup. |
| Lite public CA page | PASS | Phone `curl` and the built-in Xiaomi browser received HTTP 200 for `http://192.168.3.207:18090/`; the page rendered scan -> download -> manual-install and Wi-Fi-only HTTP/gateway guidance. |
| Lite public CA download | PASS | Tapping Download in the phone browser saved `proxybot-ca.crt` (660 bytes). SHA-256 `2d0b203c05c5c64cbefd78af8deaa5f63da622c200f45e302c12b87225d0515a` matched the Lite host's public `ca.pem`; one `BEGIN CERTIFICATE`, zero `PRIVATE KEY` markers. |
| Lite ordinary HTTP capture | PASS | Phone Wi-Fi proxy set to `192.168.3.207:18088` through Android Settings. Lite captured `GET http://example.com/` and `/s.js` from `192.168.3.208`, both 200, response bodies 577 and 1963 bytes. |
| Lite HTTPS before user-CA install | EXPECTED REJECTION | MIUI showed its security warning; certificate details reported leaf CN `example.com` issued by `ProxyBot Local CA`. The warning was not bypassed. |
| Desktop public CA page | PASS | Merged-main arm64 release ran with an isolated `PB2_DATA_DIR` and default proxy/CA ports. The phone loaded `http://192.168.3.207:8090/` and rendered the public-CA-only manual-install page. |
| Desktop public CA download | PASS | Phone browser saved `proxybot-ca-1.crt` (660 bytes). SHA-256 `a59f27af8683a9e7fc5740c8d5be87149af33b9a6186b3fdcf30fcf9e32b97df` matched Desktop's public `ca.pem`; one certificate, no private key marker. |
| Desktop ordinary HTTP capture | PASS | Phone Wi-Fi proxy set to `192.168.3.207:8088`. Desktop SQLite contained `GET http://example.com/` and `/s.js` from `192.168.3.208`, both 200, response bodies 577 and 1963 bytes. |
| Desktop HTTPS attempt before user-CA install | EXPECTED REJECTION | Desktop recorded TLS attempts for `example.com` from the phone with `passthrough=0`; MIUI certificate details showed issuer `ProxyBot Local CA`. The warning was not bypassed. |
| Manual Android CA install | BLOCKED ON OWNER DEVICE CONFIRMATION | Android reached its certificate-install warning, file picker, selected the downloaded public CA, and then displayed the system `BiometricPrompt`. No credential was entered. The prompt was cancelled, no CA was installed, and the owner must complete the phone confirmation before HTTPS trust can be rechecked. |
| Wi-Fi-only transparent Gateway data path | BLOCKED BY MAC PREREQUISITES | Real read-only doctor on the host: local capture proxy OK, root privilege BLOCKED, external `sing-box` BLOCKED, TUN/pf/version UNKNOWN; overall BLOCKED. The host has no passwordless sudo and no external GPL-3.0 sing-box binary. No gateway start or phone gateway routing claim is made. |
| WireGuard advanced path | NOT RUN | Doctor reports no prepared peer state in the default profile and it remains an advanced VPN opt-in, not the ordinary Wi-Fi-only path. No real private profile was modified. |

The certificate download target was verified against the real CA page URLs used by
the phone. Optical camera scanning of the QR image was not physically actuated in
this run; QR decoding and the exact encoded page URL are covered by the MIN-66
arm64 gate and the Lite `/api/qr.svg` implementation/tests.

## Findings recorded during the recheck

1. **MIUI stale-proxy recovery:** before testing, Android NetworkMonitor still
   routed validation probes to `192.168.3.207:8088` even though the Wi-Fi UI
   showed proxy `无` and global proxy keys were absent. Toggling Wi-Fi did not
   clear the cached proxy; rebooting did. The same happened after restoring
   proxy to `无` and was again cleared by the final reboot. Cleanup guidance
   should tell MIUI users to reboot when traffic still points at an old proxy.
2. **MIUI certificate path:** the actual path on this device was
   `设置 -> 安全 -> 更多安全设置 -> 加密与凭据 -> 安装证书 -> CA 证书`.
   Current guides omit the intermediate `更多安全设置` entry. A separate docs
   follow-up was opened as MIN-70.
3. **No user-CA-trusting browser installed:** the phone currently has only the
   MIUI built-in browser, which is known to reject Android user CAs for HTTPS.
   HTTPS decryption after manual CA install therefore needs the owner
   confirmation plus a client such as Chrome that honors user CAs. MIUI's
   warning is expected and must not be bypassed.
4. **ARTEMIS autonomous run:** device detection and read-only hierarchy/screenshot
   observation worked, but `mobile_run_task` remained unavailable because no
   multimodal LLM API key is configured. Testing used direct ADB plus
   ARTEMIS observation; the optional accessibility helper install was declined
   by the device installer and was not required.

## Restoration

- Phone Wi-Fi proxy restored to `无` in Settings and a final reboot cleared the
  cached proxy; post-reboot NetworkMonitor validation passed without proxy
  failures.
- Both downloaded test CA files and the temporary CA-page HTML were deleted
  from the phone. No ProxyBot CA was installed because confirmation was not
  completed.
- Mobile data enable flags for both SIM slots remain `1`; Wi-Fi is connected and
  validated. No router, account, VPN or unrelated trust-store entries were
  changed.
- Lite and Desktop test processes were stopped. Temporary test profiles are
  removed after this report; no private key or raw phone traffic is committed.
