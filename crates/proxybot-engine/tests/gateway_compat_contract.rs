//! MIN-29 / GW-R12 engine contract: switching between the SingBox Beta
//! compatibility backend and the WireGuard Release Candidate opt-in backend
//! must preserve WireGuard peer state, the device registry and SQLite history,
//! and the legacy default must stay SingBox until MIN-26.
#![cfg(target_os = "macos")]

use proxybot_core::{
    Confidence, DeviceTransport, IdentitySource, ListFilter, Query, QueryResponse, TransportId,
};
use proxybot_engine::device_registry::{ObservedPeer, PeerObservation};
use proxybot_engine::gateway::lease::{self, LeaseRecord, LeaseStatus};
use proxybot_engine::gateway::transport::{
    GatewayTransport, HandoffRequest, HandoffStream, PeerHandoff, TrafficPolicy, WireGuardOptions,
    WireGuardTransport, LEGACY_DEFAULT_TRANSPORT,
};
use proxybot_engine::gateway::wireguard_peer::{
    PeerStatus, WireGuardPeerManager, WireGuardServerConfig,
};
use proxybot_engine::store::Captured;
use proxybot_engine::Engine;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-gateway-compat-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

struct UnusedHandoff;

impl PeerHandoff for UnusedHandoff {
    fn connect(&self, _request: &HandoffRequest) -> io::Result<Box<dyn HandoffStream>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "handoff not used by compatibility contract",
        ))
    }
}

fn captured(ts_ms: i64, host: &str, path: &str) -> Captured {
    Captured {
        ts_ms,
        client_ip: Some("192.0.2.30".into()),
        source_type: "gateway_wireguard".into(),
        peer_ip: Some("127.0.0.1".into()),
        device_id: None,
        connection_id: Some("compat-conn".into()),
        identity_source: "wireguard_peer".into(),
        confidence: "confirmed".into(),
        scheme: "https".into(),
        method: "GET".into(),
        host: host.into(),
        path: path.into(),
        status: Some(200),
        duration_ms: Some(5),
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

fn wireguard_observation() -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::WireGuardPeer,
        confidence: Confidence::Confirmed,
        peer: ObservedPeer::WireGuardPeer {
            transport_peer_id: "compat-peer-public-key".into(),
            tunnel_addr: "10.7.0.2".parse().unwrap(),
            display_name: Some("Compat WG Phone".into()),
        },
        network: "compat-network".into(),
        generation: 1,
        instance_id: "compat-wg".into(),
    }
}

fn singbox_observation() -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::SingBox,
        identity_source: IdentitySource::TunSourceIp,
        confidence: Confidence::Inferred,
        peer: ObservedPeer::TunSourceIp {
            client_ip: "192.0.2.31".parse().unwrap(),
            display_name: Some("Compat TUN Tablet".into()),
        },
        network: "compat-network".into(),
        generation: 1,
        instance_id: "compat-singbox".into(),
    }
}

fn request_paths(engine: &Engine) -> Vec<String> {
    match engine
        .query(Query::ListRequests {
            filter: ListFilter::default(),
            limit: 50,
            cursor: None,
        })
        .unwrap()
    {
        QueryResponse::Requests(page) => {
            let mut paths: Vec<String> = page.items.into_iter().map(|item| item.path).collect();
            paths.sort();
            paths
        }
        other => panic!("unexpected query response: {other:?}"),
    }
}

#[test]
fn switching_backends_preserves_peer_state_registry_sqlite_and_legacy_default() {
    // The legacy default is deliberately not flipped by MIN-29.
    assert_eq!(LEGACY_DEFAULT_TRANSPORT, TransportId::SingBox);
    assert_eq!(
        TransportId::SingBox.display_label(),
        "SingBox (Beta compatibility)"
    );
    assert_eq!(
        TransportId::WireGuard.display_label(),
        "WireGuard (Release Candidate, opt-in)"
    );

    let dir = TestDir::new("fidelity");
    let state_path = dir.path.join("wireguard").join("peers.json");
    let mut manager =
        WireGuardPeerManager::open_or_init(&state_path, WireGuardServerConfig::default()).unwrap();
    let _delivery = manager
        .add_peer("Compat Phone", Some("192.0.2.30"))
        .unwrap();
    drop(manager);
    let peer_bytes_before = std::fs::read(&state_path).unwrap();
    let peer_count_before = WireGuardPeerManager::open_existing(&state_path)
        .unwrap()
        .list_peers()
        .len();
    assert_eq!(peer_count_before, 1);

    let db_path = dir.path.join("proxybot.sqlite");
    let engine = Engine::open(&db_path).unwrap();
    let now = now_ms();
    let registry = engine.device_registry();
    registry
        .observe_observation(&wireguard_observation(), now)
        .unwrap();
    registry
        .observe_observation(&singbox_observation(), now + 1)
        .unwrap();
    let devices_before: Vec<_> = registry
        .list_devices()
        .unwrap()
        .into_iter()
        .map(|device| {
            (
                device.device_id,
                device.transport,
                device.identity_source,
                device.confidence,
                device.status,
                device.display_name,
            )
        })
        .collect();
    assert_eq!(devices_before.len(), 2);
    assert!(devices_before
        .iter()
        .any(|device| device.1 == DeviceTransport::WireGuard
            && device.2 == "wireguard_peer"
            && device.3 == "confirmed"));
    assert!(devices_before
        .iter()
        .any(|device| device.1 == DeviceTransport::SingBox
            && device.2 == "tun_source_ip"
            && device.3 == "inferred"));

    let before_request = engine
        .record_request(&captured(now + 2, "capture.compat.test", "/before-switch"))
        .unwrap();
    assert!(before_request.id > 0);
    assert_eq!(request_paths(&engine), vec!["/before-switch".to_string()]);

    // Explicit WireGuard RC opt-in start while the SingBox Beta compatibility
    // lease is free: it takes the host-wide durable lease and must not rewrite
    // peer state, the registry or SQLite history.
    let options = WireGuardOptions {
        state_path: state_path.clone(),
        bind_ip: "127.0.0.1".parse::<IpAddr>().unwrap(),
        listen_port: Some(0),
        handoff_addr: "127.0.0.1:9".parse::<SocketAddr>().unwrap(),
        dns_upstream: None,
        max_peers: 4,
        max_tcp_connections: 4,
    };
    let transport = WireGuardTransport::with_handoff(options.clone(), Arc::new(UnusedHandoff));
    let policy = TrafficPolicy::default();
    // A preflight from the other backend observes the free lease and only
    // fails on non-root SingBox prerequisites, never on a stale lease.
    let singbox_before = proxybot_engine::gateway::transport::SingBoxTransport::default()
        .preflight(&policy)
        .unwrap();
    let singbox_issue = singbox_before.issues.join("; ");
    assert!(
        !singbox_issue.contains("gateway backend lease is held by"),
        "unexpected pre-existing lease conflict: {singbox_issue}"
    );
    let report = transport.preflight(&policy).unwrap();
    assert!(report.ready, "preflight issues: {:?}", report.issues);
    transport.start(&policy).unwrap();
    assert!(matches!(
        lease::probe(),
        LeaseStatus::Held {
            record: Some(LeaseRecord {
                backend: TransportId::WireGuard,
                ..
            })
        }
    ));
    let peer_bytes_during = std::fs::read(&state_path).unwrap();
    assert_eq!(
        peer_bytes_during, peer_bytes_before,
        "starting WireGuard must not rewrite peers.json"
    );
    assert_eq!(
        request_paths(&engine),
        vec!["/before-switch".to_string()],
        "capture history must survive the switch"
    );
    let devices_during: Vec<_> = registry
        .list_devices()
        .unwrap()
        .into_iter()
        .map(|device| {
            (
                device.device_id,
                device.transport,
                device.identity_source,
                device.confidence,
                device.status,
                device.display_name,
            )
        })
        .collect();
    assert_eq!(devices_during, devices_before);

    // While WireGuard owns the lease, the other backend's preflight must see
    // the conflict (atomic exclusivity), not a free lease.
    let singbox_conflict = proxybot_engine::gateway::transport::SingBoxTransport::default()
        .preflight(&policy)
        .unwrap();
    assert!(!singbox_conflict.ready);
    let conflict_issue = singbox_conflict.issues.join("; ");
    assert!(
        conflict_issue.contains("gateway backend lease is held by"),
        "{conflict_issue}"
    );
    assert!(conflict_issue.contains("WireGuard (Release Candidate, opt-in)"));

    // Explicit rollback: stop WireGuard (releases the lease) and prove both
    // backend owners can be selected again in a repeatable order.
    transport.stop().unwrap();
    assert_eq!(lease::probe(), LeaseStatus::Free);
    for backend in [
        TransportId::SingBox,
        TransportId::WireGuard,
        TransportId::SingBox,
    ] {
        let guard = lease::try_acquire(LeaseRecord::new(backend, "min29-compat-switch"))
            .expect("explicit backend switch");
        assert_eq!(guard.record().backend, backend);
        drop(guard);
        assert_eq!(lease::probe(), LeaseStatus::Free);
    }

    // The WireGuard registry row, peer state and SQLite capture row are all
    // still intact after the repeated switch/rollback steps.
    let peer_after = WireGuardPeerManager::open_existing(&state_path).unwrap();
    let peers = peer_after.list_peers();
    assert_eq!(peers.len(), peer_count_before);
    assert_eq!(peers[0].status, PeerStatus::Active);
    assert_eq!(peers[0].name, "Compat Phone");
    assert_eq!(std::fs::read(&state_path).unwrap(), peer_bytes_before);

    let devices_after: Vec<_> = registry
        .list_devices()
        .unwrap()
        .into_iter()
        .map(|device| {
            (
                device.device_id,
                device.transport,
                device.identity_source,
                device.confidence,
                device.status,
                device.display_name,
            )
        })
        .collect();
    assert_eq!(devices_after, devices_before);
    assert_eq!(request_paths(&engine), vec!["/before-switch".to_string()]);
    let after_request = engine
        .record_request(&captured(now + 3, "capture.compat.test", "/after-rollback"))
        .unwrap();
    assert!(after_request.id > before_request.id);
    assert_eq!(
        request_paths(&engine),
        vec!["/after-rollback".to_string(), "/before-switch".to_string()]
    );

    // The same explicit rollback order can be repeated without data loss.
    for _ in 0..2 {
        let guard = lease::try_acquire(LeaseRecord::new(TransportId::SingBox, "repeat"))
            .expect("repeat rollback to SingBox");
        drop(guard);
        assert_eq!(lease::probe(), LeaseStatus::Free);
        let guard = lease::try_acquire(LeaseRecord::new(TransportId::WireGuard, "repeat"))
            .expect("repeat opt-in to WireGuard");
        drop(guard);
        assert_eq!(lease::probe(), LeaseStatus::Free);
    }
    engine.shutdown().unwrap();
    engine.join().unwrap();
    assert_eq!(std::fs::read(&state_path).unwrap(), peer_bytes_before);
}
