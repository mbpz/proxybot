//! Capture runtime lifecycle: bind explicit proxy and transparent listeners,
//! load the CA, compose the Hudsucker MITM proxy with [`CaptureHandler`], and
//! provide cooperative shutdown/join with listener port cleanup.
//!
//! The engine runtime owns the network/capture tasks and their lifecycle. It
//! does not own the Web UI (axum/static frontend stays in the Lite adapter) or
//! the platform Gateway/WireGuard runtime (MIN-49).
//!
//! All network tasks run on a runtime-owned Tokio runtime on a dedicated
//! supervisor thread, not on the caller's Tokio runtime. Hudsucker spawns
//! upgraded CONNECT and WebSocket forwarding tasks with plain `tokio::spawn`
//! without its `ShutdownGuard`; stopping the caller-side proxy future alone
//! would leave those tasks alive. Tearing down the dedicated runtime after a
//! bounded graceful wait aborts every task it owns (including those detached
//! upgrade tasks), so shutdown/join actually closes existing tunnels.

use super::ca::{self, CaMaterial};
use super::capture::{CaptureHandler, CaptureSink, CaptureState};
use super::handoff::HandoffProvider;
use super::transparent::{self, TransparentConfig, TransparentStats, TransparentStatsSnapshot};
use crate::profile::ProfileLease;
use crate::rules::Rules;
use crate::Engine;
use anyhow::{Context, Result};
use hudsucker::certificate_authority::RcgenAuthority;
use proxybot_core::CoreError;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch, RwLock};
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
    /// Transparent adapter listener (Lite: loopback or `0.0.0.0` in gateway
    /// mode).
    pub transparent_listen: SocketAddr,
    /// Address the transparent adapter forwards to for the explicit proxy
    /// (Lite: `127.0.0.1:<proxy-port>`).
    pub explicit_proxy: SocketAddr,
    /// TCP port used in synthesized CONNECT for the TLS branch (443 in
    /// production).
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
    /// before aborting them, releasing listeners and tearing down the dedicated
    /// network runtime (which aborts detached CONNECT/WebSocket tasks).
    pub join_timeout: Duration,
    /// Optional profile lease retained for the runtime lifetime. When present,
    /// start verifies the lease is active and covers `ca_dir` before binding
    /// listeners or generating/loading the CA.
    pub profile_lease: Option<Arc<ProfileLease>>,
    /// Optional public CA download page bind address. Desktop sets the
    /// canonical reachable LAN IPv4 + configured CA port; Lite keeps its
    /// adapter-owned CA page and leaves this `None`.
    pub ca_page_bind: Option<SocketAddr>,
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
            profile_lease: None,
            ca_page_bind: None,
        }
    }

    pub fn with_ca_page_bind(mut self, addr: SocketAddr) -> Self {
        self.ca_page_bind = Some(addr);
        self
    }

    pub fn with_profile_lease(mut self, profile_lease: Arc<ProfileLease>) -> Self {
        self.profile_lease = Some(profile_lease);
        self
    }

    pub fn with_tls_port(mut self, tls_port: u16) -> Self {
        self.tls_port = tls_port;
        self
    }

    pub fn with_join_timeout(mut self, join_timeout: Duration) -> Self {
        self.join_timeout = join_timeout;
        self
    }

    /// Trust an extra DER-encoded upstream root certificate in addition to
    /// the built-in webpki roots.
    pub fn with_upstream_tls_root(mut self, root_der: Vec<u8>) -> Self {
        self.upstream_tls_roots.push(root_der);
        self
    }
}

/// Reply from the dedicated network-runtime startup.
struct StartReply<H: HandoffProvider> {
    proxy_addr: SocketAddr,
    transparent_addr: SocketAddr,
    ca_material: CaMaterial,
    state: Arc<CaptureState<H>>,
    stats: Arc<TransparentStats>,
    ca_page_addr: Option<SocketAddr>,
}

/// Tasks created inside the dedicated runtime. They stay on that runtime and
/// are dropped/aborted together when it is shut down.
struct RuntimeStart<H: HandoffProvider> {
    reply: StartReply<H>,
    proxy_task: JoinHandle<Result<(), String>>,
    transparent_task: JoinHandle<Result<(), String>>,
    ca_page_task: Option<JoinHandle<Result<(), String>>>,
    /// Kept alive from `start_runtime` through supervisor shutdown/teardown so
    /// cancelling `CaptureRuntime::start` cannot release the profile lease
    /// while listeners/CA/tasks are still being constructed or running.
    profile_lease: Option<Arc<ProfileLease>>,
}

struct ShutdownRequest {
    reply: Option<oneshot::Sender<Result<(), String>>>,
}

struct RuntimeSupervisor {
    commands: std_mpsc::Sender<ShutdownRequest>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Running engine capture runtime. Dropping it signals shutdown and tears down
/// the dedicated network runtime (including detached CONNECT/WebSocket tasks)
/// before returning; call [`CaptureRuntime::shutdown`] for the awaited engine
/// worker shutdown/join path.
pub struct CaptureRuntime<H: HandoffProvider> {
    proxy_addr: SocketAddr,
    transparent_addr: SocketAddr,
    ca_material: CaMaterial,
    state: Arc<CaptureState<H>>,
    stats: Arc<TransparentStats>,
    ca_page_addr: Option<SocketAddr>,
    shutdown: watch::Sender<bool>,
    supervisor: Option<RuntimeSupervisor>,
    engine_control: Arc<dyn EngineControl>,
    _profile_lease: Option<Arc<ProfileLease>>,
}

impl<H: HandoffProvider> CaptureRuntime<H> {
    /// Bind both listeners, load/create the CA, build the MITM proxy and start
    /// the explicit proxy + transparent adapter tasks on a dedicated,
    /// runtime-owned Tokio runtime.
    pub async fn start(config: RuntimeConfig<H>) -> Result<Self> {
        if let Some(lease) = config.profile_lease.as_deref() {
            lease.ensure_active().map_err(anyhow::Error::new)?;
            lease
                .ensure_covers_dir(&config.ca_dir)
                .map_err(anyhow::Error::new)?;
        }
        let engine_control = config.engine_control.clone();
        let profile_lease = config.profile_lease.clone();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let supervisor_shutdown = shutdown_tx.clone();
        let (commands, command_rx) = std_mpsc::channel::<ShutdownRequest>();
        let (start_tx, start_rx) = oneshot::channel::<Result<StartReply<H>, String>>();
        let supervisor = thread::Builder::new()
            .name("proxybot-runtime".into())
            .spawn(move || {
                runtime_supervisor_main(
                    config,
                    shutdown_rx,
                    supervisor_shutdown,
                    command_rx,
                    start_tx,
                );
            })
            .map_err(|error| anyhow::anyhow!("spawn capture runtime supervisor: {error}"))?;

        let reply = match start_rx.await {
            Ok(Ok(reply)) => reply,
            Ok(Err(message)) => {
                let _ = supervisor.join();
                return Err(anyhow::anyhow!("{message}"));
            }
            Err(_) => {
                let _ = supervisor.join();
                return Err(anyhow::anyhow!(
                    "capture runtime supervisor exited before startup completed"
                ));
            }
        };
        Ok(Self {
            proxy_addr: reply.proxy_addr,
            transparent_addr: reply.transparent_addr,
            ca_material: reply.ca_material,
            state: reply.state,
            stats: reply.stats,
            ca_page_addr: reply.ca_page_addr,
            shutdown: shutdown_tx,
            supervisor: Some(RuntimeSupervisor {
                commands,
                thread: Some(supervisor),
            }),
            engine_control,
            _profile_lease: profile_lease,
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

    /// Actual bound address of the optional public CA page listener, or
    /// `None` when no page was requested or the bind failed (in which case
    /// Desktop must not publish CA URLs).
    pub fn ca_page_addr(&self) -> Option<SocketAddr> {
        self.ca_page_addr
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
    /// abort fallback), tear down the dedicated runtime (closing detached
    /// CONNECT/WebSocket tasks), close/join the engine worker and release
    /// listener ports.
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

        if let Some(mut supervisor) = self.supervisor.take() {
            let (reply_tx, reply_rx) = oneshot::channel();
            if supervisor
                .commands
                .send(ShutdownRequest {
                    reply: Some(reply_tx),
                })
                .is_err()
            {
                first_error = Some(anyhow::anyhow!(
                    "capture runtime supervisor is not accepting shutdown"
                ));
            } else {
                match reply_rx.await {
                    Ok(Ok(())) => {}
                    Ok(Err(message)) => first_error = Some(anyhow::anyhow!("{message}")),
                    Err(_) => {
                        first_error = Some(anyhow::anyhow!(
                            "capture runtime supervisor stopped without a shutdown reply"
                        ));
                    }
                }
            }
            if let Some(handle) = supervisor.thread.take() {
                if handle.join().is_err() && first_error.is_none() {
                    first_error = Some(anyhow::anyhow!("capture runtime supervisor panicked"));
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
        if let Some(mut supervisor) = self.supervisor.take() {
            let _ = supervisor.commands.send(ShutdownRequest { reply: None });
            if let Some(handle) = supervisor.thread.take() {
                let _ = handle.join();
            }
        }
        let _ = self.engine_control.shutdown_engine();
        let _ = self.engine_control.join_engine();
    }
}

fn runtime_supervisor_main<H: HandoffProvider>(
    config: RuntimeConfig<H>,
    shutdown_rx: watch::Receiver<bool>,
    shutdown_tx: watch::Sender<bool>,
    commands: std_mpsc::Receiver<ShutdownRequest>,
    start_tx: oneshot::Sender<Result<StartReply<H>, String>>,
) {
    let join_timeout = config.join_timeout;
    // Independent supervisor-owned lease clone. This survives cancellation of
    // `CaptureRuntime::start` and every startup/error/shutdown branch, and is
    // dropped only after the dedicated network runtime has been torn down.
    let _supervisor_lease = config.profile_lease.clone();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("proxybot-runtime-io")
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = start_tx.send(Err(format!("build capture runtime: {error}")));
            return;
        }
    };

    let started = runtime.block_on(start_runtime(config, shutdown_rx));
    let RuntimeStart {
        reply,
        proxy_task,
        transparent_task,
        ca_page_task,
        profile_lease: _runtime_lease,
    } = match started {
        Ok(started) => started,
        Err(error) => {
            let _ = start_tx.send(Err(format!("{error:#}")));
            runtime.shutdown_timeout(Duration::from_millis(100));
            return;
        }
    };

    if start_tx.send(Ok(reply)).is_err() {
        // The start future was cancelled before CaptureRuntime was built.
        // Tear the network runtime down before the supervisor/RuntimeStart
        // lease clones release the profile lock.
        let _ = shutdown_tx.send(true);
        drop(runtime);
        return;
    }

    let mut proxy_task = Some(proxy_task);
    let mut transparent_task = Some(transparent_task);
    let mut ca_page_task = ca_page_task;
    match commands.recv() {
        Ok(request) => {
            let _ = shutdown_tx.send(true);
            let first_error = runtime.block_on(join_network_tasks(
                &mut proxy_task,
                &mut transparent_task,
                &mut ca_page_task,
                join_timeout,
            ));
            // This aborts detached CONNECT/WebSocket and other tasks that
            // Hudsucker spawned without ShutdownGuard, and waits for all
            // async tasks owned by the dedicated runtime to be dropped.
            runtime.shutdown_timeout(join_timeout);
            let result = match first_error {
                Some(message) => Err(message),
                None => Ok(()),
            };
            if let Some(reply) = request.reply {
                let _ = reply.send(result);
            }
        }
        Err(_) => {
            // All command senders were dropped without an explicit shutdown
            // request; still tear the network runtime down.
            let _ = shutdown_tx.send(true);
            drop(runtime);
        }
    }
}

async fn start_runtime<H: HandoffProvider>(
    config: RuntimeConfig<H>,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<RuntimeStart<H>> {
    let RuntimeConfig {
        proxy_listen,
        transparent_listen,
        explicit_proxy,
        tls_port,
        ca_dir,
        store,
        engine_control: _,
        rules,
        passthrough,
        handoff,
        upstream_tls_roots,
        join_timeout: _,
        profile_lease,
        ca_page_bind,
    } = config;

    let proxy_listener = bind_capture_listener(proxy_listen, "explicit proxy").await?;
    let transparent_listener =
        bind_capture_listener(transparent_listen, "transparent adapter").await?;
    let proxy_addr = proxy_listener.local_addr()?;
    let transparent_addr = transparent_listener.local_addr()?;

    let ca_material = ca::load_or_create(&ca_dir)?;
    let issuer = ca::issuer(&ca_material)?;
    let (ca_page_addr, ca_page_task) = match ca_page_bind {
        Some(addr) => match crate::runtime::ca_page::bind_public(addr).await {
            Ok(listener) => {
                let bound = listener.local_addr()?;
                let cert_pem = ca_material.cert_pem.clone();
                let task_shutdown = shutdown_rx.clone();
                let task = tokio::spawn(async move {
                    crate::runtime::ca_page::serve_ca_page(listener, cert_pem, task_shutdown)
                        .await
                        .map_err(|error| format!("public CA page stopped: {error:#}"))
                });
                (Some(bound), Some(task))
            }
            Err(error) => {
                tracing::warn!(%error, "public CA page listener unavailable");
                (None, None)
            }
        },
        None => (None, None),
    };
    let authority = RcgenAuthority::new(
        issuer,
        CA_CERT_TTL_SECS,
        hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
    );

    let state = Arc::new(CaptureState {
        store,
        rules,
        passthrough,
        handoff,
    });

    let proxy_task = if upstream_tls_roots.is_empty() {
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
        let connector = build_upstream_connector(&upstream_tls_roots)?;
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

    Ok(RuntimeStart {
        reply: StartReply {
            proxy_addr,
            transparent_addr,
            ca_material,
            state,
            stats,
            ca_page_addr,
        },
        proxy_task,
        transparent_task,
        ca_page_task,
        profile_lease,
    })
}

async fn join_network_tasks(
    proxy_task: &mut Option<JoinHandle<Result<(), String>>>,
    transparent_task: &mut Option<JoinHandle<Result<(), String>>>,
    ca_page_task: &mut Option<JoinHandle<Result<(), String>>>,
    timeout: Duration,
) -> Option<String> {
    let mut first_error: Option<String> = None;

    if let Some(mut handle) = proxy_task.take() {
        match tokio::time::timeout(timeout, &mut handle).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(message))) => first_error = Some(message),
            Ok(Err(error)) => {
                first_error = Some(format!("MITM proxy task join failed: {error}"));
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

    if let Some(mut handle) = transparent_task.take() {
        match tokio::time::timeout(timeout, &mut handle).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(message))) => {
                if first_error.is_none() {
                    first_error = Some(message);
                }
            }
            Ok(Err(error)) => {
                if first_error.is_none() {
                    first_error = Some(format!("transparent adapter task join failed: {error}"));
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

    if let Some(mut handle) = ca_page_task.take() {
        match tokio::time::timeout(timeout, &mut handle).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(message))) => {
                if first_error.is_none() {
                    first_error = Some(message);
                }
            }
            Ok(Err(error)) => {
                if first_error.is_none() {
                    first_error = Some(format!("public CA page task join failed: {error}"));
                }
            }
            Err(_) => {
                tracing::warn!(
                    ?timeout,
                    "public CA page did not stop within join timeout; aborting task"
                );
                handle.abort();
                let _ = handle.await;
            }
        }
    }

    first_error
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
