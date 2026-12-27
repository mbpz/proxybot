//! Capture runtime lifecycle: bind explicit proxy and transparent listeners,
//! load the CA, compose the Hudsucker MITM proxy with [`CaptureHandler`], and
//! provide cooperative shutdown/join with listener port cleanup.
//!
//! The engine runtime owns the network/capture tasks and their lifecycle. It
//! does not own the Web UI (axum/static frontend stays in the Lite adapter) or
//! the platform Gateway/WireGuard runtime (MIN-49).

use super::ca::{self, CaMaterial};
use super::capture::{CaptureHandler, CaptureSink, CaptureState};
use super::handoff::HandoffProvider;
use super::transparent::{self, TransparentConfig, TransparentStats, TransparentStatsSnapshot};
use crate::rules::Rules;
use crate::Engine;
use anyhow::{Context, Result};
use hudsucker::certificate_authority::RcgenAuthority;
use proxybot_core::CoreError;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

const CA_CERT_TTL_SECS: u64 = 30 * 24 * 3600;
const DEFAULT_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Engine lifecycle hooks used by the runtime to stop and join the store
/// worker. Implemented by `Engine` and by the Lite `Store` adapter.
pub trait EngineControl: Send + Sync {
    fn shutdown_engine(&self) -> Result<(), CoreError>;
    fn join_engine(&self) -> Result<(), CoreError>;
}

impl EngineControl for Engine {
    fn shutdown_engine(&self) -> Result<(), CoreError> {
        Engine::shutdown(self)
    }

    fn join_engine(&self) -> Result<(), CoreError> {
        Engine::join(self)
    }
}

/// Configuration injected by the host adapter (Lite CLI or an integration
/// test) to start the engine capture runtime.
pub struct RuntimeConfig<H: HandoffProvider> {
    /// Explicit proxy listener (Lite: `0.0.0.0:<proxy-port>`).
    pub proxy_listen: SocketAddr,
    /// Transparent adapter listener (Lite: loopback or `0.0.0.0` in gateway mode).
    pub transparent_listen: SocketAddr,
    /// Address the transparent adapter forwards to for the explicit proxy
    /// (Lite: `127.0.0.1:<proxy-port>`).
    pub explicit_proxy: SocketAddr,
    /// TCP port used in synthesized CONNECT for the TLS branch (443 in production).
    pub tls_port: u16,
    /// Directory holding `ca.pem` / `ca.key` (Lite: data dir).
    pub ca_dir: PathBuf,
    /// Capture persistence sink (engine itself or Lite Store adapter).
    pub store: Arc<dyn CaptureSink>,
    /// Engine worker lifecycle control.
    pub engine_control: Arc<dyn EngineControl>,
    pub rules: Arc<RwLock<Rules>>,
    /// Host suffixes forwarded without TLS interception.
    pub passthrough: Arc<RwLock<Vec<String>>>,
    /// Adapter-provided authenticated handoff provider.
    pub handoff: H,
    /// Optional extra DER-encoded roots trusted for upstream TLS in addition
    /// to the built-in webpki roots (for local integration upstreams or
    /// private/enterprise roots). Empty leaves Hudsucker's default webpki
    /// connector unchanged.
    pub upstream_tls_roots: Vec<Vec<u8>>,
    /// Maximum time to wait for graceful shutdown of proxy/transparent tasks
    /// before aborting them and releasing listeners.
    pub join_timeout: Duration,
}

impl<H: HandoffProvider> RuntimeConfig<H> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        proxy_listen: SocketAddr,
        transparent_listen: SocketAddr,
        explicit_proxy: SocketAddr,
        ca_dir: impl Into<PathBuf>,
        store: Arc<dyn CaptureSink>,
        engine_control: Arc<dyn EngineControl>,
        rules: Arc<RwLock<Rules>>,
        passthrough: Arc<RwLock<Vec<String>>>,
        handoff: H,
    ) -> Self {
        Self {
            proxy_listen,
            transparent_listen,
            explicit_proxy,
            tls_port: 443,
            ca_dir: ca_dir.into(),
            store,
            engine_control,
            rules,
            passthrough,
            handoff,
            upstream_tls_roots: Vec::new(),
            join_timeout: DEFAULT_JOIN_TIMEOUT,
        }
    }

    pub fn with_tls_port(mut self, tls_port: u16) -> Self {
        self.tls_port = tls_port;
        self
    }

    pub fn with_join_timeout(mut self, join_timeout: Duration) -> Self {
        self.join_timeout = join_timeout;
        self
    }

    /// Trust an extra DER-encoded upstream root certificate in addition to the
    /// built-in webpki roots.
    pub fn with_upstream_tls_root(mut self, root_der: Vec<u8>) -> Self {
        self.upstream_tls_roots.push(root_der);
        self
    }
}

/// Running engine capture runtime. Dropping it signals shutdown and aborts the
/// listener tasks; call [`CaptureRuntime::shutdown`] (or `join`) for a
/// cooperative stop that waits for task shutdown and joins the engine worker.
pub struct CaptureRuntime<H: HandoffProvider> {
    proxy_addr: SocketAddr,
    transparent_addr: SocketAddr,
    ca_material: CaMaterial,
    state: Arc<CaptureState<H>>,
    stats: Arc<TransparentStats>,
    shutdown: watch::Sender<bool>,
    proxy_task: Option<JoinHandle<Result<(), String>>>,
    transparent_task: Option<JoinHandle<Result<(), String>>>,
    engine_control: Arc<dyn EngineControl>,
    join_timeout: Duration,
}

impl<H: HandoffProvider> CaptureRuntime<H> {
    /// Bind both listeners, load/create the CA, build the MITM proxy and start
    /// the explicit proxy + transparent adapter tasks.
    pub async fn start(config: RuntimeConfig<H>) -> Result<Self> {
        let proxy_listener = bind_capture_listener(config.proxy_listen, "explicit proxy").await?;
        let transparent_listener =
            bind_capture_listener(config.transparent_listen, "transparent adapter").await?;
        let proxy_addr = proxy_listener.local_addr()?;
        let transparent_addr = transparent_listener.local_addr()?;

        let ca_material = ca::load_or_create(&config.ca_dir)?;
        let issuer = ca::issuer(&ca_material)?;
        let authority = RcgenAuthority::new(
            issuer,
            CA_CERT_TTL_SECS,
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        );

        let state = Arc::new(CaptureState {
            store: config.store,
            rules: config.rules,
            passthrough: config.passthrough,
            handoff: config.handoff,
        });

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let proxy_task = if config.upstream_tls_roots.is_empty() {
            let proxy = hudsucker::Proxy::builder()
                .with_listener(proxy_listener)
                .with_ca(authority)
                .with_rustls_connector(hudsucker::rustls::crypto::aws_lc_rs::default_provider())
                .with_http_handler(CaptureHandler::new(state.clone()))
                .with_websocket_handler(CaptureHandler::new(state.clone()))
                .with_graceful_shutdown(await_shutdown(shutdown_rx.clone()))
                .build()
                .context("build MITM proxy")?;
            tokio::spawn(run_proxy(proxy))
        } else {
            let connector = build_upstream_connector(&config.upstream_tls_roots)?;
            let proxy = hudsucker::Proxy::builder()
                .with_listener(proxy_listener)
                .with_ca(authority)
                .with_http_connector(connector)
                .with_http_handler(CaptureHandler::new(state.clone()))
                .with_websocket_handler(CaptureHandler::new(state.clone()))
                .with_graceful_shutdown(await_shutdown(shutdown_rx.clone()))
                .build()
                .context("build MITM proxy with custom upstream roots")?;
            tokio::spawn(run_proxy(proxy))
        };

        let transparent_config = TransparentConfig::default();
        let stats = transparent_config.stats.clone();
        let transparent_handoff = Some(state.handoff.clone());
        let tls_port = config.tls_port;
        let explicit_proxy = config.explicit_proxy;
        let transparent_task = tokio::spawn(async move {
            match transparent::serve_on_listener_with_shutdown(
                transparent_listener,
                explicit_proxy,
                transparent_handoff,
                tls_port,
                transparent_config,
                shutdown_rx,
            )
            .await
            {
                Ok(()) => Ok(()),
                Err(error) => {
                    tracing::error!(%error, "transparent adapter stopped");
                    Err(format!("transparent adapter stopped: {error}"))
                }
            }
        });

        Ok(Self {
            proxy_addr,
            transparent_addr,
            ca_material,
            state,
            stats,
            shutdown: shutdown_tx,
            proxy_task: Some(proxy_task),
            transparent_task: Some(transparent_task),
            engine_control: config.engine_control,
            join_timeout: config.join_timeout,
        })
    }

    pub fn proxy_addr(&self) -> SocketAddr {
        self.proxy_addr
    }

    pub fn transparent_addr(&self) -> SocketAddr {
        self.transparent_addr
    }

    pub fn ca_material(&self) -> &CaMaterial {
        &self.ca_material
    }

    /// PEM certificate served by the host adapter's CA download page.
    pub fn ca_cert_pem(&self) -> &str {
        &self.ca_material.cert_pem
    }

    pub fn capture_state(&self) -> Arc<CaptureState<H>> {
        self.state.clone()
    }

    pub fn transparent_stats(&self) -> TransparentStatsSnapshot {
        self.stats.snapshot()
    }

    /// Signal the explicit proxy and transparent adapter to stop accepting.
    pub fn signal_shutdown(&mut self) {
        let _ = self.shutdown.send(true);
    }

    /// Stop accepting traffic, join network tasks (bounded graceful wait with
    /// abort fallback), close/join the engine worker and release listener ports.
    pub async fn shutdown(&mut self) -> Result<()> {
        self.signal_shutdown();
        self.join().await
    }

    /// Alias for explicit lifecycle callers / CLI stop paths.
    pub async fn stop(&mut self) -> Result<()> {
        self.shutdown().await
    }

    /// Join the network tasks and the engine worker. If the runtime is still
    /// active this also signals shutdown first, mirroring `Engine::join`.
    pub async fn join(&mut self) -> Result<()> {
        self.signal_shutdown();
        let mut first_error: Option<anyhow::Error> = None;
        let timeout = self.join_timeout;

        if let Some(mut handle) = self.proxy_task.take() {
            match tokio::time::timeout(timeout, &mut handle).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(message))) => {
                    first_error = Some(anyhow::anyhow!("{message}"));
                }
                Ok(Err(error)) => {
                    first_error = Some(anyhow::anyhow!("MITM proxy task join failed: {error}"));
                }
                Err(_) => {
                    tracing::warn!(
                        ?timeout,
                        "MITM proxy did not stop within join timeout; aborting task"
                    );
                    handle.abort();
                    let _ = handle.await;
                }
            }
        }

        if let Some(mut handle) = self.transparent_task.take() {
            match tokio::time::timeout(timeout, &mut handle).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(message))) => {
                    if first_error.is_none() {
                        first_error = Some(anyhow::anyhow!("{message}"));
                    }
                }
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(anyhow::anyhow!(
                            "transparent adapter task join failed: {error}"
                        ));
                    }
                }
                Err(_) => {
                    tracing::warn!(
                        ?timeout,
                        "transparent adapter did not stop within join timeout; aborting task"
                    );
                    handle.abort();
                    let _ = handle.await;
                }
            }
        }

        let engine_shutdown = self.engine_control.shutdown_engine();
        let engine_join = self.engine_control.join_engine();
        if first_error.is_none() {
            if let Err(error) = engine_shutdown {
                first_error = Some(anyhow::anyhow!("shutdown engine: {error}"));
            } else if let Err(error) = engine_join {
                first_error = Some(anyhow::anyhow!("join engine: {error}"));
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl<H: HandoffProvider> Drop for CaptureRuntime<H> {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        if let Some(handle) = self.proxy_task.take() {
            handle.abort();
        }
        if let Some(handle) = self.transparent_task.take() {
            handle.abort();
        }
        let _ = self.engine_control.shutdown_engine();
    }
}

async fn await_shutdown(mut shutdown: watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        if shutdown.changed().await.is_err() {
            break;
        }
    }
}

async fn run_proxy<C, CA, H, W, F>(proxy: hudsucker::Proxy<C, CA, H, W, F>) -> Result<(), String>
where
    C: hudsucker::hyper_util::client::legacy::connect::Connect + Clone + Send + Sync + 'static,
    CA: hudsucker::certificate_authority::CertificateAuthority,
    H: hudsucker::HttpHandler,
    W: hudsucker::WebSocketHandler,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    match proxy.start().await {
        Ok(()) => Ok(()),
        Err(error) => {
            tracing::error!(%error, "MITM proxy stopped");
            Err(format!("MITM proxy stopped: {error}"))
        }
    }
}

fn build_upstream_connector(
    extra_roots: &[Vec<u8>],
) -> Result<impl hudsucker::hyper_util::client::legacy::connect::Connect + Clone> {
    use hudsucker::rustls::pki_types::CertificateDer;
    let mut roots = hudsucker::rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for der in extra_roots {
        roots
            .add(CertificateDer::from(der.clone()))
            .context("add custom upstream TLS root")?;
    }
    let tls_config = hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
        hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .context("configure upstream TLS versions")?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls_config)
        .https_or_http()
        .enable_http1()
        .build())
}

async fn bind_capture_listener(addr: SocketAddr, label: &str) -> Result<TcpListener> {
    TcpListener::bind(addr).await.with_context(|| {
        format!(
            "{label} port {addr} is already in use; stop the previous ProxyBot process and retry"
        )
    })
}
