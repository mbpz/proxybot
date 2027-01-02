//! PB2-D5 shared desktop runtime tests (cfg(test) only): typed D5 bridge/UI
//! through the real Rune runtime with deterministic backends and the real
//! WireGuard peer state manager for one-time delivery/cleanup.

use crate::app::{AppConfig, AppState, SnapshotState};
use crate::bridge::{
    AppSnapshot, BackendErrorKind, BridgeBackend, BridgeBackendError, BridgeConfig, DeviceSummary,
    SetupSummary,
};
use crate::d5_bridge::{D5DeviceCommandOutcome, D5DeviceData, D5DeviceRequest, D5SetupData};
use crate::d5_models::{D5DeviceCommand, DeviceFilter};
use crate::doctor::{GatewayDoctorReport, GatewayDoctorStatus, test_report};
use crate::navigation::NavRoute;
use crate::rune_ui::RuneUi;
use proxybot_core::{
    CaCertificate, DeviceRecord, DeviceStatus, DeviceTransport, GatewayControlAction,
    GatewayControlOutcome, GatewayControlRequest, GatewayCountersView, GatewayHealth,
    GatewayPeerView, GatewayRecoveryView, GatewayTimelineEntry, GatewayTrafficView,
    GatewayUiStatus, SourceGroups, SourceSummary, TransportId, empty_gateway_status,
};
use proxybot_engine::gateway::peer_admin::{GatewayPeerAdmin, PeerAdminError};
use proxybot_engine::gateway::wireguard_peer::{PeerStatus, WireGuardServerConfig};
use proxybot_engine::{PeerAdminCommand, PeerAdminResponse};
use rune::{Env, Runtime, TextEdit};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-d5-runtime-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn record(
    id: &str,
    name: &str,
    transport: DeviceTransport,
    identity_source: &str,
    confidence: &str,
    status: DeviceStatus,
) -> DeviceRecord {
    DeviceRecord {
        device_id: id.into(),
        transport,
        identity_source: identity_source.into(),
        confidence: confidence.into(),
        public_key: (transport == DeviceTransport::WireGuard)
            .then_some("public-key-fixture".into()),
        tunnel_addr: (transport == DeviceTransport::WireGuard)
            .then_some("10.7.0.2".parse().unwrap()),
        source_ip: (transport == DeviceTransport::SingBox)
            .then_some("192.168.50.23".parse().unwrap()),
        display_name: name.into(),
        notes: format!("notes for {name}"),
        status,
        network: Some("en0/home".into()),
        generation: Some(1),
        instance_id: Some("gw-fixture".into()),
        first_seen_at_ms: 1_000,
        last_seen_at_ms: 2_000,
        last_session_at_ms: Some(2_000),
        session_count: 3,
        revoked_at_ms: (status == DeviceStatus::Revoked).then_some(3_000),
        created_at_ms: 1_000,
        updated_at_ms: 3_000,
    }
}

fn fixture_devices() -> Vec<DeviceRecord> {
    vec![
        record(
            "dev-confirmed",
            "Phone",
            DeviceTransport::WireGuard,
            "wireguard_peer",
            "confirmed",
            DeviceStatus::Active,
        ),
        record(
            "dev-inferred",
            "LAN laptop",
            DeviceTransport::SingBox,
            "tun_source_ip",
            "inferred",
            DeviceStatus::Active,
        ),
        record(
            "dev-revoked",
            "Old phone",
            DeviceTransport::WireGuard,
            "wireguard_peer",
            "confirmed",
            DeviceStatus::Revoked,
        ),
    ]
}

fn fixture_sources() -> SourceGroups {
    SourceGroups {
        sources: vec![SourceSummary {
            client_ip: Some("192.168.50.99".into()),
            source_type: "gateway".into(),
            identity_source: "unknown".into(),
            confidence: "unknown".into(),
            device_id: None,
            count: 2,
            last_ts: 4_000,
        }],
        unknown_count: 2,
    }
}

fn fixture_setup() -> proxybot_core::SetupInfo {
    proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: "/tmp/proxybot-d5-runtime-fixture".into(),
        passthrough_path: "/tmp/proxybot-d5-runtime-fixture/rules/passthrough.txt".into(),
        gateway_supported: true,
        lan_ip: "192.0.2.10".into(),
        quic_policy: "direct".into(),
        proxy_port: 18088,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        ca_url: "http://192.0.2.10:18090/ca.crt".into(),
        ca_page_url: "http://192.0.2.10:18090/".into(),
        gateway_active: false,
    }
}

fn running_status() -> GatewayUiStatus {
    let mut status = empty_gateway_status(true, "wireguard_daemon", "running", None);
    status.available = true;
    status.transport = Some("wireguard".into());
    status.listen_endpoint = Some("192.0.2.10:51820".into());
    status.traffic = Some(GatewayTrafficView {
        counters: GatewayCountersView {
            http_captured: Some(2),
            https_captured: Some(1),
            dns_queries: Some(4),
            udp_blocked: Some(1),
            quic_blocked: Some(1),
            ipv6_dropped: None,
            rejected_packets: Some(0),
            ..GatewayCountersView::default()
        },
        counters_status: "live".into(),
        updated_at_ms: Some(9_000),
        ..GatewayTrafficView::default()
    });
    status.peers = vec![GatewayPeerView {
        transport: "wireguard".into(),
        identity: "transport_confirmed".into(),
        transport_peer_id: Some("fixture-public-key".into()),
        tunnel_addr: Some("10.7.0.2".into()),
        source_ip: None,
        display_name: Some("Phone".into()),
        last_handshake_at_ms: Some(9_500),
        rx_bytes: 123,
        tx_bytes: 456,
        last_error: None,
        online: true,
    }];
    status.recovery = GatewayRecoveryView {
        status: "success".into(),
        errors: Vec::new(),
    };
    status.timeline = vec![GatewayTimelineEntry {
        at_ms: 9_500,
        kind: "peer_handshake".into(),
        detail: "WireGuard handshake: Phone".into(),
    }];
    status.state_updated_at_ms = Some(9_900);
    status
}

struct D5TestBackend {
    devices: Vec<DeviceRecord>,
    sources: SourceGroups,
    gateway: GatewayUiStatus,
    setup: proxybot_core::SetupInfo,
    ca: Option<CaCertificate>,
    peer_state: PathBuf,
    deny_gateway_start: bool,
    gateway_doctor_singbox: Result<GatewayDoctorReport, String>,
    gateway_doctor_wireguard: Result<GatewayDoctorReport, String>,
}

impl D5TestBackend {
    fn new(root: &std::path::Path) -> Self {
        Self {
            devices: fixture_devices(),
            sources: fixture_sources(),
            gateway: running_status(),
            setup: fixture_setup(),
            ca: Some(CaCertificate {
                pem: "-----BEGIN CERTIFICATE-----\nfixture-ca\n-----END CERTIFICATE-----\n".into(),
            }),
            peer_state: root.join("wireguard").join("peers.json"),
            deny_gateway_start: true,
            gateway_doctor_singbox: Ok(test_report(
                TransportId::SingBox,
                GatewayDoctorStatus::Blocked,
                &[
                    ("backend_selection", GatewayDoctorStatus::Info),
                    ("privileges", GatewayDoctorStatus::Blocked),
                    ("external_singbox_binary", GatewayDoctorStatus::Blocked),
                    (
                        "singbox_version_compatibility",
                        GatewayDoctorStatus::Unknown,
                    ),
                ],
            )),
            gateway_doctor_wireguard: Ok(test_report(
                TransportId::WireGuard,
                GatewayDoctorStatus::Blocked,
                &[
                    ("backend_selection", GatewayDoctorStatus::Info),
                    ("privileges", GatewayDoctorStatus::Ok),
                    ("wireguard_prerequisites", GatewayDoctorStatus::Blocked),
                ],
            )),
        }
    }

    fn snapshot(&self) -> AppSnapshot {
        let mut snapshot = AppSnapshot::empty_loading_placeholder();
        snapshot.devices = self
            .devices
            .iter()
            .map(|device| DeviceSummary {
                id: device.device_id.clone(),
                display_name: device.display_name.clone(),
                transport: device.transport.as_str().into(),
                status: device.status.as_str().into(),
                confidence: device.confidence.clone(),
            })
            .collect();
        snapshot.sources = self
            .sources
            .sources
            .iter()
            .map(|source| crate::bridge::SourceRow {
                client_ip: source.client_ip.clone().unwrap_or_else(|| "-".into()),
                source_type: source.source_type.clone(),
                identity_source: source.identity_source.clone(),
                confidence: source.confidence.clone(),
                device_id: source.device_id.clone().unwrap_or_else(|| "-".into()),
                count: source.count.max(0) as u64,
                last_ts_ms: source.last_ts.max(0) as u64,
            })
            .collect();
        snapshot.setup = SetupSummary {
            platform: self.setup.platform.clone(),
            proxy_port: self.setup.proxy_port,
            transparent_port: self.setup.transparent_port,
            web_port: self.setup.web_port,
            ca_port: self.setup.ca_port,
            lan_hint: self.setup.lan_ip.clone(),
        };
        snapshot
    }

    fn peer_admin(&self) -> GatewayPeerAdmin {
        GatewayPeerAdmin::new(&self.peer_state, WireGuardServerConfig::default())
    }

    fn map_peer_error(error: PeerAdminError) -> BridgeBackendError {
        BridgeBackendError::new(BackendErrorKind::Backend, error.to_string())
    }
}

impl BridgeBackend for D5TestBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Ok(self.snapshot())
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Ok(self.snapshot())
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Ok(self.snapshot())
    }

    fn d5_device(&mut self, request: D5DeviceRequest) -> Result<D5DeviceData, BridgeBackendError> {
        match request {
            D5DeviceRequest::List => Ok(D5DeviceData::List {
                devices: self.devices.clone(),
                sources: self.sources.clone(),
            }),
            D5DeviceRequest::Detail { device_id } => Ok(D5DeviceData::Detail(
                self.devices
                    .iter()
                    .find(|device| device.device_id == device_id)
                    .cloned(),
            )),
            D5DeviceRequest::Execute(command) => match command {
                D5DeviceCommand::Rename {
                    device_id,
                    display_name,
                    notes,
                } => {
                    let device = self
                        .devices
                        .iter_mut()
                        .find(|device| device.device_id == device_id)
                        .ok_or_else(|| {
                            BridgeBackendError::new(BackendErrorKind::Backend, "device not found")
                        })?;
                    device.display_name = display_name;
                    if let Some(notes) = notes {
                        device.notes = notes;
                    }
                    device.updated_at_ms += 1;
                    Ok(D5DeviceData::Command(D5DeviceCommandOutcome::Renamed(
                        device.clone(),
                    )))
                }
                D5DeviceCommand::Revoke { device_id } => {
                    let device = self
                        .devices
                        .iter_mut()
                        .find(|device| device.device_id == device_id)
                        .ok_or_else(|| {
                            BridgeBackendError::new(BackendErrorKind::Backend, "device not found")
                        })?;
                    device.status = DeviceStatus::Revoked;
                    device.revoked_at_ms = Some(5_000);
                    Ok(D5DeviceData::Command(D5DeviceCommandOutcome::Revoked(
                        device.clone(),
                    )))
                }
                D5DeviceCommand::Delete { device_id } => {
                    let before = self.devices.len();
                    self.devices.retain(|device| device.device_id != device_id);
                    Ok(D5DeviceData::Command(D5DeviceCommandOutcome::Deleted {
                        device_id,
                        deleted: self.devices.len() != before,
                    }))
                }
            },
        }
    }

    fn d5_gateway_status(&mut self) -> Result<Option<GatewayUiStatus>, BridgeBackendError> {
        Ok(Some(self.gateway.clone()))
    }

    fn d5_gateway_doctor(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayDoctorReport, BridgeBackendError> {
        let result = match transport {
            TransportId::SingBox => &self.gateway_doctor_singbox,
            TransportId::WireGuard => &self.gateway_doctor_wireguard,
        };
        result
            .clone()
            .map_err(|error| BridgeBackendError::new(BackendErrorKind::Backend, error))
    }

    fn d5_gateway_control(
        &mut self,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, BridgeBackendError> {
        if self.deny_gateway_start && request.action == GatewayControlAction::Start {
            return Err(BridgeBackendError::new(
                BackendErrorKind::Runtime,
                "permission denied: headless fixture provider",
            ));
        }
        Ok(match request.action {
            GatewayControlAction::Start => GatewayControlOutcome::Started {
                transport: request.transport,
                instance_id: Some("d5-fixture".into()),
                supervisor_pid: Some(111),
                delegated_to_launchd: false,
                warnings: Vec::new(),
            },
            GatewayControlAction::Stop => GatewayControlOutcome::Stopped {
                transport: request.transport,
                already_stopped: false,
                stale_recovery: false,
                warnings: Vec::new(),
            },
        })
    }

    fn d5_setup(&mut self) -> Result<Option<D5SetupData>, BridgeBackendError> {
        let peers = match self
            .peer_admin()
            .execute(PeerAdminCommand::List, None, false)
            .map_err(D5TestBackend::map_peer_error)?
        {
            PeerAdminResponse::Peers(peers) => peers,
            _ => Vec::new(),
        };
        Ok(Some(D5SetupData {
            setup: self.setup.clone(),
            ca_certificate: self.ca.clone(),
            peers,
        }))
    }

    fn d5_peer_admin(
        &mut self,
        command: PeerAdminCommand,
        confirmed: bool,
    ) -> Result<PeerAdminResponse, BridgeBackendError> {
        self.peer_admin()
            .execute(command, Some("192.0.2.10"), confirmed)
            .map_err(D5TestBackend::map_peer_error)
    }
}

fn config_for(route: NavRoute, data_dir: PathBuf) -> AppConfig {
    AppConfig {
        bridge: BridgeConfig::default()
            .with_heartbeat_ms(0)
            .with_refresh_delay_ms(5)
            .with_reconnect_delay_ms(5)
            .with_traffic_rows(8),
        data_dir,
        proxy_port: 0,
        transparent_port: 0,
        web_port: 0,
        ca_port: 0,
        bind_lan: false,
        auto_exit_ms: None,
        status_file: None,
        initial_route: route,
        traffic_page_limit: 8,
    }
}

fn runtime_for(
    backend: D5TestBackend,
    route: NavRoute,
    viewport: (f32, f32),
    root: &std::path::Path,
) -> Runtime<AppState> {
    let state = AppState::with_backend(config_for(route, root.to_path_buf()), backend);
    RuneUi::build_app_with_state(state).headless_runtime(viewport, Env::new(false, 1.0))
}

fn wait_until(
    rt: &mut Runtime<AppState>,
    timeout: Duration,
    mut condition: impl FnMut(&AppState) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        rt.frame(1.0 / 60.0);
        if condition(&rt.state) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "D5 runtime condition timed out: route={:?} connection={:?} gateway_health={} gateway_error={:?} setup_error={:?} peers_len={} peer_secret={} snapshot_ready={} last={}",
            rt.state.route,
            rt.state.connection,
            rt.state.d5_gateway.model().health_label,
            rt.state.d5_gateway.last_error(),
            rt.state.d5_setup.last_error(),
            rt.state.d5_setup.peers().len(),
            rt.state.d5_setup.peer_secret_revealed(),
            matches!(rt.state.snapshot, SnapshotState::Ready(_)),
            rt.state.last_event
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn tree(rt: &Runtime<AppState>) -> String {
    format!("{:?}", rt.elements())
}

fn device_fixture_view(viewport: (f32, f32)) {
    let root = TempDir::new("devices");
    let backend = D5TestBackend::new(&root.0);
    let mut rt = runtime_for(backend, NavRoute::Devices, viewport, &root.0);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_devices.rows().len() == 4 && matches!(state.snapshot, SnapshotState::Ready(_))
    });
    assert!(rt.find("devices-list").is_some());
    assert!(rt.find("d5-devices-summary").is_some());
    let rendered = tree(&rt);
    assert!(rendered.contains("已确认"));
    assert!(rendered.contains("可能在线"));
    assert!(rendered.contains("已移除"));
    assert!(rendered.contains("未识别来源"));
    assert!(rendered.contains("2 个未识别来源"));
    for forbidden in [
        "confirmed (WireGuard",
        "inferred (TUN",
        "unknown sources=",
        "GLOBAL evidence",
    ] {
        assert!(
            !rendered.contains(forbidden),
            "devices page leaked {forbidden:?}"
        );
    }

    rt.click("d5-devices-filter-confirmed");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.d5_devices.filtered_rows().len(), 2);
    rt.click("d5-devices-filter-revoked");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.d5_devices.filtered_rows().len(), 1);
    rt.click("d5-devices-filter-unknown");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.d5_devices.filtered_rows().len(), 1);
    rt.click("d5-devices-filter-all");
    rt.frame(1.0 / 60.0);

    rt.click("d5-device-row-0");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_devices.detail().is_some()
    });
    rt.state.d5_device_rename = TextEdit::new("Renamed phone");
    rt.state.d5_device_notes = TextEdit::new("notes edited in Rune");
    rt.click("d5-device-rename-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state
            .d5_devices
            .rows()
            .iter()
            .any(|row| row.id == "dev-confirmed" && row.display_name == "Renamed phone")
    });
    assert!(rt.state.d5_devices.detail().unwrap().notes == "notes edited in Rune");

    rt.click("d5-device-revoke-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-cancel");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dialog.is_none());
    rt.click("d5-device-revoke-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state
            .d5_devices
            .rows()
            .iter()
            .any(|row| row.id == "dev-confirmed" && row.revoked)
    });
    assert!(
        rt.state
            .d5_devices
            .rows()
            .iter()
            .any(|row| row.id == "dev-confirmed")
    );

    rt.click("d5-device-delete-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        !state
            .d5_devices
            .rows()
            .iter()
            .any(|row| row.id == "dev-confirmed")
    });
    assert!(rt.state.d5_devices.detail().is_none());
    assert_eq!(rt.state.d5_devices.filter(), DeviceFilter::All);
}

#[test]
fn d5_devices_headless_regular_and_narrow_cover_all_evidence_and_actions() {
    device_fixture_view((920.0, 720.0));
    device_fixture_view((640.0, 900.0));
}

fn gateway_status_fixture(mut status: GatewayUiStatus, label: &str) -> GatewayUiStatus {
    match label {
        "stopped" => {
            let mut stopped = empty_gateway_status(true, "none", "stopped", None);
            stopped.traffic = Some(GatewayTrafficView {
                counters_status: "unknown".into(),
                ..GatewayTrafficView::default()
            });
            stopped.recovery = GatewayRecoveryView {
                status: "not_needed".into(),
                errors: Vec::new(),
            };
            stopped
        }
        "stale" => {
            status.health = "stale".into();
            if let Some(traffic) = status.traffic.as_mut() {
                traffic.counters_status = "stale".into();
                traffic.updated_at_ms = Some(1_000);
            }
            status
        }
        "error" => {
            status.health = "recovery_failed".into();
            status.error = Some("gateway recovery failed: fixture".into());
            status.recovery = GatewayRecoveryView {
                status: "failed".into(),
                errors: vec!["network restore failed".into()],
            };
            status.timeline.push(GatewayTimelineEntry {
                at_ms: 9_800,
                kind: "error".into(),
                detail: "network restore failed".into(),
            });
            status
        }
        _ => status,
    }
}

#[test]
fn d5_gateway_headless_regular_and_narrow_cover_states_and_confirmed_controls() {
    for (viewport, width_label) in [((920.0, 720.0), "regular"), ((640.0, 900.0), "narrow")] {
        for state_label in ["running", "stopped", "stale", "error"] {
            let root = TempDir::new("gateway");
            let mut backend = D5TestBackend::new(&root.0);
            backend.gateway = gateway_status_fixture(running_status(), state_label);
            let mut rt = runtime_for(backend, NavRoute::Gateway, viewport, &root.0);
            let expected_health = if state_label == "error" {
                "recovery_failed"
            } else {
                state_label
            };
            wait_until(&mut rt, Duration::from_secs(3), |state| {
                state.d5_gateway.model().health_label == expected_health
                    && state.connection == crate::bridge::ConnectionState::Connected
            });
            let rendered = tree(&rt);
            assert!(
                rendered.contains("gateway-page"),
                "{} {state_label}",
                width_label
            );
            assert!(rendered.contains("d5-gateway-summary"));
            assert!(rendered.contains("d5-gateway-counters"));
            assert!(rendered.contains("d5-gateway-recovery"));
            if state_label == "running" {
                assert!(rendered.contains("WireGuard (Release Candidate, opt-in)"));
                assert!(rendered.contains("WireGuard handshake: Phone"));
                assert!(rendered.contains("d5-gateway-peer-0"));
            }
            if state_label == "stale" {
                assert!(rendered.contains("status=stale"));
                assert!(rendered.contains("unknown"));
            }
            if state_label == "error" {
                assert!(rendered.contains("recovery_failed"));
                assert!(rendered.contains("network restore failed"));
                assert!(rendered.contains("d5-gateway-timeline"));
            }
            if state_label == "stopped" {
                assert!(rendered.contains("counters: unavailable"));
            }
        }
    }

    // Doctor reports are requested on route load and rendered with same-source
    // overall/check statuses; blocked/warning/unknown never look ready/OK.
    let root = TempDir::new("gateway-doctor");
    let mut backend = D5TestBackend::new(&root.0);
    backend.gateway_doctor_singbox = Ok(test_report(
        TransportId::SingBox,
        GatewayDoctorStatus::Blocked,
        &[
            ("backend_selection", GatewayDoctorStatus::Info),
            ("privileges", GatewayDoctorStatus::Blocked),
            (
                "singbox_version_compatibility",
                GatewayDoctorStatus::Unknown,
            ),
        ],
    ));
    backend.gateway_doctor_wireguard = Ok(test_report(
        TransportId::WireGuard,
        GatewayDoctorStatus::Warning,
        &[
            ("privileges", GatewayDoctorStatus::Ok),
            ("wireguard_prerequisites", GatewayDoctorStatus::Warning),
        ],
    ));
    let mut rt = runtime_for(backend, NavRoute::Gateway, (920.0, 720.0), &root.0);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_gateway.doctor(TransportId::SingBox).is_some()
            && state.d5_gateway.doctor(TransportId::WireGuard).is_some()
            && state.connection == crate::bridge::ConnectionState::Connected
    });
    for key in [
        "gateway-wifi-doctor-overall",
        "gateway-wifi-doctor-check-box",
        "gateway-wifi-doctor-check-privileges",
        "gateway-wifi-doctor-check-singbox_version_compatibility",
        "gateway-wireguard-doctor-overall",
        "gateway-wireguard-doctor-check-privileges",
        "gateway-wireguard-doctor-check-wireguard_prerequisites",
        "gateway-wireguard-doctor-fallback",
    ] {
        assert!(rt.find(key).is_some(), "gateway doctor UI missing {key}");
    }
    let rendered = tree(&rt);
    for text in [
        "doctor overall=BLOCKED",
        "[BLOCKED] title privileges",
        "[UNKNOWN] title singbox_version_compatibility",
        "doctor overall=WARN",
        "[WARN] title wireguard_prerequisites",
        "可用性：未就绪",
        "HTTP 代理",
    ] {
        assert!(rendered.contains(text), "gateway doctor UI missing {text}");
    }
    assert!(!rendered.contains("doctor overall=OK"));
    assert!(!rendered.contains("可用性：doctor overall=OK"));

    // Confirmed start returns a typed provider/permission error, not success;
    // the status truth source remains stopped. Confirmed stop returns a typed
    // outcome but still does not fabricate a new status.
    let root = TempDir::new("gateway-control");
    let mut backend = D5TestBackend::new(&root.0);
    backend.gateway = gateway_status_fixture(running_status(), "stopped");
    let mut rt = runtime_for(backend, NavRoute::Gateway, (920.0, 720.0), &root.0);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_gateway.model().health_label == "stopped"
            && state.connection == crate::bridge::ConnectionState::Connected
            && state.d5_gateway.doctor(TransportId::SingBox).is_some()
            && state.d5_gateway.doctor(TransportId::WireGuard).is_some()
    });
    scroll_gateway_until_visible(&mut rt, "d5-gateway-start-wireguard");
    rt.click("d5-gateway-start-wireguard");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_gateway.last_error().is_some()
    });
    assert_eq!(rt.state.d5_gateway.model().health, GatewayHealth::Stopped);
    assert!(tree(&rt).contains("permission denied: headless fixture provider"));

    scroll_gateway_until_visible(&mut rt, "d5-gateway-stop-wireguard");
    rt.click("d5-gateway-stop-wireguard");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_gateway.last_control_outcome().is_some()
    });
    assert_eq!(rt.state.d5_gateway.model().health, GatewayHealth::Stopped);
    assert!(
        rt.state
            .d5_gateway
            .last_control_outcome()
            .unwrap()
            .contains("stopped")
    );
}

const SINGBOX_DOCTOR_IDS: &[&str] = &[
    "backend_selection",
    "backend_lease",
    "legacy_backend_state",
    "policy_toggle",
    "local_capture_proxy",
    "launchd_service",
    "privileges",
    "network_detection",
    "tun_interface",
    "pf_rules",
    "external_singbox_binary",
    "singbox_version_compatibility",
    "wireguard_rc_optin",
    "migration_and_rollback",
];

const WIREGUARD_DOCTOR_IDS: &[&str] = &[
    "backend_selection",
    "backend_lease",
    "legacy_backend_state",
    "policy_toggle",
    "local_capture_proxy",
    "launchd_service",
    "privileges",
    "wireguard_prerequisites",
    "singbox_compat_optin",
    "migration_and_rollback",
];

fn long_doctor_report(transport: TransportId, ids: &[&str]) -> GatewayDoctorReport {
    let checks: Vec<(&str, GatewayDoctorStatus)> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let status = match index % 3 {
                0 => GatewayDoctorStatus::Blocked,
                1 => GatewayDoctorStatus::Warning,
                _ => GatewayDoctorStatus::Unknown,
            };
            (*id, status)
        })
        .collect();
    let mut report = test_report(transport, GatewayDoctorStatus::Blocked, &checks);
    for check in &mut report.checks {
        check.detail = format!(
            "detail {} — long compatibility doctor feedback that wraps across lines and must remain reachable",
            check.id
        );
        check.hint = Some(format!(
            "hint {} — repair the prerequisite or fall back to HTTP proxy + public CA QR",
            check.id
        ));
    }
    report
}

fn key_rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing keyed element {key}"))
        .rect
}

fn record_visible_keys(
    rt: &Runtime<AppState>,
    required: &HashSet<String>,
    seen: &mut HashSet<String>,
) {
    for element in rt.elements() {
        if let Some(key) = element.key.as_deref()
            && required.contains(key)
            && element.visible[2] > 1.0
            && element.visible[3] > 1.0
        {
            seen.insert(key.to_string());
        }
    }
}

fn gateway_observations_settled(state: &AppState) -> bool {
    state.connection == crate::bridge::ConnectionState::Connected
        && state.d5_gateway.model().health_label != "unknown"
        && [TransportId::SingBox, TransportId::WireGuard]
            .into_iter()
            .all(|transport| {
                state.d5_gateway.doctor(transport).is_some()
                    || state.d5_gateway.doctor_error(transport).is_some()
            })
}

fn gateway_control_error(state: &AppState) -> Option<String> {
    state
        .d5_gateway
        .last_error()
        .map(str::to_owned)
        .or_else(|| {
            state
                .last_error
                .as_ref()
                .map(|error| error.as_str().to_owned())
        })
}

fn scroll_gateway_until_visible(rt: &mut Runtime<AppState>, key: &str) {
    // Gateway status/doctor responses arrive asynchronously and change the page
    // height. Wait for all three reads before scrolling so the button stays in
    // the same layout the click will resolve against.
    wait_until(rt, Duration::from_secs(8), gateway_observations_settled);
    rt.frame(1.0 / 60.0);
    let (gx, gy) = rt.find("gateway-scroll").expect("gateway scroll geometry");
    rt.pointer_move(gx, gy);
    let mut last_offset = -1.0_f64;
    for _ in 0..80 {
        let offset = rt
            .scroll_offset_f64("gateway-scroll")
            .expect("gateway-scroll offset")
            .1;
        if rt.scroll_at_bottom("gateway-scroll") == Some(true) || (offset - last_offset).abs() < 0.5
        {
            break;
        }
        last_offset = offset;
        rt.wheel(gx, gy, -240.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find(key).is_some(),
        "{key} missing after scrolling gateway-scroll"
    );
}

#[test]
fn gateway_doctor_scroll_reaches_all_checks_and_controls_at_regular_and_narrow_viewports() {
    for viewport in [(920.0, 720.0), (620.0, 720.0)] {
        let root = TempDir::new("gateway-doctor-scroll");
        let mut backend = D5TestBackend::new(&root.0);
        backend.gateway = gateway_status_fixture(running_status(), "stopped");
        backend.gateway_doctor_singbox =
            Ok(long_doctor_report(TransportId::SingBox, SINGBOX_DOCTOR_IDS));
        backend.gateway_doctor_wireguard = Ok(long_doctor_report(
            TransportId::WireGuard,
            WIREGUARD_DOCTOR_IDS,
        ));
        let mut rt = runtime_for(backend, NavRoute::Gateway, viewport, &root.0);
        wait_until(&mut rt, Duration::from_secs(3), |state| {
            state.d5_gateway.doctor(TransportId::SingBox).is_some()
                && state.d5_gateway.doctor(TransportId::WireGuard).is_some()
                && state.connection == crate::bridge::ConnectionState::Connected
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        for box_key in [
            "gateway-wifi-doctor-check-box",
            "gateway-wireguard-doctor-check-box",
        ] {
            let el = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(box_key))
                .unwrap_or_else(|| panic!("{viewport:?} missing {box_key}"));
            assert!(
                !el.clips,
                "{viewport:?} {box_key} must not clip doctor feedback"
            );
            assert_eq!(
                el.scroll_axes,
                [false, false],
                "{viewport:?} {box_key} must not create a nested scroll trap"
            );
        }
        for (card_key, last_check_key) in [
            (
                "gateway-wifi-card",
                "gateway-wifi-doctor-check-migration_and_rollback",
            ),
            (
                "gateway-wireguard-advanced-card",
                "gateway-wireguard-doctor-check-migration_and_rollback",
            ),
        ] {
            let card = key_rect(&rt, card_key);
            let last_check = key_rect(&rt, last_check_key);
            assert!(
                card[1] + card[3] >= last_check[1] + last_check[3] - 0.5,
                "{viewport:?} {card_key} height {} does not include {last_check_key} bottom {}",
                card[1] + card[3],
                last_check[1] + last_check[3]
            );
        }

        let mut required = HashSet::new();
        for id in SINGBOX_DOCTOR_IDS {
            required.insert(format!("gateway-wifi-doctor-check-{id}"));
        }
        for id in WIREGUARD_DOCTOR_IDS {
            required.insert(format!("gateway-wireguard-doctor-check-{id}"));
        }
        for button in [
            "d5-gateway-refresh",
            "d5-gateway-start-singbox",
            "d5-gateway-stop-singbox",
            "d5-gateway-start-wireguard",
            "d5-gateway-stop-wireguard",
        ] {
            required.insert(button.to_string());
        }
        let mut seen = HashSet::new();
        record_visible_keys(&rt, &required, &mut seen);

        let (gx, gy) = rt.find("gateway-scroll").expect("gateway-scroll geometry");
        let max_y = rt
            .scroll_max_f64("gateway-scroll")
            .expect("gateway-scroll max")
            .1;
        assert!(
            max_y > 1.0,
            "{viewport:?} gateway-scroll must include full doctor content"
        );
        rt.pointer_move(gx, gy);
        for _ in 0..120 {
            let offset = rt
                .scroll_offset_f64("gateway-scroll")
                .expect("gateway-scroll offset")
                .1;
            if offset >= max_y - 1.0 || rt.scroll_at_bottom("gateway-scroll") == Some(true) {
                break;
            }
            rt.wheel(gx, gy, -240.0);
            let mut last = offset;
            let mut stable = 0;
            for _ in 0..24 {
                rt.frame(1.0 / 60.0);
                record_visible_keys(&rt, &required, &mut seen);
                let now = rt
                    .scroll_offset_f64("gateway-scroll")
                    .expect("gateway-scroll offset")
                    .1;
                if (now - last).abs() < 0.01 {
                    stable += 1;
                    if stable >= 2 {
                        break;
                    }
                } else {
                    stable = 0;
                }
                last = now;
            }
        }
        let bottom_offset = rt
            .scroll_offset_f64("gateway-scroll")
            .expect("gateway-scroll offset")
            .1;
        assert!(
            bottom_offset >= max_y - 1.0 || rt.scroll_at_bottom("gateway-scroll") == Some(true),
            "{viewport:?} gateway-scroll did not reach bottom: offset={bottom_offset} max={max_y}"
        );
        let missing: Vec<&String> = required.difference(&seen).collect();
        assert!(
            missing.is_empty(),
            "{viewport:?} unreachable Gateway doctor checks/controls: {missing:?}"
        );
        for key in [
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
            "gateway-wireguard-doctor-check-migration_and_rollback",
            "gateway-wireguard-doctor-fallback",
        ] {
            let visible = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.visible)
                .unwrap_or_else(|| panic!("{viewport:?} missing {key} at bottom"));
            assert!(
                visible[2] > 1.0 && visible[3] > 1.0,
                "{viewport:?} {key} is not visible at scroll bottom: {visible:?}"
            );
        }
    }
}

#[test]
fn confirm_modal_buttons_stay_within_regular_and_narrow_viewports() {
    for viewport in [(920.0, 720.0), (640.0, 900.0), (620.0, 720.0)] {
        let root = TempDir::new("confirm-modal-bounds");
        let mut backend = D5TestBackend::new(&root.0);
        backend.gateway = gateway_status_fixture(running_status(), "stopped");
        backend.deny_gateway_start = false;
        let mut rt = runtime_for(backend, NavRoute::Gateway, viewport, &root.0);
        wait_until(&mut rt, Duration::from_secs(3), |state| {
            state.d5_gateway.model().health_label == "stopped"
                && state.connection == crate::bridge::ConnectionState::Connected
                && state.d5_gateway.doctor(TransportId::SingBox).is_some()
                && state.d5_gateway.doctor(TransportId::WireGuard).is_some()
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        scroll_gateway_until_visible(&mut rt, "d5-gateway-start-wireguard");
        rt.click("d5-gateway-start-wireguard");
        rt.frame(1.0 / 60.0);
        assert!(
            rt.find("confirm-modal").is_some(),
            "{viewport:?} modal missing"
        );

        let modal = key_rect(&rt, "confirm-modal");
        let cancel = key_rect(&rt, "confirm-cancel");
        let confirm = key_rect(&rt, "confirm-confirm");
        let within = |rect: [f32; 4]| {
            rect[0] >= -0.01
                && rect[1] >= -0.01
                && rect[0] + rect[2] <= viewport.0 + 0.01
                && rect[1] + rect[3] <= viewport.1 + 0.01
        };
        assert!(
            within(modal),
            "{viewport:?} modal outside viewport: {modal:?}"
        );
        for (name, rect) in [("cancel", cancel), ("confirm", confirm)] {
            assert!(
                within(rect),
                "{viewport:?} {name} outside viewport: {rect:?}"
            );
            assert!(
                rect[0] >= modal[0] - 0.01
                    && rect[0] + rect[2] <= modal[0] + modal[2] + 0.01
                    && rect[1] >= modal[1] - 0.01
                    && rect[1] + rect[3] <= modal[1] + modal[3] + 0.01,
                "{viewport:?} {name} outside modal: {rect:?} modal={modal:?}"
            );
        }
        for key in ["confirm-modal", "confirm-cancel", "confirm-confirm"] {
            let visible = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .expect("modal element")
                .visible;
            assert!(
                visible[2] > 1.0 && visible[3] > 1.0,
                "{viewport:?} {key} clipped: {visible:?}"
            );
        }

        // Cancel must be reachable without confirming.
        rt.click("confirm-cancel");
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.dialog.is_none(),
            "{viewport:?} cancel did not close"
        );
        assert!(
            rt.state.d5_gateway.last_error().is_none()
                && rt.state.d5_gateway.last_control_outcome().is_none(),
            "{viewport:?} cancel must not execute the action"
        );

        // Reopen and confirm: the dangerous action still requires the explicit
        // second step, and the persistent typed outcome proves it executed.
        rt.click("d5-gateway-start-wireguard");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("confirm-modal").is_some());
        rt.click("confirm-confirm");
        wait_until(&mut rt, Duration::from_secs(3), |state| {
            state.d5_gateway.last_control_outcome().is_some()
        });
        assert!(
            rt.state
                .d5_gateway
                .last_control_outcome()
                .unwrap()
                .contains("started")
        );
        assert!(rt.state.dialog.is_none());
    }
}

#[test]
fn d5_gateway_doctor_failure_is_honest_and_points_to_http_fallback() {
    let root = TempDir::new("gateway-doctor-failure");
    let mut backend = D5TestBackend::new(&root.0);
    backend.gateway_doctor_singbox = Ok(test_report(
        TransportId::SingBox,
        GatewayDoctorStatus::Unknown,
        &[(
            "singbox_version_compatibility",
            GatewayDoctorStatus::Unknown,
        )],
    ));
    backend.gateway_doctor_wireguard =
        Err("doctor worker failed: token=SUPER_SECRET_FIXTURE".into());
    let mut rt = runtime_for(backend, NavRoute::Gateway, (920.0, 720.0), &root.0);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state
            .d5_gateway
            .doctor_availability(TransportId::SingBox)
            .contains("未就绪")
            && state
                .d5_gateway
                .doctor_error(TransportId::WireGuard)
                .is_some()
    });
    let rendered = tree(&rt);
    assert!(rendered.contains("gateway-wireguard-doctor-overall"));
    assert!(rendered.contains("doctor overall=UNKNOWN"));
    assert!(rendered.contains("doctor 查询失败（已脱敏）"));
    assert!(rendered.contains("doctor worker failed"));
    assert!(
        !rendered.contains("SUPER_SECRET_FIXTURE"),
        "secret leaked: {rendered}"
    );
    assert!(rendered.contains("回退 HTTP 代理"));
    assert!(!rendered.contains("doctor overall=OK"));
    assert!(!rendered.contains("可用性：doctor overall=OK"));

    // A failure for the ordinary SingBox transport also clears its stale
    // report and never shows ready/OK.
    let root = TempDir::new("gateway-doctor-failure-singbox");
    let mut backend = D5TestBackend::new(&root.0);
    backend.gateway_doctor_singbox = Err("doctor backend offline".into());
    let mut rt = runtime_for(backend, NavRoute::Gateway, (920.0, 720.0), &root.0);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state
            .d5_gateway
            .doctor_error(TransportId::SingBox)
            .is_some()
    });
    assert!(rt.state.d5_gateway.doctor(TransportId::SingBox).is_none());
    let rendered = tree(&rt);
    assert!(rendered.contains("doctor 查询失败/不可用（已脱敏）："));
    assert!(rendered.contains("doctor backend offline"));
    assert!(rendered.contains("不可视为就绪"));
    assert!(rendered.contains("HTTP 代理"));
    assert!(!rendered.contains("doctor overall=OK"));
}

fn setup_fixture_view(viewport: (f32, f32)) {
    let root = TempDir::new("setup");
    let backend = D5TestBackend::new(&root.0);
    let mut rt = runtime_for(backend, NavRoute::Setup, viewport, &root.0);
    // Wait for the setup event itself (CA attached) rather than only the
    // initial snapshot; the explicit show/copy/clear path is exercised below.
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_setup.model().ca_url == "http://192.0.2.10:18090/ca.crt"
    });
    rt.click("d5-ca-show");
    rt.frame(1.0 / 60.0);
    assert!(tree(&rt).contains("BEGIN CERTIFICATE"));
    rt.click("d5-ca-copy");
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .last_event
            .as_str()
            .contains("CA certificate copied")
    );
    rt.click("d5-ca-clear");
    rt.frame(1.0 / 60.0);
    assert!(!tree(&rt).contains("BEGIN CERTIFICATE"));

    // Peer/key administration now lives in the on-demand advanced diagnostics.
    rt.click("nav-advanced");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("d5-peer-card").is_some());
    if viewport.0 < 700.0 {
        let (gx, gy) = rt.find("gateway-scroll").expect("gateway scroll geometry");
        rt.pointer_move(gx, gy);
        rt.wheel(gx, gy, -120.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
    }

    rt.state.d5_peer_name = TextEdit::new("Phone");
    rt.click("d5-peer-add-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_setup.peer_secret_revealed()
    });
    // The one-time delivery is hidden until explicit show; it is not in the
    // status document, diagnostics copy or default tree.
    let hidden_tree = tree(&rt);
    let status = rt.state.status_document(crate::RUNE_REV).to_json();
    let diagnostics = rt.state.diagnostics_copy_text();
    assert!(!hidden_tree.contains("PrivateKey ="));
    assert!(!status.contains("PrivateKey ="));
    assert!(!diagnostics.contains("PrivateKey ="));

    rt.click("d5-peer-show-config");
    rt.frame(1.0 / 60.0);
    let config = rt.state.d5_setup.copy_peer_config().unwrap().to_string();
    let private_line = config
        .lines()
        .find(|line| line.starts_with("PrivateKey"))
        .unwrap()
        .to_string();
    assert!(rt.find("d5-peer-config-text").is_some());
    assert!(tree(&rt).contains(&private_line));
    assert!(
        !rt.state
            .status_document(crate::RUNE_REV)
            .to_json()
            .contains(&private_line)
    );
    rt.click("d5-peer-copy-config");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.last_event.as_str().contains("peer config copied"));
    rt.click("d5-peer-show-qr");
    rt.frame(1.0 / 60.0);
    let qr = rt.state.d5_setup.copy_peer_qr().unwrap().to_string();
    assert!(rt.find("d5-peer-qr-svg").is_some());
    assert!(tree(&rt).contains("<svg"));
    rt.click("d5-peer-copy-qr");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.last_event.as_str().contains("peer QR copied"));
    rt.click("d5-peer-clear");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.d5_setup.peer_secret_revealed());
    let cleared_tree = tree(&rt);
    assert!(!cleared_tree.contains(&private_line));
    assert!(rt.find("d5-peer-config-text").is_none());
    assert!(rt.find("d5-peer-qr-svg").is_none());
    assert!(
        !rt.state
            .status_document(crate::RUNE_REV)
            .to_json()
            .contains(&private_line)
    );
    assert!(!rt.state.diagnostics_copy_text().contains(&private_line));
    let _ = qr;

    // Re-add and verify navigation clears/zeroizes the delivery.
    rt.state.d5_peer_name = TextEdit::new("Tablet");
    rt.click("d5-peer-add-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.d5_setup.peer_secret_revealed()
    });
    rt.click("d5-peer-show-config");
    rt.frame(1.0 / 60.0);
    let config2 = rt.state.d5_setup.copy_peer_config().unwrap().to_string();
    let private_line2 = config2
        .lines()
        .find(|line| line.starts_with("PrivateKey"))
        .unwrap()
        .to_string();
    rt.click("nav-activity");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.d5_setup.peer_secret_revealed());
    assert!(!tree(&rt).contains(&private_line2));
    assert!(
        !rt.state
            .status_document(crate::RUNE_REV)
            .to_json()
            .contains(&private_line2)
    );
}

#[test]
fn d5_setup_headless_regular_and_narrow_explicit_secret_roundtrip_and_cleanup() {
    setup_fixture_view((920.0, 720.0));
    setup_fixture_view((640.0, 900.0));
}

fn real_config_for(route: NavRoute, data_dir: PathBuf) -> AppConfig {
    AppConfig {
        bridge: BridgeConfig::default()
            .with_heartbeat_ms(0)
            .with_refresh_delay_ms(5)
            .with_reconnect_delay_ms(5)
            .with_traffic_rows(8),
        data_dir,
        proxy_port: 0,
        transparent_port: 0,
        web_port: 0,
        ca_port: 0,
        bind_lan: false,
        auto_exit_ms: None,
        status_file: None,
        initial_route: route,
        traffic_page_limit: 8,
    }
}

#[test]
fn d5_real_engine_backend_headless_devices_setup_gateway_roundtrip() {
    use proxybot_core::{Confidence, DeviceResolution, IdentitySource};
    use proxybot_engine::{Engine, ObservedPeer, PeerObservation};

    let root = TempDir::new("real-engine");
    let db = root.0.join("history.sqlite");
    let engine = Engine::open(&db).expect("open real seed engine");
    let observation = PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::WireGuardPeer,
        confidence: Confidence::Confirmed,
        peer: ObservedPeer::WireGuardPeer {
            transport_peer_id: "confirmed-peer-public-key".into(),
            tunnel_addr: "10.7.0.2".parse().unwrap(),
            display_name: Some("Phone".into()),
        },
        network: "en0/home".into(),
        generation: 1,
        instance_id: "gw-real-fixture".into(),
    };
    let seeded = match engine
        .device_registry()
        .observe_observation(&observation, 1_000)
        .expect("observe verified device")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected active seeded device, got {other:?}"),
    };
    let device_id = seeded.device_id;
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);

    let state = AppState::new(real_config_for(NavRoute::Devices, root.0.clone()));
    let mut rt =
        RuneUi::build_app_with_state(state).headless_runtime((920.0, 720.0), Env::new(false, 1.0));

    // Real Engine query through EngineBridge: seeded device appears with its
    // real evidence and can be selected for detail.
    wait_until(&mut rt, Duration::from_secs(8), |state| {
        state.connection == crate::bridge::ConnectionState::Connected
            && state
                .d5_devices
                .rows()
                .iter()
                .any(|row| row.id == device_id)
    });
    assert!(tree(&rt).contains("d5-device-row-0"));
    rt.click("d5-device-row-0");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .d5_devices
            .detail()
            .is_some_and(|detail| detail.device_id == device_id)
    });
    assert_eq!(
        rt.state.d5_devices.detail().unwrap().identity_source,
        "wireguard_peer"
    );
    assert_eq!(
        rt.state.d5_devices.detail().unwrap().confidence,
        "confirmed"
    );
    rt.state.d5_device_rename = TextEdit::new("Phone renamed");
    rt.state.d5_device_notes = TextEdit::new("real backend notes");
    rt.click("d5-device-rename-button");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .d5_devices
            .detail()
            .is_some_and(|detail| detail.display_name == "Phone renamed")
    });
    assert!(
        rt.state
            .d5_devices
            .detail()
            .unwrap()
            .notes
            .contains("real backend notes")
    );

    // Revoke through the shared danger confirmation and real Engine command.
    rt.click("d5-device-revoke-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .d5_devices
            .detail()
            .is_some_and(|detail| detail.status == DeviceStatus::Revoked)
    });
    assert!(
        rt.state
            .d5_devices
            .detail()
            .unwrap()
            .revoked_at_ms
            .is_some()
    );
    assert_eq!(rt.state.d5_devices.rows()[0].display_name, "Phone renamed");

    // Explicit delete removes the registry row from the real store.
    rt.click("d5-device-delete-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .d5_devices
            .rows()
            .iter()
            .all(|row| row.id != device_id)
    });

    // Real Setup query returns engine setup metadata and the generated CA.
    rt.click("nav-settings");
    let data_dir_text = root.0.display().to_string();
    wait_until(&mut rt, Duration::from_secs(8), |state| {
        state.d5_setup.model().data_dir == data_dir_text && state.d5_setup.last_error().is_none()
    });
    assert!(rt.state.d5_setup.model().data_dir == data_dir_text);
    rt.click("d5-ca-show");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("d5-ca-pem").is_some());
    assert!(tree(&rt).contains("BEGIN CERTIFICATE"));
    rt.click("d5-ca-clear");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("d5-ca-pem").is_none());

    // Peer administration lives in advanced diagnostics now.
    rt.click("nav-advanced");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    // Real GatewayPeerAdmin Add produces one-time PeerDelivery through the
    // dedicated bridge channel; the secret stays hidden until explicit show.
    rt.state.d5_peer_name = TextEdit::new("Real Phone");
    rt.click("d5-peer-add-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(8), |state| {
        state.d5_setup.peers().len() == 1 && state.d5_setup.peer_secret_revealed()
    });
    assert_eq!(rt.state.d5_setup.peers()[0].name, "Real Phone");
    assert_eq!(rt.state.d5_setup.peers()[0].status, PeerStatus::Active);
    let hidden_tree = tree(&rt);
    let status = rt.state.status_document(crate::RUNE_REV).to_json();
    let diagnostics = rt.state.diagnostics_copy_text();
    assert!(!hidden_tree.contains("PrivateKey"));
    assert!(!status.contains("PrivateKey"));
    assert!(!diagnostics.contains("PrivateKey"));
    rt.click("d5-peer-show-config");
    rt.frame(1.0 / 60.0);
    let config = rt.state.d5_setup.copy_peer_config().unwrap().to_string();
    assert!(config.contains("PrivateKey"));
    assert!(rt.find("d5-peer-config-text").is_some());
    // Leaving the route drops and zeroizes the one-time delivery.
    rt.click("nav-activity");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.d5_setup.peer_secret_revealed());
    assert!(rt.state.d5_setup.copy_peer_config().is_none());
    assert!(!tree(&rt).contains("PrivateKey"));

    // Real Gateway status query. This test runs from a development cargo target
    // without a packaged Resources runtime (manifest/sidecar/sing-box): only in
    // that development case start must surface the typed "installation
    // incomplete" error and never fabricate running state. Built-in runtime
    // resolution/integrity is covered by bundled_runtime.rs and by the real
    // packaged arm64 App evidence.
    rt.click("nav-advanced");
    wait_until(&mut rt, Duration::from_secs(8), |state| {
        state.connection == crate::bridge::ConnectionState::Connected
            && state.d5_gateway.model().health_label != "unknown"
            && state.d5_gateway.last_error().is_none()
    });
    // Route changes paint a one-frame input shell first; let the follow-up frame
    // build and settle the full Gateway body before scrolling to its controls.
    rt.frame(1.0 / 60.0);
    let bundled_runtime_available = crate::bundled_runtime::RuntimeLocation::from_executable(
        &std::env::current_exe().expect("current exe"),
    )
    .map(|location| location.manifest_path.is_file())
    .unwrap_or(false);
    if !bundled_runtime_available && cfg!(target_os = "macos") {
        scroll_gateway_until_visible(&mut rt, "d5-gateway-start-wireguard");
        rt.click("d5-gateway-start-wireguard");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("confirm-modal").is_some());
        rt.click("confirm-confirm");
        wait_until(&mut rt, Duration::from_secs(8), |state| {
            gateway_control_error(state)
                .is_some_and(|error| error.contains("安装不完整，需要修复安装"))
        });
        let error = gateway_control_error(&rt.state).expect("gateway control error");
        assert!(
            error.contains("安装不完整，需要修复安装"),
            "unexpected gateway control error: {error}"
        );
        assert!(
            !error.contains("PROXYBOT_GATEWAY_HOST_PROGRAM") && !error.contains("PROXYBOT_SINGBOX"),
            "ordinary path must not point at external program variables: {error}"
        );
        assert!(
            error.contains("bundled-runtime.manifest.json"),
            "development error must name the missing packaged runtime manifest: {error}"
        );
        assert_ne!(rt.state.d5_gateway.model().health, GatewayHealth::Running);
        assert!(rt.state.d5_gateway.last_control_outcome().is_none());
    }
}
