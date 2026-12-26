# Physical Android phone validation (2026-12-26)

## Device and host

- Physical Xiaomi Mi 10 (`umi`), Android 13 / API 33, build
  `TKQ1.221114.001`, USB-authorized and unlocked; not an emulator.
- Phone Wi-Fi `192.168.3.121/24`, Mac LAN `192.168.3.207/24`; the phone
  reached the Mac over the same Wi-Fi/LAN (`ping` succeeded).
- Mac: macOS 27.3.1 arm64, non-root. Binary under test: the published
  ProxyBot CLI **2.1.1** arm64 asset from `minimal-v2.1.1`.
- Test instance used a temporary data directory and dedicated ports
  `18088/18089/18899/18090`, with no system proxy, keychain, LaunchDaemon or
  Gateway changes and no root.

## Procedure and observed results

1. The phone's original global proxy was `null`. ProxyBot's generated CA
   (`CN=ProxyBot Local CA`) was installed into Android's user trust store via
   Settings, with the device-credential confirmation performed by the phone
   owner. Chrome was temporarily installed from its Xiaomi App Store listing
   without signing in to an account.
2. Built-in MIUI browser loaded `http://example.com/` normally. ProxyBot
   recorded two requests from phone IP `192.168.3.121`: `GET http example.com
   /` and `/s.js`, both status 200; stored response bodies were the 577-byte
   HTML page and 1963-byte JavaScript.
3. Opening `https://example.com/` in the built-in MIUI browser produced a
   certificate warning. Certificate details showed leaf `CN=example.com`
   issued by `CN=ProxyBot Local CA`: interception was active, but this MIUI
   browser does not trust Android user-installed CAs. The warning was not
   bypassed and this path is recorded as a browser compatibility limitation.
4. Temporary Chrome loaded `https://example.com/` normally with the user CA
   installed. ProxyBot captured from phone IP `192.168.3.121` both
   `GET https example.com /` (1439 ms, `text/html`, 577 bytes) and `/s.js`
   (189 ms, `text/javascript`, 1963 bytes), both status 200. Request detail
   returned the complete decrypted HTML (`<title>Example Domain</title>`)
   and complete JavaScript response body. The TLS host snapshot showed
   `example.com`, attempts 4, `passthrough=false`.

This is real-device evidence for Android browser HTTP/HTTPS capture through
an explicit LAN proxy, user-CA installation and HTTPS MITM response
decryption. It also records a real limitation: MIUI's built-in browser
rejects user-installed CAs while Chrome trusts them.

## Cleanup and retention

- Restored the phone's global proxy to `null`.
- Uninstalled the temporary Chrome browser and removed the pushed test CA
  file from Download.
- Removed only `ProxyBot Local CA` from the phone's user trust store; the
  phone's pre-existing ProxyPin and Charles CA entries were left untouched.
- Sent SIGINT to ProxyBot; ports `18088/18089/18090/18899` all closed.
- Isolated SQLite database remained readable with `integrity_check=ok`, 26
  captured rows including two `example.com` HTTP and two HTTPS rows. Raw
  phone traffic was not committed to this repository.

## Limits / remaining acceptance

This closes the physical-phone explicit-proxy HTTP/HTTPS and user-CA path on
the local same-LAN Mac for 2.1.1. It does not complete all of MIN-11: a
separate external clean Mac, OS keychain/system-CA install/remove, root /
pf / TUN / forwarding / Gateway validation, real WeChat/banking or pinned
apps that may ignore user CAs, and the 0.1.13-to-2.1.1 upgrade still need
separate evidence. It is not Windows physical-device acceptance (MIN-9).
