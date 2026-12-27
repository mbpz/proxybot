//! PB2-D5 engine integration/negative tests: real SQLite + ProfileLease
//! device flow, typed Gateway control confirmation/errors, and WireGuard
//! peer admin one-time secret/zeroize/Debug hygiene.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::device_registry::{ObservedPeer, PeerObservation};
use crate::gateway::peer_admin::{
    GatewayPeerAdmin, PeerAdminCommand, PeerAdminError, PeerAdminResponse,
};
use crate::gateway::wireguard_peer::{PeerStatus, WireGuardPeerManager, WireGuardServerConfig};
use crate::{Engine, EngineConfig, ProfileLease};
use proxybot_core::{
    empty_gateway_status, Command, CommandResult, Confidence, CoreError, CoreErrorKind,
    DeviceResolution, DeviceStatus, DeviceTransport, GatewayControlAction, GatewayControlOutcome,
    GatewayControlRequest, IdentitySource, Query, QueryResponse, TransportId,
};

use crate::store::Captured;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProfile {
    dir: PathBuf,
}

impl TempProfile {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-d5-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
}

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn config() -> EngineConfig {
    EngineConfig::new("d5-test")
        .with_event_capacity(32)
        .with_gateway_status(Arc::new(|| {
            empty_gateway_status(true, "none", "stopped", None)
        }))
}

fn wg_observation(key: &str, tunnel: &str, name: &str) -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::WireGuardPeer,
        confidence: Confidence::Confirmed,
        peer: ObservedPeer::WireGuardPeer {
            transport_peer_id: key.into(),
            tunnel_addr: tunnel.parse().unwrap(),
            display_name: Some(name.into()),
        },
        network: "en0/net-a".into(),
        generation: 1,
        instance_id: "gw-d5".into(),
    }
}

fn tun_observation(ip: &str) -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::SingBox,
        identity_source: IdentitySource::TunSourceIp,
        confidence: Confidence::Inferred,
        peer: ObservedPeer::TunSourceIp {
            client_ip: ip.parse().unwrap(),
            display_name: Some("LAN inferred".into()),
        },
        network: "en0/net-a".into(),
        generation: 2,
        instance_id: "gw-d5".into(),
    }
}

fn unknown_observation() -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::Unknown,
        confidence: Confidence::Unknown,
        peer: ObservedPeer::Unknown,
        network: "en0/net-a".into(),
        generation: 1,
        instance_id: "gw-d5".into(),
    }
}

fn captured_unknown() -> Captured {
    Captured {
        ts_ms: 2_000,
        client_ip: None,
        source_type: "gateway".into(),
        peer_ip: None,
        device_id: None,
        connection_id: None,
        identity_source: "unknown".into(),
        confidence: "unknown".into(),
        scheme: "https".into(),
        method: "GET".into(),
        host: "unknown.example".into(),
        path: "/unresolved".into(),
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

#[test]
fn real_sqlite_profile_lease_devices_detail_rename_notes_revoke_delete() {
    let profile = TempProfile::new("devices");
    let db = profile.dir.join("history.sqlite");
    let lease = Arc::new(ProfileLease::acquire(&profile.dir).unwrap());
    let engine = Engine::open_with_profile(&db, config(), lease.clone()).unwrap();

    let DeviceResolution::Active(phone) = engine
        .observe_verified(&wg_observation("key-phone", "10.7.0.2", "Phone"), 1_000)
        .unwrap()
    else {
        panic!("expected confirmed phone");
    };
    assert_eq!(phone.transport, DeviceTransport::WireGuard);
    assert_eq!(phone.identity_source, "wireguard_peer");
    assert_eq!(phone.confidence, "confirmed");

    let DeviceResolution::Active(lan) = engine
        .observe_verified(&tun_observation("192.168.50.23"), 1_100)
        .unwrap()
    else {
        panic!("expected inferred LAN device");
    };
    assert_eq!(lan.transport, DeviceTransport::SingBox);
    assert_eq!(lan.confidence, "inferred");
    assert_eq!(
        engine
            .observe_verified(&unknown_observation(), 1_200)
            .unwrap(),
        DeviceResolution::Unknown
    );
    engine.record_request(&captured_unknown()).unwrap();

    let QueryResponse::Devices(devices) = engine.query(Query::ListDevices).unwrap() else {
        panic!("expected devices");
    };
    assert_eq!(
        devices.len(),
        2,
        "unknown observation never becomes a device"
    );
    let QueryResponse::Device(Some(detail)) = engine
        .query(Query::Device {
            device_id: phone.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected device detail");
    };
    assert_eq!(detail.display_name, "Phone");
    let QueryResponse::Sources(sources) = engine.query(Query::Sources).unwrap() else {
        panic!("expected source groups");
    };
    assert!(sources.unknown_count >= 1);

    let CommandResult::Device(renamed) = engine
        .execute(Command::RenameDevice {
            device_id: phone.device_id.clone(),
            display_name: "Phone renamed".into(),
            notes: Some("primary handset; public-key confirmed".into()),
        })
        .unwrap()
    else {
        panic!("expected renamed device");
    };
    assert_eq!(renamed.display_name, "Phone renamed");
    assert_eq!(renamed.notes, "primary handset; public-key confirmed");
    let QueryResponse::Device(Some(detail)) = engine
        .query(Query::Device {
            device_id: phone.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected renamed detail");
    };
    assert_eq!(detail.notes, "primary handset; public-key confirmed");

    let CommandResult::Device(revoked) = engine
        .execute(Command::RevokeDevice {
            device_id: phone.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected revoked device");
    };
    assert_eq!(revoked.status, DeviceStatus::Revoked);
    assert!(revoked.revoked_at_ms.is_some());
    let QueryResponse::Devices(history) = engine.query(Query::ListDevices).unwrap() else {
        panic!("expected revoked history");
    };
    assert_eq!(history.len(), 2, "revoked history remains queryable");
    assert!(history.iter().any(|device| {
        device.device_id == phone.device_id && device.status == DeviceStatus::Revoked
    }));

    let CommandResult::DeviceDeleted(deleted) = engine
        .execute(Command::DeleteDevice {
            device_id: phone.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected deleted response");
    };
    assert!(deleted.deleted);
    assert!(matches!(
        engine.query(Query::Device {
            device_id: phone.device_id.clone()
        }),
        Ok(QueryResponse::Device(None))
    ));
    assert!(matches!(
        engine.execute(Command::DeleteDevice {
            device_id: phone.device_id.clone()
        }),
        Err(CoreError::DeviceNotFound { .. })
    ));

    // Real profile lease is still held while the engine is open, and is
    // released only after the engine/worker lease is dropped.
    assert!(matches!(
        ProfileLease::acquire(&profile.dir),
        Err(crate::ProfileError::Busy { .. })
    ));
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);
    drop(lease);
    let _reacquired = ProfileLease::acquire(&profile.dir).unwrap();
}

#[test]
fn typed_gateway_control_requires_confirmation_and_propagates_errors_without_fake_status() {
    let profile = TempProfile::new("gateway-control");
    let db = profile.dir.join("history.sqlite");
    let requests = Arc::new(Mutex::new(Vec::<GatewayControlRequest>::new()));
    let seen = requests.clone();
    let provider: crate::GatewayControlProvider = Arc::new(move |request| {
        seen.lock().unwrap().push(request.clone());
        if request.transport == TransportId::SingBox {
            return Err(CoreError::Unsupported {
                feature: "gateway_lease_busy".into(),
            });
        }
        match request.action {
            GatewayControlAction::Start => Ok(GatewayControlOutcome::Started {
                transport: request.transport,
                instance_id: Some("wg-d5".into()),
                supervisor_pid: None,
                delegated_to_launchd: false,
                warnings: vec!["fixture provider".into()],
            }),
            GatewayControlAction::Stop => Ok(GatewayControlOutcome::Stopped {
                transport: request.transport,
                already_stopped: false,
                stale_recovery: true,
                warnings: Vec::new(),
            }),
        }
    });
    let engine = Engine::open_with_config(&db, config().with_gateway_control(provider)).unwrap();

    let unconfirmed = GatewayControlRequest::start(TransportId::WireGuard);
    assert_eq!(
        engine
            .execute(Command::GatewayControl {
                request: unconfirmed,
            })
            .unwrap_err(),
        CoreError::ConfirmationRequired {
            action: "gateway start".into()
        }
    );
    assert!(requests.lock().unwrap().is_empty());

    let started = engine
        .execute(Command::GatewayControl {
            request: GatewayControlRequest::start(TransportId::WireGuard).confirm(),
        })
        .unwrap();
    let CommandResult::GatewayControl(GatewayControlOutcome::Started {
        transport,
        instance_id,
        ..
    }) = started
    else {
        panic!("expected started outcome");
    };
    assert_eq!(transport, TransportId::WireGuard);
    assert_eq!(instance_id.as_deref(), Some("wg-d5"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(requests.lock().unwrap()[0].confirmed);

    let stopped = engine
        .execute(Command::GatewayControl {
            request: GatewayControlRequest::stop(TransportId::WireGuard).confirm(),
        })
        .unwrap();
    assert_eq!(
        stopped,
        CommandResult::GatewayControl(GatewayControlOutcome::Stopped {
            transport: TransportId::WireGuard,
            already_stopped: false,
            stale_recovery: true,
            warnings: Vec::new(),
        })
    );

    // A provider/lease rejection stays typed and never invents success.
    let error = engine
        .execute(Command::GatewayControl {
            request: GatewayControlRequest::start(TransportId::SingBox).confirm(),
        })
        .unwrap_err();
    assert_eq!(
        error,
        CoreError::Unsupported {
            feature: "gateway_lease_busy".into()
        }
    );
    assert_eq!(error.kind(), CoreErrorKind::Unsupported);

    // Control outcomes do not mutate the status truth source: status is still
    // whatever the GatewayStatus provider reports until a fresh query says so.
    let QueryResponse::GatewayStatus(status) = engine.query(Query::GatewayStatus).unwrap() else {
        panic!("expected gateway status");
    };
    assert_eq!(status.health, "stopped");

    // An Engine without an injected control provider is explicitly unsupported.
    let no_provider_profile = TempProfile::new("gateway-no-provider");
    let no_provider =
        Engine::open_with_config(&no_provider_profile.dir.join("history.sqlite"), config())
            .unwrap();
    assert_eq!(
        no_provider
            .control_gateway(GatewayControlRequest::stop(TransportId::WireGuard).confirm())
            .unwrap_err(),
        CoreError::Unsupported {
            feature: "gateway_control".into()
        }
    );
    let _ = no_provider.shutdown();
    let _ = no_provider.join();
    let _ = engine.shutdown();
    let _ = engine.join();
}

#[test]
fn peer_admin_real_state_one_time_secret_qr_and_confirmation_hygiene() {
    let profile = TempProfile::new("peers");
    let state_path = profile.dir.join("wireguard").join("peers.json");
    let admin = GatewayPeerAdmin::new(&state_path, WireGuardServerConfig::default());

    let PeerAdminResponse::Peers(empty) =
        admin.execute(PeerAdminCommand::List, None, false).unwrap()
    else {
        panic!("expected empty peer list");
    };
    assert!(empty.is_empty());
    assert!(!state_path.exists(), "list must not create secret state");

    let add = PeerAdminCommand::Add {
        name: "Alice".into(),
    };
    assert!(matches!(
        admin.execute(add.clone(), Some("192.0.2.10"), false),
        Err(PeerAdminError::ConfirmationRequired { .. })
    ));
    assert!(
        !state_path.exists(),
        "unconfirmed add must not initialize state"
    );

    let response = admin.execute(add, Some("192.0.2.10"), true).unwrap();
    let debug = format!("{response:?}");
    let PeerAdminResponse::Delivery(alice) = response else {
        panic!("expected one-time Alice delivery");
    };
    let alice_peer = alice.peer().clone();
    let alice_public = alice_peer.public_key.clone().unwrap();
    let alice_private = alice.device_private_key_base64().to_string();
    let alice_config = alice.config_text().to_string();
    let alice_qr_svg = alice.qr_svg().to_string();
    let alice_qr_terminal = alice.qr_terminal().to_string();
    assert!(alice_config.contains("[Interface]") && alice_config.contains("[Peer]"));
    assert!(alice_qr_svg.starts_with("<?xml") && alice_qr_svg.contains("<svg"));
    assert!(!alice_qr_terminal.is_empty());
    assert!(!debug.contains(&alice_private));
    assert!(!debug.contains(&alice_config));
    assert!(!debug.contains(&alice_qr_svg));
    assert!(debug.contains("<redacted>"));
    drop(alice);

    let PeerAdminResponse::Peers(peers) =
        admin.execute(PeerAdminCommand::List, None, false).unwrap()
    else {
        panic!("expected peer metadata");
    };
    assert_eq!(peers.len(), 1);
    let metadata = serde_json::to_string(&peers).unwrap();
    assert!(metadata.contains(&alice_public));
    for secret in [
        &alice_private,
        &alice_config,
        &alice_qr_svg,
        &alice_qr_terminal,
    ] {
        assert!(!metadata.contains(secret));
    }

    let revoke = PeerAdminCommand::Revoke {
        id: alice_peer.id.clone(),
    };
    assert!(matches!(
        admin.execute(revoke.clone(), None, false),
        Err(PeerAdminError::ConfirmationRequired { .. })
    ));
    let PeerAdminResponse::Peer(revoked) = admin.execute(revoke, None, true).unwrap() else {
        panic!("expected revoked peer");
    };
    assert_eq!(revoked.status, PeerStatus::Revoked);
    let manager = WireGuardPeerManager::open_existing(&state_path).unwrap();
    assert!(!manager.is_public_key_authorized(&alice_public));
    assert!(manager.active_peer_for_public_key(&alice_public).is_none());

    let bob = PeerAdminCommand::Add { name: "Bob".into() };
    let PeerAdminResponse::Delivery(bob) = admin.execute(bob, Some("192.0.2.10"), true).unwrap()
    else {
        panic!("expected Bob delivery");
    };
    let bob_id = bob.peer().id.clone();
    let bob_public_old = bob.peer().public_key.clone().unwrap();
    let bob_config_old = bob.config_text().to_string();
    drop(bob);
    assert!(WireGuardPeerManager::open_existing(&state_path)
        .unwrap()
        .is_public_key_authorized(&bob_public_old));

    let reissue = PeerAdminCommand::Reissue { id: bob_id.clone() };
    assert!(matches!(
        admin.execute(reissue.clone(), Some("192.0.2.10"), false),
        Err(PeerAdminError::ConfirmationRequired { .. })
    ));
    let PeerAdminResponse::Delivery(reissued) =
        admin.execute(reissue, Some("192.0.2.10"), true).unwrap()
    else {
        panic!("expected reissued delivery");
    };
    assert_ne!(
        reissued.peer().public_key.as_deref(),
        Some(bob_public_old.as_str())
    );
    assert_ne!(reissued.config_text(), bob_config_old);
    let new_config = reissued.config_text().to_string();
    let new_qr = reissued.qr_svg().to_string();
    drop(reissued);
    assert!(!WireGuardPeerManager::open_existing(&state_path)
        .unwrap()
        .is_public_key_authorized(&bob_public_old));
    let PeerAdminResponse::Peers(peers) =
        admin.execute(PeerAdminCommand::List, None, false).unwrap()
    else {
        panic!("expected final peer list");
    };
    let metadata = serde_json::to_string(&peers).unwrap();
    assert!(!metadata.contains(&new_config));
    assert!(!metadata.contains(&new_qr));

    let rotation = admin
        .execute(PeerAdminCommand::RotateServer, None, true)
        .unwrap();
    assert!(matches!(rotation, PeerAdminResponse::ServerRotation(_)));
    let debug = format!("{rotation:?}");
    assert!(!debug.contains(&alice_private));
    assert!(!debug.contains(&new_config));
    assert!(!debug.contains(&new_qr));
}
