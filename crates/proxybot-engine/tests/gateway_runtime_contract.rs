//! MIN-49 (PB2-D1b3) engine Gateway runtime integration contract:
//! handoff key rotation, peer key rotate/revoke, WireGuard transport lifecycle
//! shutdown and UDP port release through the public engine runtime API.
#![cfg(target_os = "macos")]

use proxybot_core::{GatewayHealth, TrafficPolicy, TransportId};
use proxybot_engine::gateway::handoff::{
    HandoffPeer, HandoffRuntime, HandoffSigner, HandoffTransport, HandoffVerifier,
};
use proxybot_engine::gateway::transport::{
    GatewayTransport, HandoffRequest, HandoffStream, PeerHandoff, WireGuardOptions,
    WireGuardTransport,
};
use proxybot_engine::gateway::wireguard_peer::{
    PeerStatus, WireGuardPeerManager, WireGuardServerConfig,
};
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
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
            "proxybot-gateway-contract-{label}-{}-{}",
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
            "handoff not used by lifecycle contract",
        ))
    }
}

#[test]
fn gateway_handoff_rotate_invalidates_old_tokens_and_in_memory_is_one_shot() {
    let dir = TestDir::new("handoff-rotate");
    let key_file = dir.path.join("gateway-handoff.json");
    let signer = HandoffSigner::generate_instance_lifetime("gw-contract", 1, "net-a").unwrap();
    signer.write_key_file(&key_file, None).unwrap();
    let now = now_ms();
    let old_token = signer
        .sign(HandoffPeer::wireguard_peer(
            "wg-contract-key",
            "10.7.0.2".parse().unwrap(),
            Some("Phone".into()),
        ))
        .unwrap();
    let verified = HandoffVerifier::new(&key_file)
        .verify_token(&old_token, now)
        .unwrap();
    assert_eq!(verified.transport(), HandoffTransport::WireGuard);
    assert_eq!(verified.client_ip(), None);
    assert_eq!(verified.tunnel_addr(), Some("10.7.0.2".parse().unwrap()));
    assert_eq!(verified.display_name(), Some("Phone"));

    let runtime = HandoffRuntime::ephemeral();
    runtime
        .register_in_memory("127.0.0.1:45000", verified.clone())
        .unwrap();
    assert_eq!(runtime.in_memory_len(), 1);
    let consumed = runtime.take_in_memory("127.0.0.1:45000", now).unwrap();
    assert_eq!(consumed.peer(), verified.peer());
    assert!(runtime.take_in_memory("127.0.0.1:45000", now).is_none());
    assert_eq!(runtime.in_memory_len(), 0);

    // Gateway key rotation replaces the key file; tokens signed before the
    // rotation stop verifying immediately while new tokens verify.
    let rotated = HandoffSigner::generate_instance_lifetime("gw-contract", 2, "net-a").unwrap();
    rotated.write_key_file(&key_file, None).unwrap();
    assert!(HandoffVerifier::new(&key_file)
        .verify_token(&old_token, now)
        .is_err());
    let new_token = rotated.sign(HandoffPeer::Unknown).unwrap();
    let reverified = HandoffVerifier::new(&key_file)
        .verify_token(&new_token, now)
        .unwrap();
    assert_eq!(reverified.peer(), &HandoffPeer::Unknown);
}

#[test]
fn peer_rotate_revoke_and_wireguard_transport_shutdown_releases_port() {
    let dir = TestDir::new("wireguard-lifecycle");
    let state_path = dir.path.join("wireguard").join("peers.json");
    let mut manager =
        WireGuardPeerManager::open_or_init(&state_path, WireGuardServerConfig::default()).unwrap();
    let delivery = manager.add_peer("Phone", Some("192.0.2.20")).unwrap();
    let peer_id = delivery.peer().id.clone();
    let old_public = delivery.peer().public_key.clone().unwrap();
    assert!(manager.is_public_key_authorized(&old_public));

    let rotated = manager
        .rotate_peer_key(&peer_id, Some("192.0.2.20"))
        .unwrap();
    let new_public = rotated.peer().public_key.clone().unwrap();
    assert_ne!(old_public, new_public);
    assert!(!manager.is_public_key_authorized(&old_public));
    assert!(manager.is_public_key_authorized(&new_public));

    let revoked = manager.revoke_peer(&peer_id).unwrap();
    assert_eq!(revoked.status, PeerStatus::Revoked);
    assert!(!manager.is_public_key_authorized(&new_public));
    let rotation = manager.rotate_server_key().unwrap();
    assert_ne!(
        rotation.previous_server_public_key,
        rotation.server_public_key
    );

    // Leave one active peer for the data-plane runtime, then start/stop the
    // transport and prove the bound UDP port is released on shutdown.
    let _ = manager
        .add_peer("Runtime Phone", Some("192.0.2.21"))
        .unwrap();
    drop(manager);
    let reopened = WireGuardPeerManager::open_existing(&state_path).unwrap();
    assert!(reopened
        .list_peers()
        .iter()
        .any(|peer| peer.name == "Runtime Phone" && peer.status == PeerStatus::Active));

    let options = WireGuardOptions {
        state_path: state_path.clone(),
        bind_ip: "127.0.0.1".parse::<IpAddr>().unwrap(),
        listen_port: Some(0),
        handoff_addr: "127.0.0.1:9".parse::<SocketAddr>().unwrap(),
        dns_upstream: None,
        max_peers: 4,
        max_tcp_connections: 4,
    };
    let transport = WireGuardTransport::with_handoff(options, Arc::new(UnusedHandoff));
    let policy = TrafficPolicy::default();
    let report = transport.preflight(&policy).unwrap();
    assert!(report.ready, "preflight issues: {:?}", report.issues);
    let event = transport.start(&policy).unwrap();
    assert_eq!(event.transport(), TransportId::WireGuard);
    let status = transport.status().unwrap();
    assert_eq!(status.health, GatewayHealth::Running);
    let runtime_status = transport.runtime_status().expect("runtime active");
    let listen_addr = runtime_status.listen_addr.expect("ephemeral UDP bound");
    assert_eq!(listen_addr.ip().to_string(), "127.0.0.1");
    assert_ne!(listen_addr.port(), 0);
    assert!(runtime_status
        .peers
        .iter()
        .any(|peer| peer.context.display_name.as_deref() == Some("Runtime Phone")));

    let stopped = transport.stop().unwrap();
    assert_eq!(stopped.transport(), TransportId::WireGuard);
    assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
    assert!(transport.snapshot().unwrap().is_none());
    let rebound = UdpSocket::bind(listen_addr).expect("WireGuard UDP port released on shutdown");
    drop(rebound);
}
