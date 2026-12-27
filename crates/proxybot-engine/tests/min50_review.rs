//! Fixed MIN-50 review regressions for `proxybot-engine` lifecycle findings.
//!
//! These replace the characterization PoCs with pass/fail gates for F1
//! (off-worker GatewayStatus provider), F2 (contained provider/worker failure),
//! F4 (lifecycle-gated public registry handle) and concurrent join behavior.
//! Run:
//!   cargo test --locked --manifest-path crates/Cargo.toml --test min50_review

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use proxybot_core::{
    empty_gateway_status, Confidence, CoreError, CoreErrorKind, DeviceTransport, IdentitySource,
    ListFilter, Query, QueryResponse,
};
use proxybot_engine::device_registry::{ObservedPeer, PeerObservation};
use proxybot_engine::store::Captured;
use proxybot_engine::{Engine, EngineConfig};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-min50-regression-{label}-{}-{}.sqlite",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        Self { path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}

fn captured(host: &str, path: &str) -> Captured {
    Captured {
        ts_ms: 1_000,
        client_ip: Some("127.0.0.1".into()),
        source_type: "local_proxy".into(),
        peer_ip: Some("127.0.0.1".into()),
        device_id: None,
        connection_id: Some("conn".into()),
        identity_source: "unknown".into(),
        confidence: "unknown".into(),
        scheme: "http".into(),
        method: "GET".into(),
        host: host.into(),
        path: path.into(),
        status: Some(200),
        duration_ms: Some(1),
        app: None,
        app_source: None,
        req_headers: Vec::new(),
        req_body: None,
        req_truncated: false,
        req_body_state: "none".into(),
        resp_headers: Vec::new(),
        resp_body: None,
        resp_truncated: false,
        content_type: None,
        error: None,
    }
}

fn post_close_observation() -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::WireGuardPeer,
        confidence: Confidence::Confirmed,
        peer: ObservedPeer::WireGuardPeer {
            transport_peer_id: "post-close-public-key".into(),
            tunnel_addr: "10.7.0.44".parse().unwrap(),
            display_name: Some("post-close".into()),
        },
        network: "net-a".into(),
        generation: 1,
        instance_id: "gw-1".into(),
    }
}

/// Provider that announces entry via `entered`, then blocks until `release`.
fn blocking_config(
    entered: Arc<Barrier>,
    release: Arc<(Mutex<bool>, Condvar)>,
    calls: Arc<AtomicUsize>,
) -> EngineConfig {
    EngineConfig::new("min50-regression").with_gateway_status(Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
        entered.wait();
        let (lock, condvar) = &*release;
        let mut released = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while !*released {
            released = condvar
                .wait(released)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        empty_gateway_status(true, "review", "running", None)
    }))
}

fn release(release: &Arc<(Mutex<bool>, Condvar)>) {
    let (lock, condvar) = &**release;
    let mut released = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *released = true;
    condvar.notify_all();
}

#[test]
fn blocking_status_provider_does_not_starve_capture_or_cancel_queued_work() {
    const OTHER_CALLERS: usize = 64;

    let db = TempDb::new("off-worker-provider");
    let entered = Arc::new(Barrier::new(2));
    let release_gate = Arc::new((Mutex::new(false), Condvar::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let engine = Arc::new(
        Engine::open_with_config(
            &db.path,
            blocking_config(entered.clone(), release_gate.clone(), calls.clone()),
        )
        .unwrap(),
    );

    let status_engine = engine.clone();
    let (status_tx, status_rx) = mpsc::channel();
    let status_waiter = thread::spawn(move || {
        let started = Instant::now();
        let result = status_engine.query(Query::GatewayStatus).map(|_| ());
        let _ = status_tx.send((started.elapsed(), result));
    });
    entered.wait(); // provider is blocked on its own thread, not the worker

    // Capture and normal queries must keep completing while the provider is
    // blocked. Use a per-call completion channel so a regression fails fast.
    let started = Instant::now();
    let summary = engine
        .record_request(&captured("capture.test", "/during-block"))
        .expect("capture write must not wait for gateway probing");
    assert!(summary.id > 0);
    let mut completions = Vec::with_capacity(OTHER_CALLERS);
    for _ in 0..OTHER_CALLERS {
        let caller_engine = engine.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let result = caller_engine.query(Query::Sources).map(|_| ());
            let _ = tx.send(result);
        });
        completions.push((handle, rx));
    }
    for (handle, rx) in completions {
        let result = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("queued query completed while provider is blocked");
        result.expect("query succeeds while status provider is blocked");
        handle.join().unwrap();
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "other requests took too long under a blocked provider: {:?}",
        started.elapsed()
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "concurrent status probes must share one in-flight provider call"
    );

    // A second status waiter shares the same blocked flight; cancel must wake
    // both status waiters promptly without releasing the provider.
    let second_engine = engine.clone();
    let (second_tx, second_rx) = mpsc::channel();
    let second_waiter = thread::spawn(move || {
        let started = Instant::now();
        let result = second_engine.query(Query::GatewayStatus).map(|_| ());
        let _ = second_tx.send((started.elapsed(), result));
    });
    thread::sleep(Duration::from_millis(50));
    let cancel_started = Instant::now();
    engine.cancel().unwrap();
    assert!(
        cancel_started.elapsed() < Duration::from_millis(200),
        "cancel must not wait for the blocked provider"
    );

    for (elapsed, result) in [
        status_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first status waiter returns after cancel"),
        second_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("second status waiter returns after cancel"),
    ] {
        assert!(
            elapsed < Duration::from_secs(2),
            "status waiter was not woken promptly: {elapsed:?}"
        );
        assert_eq!(result, Err(CoreError::Cancelled));
    }
    assert_eq!(
        engine.query(Query::Sources).unwrap_err(),
        CoreError::Cancelled
    );
    status_waiter.join().unwrap();
    second_waiter.join().unwrap();

    // Release the provider so its detached thread exits cleanly; join the
    // worker and confirm normal cancelled lifecycle result.
    release(&release_gate);
    engine.join().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn panicking_status_provider_returns_internal_and_leaves_engine_usable() {
    let db = TempDb::new("provider-panic");
    let config = EngineConfig::new("min50-regression")
        .with_gateway_status(Arc::new(|| panic!("review provider panic")));
    let engine = Engine::open_with_config(&db.path, config).unwrap();

    let error = engine.query(Query::GatewayStatus).unwrap_err();
    assert_eq!(error.kind(), CoreErrorKind::Internal);
    assert!(
        error
            .to_string()
            .contains("gateway status provider panicked: review provider panic"),
        "unexpected error: {error}"
    );
    // Provider failure is contained off the store worker: queries, capture
    // writes, HAR and registry remain usable and the engine is not Closed.
    assert!(matches!(
        engine.query(Query::Sources).unwrap(),
        QueryResponse::Sources(_)
    ));
    assert!(engine
        .record_request(&captured("after-panic.test", "/ok"))
        .is_ok());
    assert_eq!(
        engine
            .har_summary(&ListFilter::default(), None)
            .unwrap()
            .total,
        1
    );
    assert!(engine.device_registry().list_devices().unwrap().is_empty());
    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn public_device_registry_handle_rejects_after_shutdown_and_cancel() {
    let db = TempDb::new("post-close-registry");
    let engine = Engine::open_with_config(&db.path, EngineConfig::new("min50-regression")).unwrap();
    // A handle obtained while active must still be lifecycle-gated after close.
    let registry = engine.device_registry();
    engine.shutdown().unwrap();
    engine.join().unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);

    let observation = post_close_observation();
    assert_eq!(
        registry
            .observe_observation(&observation, 1_234)
            .unwrap_err(),
        CoreError::Closed
    );
    assert_eq!(registry.list_devices().unwrap_err(), CoreError::Closed);
    assert_eq!(
        registry
            .rename_device("dev_missing", "Blocked", None)
            .unwrap_err(),
        CoreError::Closed
    );
    drop(engine);

    // Reopening proves no post-close device row was written.
    let reopened =
        Engine::open_with_config(&db.path, EngineConfig::new("min50-regression")).unwrap();
    let QueryResponse::Devices(devices) = reopened.query(Query::ListDevices).unwrap() else {
        panic!("expected devices response");
    };
    assert!(devices.is_empty());
    reopened.shutdown().unwrap();
    reopened.join().unwrap();

    // Cancelled lifecycle likewise rejects registry reads/writes.
    let cancel_db = TempDb::new("cancelled-registry");
    let cancelled =
        Engine::open_with_config(&cancel_db.path, EngineConfig::new("min50-regression")).unwrap();
    let cancelled_registry = cancelled.device_registry();
    cancelled.cancel().unwrap();
    assert_eq!(
        cancelled_registry
            .observe_observation(&observation, 1_234)
            .unwrap_err(),
        CoreError::Cancelled
    );
    assert_eq!(
        cancelled_registry.list_devices().unwrap_err(),
        CoreError::Cancelled
    );
    cancelled.join().unwrap();
}

#[test]
fn gateway_status_waiter_bound_rejects_excess_and_cancel_releases_waiters() {
    let db = TempDb::new("status-waiters");
    let entered = Arc::new(Barrier::new(2));
    let release_gate = Arc::new((Mutex::new(false), Condvar::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let engine = Arc::new(
        Engine::open_with_config(
            &db.path,
            blocking_config(entered.clone(), release_gate.clone(), calls)
                .with_gateway_status_waiters(2),
        )
        .unwrap(),
    );

    let (tx, rx) = mpsc::channel();
    let mut callers = Vec::new();
    for id in 0..6 {
        let engine = engine.clone();
        let tx = tx.clone();
        callers.push(thread::spawn(move || {
            let result = engine.query(Query::GatewayStatus).map(|_| ());
            let _ = tx.send((id, result));
        }));
    }
    drop(tx);
    entered.wait(); // provider thread is blocked on its dedicated status thread

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let metrics = engine.metrics();
        if metrics.gateway_status_waiters == 2 && metrics.gateway_status_rejected_busy_total == 4 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "waiter bound was not enforced: {:?}",
            engine.metrics()
        );
        thread::sleep(Duration::from_millis(5));
    }

    engine.cancel().unwrap();
    let mut busy = 0;
    let mut cancelled = 0;
    for _ in 0..6 {
        let (_, result) = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("all status callers must finish after cancel");
        match result {
            Err(CoreError::Busy { capacity: 2 }) => busy += 1,
            Err(CoreError::Cancelled) => cancelled += 1,
            other => panic!("unexpected status caller result: {other:?}"),
        }
    }
    assert_eq!(busy, 4);
    assert_eq!(cancelled, 2);
    for caller in callers {
        caller.join().unwrap();
    }
    assert_eq!(engine.metrics().gateway_status_waiters, 0);
    assert_eq!(engine.metrics().gateway_status_rejected_busy_total, 4);

    release(&release_gate);
    engine.join().unwrap();
}

#[test]
fn gateway_status_unconfigured_remains_unsupported() {
    let db = TempDb::new("no-provider");
    let engine = Engine::open_with_config(&db.path, EngineConfig::new("min50-regression")).unwrap();
    assert_eq!(
        engine.query(Query::GatewayStatus).unwrap_err(),
        CoreError::Unsupported {
            feature: "gateway_status".into()
        }
    );
    // Still no worker involvement required; normal queries continue.
    assert!(engine.query(Query::Sources).is_ok());
    engine.shutdown().unwrap();
    engine.join().unwrap();
    // Unsupported remains after close? lifecycle rejects first.
    assert_eq!(
        engine.query(Query::GatewayStatus).unwrap_err(),
        CoreError::Closed
    );
}
