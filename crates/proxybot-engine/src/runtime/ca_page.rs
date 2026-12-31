//! Public device CA page owned by the engine capture runtime.
//!
//! The service intentionally serves only two fixed GET routes:
//! `GET /` (ordinary-user download/manual-install instructions) and
//! `GET /ca.crt` (the current public CA PEM with download headers). It never
//! accepts a path parameter, reads a file, or exposes `ca.key`, WireGuard peer
//! material or handoff secrets. Binding is opt-in via `RuntimeConfig` so Lite's
//! existing adapter-owned CA page stays unchanged.

use anyhow::{bail, Context, Result};
use proxybot_core::{CA_CERT_CONTENT_DISPOSITION, CA_CERT_CONTENT_TYPE};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio::time::{timeout, Duration};

const MAX_REQUEST_BYTES: usize = 8 * 1024;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONCURRENT_CONNECTIONS: usize = 8;

const CA_PAGE_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>ProxyBot 公开 CA 证书</title>
<style>
  body { margin: 0; font: 16px/1.55 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; background: #f6f8fb; color: #18212f; }
  main { max-width: 680px; margin: 0 auto; padding: 28px 20px 60px; }
  h1 { font-size: 24px; margin: 0 0 8px; }
  h2 { font-size: 17px; margin: 26px 0 6px; }
  p, li { color: #354255; }
  code { font-family: ui-monospace, Menlo, monospace; background: #e8edf5; padding: 2px 6px; border-radius: 4px; }
  a.button { display: inline-block; background: #1f6feb; color: #fff; text-decoration: none; padding: 11px 18px; border-radius: 8px; font-weight: 600; margin: 10px 0; }
  .box { border: 1px solid #d4dce8; background: #fff; border-radius: 10px; padding: 16px 18px; margin-top: 12px; }
  .muted { color: #65758b; font-size: 14px; }
</style>
</head>
<body>
<main>
  <h1>ProxyBot 公开 CA 证书</h1>
  <p class="muted">This page is served by ProxyBot on your computer. Keep ProxyBot running while installing the certificate.</p>
  <h2>1. Download and manually install the public CA / 下载并手动安装公开 CA</h2>
  <div class="box">
    <p>这里只提供公开 CA 证书（ca.crt）。绝不会提供 ca.key、任何私钥、peer 配置、handoff secret 或任意其他文件。</p>
    <a class="button" href="/ca.crt">下载 CA 证书 / Download ca.crt</a>
    <p class="muted">扫码先打开本公开 CA 页面 → 点击下载 ca.crt → 手动安装并信任。The certificate is not installed automatically; finish the manual steps below. 只安装这个公开 CA 证书；不要分享或传输 ca.key（私钥）。</p>
    <p><strong>iPhone / iPad：</strong>下载后打开 设置 → 通用 → VPN 与设备管理，安装描述文件；再到 设置 → 通用 → 关于本机 → 证书信任设置，为 “ProxyBot Local CA” 打开完全信任。</p>
    <p><strong>Android：</strong>下载后打开 设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书（Xiaomi/MIUI Android 13 实测路径；其他厂商菜单名称可能不同），选择下载的 <code>proxybot-ca.crt</code>；再在 信任的凭据 → 用户 中确认 “ProxyBot Local CA”。用户 CA 只对愿意信任它的客户端生效，部分浏览器/证书固定应用可能仍拒绝 HTTPS；不要关闭安全警告或 root 手机。</p>
  </div>

  <h2>2. Connect this phone using Wi-Fi settings only / 仅通过手机 Wi‑Fi 设置接入</h2>
  <div class="box">
    <h3>Option A — Explicit HTTP proxy (supported, no admin) / 显式 HTTP 代理（支持，无需管理员）</h3>
    <p>手机 Wi‑Fi → 代理 → 手动，服务器填电脑显示的局域网 IP，端口填电脑显示的 HTTP 代理端口（默认 8088）。路由器/网关和 DNS 保持不变，IP 设置保持 DHCP/自动（或原来的自动设置）。</p>
    <h3>Option B — Wi‑Fi-only Gateway（仅 macOS Beta，透明 SingBox/TUN/pf）</h3>
    <p class="muted">Xiaomi/MIUI Android 13 实测需进入 Wi‑Fi 详情 → IP 设置 → 静态，填写同网段且未被占用的手机 IP、路由器/网关 = Mac 的局域网 IPv4、DNS = 原路由器/DHCP 下发的值，并保持 HTTP 代理=关闭、VPN=关闭（其他 Android 菜单可能不同）。手机侧无需 root/ADB，也不需要改路由器；该路径仍需要 Mac 的 macOS root/TUN/pf 与单独安装的 GPL-3.0 sing-box（with_gvisor；ProxyBot 不捆绑、不自提权）。不可用/未知时回退显式 HTTP 代理（只手动设置 HTTP 代理并保持 DHCP/自动）。测试后把 IP 设置改回 DHCP/自动并确认联网恢复。</p>
    <p class="muted">If you cannot set the phone/OS Wi-Fi gateway address, or the Mac prerequisites are unavailable, use Option A explicit HTTP proxy. Gateway is not reported ready when requirements are blocked or unknown.</p>
  </div>

  <h2>3. Verify / 验证</h2>
  <div class="box">
    <p>在手机打开 <code>http://example.com</code>，再打开 <code>https://example.com</code>。二者都应出现在 ProxyBot 的 Traffic/Live 中；仅有 TLS/SNI 记录不代表 HTTPS 已解密，证书固定应用会拒绝拦截（这是应用安全边界，不是 ProxyBot 故障）。</p>
  </div>

  <h2>4. Clean up and restore / 清理并恢复</h2>
  <div class="box">
    <p>在手机上：把 Wi‑Fi HTTP 代理恢复为“关闭/自动”；若使用了 Wi‑Fi-only Gateway，把 IP 设置改回 DHCP/自动、路由器/网关恢复自动并保持 HTTP 代理关闭。在 Mac 上：停止 Gateway（若在运行）并停止 ProxyBot 捕获。不再需要时，在系统设置中移除 “ProxyBot Local CA”（iOS 描述文件/信任设置；Android 信任的凭据 → 用户）。MIUI 旧代理缓存：若在 Wi-Fi 把代理恢复为“无/关闭”后系统仍走旧代理（仅切换 Wi-Fi 可能无效），请重启手机清除缓存代理并确认联网恢复。</p>
  </div>
</main>
</body>
</html>
"#;

fn is_benchmark_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
}

/// Same phone-facing IPv4 suitability rules as the Desktop LAN helper: no
/// loopback, link-local, unspecified, multicast, broadcast or RFC 2544 range.
pub fn usable_lan_ipv4(raw: &str) -> Option<Ipv4Addr> {
    let ip = raw.trim().parse::<Ipv4Addr>().ok()?;
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip == Ipv4Addr::BROADCAST
        || is_benchmark_ipv4(ip)
    {
        return None;
    }
    Some(ip)
}

/// Canonical LAN+port bind address for the Desktop public CA page, or `None`
/// when no port/LAN is available. The Desktop UI derives its display URL from
/// this same LAN/port pair.
pub fn ca_bind_address(lan_raw: &str, ca_port: u16) -> Option<SocketAddr> {
    if ca_port == 0 {
        return None;
    }
    let ip = usable_lan_ipv4(lan_raw)?;
    Some(SocketAddr::new(IpAddr::V4(ip), ca_port))
}

fn validate_bind_addr(addr: SocketAddr) -> Result<()> {
    let SocketAddr::V4(v4) = addr else {
        bail!("public CA page listener requires an IPv4 address");
    };
    let ip = *v4.ip();
    if ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_link_local()
        || is_benchmark_ipv4(ip)
    {
        bail!("public CA page listener refuses untrusted/non-unicast IPv4 {ip}");
    }
    Ok(())
}

/// Bind the public CA page listener on a validated IPv4 address. A loopback
/// address is accepted only for local tests; Desktop always supplies the
/// canonical phone-facing LAN address via [`ca_bind_address`].
pub async fn bind_public(addr: SocketAddr) -> Result<TcpListener> {
    validate_bind_addr(addr)?;
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("bind public CA page on {addr}"))?;
    Ok(listener)
}

async fn wait_shutdown(shutdown: &mut watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        if shutdown.changed().await.is_err() {
            break;
        }
    }
}

/// Serve the fixed public CA page routes until the runtime shutdown signal or
/// task cancellation. The listener is dropped on return, releasing its port.
pub async fn serve_ca_page(
    listener: TcpListener,
    cert_pem: String,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let cert = Arc::new(cert_pem.into_bytes());
    let permits = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = wait_shutdown(&mut shutdown) => {
                connections.abort_all();
                while connections.join_next().await.is_some() {}
                return Ok(());
            }
            Some(joined) = connections.join_next(), if !connections.is_empty() => {
                if let Err(error) = joined {
                    if error.is_panic() {
                        tracing::warn!("public CA page connection task panicked");
                    }
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _peer)) => {
                        let Ok(permit) = permits.clone().try_acquire_owned() else {
                            tracing::debug!("public CA page connection limit reached; dropping connection");
                            drop(stream);
                            continue;
                        };
                        let cert = cert.clone();
                        connections.spawn(async move {
                            let _permit = permit;
                            match timeout(CONNECTION_TIMEOUT, handle_connection(stream, cert)).await {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => {
                                    tracing::debug!(%error, "public CA page connection failed");
                                }
                                Err(_) => {
                                    tracing::debug!("public CA page connection timed out");
                                }
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "public CA page accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
}

async fn handle_connection(mut stream: TcpStream, cert: Arc<Vec<u8>>) -> Result<()> {
    let mut buffer = Vec::with_capacity(1024);
    loop {
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if buffer.len() >= MAX_REQUEST_BYTES {
            write_response(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain; charset=utf-8",
                None,
                b"request too large\n",
            )
            .await?;
            return Ok(());
        }
        let read = timeout(CONNECTION_TIMEOUT, stream.read_buf(&mut buffer))
            .await
            .context("timeout reading public CA page request")??;
        if read == 0 {
            break;
        }
    }
    let request = String::from_utf8_lossy(&buffer);
    let request_line = request.lines().next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or(target);
    if method != "GET" {
        write_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            None,
            b"method not allowed\n",
        )
        .await?;
        return Ok(());
    }
    match path {
        "/" => {
            write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                None,
                CA_PAGE_HTML.as_bytes(),
            )
            .await?;
        }
        "/ca.crt" => {
            write_response(
                &mut stream,
                "200 OK",
                CA_CERT_CONTENT_TYPE,
                Some(CA_CERT_CONTENT_DISPOSITION),
                cert.as_slice(),
            )
            .await?;
        }
        _ => {
            write_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                None,
                b"not found\n",
            )
            .await?;
        }
    }
    Ok(())
}

async fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    content_disposition: Option<&str>,
    body: &[u8],
) -> Result<()> {
    let mut headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(disposition) = content_disposition {
        headers.push_str(&format!("Content-Disposition: {disposition}\r\n"));
    }
    if content_type.starts_with("text/html") {
        headers
            .push_str("Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n");
    }
    headers.push_str("\r\n");
    timeout(CONNECTION_TIMEOUT, async {
        stream.write_all(headers.as_bytes()).await?;
        stream.write_all(body).await?;
        stream.shutdown().await
    })
    .await
    .context("timeout writing public CA page response")??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::sleep;

    async fn http_request(addr: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        String::from_utf8_lossy(&response).into_owned()
    }

    fn test_cert_pem() -> String {
        "-----BEGIN CERTIFICATE-----\nPUBLIC-TEST-CA\n-----END CERTIFICATE-----\n".to_string()
    }

    #[test]
    fn ca_bind_address_uses_only_usable_phone_facing_ipv4() {
        assert_eq!(
            ca_bind_address("192.168.3.207", 8090),
            Some(([192, 168, 3, 207], 8090).into())
        );
        assert_eq!(
            ca_bind_address("192.0.2.10", 18090),
            Some(([192, 0, 2, 10], 18090).into())
        );
        assert_eq!(ca_bind_address("127.0.0.1", 8090), None);
        assert_eq!(ca_bind_address("198.18.0.1", 8090), None);
        assert_eq!(ca_bind_address("169.254.2.2", 8090), None);
        assert_eq!(ca_bind_address("192.168.3.207", 0), None);
        assert_eq!(ca_bind_address("", 8090), None);
        let err = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(bind_public(([0, 0, 0, 0], 8090).into()))
            .unwrap_err();
        assert!(format!("{err:#}").contains("refuses untrusted"));
    }

    #[tokio::test]
    async fn serves_only_public_ca_page_and_certificate_and_releases_port() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cert = test_cert_pem();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(serve_ca_page(listener, cert.clone(), shutdown_rx));
        sleep(Duration::from_millis(50)).await;

        let page = http_request(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(page.contains("Content-Type: text/html; charset=utf-8"));
        assert!(page.contains("href=\"/ca.crt\""));
        assert!(page.contains("手动安装"));
        assert!(page.contains("更多安全设置"));
        assert!(page.contains("MIUI 旧代理缓存"));
        assert!(page.contains("IP 设置 → 静态"));
        assert!(page.contains("DNS = 原路由器/DHCP 下发的值"));
        assert!(page.contains("HTTP 代理=关闭、VPN=关闭"));
        assert!(page.contains("手机侧无需 root/ADB，也不需要改路由器"));
        assert!(page.contains("DHCP/自动"));
        assert!(page.contains("确认联网恢复"));
        assert!(page.contains("绝不会提供 ca.key"));
        assert!(page.contains("Option A — Explicit HTTP proxy"));
        assert!(page.contains("Option B — Wi‑Fi-only Gateway"));
        assert!(!page.contains("WireGuard"));
        assert!(!page.contains("-----BEGIN PRIVATE KEY-----"));
        // The Desktop public CA page and Lite's public CA page must keep the
        // same four onboarding steps in the same order (MIN-63).
        let lite_page = include_str!("../../../../minimal/web/ca.html");
        let mut last = 0;
        for heading in [
            "1. Download and manually install the public CA",
            "2. Connect this phone using Wi-Fi settings only",
            "3. Verify",
            "4. Clean up and restore",
        ] {
            let pos = page
                .find(heading)
                .unwrap_or_else(|| panic!("Desktop CA page missing step heading: {heading}"));
            assert!(pos >= last, "Desktop CA page step out of order: {heading}");
            assert!(
                lite_page.contains(heading),
                "Lite CA page missing step heading: {heading}"
            );
            last = pos;
        }

        let cert_response = http_request(
            addr,
            "GET /ca.crt HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(cert_response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(cert_response.contains(&format!("Content-Type: {CA_CERT_CONTENT_TYPE}")));
        assert!(cert_response.contains(&format!(
            "Content-Disposition: {CA_CERT_CONTENT_DISPOSITION}"
        )));
        assert!(
            cert_response.ends_with(&cert),
            "response must be exactly the public CA PEM"
        );
        assert!(!cert_response.contains("PRIVATE KEY"));

        for path in [
            "/ca.key",
            "/wireguard/peers.json",
            "/gateway-handoff.json",
            "/../ca.pem",
            "/other",
        ] {
            let response = http_request(
                addr,
                &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
            )
            .await;
            assert!(
                response.starts_with("HTTP/1.1 404 Not Found\r\n"),
                "{path}: {response}"
            );
            assert!(!response.contains(&cert));
        }
        let post = http_request(
            addr,
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(post.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));

        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let rebound = TcpListener::bind(addr).await;
        assert!(
            rebound.is_ok(),
            "public CA page port must be released on shutdown: {rebound:?}"
        );
    }

    #[tokio::test]
    async fn slow_partial_client_does_not_block_a_normal_ca_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(serve_ca_page(listener, test_cert_pem(), shutdown_rx));
        sleep(Duration::from_millis(50)).await;

        // Hold a connection open without completing its request headers.
        let mut slow = TcpStream::connect(addr).await.unwrap();
        slow.write_all(b"GET / HTTP/1.1\r\nHost:").await.unwrap();
        sleep(Duration::from_millis(100)).await;

        let response = tokio::time::timeout(
            Duration::from_secs(2),
            http_request(
                addr,
                "GET /ca.crt HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            ),
        )
        .await
        .expect("normal CA request must not wait for the slow connection");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with(&test_cert_pem()));
        drop(slow);
        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
