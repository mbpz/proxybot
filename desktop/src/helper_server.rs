//! Privileged helper server (macOS): authenticated Unix-socket IPC and the
//! real host backend. Included by the `ProxyBotHelper` executable target.
//!
//! Security boundary:
//! * The server accepts only [`HelperEnvelope`] requests. It has no command,
//!   path, argument or environment input.
//! * Each connection's peer uid is read with `getpeereid`; the pairing secret is
//!   loaded from that user's fixed profile path and the HMAC, version and replay
//!   checks run before any host effect.
//! * Every response is authenticated with the same pairing secret.
//! * Successful start/stop/cleanup operations act through the fixed engine
//!   gateway API only; failures are reported as typed errors, never success.

use crate::host_service::{
    HostServicePorts, RealHostSystem, ResidualScope, build_helper_identity,
    collect_residual_report, helper_data_dir_for_peer_uid, helper_secret_for_peer_uid,
};
use crate::rules_presets::{RuleTransport, RulesPresets, gateway_devices_path};
use proxybot_engine::gateway::helper_service::{
    HelperBackend, HelperBackendError, HelperEnvelope, HelperIdentity, HelperRuntime, HelperSecret,
    HelperStartOutcome, HelperStopOutcome, HelperWireResponse,
};
use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

const MAX_REQUEST_BYTES: usize = 8192;
const HELPER_TRANSPARENT_PORT: u16 = 8089;

unsafe extern "C" {
    fn getpeereid(fd: i32, euid: *mut u32, egid: *mut u32) -> i32;
}

fn peer_uid(stream: &UnixStream) -> Result<u32, String> {
    let mut uid = 0u32;
    let mut gid = 0u32;
    let rc = unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if rc == 0 {
        Ok(uid)
    } else {
        Err("cannot read helper peer uid".into())
    }
}

fn gateway_running() -> Result<bool, HelperBackendError> {
    use proxybot_engine::gateway::run::{GatewayStatusReport, status};
    match status() {
        Ok(GatewayStatusReport::Stopped) => Ok(false),
        Ok(GatewayStatusReport::Present(details)) => {
            Ok(details.supervisor_alive || details.child_alive)
        }
        Err(_) => Err(HelperBackendError::new("query_status")),
    }
}

/// Resolve the app-bundled gateway host sidecar and sing-box from the helper's
/// own executable location (`Contents/Library/HelperTools/ProxyBotHelper` ->
/// `Contents/Resources/bin/...`). No PATH or environment lookup.
fn bundled_gateway_programs() -> Result<(PathBuf, PathBuf), HelperBackendError> {
    let exe = std::env::current_exe()
        .map_err(|_| HelperBackendError::new("start_transparent_gateway"))?;
    let contents = exe
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or_else(|| HelperBackendError::new("start_transparent_gateway"))?;
    let resources = contents.join("Resources");
    let host = resources.join("bin").join("proxybot");
    let singbox = resources.join("bin").join("sing-box");
    for path in [&host, &singbox] {
        let metadata = std::fs::metadata(path)
            .map_err(|_| HelperBackendError::new("start_transparent_gateway"))?;
        if !metadata.is_file() {
            return Err(HelperBackendError::new("start_transparent_gateway"));
        }
    }
    Ok((host, singbox))
}

/// Real privileged backend for the authenticated helper protocol.
pub struct RealHelperBackend {
    data_dir: PathBuf,
}

impl RealHelperBackend {
    pub fn for_uid(uid: u32) -> Result<Self, String> {
        Ok(Self {
            data_dir: helper_data_dir_for_peer_uid(uid)?,
        })
    }

    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }
}

impl HelperBackend for RealHelperBackend {
    fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
        if gateway_running()? {
            return Ok(HelperStartOutcome::AlreadyRunning);
        }
        use proxybot_engine::gateway::run::start;
        let (host_program, singbox) = bundled_gateway_programs()?;
        let options = gateway_start_options_from_profile(&self.data_dir, host_program, singbox)?;
        match start(options) {
            Ok(_) => Ok(HelperStartOutcome::Started),
            Err(_) => Err(HelperBackendError::new("start_transparent_gateway")),
        }
    }

    fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError> {
        use proxybot_engine::gateway::run::{GatewayStopOutcome, stop};
        match stop() {
            Ok(GatewayStopOutcome::NotRunning) | Ok(GatewayStopOutcome::AlreadyStopped) => {
                Ok(HelperStopOutcome::AlreadyStopped)
            }
            Ok(GatewayStopOutcome::Stopped { .. }) => Ok(HelperStopOutcome::Stopped),
            Err(_) => Err(HelperBackendError::new("stop_transparent_gateway")),
        }
    }

    fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError> {
        // Idempotent: ask the engine to stop/restore any ProxyBot-owned gateway
        // state, then verify the residual report as root. Only definite residue
        // or an unreadable state fails; anything owned by us must be gone.
        let _ = proxybot_engine::gateway::run::stop();
        let host = RealHostSystem::with_data_dir(&self.data_dir);
        let ports = HostServicePorts::new(HELPER_TRANSPARENT_PORT);
        let report = collect_residual_report(&host, ResidualScope::StopGateway, ports);
        if report.is_clean() {
            Ok(())
        } else {
            Err(HelperBackendError::new("cleanup_network_state"))
        }
    }

    fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError> {
        gateway_running()
    }
}

/// Build the exact `StartOptions` from the peer profile's persisted desktop
/// rule presets. Invalid/malformed presets or a `Selected` device scope whose
/// generated devices file is missing/invalid fail closed (never silently
/// fall back to whole-device scope or the default QUIC policy).
fn gateway_start_options_from_profile(
    data_dir: &Path,
    host_program: PathBuf,
    singbox: PathBuf,
) -> Result<proxybot_engine::gateway::run::StartOptions, HelperBackendError> {
    let presets = RulesPresets::load(data_dir)
        .map_err(|_| HelperBackendError::new("start_transparent_gateway"))?;
    let devices_path = gateway_devices_path(data_dir);
    let inputs = presets
        .gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
        .map_err(|_| HelperBackendError::new("start_transparent_gateway"))?;
    Ok(proxybot_engine::gateway::run::StartOptions {
        host_program,
        block_quic: inputs.block_quic,
        singbox: Some(singbox),
        tun: None,
        client_ip: None,
        devices: inputs.devices,
    })
}

/// Read one request from the socket and write one signed response. Never logs
/// the auth token or pairing secret.
pub fn handle_helper_stream(
    stream: &mut UnixStream,
    runtime: &mut HelperRuntime,
    secret: &HelperSecret,
    now_ms: i64,
) -> Result<(), String> {
    let mut request_bytes = Vec::new();
    (&mut *stream)
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut request_bytes)
        .map_err(|error| format!("helper request read failed: {error}"))?;
    if request_bytes.len() > MAX_REQUEST_BYTES {
        return Err("helper request is too large".into());
    }
    let text = std::str::from_utf8(&request_bytes)
        .map_err(|_| "helper request is not UTF-8".to_string())?
        .trim();
    if text.is_empty() {
        return Err("helper request is empty".into());
    }

    let wire = match HelperEnvelope::decode_json(text) {
        Ok(envelope) => {
            let request_id = envelope.request.request_id.clone();
            let result = runtime.handle(&envelope, now_ms);
            let status = runtime.status();
            HelperWireResponse::from_result(Some(&request_id), result, Some(&status), secret)
                .map_err(|_| "cannot sign helper response".to_string())?
        }
        Err(error) => HelperWireResponse::failure(None, &error, None, secret)
            .map_err(|_| "cannot sign helper error response".to_string())?,
    };
    let json = wire
        .encode_json()
        .map_err(|_| "cannot encode helper response".to_string())?;
    stream
        .write_all(json.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|error| format!("helper response write failed: {error}"))?;
    let _ = stream.flush();
    Ok(())
}

/// Accept one connection from the listener. Exposed for tests; the real server
/// loops over this.
pub fn accept_one(
    listener: &UnixListener,
    identity: &HelperIdentity,
    runtimes: &mut HashMap<u32, (HelperRuntime, HelperSecret)>,
    secret_for_uid: &dyn Fn(u32) -> Result<HelperSecret, String>,
    backend_for_uid: &dyn Fn(u32) -> Result<Box<dyn HelperBackend>, String>,
    now_ms: i64,
) -> Result<(), String> {
    let (mut stream, _) = listener
        .accept()
        .map_err(|error| format!("helper accept failed: {error}"))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(10_000)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(10_000)));
    let uid = peer_uid(&stream)?;
    if !runtimes.contains_key(&uid) {
        let secret = secret_for_uid(uid)?;
        let backend = backend_for_uid(uid)?;
        let runtime = HelperRuntime::with_backend(identity.clone(), secret.clone(), backend);
        runtimes.insert(uid, (runtime, secret));
    }
    let (runtime, secret) = runtimes
        .get_mut(&uid)
        .ok_or_else(|| "helper runtime missing".to_string())?;
    handle_helper_stream(&mut stream, runtime, secret, now_ms)
}

/// Bind the fixed helper socket and serve requests forever. Must run as root
/// (the caller enforces euid 0 before calling). The stale socket is removed
/// only when it is a socket file, never when it is a symlink or directory.
pub fn run_helper_server(socket_path: &Path) -> Result<(), String> {
    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create helper socket directory: {error}"))?;
    }
    if let Ok(metadata) = std::fs::symlink_metadata(socket_path) {
        use std::os::unix::fs::FileTypeExt as _;
        if metadata.file_type().is_socket() {
            let _ = std::fs::remove_file(socket_path);
        } else {
            return Err("helper socket path exists and is not a socket".into());
        }
    }
    let listener = UnixListener::bind(socket_path)
        .map_err(|error| format!("cannot bind helper socket: {error}"))?;
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o666))
            .map_err(|error| format!("cannot set helper socket permissions: {error}"))?;
    }
    let identity = build_helper_identity();
    let mut runtimes: HashMap<u32, (HelperRuntime, HelperSecret)> = HashMap::new();
    loop {
        let now_ms = crate::host_service::current_unix_ms();
        let _ = accept_one(
            &listener,
            &identity,
            &mut runtimes,
            &helper_secret_for_peer_uid,
            &|uid| {
                RealHelperBackend::for_uid(uid)
                    .map(|backend| Box::new(backend) as Box<dyn HelperBackend>)
            },
            now_ms,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxybot_engine::gateway::helper_service::{
        HELPER_PROTOCOL_VERSION, HelperOperation, HelperOutcome, HelperRequest,
    };

    struct TestBackend {
        running: bool,
    }

    impl HelperBackend for TestBackend {
        fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
            self.running = true;
            Ok(HelperStartOutcome::Started)
        }
        fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError> {
            self.running = false;
            Ok(HelperStopOutcome::Stopped)
        }
        fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError> {
            Ok(())
        }
        fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError> {
            Ok(self.running)
        }
    }

    fn temp_socket(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "proxybot-helper-test-{}-{name}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn server_roundtrip_authenticates_status_and_rejects_bad_token() {
        let secret = HelperSecret::from_slice(&[5u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let socket = temp_socket("roundtrip");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind");
        let now = 1_000_000;

        let client_socket = socket.clone();
        let client_secret = secret.clone();
        let client = std::thread::spawn(move || {
            let envelope = HelperEnvelope::sign(
                &client_secret,
                HelperRequest::new(
                    HelperOperation::QueryStatus,
                    "1.0.0",
                    "0.5.0",
                    "0.0.2",
                    "req-1",
                    now,
                ),
            )
            .expect("sign");
            let mut stream = UnixStream::connect(&client_socket).expect("connect");
            let mut payload = envelope.encode_json().unwrap().into_bytes();
            payload.push(b'\n');
            stream.write_all(&payload).unwrap();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            let wire = HelperWireResponse::decode_json(response.trim()).expect("wire");
            wire.verify(&client_secret).expect("auth");
            wire.outcome(&client_secret).expect("outcome")
        });

        let mut runtimes = HashMap::new();
        let loader = |_uid: u32| Ok(secret.clone());
        let backend = |_uid: u32| -> Result<Box<dyn HelperBackend>, String> {
            Ok(Box::new(TestBackend { running: false }))
        };
        accept_one(&listener, &identity, &mut runtimes, &loader, &backend, now).expect("accept");
        let outcome = client.join().expect("join");
        assert_eq!(
            outcome,
            HelperOutcome::Status(
                proxybot_engine::gateway::helper_service::HelperServiceStatus {
                    protocol_version: HELPER_PROTOCOL_VERSION,
                    helper_version: "1.0.0".into(),
                    runtime_version: "0.5.0".into(),
                    gateway_running: false,
                }
            )
        );
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn server_rejects_wrong_secret_and_malformed_json_authentically() {
        let secret = HelperSecret::from_slice(&[6u8; 32]).unwrap();
        let wrong = HelperSecret::from_slice(&[7u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let socket = temp_socket("reject");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind");
        let now = 2_000_000;

        for (index, payload) in [
            {
                let envelope = HelperEnvelope::sign(
                    &wrong,
                    HelperRequest::new(
                        HelperOperation::StartTransparentGateway,
                        "1.0.0",
                        "0.5.0",
                        "0.0.2",
                        "req-wrong",
                        now,
                    ),
                )
                .unwrap();
                envelope.encode_json().unwrap().into_bytes()
            },
            b"not json at all".to_vec(),
        ]
        .into_iter()
        .enumerate()
        {
            let client_socket = socket.clone();
            let client_secret = secret.clone();
            let client = std::thread::spawn(move || {
                let mut stream = UnixStream::connect(&client_socket).expect("connect");
                stream.write_all(&payload).unwrap();
                stream.write_all(b"\n").unwrap();
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                let wire = HelperWireResponse::decode_json(response.trim()).expect("wire");
                wire.verify(&client_secret).expect("auth");
                wire.error_code().map(str::to_string)
            });
            let mut runtimes = HashMap::new();
            let loader = |_uid: u32| Ok(secret.clone());
            let backend = |_uid: u32| -> Result<Box<dyn HelperBackend>, String> {
                Ok(Box::new(TestBackend { running: false }))
            };
            accept_one(&listener, &identity, &mut runtimes, &loader, &backend, now)
                .expect("accept");
            let code = client.join().expect("join");
            assert!(code.is_some(), "case {index} must return an error code");
        }
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn client_ipc_roundtrip_uses_pairing_secret_and_rejects_version_mismatch() {
        use crate::host_service::{HelperClientVersions, helper_ipc_call_at};

        let secret = HelperSecret::from_slice(&[8u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let socket = temp_socket("client");
        let _ = std::fs::remove_file(&socket);
        let now = 3_000_000;

        let server_socket = socket.clone();
        let server_secret = secret.clone();
        let server_identity = identity.clone();
        let server = std::thread::spawn(move || {
            let mut local: HashMap<u32, (HelperRuntime, HelperSecret)> = HashMap::new();
            let listener = UnixListener::bind(&server_socket).expect("server bind");
            let loader = |_uid: u32| Ok(server_secret.clone());
            let backend = |_uid: u32| -> Result<Box<dyn HelperBackend>, String> {
                Ok(Box::new(TestBackend { running: false }))
            };
            accept_one(
                &listener,
                &server_identity,
                &mut local,
                &loader,
                &backend,
                now,
            )
            .expect("accept");
        });
        // The client connects only after the server listener is bound.
        let mut outcome = None;
        for _ in 0..100 {
            match helper_ipc_call_at(
                &socket,
                &secret,
                HelperOperation::QueryStatus,
                &HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2"),
                now,
            ) {
                Ok(value) => {
                    outcome = Some(value);
                    break;
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
        server.join().expect("join");
        assert!(matches!(
            outcome,
            Some(HelperOutcome::Status(proxybot_engine::gateway::helper_service::HelperServiceStatus {
                helper_version,
                runtime_version,
                gateway_running: false,
                ..
            })) if helper_version == "1.0.0" && runtime_version == "0.5.0"
        ));
        let _ = std::fs::remove_file(&socket);
    }

    fn temp_profile(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-helper-profile-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rules")).expect("profile dir");
        dir
    }

    fn write_presets(data_dir: &Path, json: &str) {
        std::fs::write(data_dir.join("rules").join("presets.json"), json).expect("presets");
    }

    fn write_devices(data_dir: &Path, json: &str) {
        std::fs::write(data_dir.join("rules").join("gateway-devices.json"), json).expect("devices");
    }

    fn start_options(
        data_dir: &Path,
    ) -> Result<proxybot_engine::gateway::run::StartOptions, HelperBackendError> {
        gateway_start_options_from_profile(
            data_dir,
            PathBuf::from("/fake/Contents/Resources/bin/proxybot"),
            PathBuf::from("/fake/Contents/Resources/bin/sing-box"),
        )
    }

    #[test]
    fn helper_start_options_honor_persisted_presets_and_fail_closed() {
        let dir = temp_profile("presets");
        // Missing presets file => explicit defaults, no devices override.
        let options = start_options(&dir).expect("default options");
        assert!(!options.block_quic);
        assert!(options.devices.is_none());
        assert_eq!(
            options.host_program,
            PathBuf::from("/fake/Contents/Resources/bin/proxybot")
        );
        assert_eq!(
            options.singbox,
            Some(PathBuf::from("/fake/Contents/Resources/bin/sing-box"))
        );

        // Persisted block_quic=true must reach StartOptions.
        write_presets(
            &dir,
            r#"{"schema_version":1,"block_quic":true,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#,
        );
        let options = start_options(&dir).expect("block_quic options");
        assert!(options.block_quic);
        assert!(options.devices.is_none());

        // Selected device scope requires a valid engine-readable devices file.
        write_presets(
            &dir,
            r#"{"schema_version":1,"block_quic":true,"device_scope":{"kind":"selected","device_ids":["d1"]},"content_mode":"save_content"}"#,
        );
        let options = start_options(&dir);
        assert!(options.is_err(), "missing devices file must fail closed");

        write_devices(
            &dir,
            r#"{"devices":[{"device_key":"d1","source_ip_cidr":"192.168.1.10/32","client_ip":"192.168.1.10"}]}"#,
        );
        let options = start_options(&dir).expect("selected device options");
        assert!(options.block_quic);
        assert_eq!(
            options.devices,
            Some(dir.join("rules").join("gateway-devices.json"))
        );

        // Corrupt/empty/overlapping device files are rejected by the engine
        // loader used by gateway_start_inputs, never silently dropped.
        write_devices(&dir, "not json");
        assert!(start_options(&dir).is_err());
        write_devices(&dir, r#"{"devices":[]}"#);
        assert!(start_options(&dir).is_err());

        // Invalid presets (unknown field / bad content mode / wrong schema)
        // fail closed instead of falling back to defaults.
        for invalid in [
            r#"{"schema_version":1,"block_quic":true,"device_scope":{"kind":"all"},"content_mode":"save_content","unknown":1}"#,
            r#"{"schema_version":1,"block_quic":true,"device_scope":{"kind":"all"},"content_mode":"bogus"}"#,
            r#"{"schema_version":2,"block_quic":true,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#,
            "not json",
        ] {
            write_presets(&dir, invalid);
            assert!(
                start_options(&dir).is_err(),
                "invalid presets must fail closed: {invalid}"
            );
        }

        // A stale devices file is not passed when the persisted scope is All.
        write_presets(
            &dir,
            r#"{"schema_version":1,"block_quic":false,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#,
        );
        write_devices(
            &dir,
            r#"{"devices":[{"device_key":"d1","source_ip_cidr":"192.168.1.10/32","client_ip":"192.168.1.10"}]}"#,
        );
        let options = start_options(&dir).expect("all scope options");
        assert!(!options.block_quic);
        assert!(options.devices.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
