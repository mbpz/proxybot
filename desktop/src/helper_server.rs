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

use crate::helper_snapshot::{HelperSnapshotGuard, helper_state_dir_default};
use crate::host_service::{
    HostServicePorts, RealHostSystem, ResidualScope, build_helper_identity,
    collect_residual_report, helper_data_dir_for_peer_uid, helper_secret_for_peer_uid,
};
use proxybot_engine::gateway::helper_service::{
    HelperBackend, HelperBackendError, HelperEnvelope, HelperIdentity, HelperRuntime, HelperSecret,
    HelperStartOutcome, HelperStopOutcome, HelperWireResponse,
};
use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_REQUEST_BYTES: usize = 8192;
const HELPER_TRANSPARENT_PORT: u16 = 8089;
const DEFAULT_WORKER_COUNT: usize = 4;
const DEFAULT_QUEUE_CAPACITY: usize = 16;
const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_CONNECTION_DEADLINE: Duration = Duration::from_secs(5);
const DEFAULT_ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(2);

/// Bundle identifier of the desktop app allowed to drive the root helper.
pub const DESKTOP_BUNDLE_ID: &str = "com.proxybot.desktop";
/// Acceptable signing identifiers of the helper itself. `ProxyBotHelper` is
/// the identifier codesign assigns to the nested standalone Mach-O helper.
pub const HELPER_SIGNING_IDENTIFIERS: [&str; 2] = ["com.proxybot.desktop.helper", "ProxyBotHelper"];

unsafe extern "C" {
    fn getpeereid(fd: i32, euid: *mut u32, egid: *mut u32) -> i32;
    fn getsockopt(
        fd: i32,
        level: i32,
        name: i32,
        value: *mut std::ffi::c_void,
        length: *mut u32,
    ) -> i32;
}

/// Kernel-attested identity of the process on the other end of the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCredentials {
    pub uid: u32,
    pub pid: i32,
}

/// Decides whether a connecting process may use the root helper. The real
/// implementation validates the peer's macOS code signature; tests inject a
/// fake. Authorization runs before the pairing key is loaded, before a runtime
/// is created and before any backend is constructed.
pub trait PeerAuthorizer: Send + Sync {
    fn authorize(&self, peer: PeerCredentials) -> Result<(), String>;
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

fn peer_pid(stream: &UnixStream) -> Result<i32, String> {
    // Darwin: SOL_LOCAL = 0, LOCAL_PEERPID = 0x002.
    const SOL_LOCAL: i32 = 0;
    const LOCAL_PEERPID: i32 = 0x002;
    let mut pid: i32 = 0;
    let mut length = std::mem::size_of::<i32>() as u32;
    let rc = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            SOL_LOCAL,
            LOCAL_PEERPID,
            (&mut pid as *mut i32).cast(),
            &mut length,
        )
    };
    if rc == 0 && length == std::mem::size_of::<i32>() as u32 && pid > 0 {
        Ok(pid)
    } else {
        Err("cannot read helper peer pid".into())
    }
}

fn peer_credentials(stream: &UnixStream) -> Result<PeerCredentials, String> {
    Ok(PeerCredentials {
        uid: peer_uid(stream)?,
        pid: peer_pid(stream)?,
    })
}

// ---------------------------------------------------------------------------
// macOS code-signature authorization (Security.framework)
// ---------------------------------------------------------------------------

const SEC_CS_ADHOC: u32 = 0x0002;
const SEC_CS_LINKER_SIGNED: u32 = 0x20000;
const SEC_CS_SIGNING_INFORMATION: u32 = 1 << 1;
const CF_NUMBER_SINT32_TYPE: i32 = 3;
const CF_NUMBER_SINT64_TYPE: i32 = 4;
const CF_STRING_ENCODING_UTF8: u32 = 0x08000100;

#[repr(C)]
struct CFDictionaryKeyCallBacks {
    _private: [usize; 6],
}

#[repr(C)]
struct CFDictionaryValueCallBacks {
    _private: [usize; 4],
}

type CFTypeRef = *const std::ffi::c_void;
type CFStringRef = *const std::ffi::c_void;
type CFDictionaryRef = *const std::ffi::c_void;
type CFNumberRef = *const std::ffi::c_void;
type SecCodeRef = *const std::ffi::c_void;
type SecRequirementRef = *const std::ffi::c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: isize,
        key_callbacks: *const CFDictionaryKeyCallBacks,
        value_callbacks: *const CFDictionaryValueCallBacks,
    ) -> CFDictionaryRef;
    fn CFNumberCreate(
        allocator: CFTypeRef,
        number_type: i32,
        value_ptr: *const std::ffi::c_void,
    ) -> CFNumberRef;
    fn CFStringCreateWithCString(
        allocator: CFTypeRef,
        c_str: *const std::ffi::c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut std::ffi::c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(
        number: CFNumberRef,
        number_type: i32,
        value_ptr: *mut std::ffi::c_void,
    ) -> u8;
    fn CFDictionaryGetValue(
        dictionary: CFDictionaryRef,
        key: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecGuestAttributePid: CFStringRef;
    static kSecCodeInfoIdentifier: CFStringRef;
    static kSecCodeInfoTeamIdentifier: CFStringRef;
    static kSecCodeInfoFlags: CFStringRef;
    fn SecCodeCopySelf(flags: u32, code: *mut SecCodeRef) -> i32;
    fn SecCodeCopyGuestWithAttributes(
        host: SecCodeRef,
        attributes: CFDictionaryRef,
        flags: u32,
        guest: *mut SecCodeRef,
    ) -> i32;
    fn SecCodeCheckValidity(code: SecCodeRef, flags: u32, requirement: SecRequirementRef) -> i32;
    fn SecCodeCopySigningInformation(
        code: SecCodeRef,
        flags: u32,
        information: *mut CFDictionaryRef,
    ) -> i32;
    fn SecRequirementCreateWithString(
        text: CFStringRef,
        flags: u32,
        requirement: *mut SecRequirementRef,
    ) -> i32;
}

struct CfOwned(CFTypeRef);

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

/// Signing attributes extracted from a SecCode. Kept separate from the FFI
/// calls so the accept/reject policy is testable without real signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CodeIdentity {
    identifier: String,
    team_id: Option<String>,
    flags: u32,
}

fn is_developer_id_identity(identity: &CodeIdentity) -> bool {
    identity.flags & (SEC_CS_ADHOC | SEC_CS_LINKER_SIGNED) == 0
}

fn helper_signing_team(identity: &CodeIdentity) -> Result<&str, String> {
    if !HELPER_SIGNING_IDENTIFIERS.contains(&identity.identifier.as_str()) {
        return Err("helper signing identifier is not recognized".into());
    }
    if !is_developer_id_identity(identity) {
        return Err("helper is not Developer ID signed".into());
    }
    let team = identity
        .team_id
        .as_deref()
        .ok_or_else(|| "helper has no signing team".to_string())?;
    if team.is_empty() || !team.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err("helper signing team is invalid".into());
    }
    Ok(team)
}

/// Pure authorization policy: the helper itself must be Developer ID signed
/// with a known identifier and team; the peer must be the desktop bundle,
/// Developer ID signed by the exact same team. Ad-hoc, linker-signed, unsigned
/// and missing-team identities fail closed. (The FFI path additionally checks
/// Apple's anchor through SecRequirement before trusting these attributes.)
fn authorize_code_identity(helper: &CodeIdentity, peer: &CodeIdentity) -> Result<(), String> {
    let team = helper_signing_team(helper)?;
    if peer.identifier != DESKTOP_BUNDLE_ID {
        return Err("helper peer bundle identifier is not authorized".into());
    }
    if !is_developer_id_identity(peer) {
        return Err("helper peer is not Developer ID signed".into());
    }
    match peer.team_id.as_deref() {
        Some(peer_team) if peer_team == team => Ok(()),
        _ => Err("helper peer signing team does not match".into()),
    }
}

unsafe fn cf_string(value: &str) -> Result<CfOwned, String> {
    let c_string =
        std::ffi::CString::new(value).map_err(|_| "invalid code requirement".to_string())?;
    let pointer = unsafe {
        CFStringCreateWithCString(std::ptr::null(), c_string.as_ptr(), CF_STRING_ENCODING_UTF8)
    };
    if pointer.is_null() {
        Err("cannot create code requirement".into())
    } else {
        Ok(CfOwned(pointer))
    }
}

unsafe fn cf_string_value(value: CFStringRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let mut buffer = [0 as std::ffi::c_char; 512];
    let ok = unsafe {
        CFStringGetCString(
            value,
            buffer.as_mut_ptr(),
            buffer.len() as isize,
            CF_STRING_ENCODING_UTF8,
        )
    };
    if ok == 0 {
        return None;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) };
    text.to_str().ok().map(str::to_string)
}

unsafe fn dictionary_string(dictionary: CFDictionaryRef, key: CFStringRef) -> Option<String> {
    let value = unsafe { CFDictionaryGetValue(dictionary, key) };
    if value.is_null() {
        return None;
    }
    if unsafe { CFGetTypeID(value) } != unsafe { CFStringGetTypeID() } {
        return None;
    }
    unsafe { cf_string_value(value) }
}

unsafe fn dictionary_u32(dictionary: CFDictionaryRef, key: CFStringRef) -> Option<u32> {
    let value = unsafe { CFDictionaryGetValue(dictionary, key) };
    if value.is_null() {
        return None;
    }
    if unsafe { CFGetTypeID(value) } != unsafe { CFNumberGetTypeID() } {
        return None;
    }
    let mut flags: i64 = 0;
    let ok = unsafe {
        CFNumberGetValue(
            value,
            CF_NUMBER_SINT64_TYPE,
            (&mut flags as *mut i64).cast(),
        )
    };
    if ok == 0 || flags < 0 || flags > u32::MAX as i64 {
        return None;
    }
    Some(flags as u32)
}

unsafe fn signing_identity(code: SecCodeRef) -> Result<CodeIdentity, String> {
    let mut information: CFDictionaryRef = std::ptr::null();
    let status = unsafe {
        SecCodeCopySigningInformation(code, SEC_CS_SIGNING_INFORMATION, &mut information)
    };
    if status != 0 || information.is_null() {
        return Err("cannot read helper code signing information".into());
    }
    let information = CfOwned(information);
    unsafe {
        let identifier = dictionary_string(information.0, kSecCodeInfoIdentifier)
            .ok_or_else(|| "code signature has no identifier".to_string())?;
        let team_id = dictionary_string(information.0, kSecCodeInfoTeamIdentifier);
        let flags = dictionary_u32(information.0, kSecCodeInfoFlags)
            .ok_or_else(|| "code signature has no flags".to_string())?;
        Ok(CodeIdentity {
            identifier,
            team_id,
            flags,
        })
    }
}

unsafe fn copy_self_code() -> Result<CfOwned, String> {
    let mut code: SecCodeRef = std::ptr::null();
    let status = unsafe { SecCodeCopySelf(0, &mut code) };
    if status != 0 || code.is_null() {
        return Err("helper code signature is unavailable".into());
    }
    Ok(CfOwned(code))
}

unsafe fn copy_guest_code(pid: i32) -> Result<CfOwned, String> {
    let mut pid_value = pid;
    let number = unsafe {
        CFNumberCreate(
            std::ptr::null(),
            CF_NUMBER_SINT32_TYPE,
            (&mut pid_value as *mut i32).cast(),
        )
    };
    if number.is_null() {
        return Err("cannot inspect helper peer code signature".into());
    }
    let number = CfOwned(number);
    let keys = [unsafe { kSecGuestAttributePid }];
    let values = [number.0];
    let attributes = unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks),
            std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks),
        )
    };
    if attributes.is_null() {
        return Err("cannot inspect helper peer code signature".into());
    }
    let attributes = CfOwned(attributes);
    let mut code: SecCodeRef = std::ptr::null();
    let status =
        unsafe { SecCodeCopyGuestWithAttributes(std::ptr::null(), attributes.0, 0, &mut code) };
    if status != 0 || code.is_null() {
        return Err("cannot inspect helper peer code signature".into());
    }
    Ok(CfOwned(code))
}

unsafe fn check_requirement(code: SecCodeRef, identifier: &str, team: &str) -> Result<(), String> {
    if identifier.is_empty()
        || !identifier
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        || team.is_empty()
        || !team.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        return Err("helper code requirement is invalid".into());
    }
    let text = format!(
        "anchor apple generic and identifier \"{identifier}\" and certificate leaf[subject.OU] = \"{team}\""
    );
    let text = unsafe { cf_string(&text)? };
    let mut requirement: SecRequirementRef = std::ptr::null();
    let status = unsafe { SecRequirementCreateWithString(text.0, 0, &mut requirement) };
    if status != 0 || requirement.is_null() {
        return Err("cannot build helper code requirement".into());
    }
    let requirement = CfOwned(requirement);
    let status = unsafe { SecCodeCheckValidity(code, 0, requirement.0) };
    if status == 0 {
        Ok(())
    } else {
        Err("code signature is not authorized".into())
    }
}

fn authorize_peer_pid(pid: i32) -> Result<(), String> {
    if pid <= 0 {
        return Err("invalid helper peer pid".into());
    }
    unsafe {
        let helper_code = copy_self_code()?;
        // Basic validity first; signing information is only trusted after this.
        if SecCodeCheckValidity(helper_code.0, 0, std::ptr::null()) != 0 {
            return Err("helper code signature is not valid".into());
        }
        let helper_identity = signing_identity(helper_code.0)?;
        let team = helper_signing_team(&helper_identity)?.to_string();
        check_requirement(helper_code.0, &helper_identity.identifier, &team)?;
        let peer_code = copy_guest_code(pid)?;
        check_requirement(peer_code.0, DESKTOP_BUNDLE_ID, &team)?;
        let peer_identity = signing_identity(peer_code.0)?;
        authorize_code_identity(&helper_identity, &peer_identity)
    }
}

/// Production authorizer: requires the helper itself and the connecting
/// process to carry valid Apple-anchored Developer ID signatures with the same
/// team, and the peer to be the `com.proxybot.desktop` app bundle. An ad-hoc,
/// linker-signed or unsigned helper (such as debug/preview builds) rejects
/// every connection.
pub struct SystemPeerAuthorizer;

impl PeerAuthorizer for SystemPeerAuthorizer {
    fn authorize(&self, peer: PeerCredentials) -> Result<(), String> {
        authorize_peer_pid(peer.pid)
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
    uid: u32,
    secret: HelperSecret,
    state_dir: PathBuf,
    starter: Arc<
        dyn Fn(proxybot_engine::gateway::run::StartOptions) -> Result<(), HelperBackendError>
            + Send
            + Sync,
    >,
    running_probe: Arc<dyn Fn() -> Result<bool, HelperBackendError> + Send + Sync>,
    programs: Arc<dyn Fn() -> Result<(PathBuf, PathBuf), HelperBackendError> + Send + Sync>,
}

impl RealHelperBackend {
    pub fn for_uid(uid: u32) -> Result<Self, String> {
        let data_dir = helper_data_dir_for_peer_uid(uid)?;
        let secret = helper_secret_for_peer_uid(uid)?;
        let starter: Arc<
            dyn Fn(proxybot_engine::gateway::run::StartOptions) -> Result<(), HelperBackendError>
                + Send
                + Sync,
        > = Arc::new(|options| {
            proxybot_engine::gateway::run::start(options)
                .map(|_| ())
                .map_err(|_| HelperBackendError::new("start_transparent_gateway"))
        });
        let running_probe: Arc<dyn Fn() -> Result<bool, HelperBackendError> + Send + Sync> =
            Arc::new(gateway_running);
        let programs: Arc<
            dyn Fn() -> Result<(PathBuf, PathBuf), HelperBackendError> + Send + Sync,
        > = Arc::new(bundled_gateway_programs);
        Ok(Self {
            data_dir,
            uid,
            secret,
            state_dir: helper_state_dir_default(),
            starter,
            running_probe,
            programs,
        })
    }

    #[cfg(test)]
    fn for_snapshot_test(
        data_dir: PathBuf,
        uid: u32,
        secret: HelperSecret,
        state_dir: PathBuf,
        starter: Arc<
            dyn Fn(proxybot_engine::gateway::run::StartOptions) -> Result<(), HelperBackendError>
                + Send
                + Sync,
        >,
    ) -> Self {
        Self {
            data_dir,
            uid,
            secret,
            state_dir,
            starter,
            running_probe: Arc::new(|| Ok(false)),
            programs: Arc::new(|| {
                Ok((
                    PathBuf::from("/fake/Contents/Resources/bin/proxybot"),
                    PathBuf::from("/fake/Contents/Resources/bin/sing-box"),
                ))
            }),
        }
    }
}

impl HelperBackend for RealHelperBackend {
    fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
        if (self.running_probe)()? {
            return Ok(HelperStartOutcome::AlreadyRunning);
        }
        let (host_program, singbox) = (self.programs)()?;
        let guard = HelperSnapshotGuard::new(self.uid, &self.state_dir, self.secret.clone());
        let inputs = guard
            .prepare_gateway_inputs(&self.data_dir)
            .map_err(|_| HelperBackendError::new("start_transparent_gateway"))?;
        let options = proxybot_engine::gateway::run::StartOptions {
            host_program,
            block_quic: inputs.block_quic,
            singbox: Some(singbox),
            tun: None,
            client_ip: None,
            devices: inputs.devices,
        };
        (self.starter)(options)?;
        Ok(HelperStartOutcome::Started)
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

/// Read one bounded request. A newline terminates the request (the desktop
/// client always sends one); EOF without a newline is still accepted for
/// compatibility with the original protocol tests. At most one extra byte is
/// read so oversized requests are rejected without unbounded memory use.
fn read_request_bytes(stream: &mut UnixStream) -> Result<Vec<u8>, String> {
    let mut request_bytes = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let remaining = MAX_REQUEST_BYTES + 1 - request_bytes.len();
        let read_len = remaining.min(buffer.len());
        let count = (&mut *stream)
            .read(&mut buffer[..read_len])
            .map_err(|error| format!("helper request read failed: {error}"))?;
        if count == 0 {
            break;
        }
        request_bytes.extend_from_slice(&buffer[..count]);
        if request_bytes.len() > MAX_REQUEST_BYTES {
            return Err("helper request is too large".into());
        }
        if let Some(position) = request_bytes.iter().position(|byte| *byte == b'\n') {
            request_bytes.truncate(position);
            break;
        }
    }
    Ok(request_bytes)
}

/// Read one request from the socket and write one signed response. Never logs
/// the auth token or pairing secret.
pub fn handle_helper_stream(
    stream: &mut UnixStream,
    runtime: &mut HelperRuntime,
    secret: &HelperSecret,
    now_ms: i64,
) -> Result<(), String> {
    let request_bytes = read_request_bytes(stream)?;
    handle_helper_request_bytes(stream, &request_bytes, runtime, secret, now_ms)
}

fn handle_helper_request_bytes(
    stream: &mut UnixStream,
    request_bytes: &[u8],
    runtime: &mut HelperRuntime,
    secret: &HelperSecret,
    now_ms: i64,
) -> Result<(), String> {
    let text = std::str::from_utf8(request_bytes)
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

/// One authorized peer session. The runtime mutex serializes every request for
/// a uid (including concurrent start/stop) while the immutable pairing secret
/// is compared against the key file on each new connection.
struct HelperSession {
    secret: HelperSecret,
    runtime: Mutex<HelperRuntime>,
}

type SessionRegistry = Arc<Mutex<HashMap<u32, Arc<HelperSession>>>>;

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Copy)]
pub struct HelperServerConfig {
    pub worker_count: usize,
    pub queue_capacity: usize,
    pub io_timeout: Duration,
    pub connection_deadline: Duration,
    pub accept_poll_interval: Duration,
}

impl Default for HelperServerConfig {
    fn default() -> Self {
        Self {
            worker_count: DEFAULT_WORKER_COUNT,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            io_timeout: DEFAULT_IO_TIMEOUT,
            connection_deadline: DEFAULT_CONNECTION_DEADLINE,
            accept_poll_interval: DEFAULT_ACCEPT_POLL_INTERVAL,
        }
    }
}

impl HelperServerConfig {
    fn validate(&self) -> Result<(), String> {
        if self.worker_count == 0
            || self.queue_capacity == 0
            || self.io_timeout.is_zero()
            || self.connection_deadline.is_zero()
        {
            return Err("invalid helper server limits".into());
        }
        Ok(())
    }
}

#[derive(Clone)]
struct HelperServerDependencies {
    identity: HelperIdentity,
    authorizer: Arc<dyn PeerAuthorizer>,
    secret_for_uid: Arc<dyn Fn(u32) -> Result<HelperSecret, String> + Send + Sync>,
    backend_for_uid: Arc<dyn Fn(u32) -> Result<Box<dyn HelperBackend>, String> + Send + Sync>,
}

struct QueuedConnection {
    stream: UnixStream,
    deadline: Instant,
}

/// Resolve the session for an already-authorized peer. The key file is loaded
/// on every connection; if it changed since the session was created the
/// connection is rejected instead of silently switching keys. The backend and
/// runtime are only created for a new session, under the registry lock.
fn session_for_uid(
    uid: u32,
    deps: &HelperServerDependencies,
    sessions: &SessionRegistry,
) -> Result<Arc<HelperSession>, String> {
    let secret = (deps.secret_for_uid)(uid)?;
    let mut map = lock_unpoisoned(sessions);
    if let Some(existing) = map.get(&uid) {
        if existing.secret != secret {
            return Err("helper pairing key changed".into());
        }
        return Ok(existing.clone());
    }
    let backend = (deps.backend_for_uid)(uid)?;
    let runtime = HelperRuntime::with_backend(deps.identity.clone(), secret.clone(), backend);
    let session = Arc::new(HelperSession {
        secret,
        runtime: Mutex::new(runtime),
    });
    map.insert(uid, session.clone());
    Ok(session)
}

fn handle_connection_at(
    mut stream: UnixStream,
    deadline: Instant,
    now_ms: i64,
    io_timeout: Duration,
    deps: &HelperServerDependencies,
    sessions: &SessionRegistry,
) -> Result<(), String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("helper connection expired".into());
    }
    let io_timeout = io_timeout.min(remaining);
    if io_timeout.is_zero() {
        return Err("helper connection expired".into());
    }
    stream
        .set_read_timeout(Some(io_timeout))
        .and_then(|_| stream.set_write_timeout(Some(io_timeout)))
        .map_err(|_| "cannot configure helper connection timeouts".to_string())?;

    // Authorization is strictly before key loading, runtime creation and any
    // backend construction.
    let credentials = peer_credentials(&stream)?;
    deps.authorizer.authorize(credentials)?;

    // Bound and finish the request read before taking the per-uid runtime
    // mutex, so a slow sender cannot hold up other requests for the same uid.
    let request_bytes = read_request_bytes(&mut stream)?;
    let session = session_for_uid(credentials.uid, deps, sessions)?;
    let mut runtime = lock_unpoisoned(&session.runtime);
    handle_helper_request_bytes(
        &mut stream,
        &request_bytes,
        &mut runtime,
        &session.secret,
        now_ms,
    )
}

/// Accept one connection from a blocking listener and handle it. Used by the
/// legacy protocol tests; the real server uses the bounded worker pool below.
fn accept_one(
    listener: &UnixListener,
    deps: &HelperServerDependencies,
    sessions: &SessionRegistry,
    now_ms: i64,
) -> Result<(), String> {
    let (stream, _) = listener
        .accept()
        .map_err(|error| format!("helper accept failed: {error}"))?;
    let _ = stream.set_nonblocking(false);
    let config = HelperServerConfig::default();
    let deadline = Instant::now() + config.connection_deadline;
    handle_connection_at(stream, deadline, now_ms, config.io_timeout, deps, sessions)
}

/// Bind the helper socket and serve with a fixed worker pool and bounded
/// queue. Over-limit connections are accepted and closed immediately. Each
/// connection has a bounded lifetime and I/O timeout, and all requests for a
/// uid serialize on that session's runtime.
fn run_helper_server_with(
    socket_path: &Path,
    config: HelperServerConfig,
    deps: HelperServerDependencies,
    shutdown: Arc<AtomicBool>,
) -> Result<(), String> {
    config.validate()?;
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
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("cannot configure helper listener: {error}"))?;

    let sessions: SessionRegistry = Arc::new(Mutex::new(HashMap::new()));
    let (sender, receiver) = sync_channel::<QueuedConnection>(config.queue_capacity);
    let receiver = Arc::new(Mutex::new(receiver));

    let mut workers = Vec::with_capacity(config.worker_count);
    for _ in 0..config.worker_count {
        let receiver = receiver.clone();
        let deps = deps.clone();
        let sessions = sessions.clone();
        workers.push(std::thread::spawn(move || {
            loop {
                let next = { lock_unpoisoned(&receiver).recv() };
                let connection = match next {
                    Ok(connection) => connection,
                    Err(_) => break,
                };
                let now_ms = crate::host_service::current_unix_ms();
                let _ = handle_connection_at(
                    connection.stream,
                    connection.deadline,
                    now_ms,
                    config.io_timeout,
                    &deps,
                    &sessions,
                );
            }
        }));
    }

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let deadline = Instant::now() + config.connection_deadline;
                match sender.try_send(QueuedConnection { stream, deadline }) {
                    Ok(()) => {}
                    Err(TrySendError::Full(connection)) => {
                        let _ = connection.stream.shutdown(std::net::Shutdown::Both);
                    }
                    Err(TrySendError::Disconnected(_)) => break,
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(config.accept_poll_interval);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                std::thread::sleep(config.accept_poll_interval);
            }
        }
    }
    drop(sender);
    for worker in workers {
        let _ = worker.join();
    }
    Ok(())
}

/// Bind the fixed helper socket and serve requests forever. Must run as root
/// (the caller enforces euid 0 before calling). The stale socket is removed
/// only when it is a socket file, never when it is a symlink or directory.
///
/// A real Developer ID signed helper only authorizes connections from the
/// `com.proxybot.desktop` app signed by the same team; ad-hoc/unsigned builds
/// (including local debug builds) reject all connections.
pub fn run_helper_server(socket_path: &Path) -> Result<(), String> {
    let deps = HelperServerDependencies {
        identity: build_helper_identity(),
        authorizer: Arc::new(SystemPeerAuthorizer),
        secret_for_uid: Arc::new(|uid| helper_secret_for_peer_uid(uid)),
        backend_for_uid: Arc::new(|uid| {
            RealHelperBackend::for_uid(uid)
                .map(|backend| Box::new(backend) as Box<dyn HelperBackend>)
        }),
    };
    run_helper_server_with(
        socket_path,
        HelperServerConfig::default(),
        deps,
        Arc::new(AtomicBool::new(false)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_service::{
        HelperClientVersions, helper_ipc_call_at, helper_key_path, load_or_create_helper_secret,
    };
    use proxybot_engine::gateway::helper_service::{
        HELPER_PROTOCOL_VERSION, HelperOperation, HelperOutcome, HelperRequest,
    };
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::sync::Barrier;
    use std::sync::atomic::AtomicUsize;

    struct AllowAllAuthorizer;

    impl PeerAuthorizer for AllowAllAuthorizer {
        fn authorize(&self, _peer: PeerCredentials) -> Result<(), String> {
            Ok(())
        }
    }

    struct DenyAllAuthorizer;

    impl PeerAuthorizer for DenyAllAuthorizer {
        fn authorize(&self, _peer: PeerCredentials) -> Result<(), String> {
            Err("peer is not authorized".into())
        }
    }

    struct RecordingAuthorizer {
        seen: Mutex<Vec<PeerCredentials>>,
        allow: bool,
    }

    impl RecordingAuthorizer {
        fn new(allow: bool) -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
                allow,
            }
        }
    }

    impl PeerAuthorizer for RecordingAuthorizer {
        fn authorize(&self, peer: PeerCredentials) -> Result<(), String> {
            self.seen.lock().expect("seen lock").push(peer);
            if self.allow {
                Ok(())
            } else {
                Err("peer is not authorized".into())
            }
        }
    }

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

    fn test_backend_for_uid()
    -> Arc<dyn Fn(u32) -> Result<Box<dyn HelperBackend>, String> + Send + Sync> {
        Arc::new(|_uid| Ok(Box::new(TestBackend { running: false }) as Box<dyn HelperBackend>))
    }

    fn test_dependencies(
        identity: &HelperIdentity,
        authorizer: Arc<dyn PeerAuthorizer>,
        secret: HelperSecret,
        backend_for_uid: Arc<dyn Fn(u32) -> Result<Box<dyn HelperBackend>, String> + Send + Sync>,
    ) -> HelperServerDependencies {
        HelperServerDependencies {
            identity: identity.clone(),
            authorizer,
            secret_for_uid: Arc::new(move |_uid| Ok(secret.clone())),
            backend_for_uid,
        }
    }

    fn empty_sessions() -> SessionRegistry {
        Arc::new(Mutex::new(HashMap::new()))
    }

    fn test_server_config(worker_count: usize, queue_capacity: usize) -> HelperServerConfig {
        HelperServerConfig {
            worker_count,
            queue_capacity,
            io_timeout: Duration::from_secs(3),
            connection_deadline: Duration::from_secs(5),
            accept_poll_interval: Duration::from_millis(1),
        }
    }

    fn start_test_server(
        name: &str,
        config: HelperServerConfig,
        deps: HelperServerDependencies,
    ) -> (
        PathBuf,
        Arc<AtomicBool>,
        std::thread::JoinHandle<Result<(), String>>,
    ) {
        let socket = temp_socket(name);
        let _ = std::fs::remove_file(&socket);
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_socket = socket.clone();
        let thread_shutdown = shutdown.clone();
        let handle = std::thread::spawn(move || {
            run_helper_server_with(&thread_socket, config, deps, thread_shutdown)
        });
        for _ in 0..500 {
            if std::fs::symlink_metadata(&socket).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
                return (socket, shutdown, handle);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
        panic!("helper test server did not create {}", socket.display());
    }

    fn stop_test_server(
        socket: &Path,
        shutdown: Arc<AtomicBool>,
        handle: std::thread::JoinHandle<Result<(), String>>,
    ) {
        shutdown.store(true, Ordering::Relaxed);
        let result = handle.join().expect("helper test server thread panicked");
        let _ = std::fs::remove_file(socket);
        assert!(result.is_ok(), "helper test server failed: {result:?}");
    }

    #[derive(Default)]
    struct BackendCounters {
        running: AtomicBool,
        start_calls: AtomicUsize,
        stop_calls: AtomicUsize,
        cleanup_calls: AtomicUsize,
        active_calls: AtomicUsize,
        max_active_calls: AtomicUsize,
    }

    struct CountingBackend {
        counters: Arc<BackendCounters>,
        delay: Duration,
    }

    impl CountingBackend {
        fn enter(&self) {
            let active = self.counters.active_calls.fetch_add(1, Ordering::SeqCst) + 1;
            self.counters
                .max_active_calls
                .fetch_max(active, Ordering::SeqCst);
        }

        fn leave(&self) {
            self.counters.active_calls.fetch_sub(1, Ordering::SeqCst);
        }

        fn pause(&self) {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
        }
    }

    impl HelperBackend for CountingBackend {
        fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
            self.enter();
            self.pause();
            self.counters.start_calls.fetch_add(1, Ordering::SeqCst);
            let was_running = self.counters.running.swap(true, Ordering::SeqCst);
            self.leave();
            Ok(if was_running {
                HelperStartOutcome::AlreadyRunning
            } else {
                HelperStartOutcome::Started
            })
        }

        fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError> {
            self.enter();
            self.pause();
            self.counters.stop_calls.fetch_add(1, Ordering::SeqCst);
            let was_running = self.counters.running.swap(false, Ordering::SeqCst);
            self.leave();
            Ok(if was_running {
                HelperStopOutcome::Stopped
            } else {
                HelperStopOutcome::AlreadyStopped
            })
        }

        fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError> {
            self.enter();
            self.pause();
            self.counters.cleanup_calls.fetch_add(1, Ordering::SeqCst);
            self.leave();
            Ok(())
        }

        fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError> {
            Ok(self.counters.running.load(Ordering::SeqCst))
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

        let deps = test_dependencies(
            &identity,
            Arc::new(AllowAllAuthorizer),
            secret.clone(),
            test_backend_for_uid(),
        );
        let sessions = empty_sessions();
        accept_one(&listener, &deps, &sessions, now).expect("accept");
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
            let deps = test_dependencies(
                &identity,
                Arc::new(AllowAllAuthorizer),
                secret.clone(),
                test_backend_for_uid(),
            );
            let sessions = empty_sessions();
            accept_one(&listener, &deps, &sessions, now).expect("accept");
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
            let listener = UnixListener::bind(&server_socket).expect("server bind");
            let deps = test_dependencies(
                &server_identity,
                Arc::new(AllowAllAuthorizer),
                server_secret.clone(),
                test_backend_for_uid(),
            );
            let sessions = empty_sessions();
            accept_one(&listener, &deps, &sessions, now).expect("accept");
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

    #[test]
    fn real_socket_reports_kernel_peer_uid_and_pid_to_authorizer() {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let secret = HelperSecret::from_slice(&[11u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let socket = temp_socket("peer-credentials");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind");
        let now = 4_000_000;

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
                    "req-peer",
                    now,
                ),
            )
            .expect("sign");
            let mut payload = envelope.encode_json().unwrap().into_bytes();
            payload.push(b'\n');
            let mut stream = UnixStream::connect(&client_socket).expect("connect");
            stream.write_all(&payload).unwrap();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            let wire = HelperWireResponse::decode_json(response.trim()).expect("wire");
            wire.outcome(&client_secret).expect("outcome")
        });

        let authorizer = Arc::new(RecordingAuthorizer::new(true));
        let deps = test_dependencies(
            &identity,
            authorizer.clone(),
            secret.clone(),
            test_backend_for_uid(),
        );
        let sessions = empty_sessions();
        accept_one(&listener, &deps, &sessions, now).expect("accept");
        assert!(matches!(
            client.join().expect("join"),
            HelperOutcome::Status(_)
        ));
        let seen = authorizer.seen.lock().expect("seen").clone();
        assert_eq!(
            seen,
            vec![PeerCredentials {
                uid: unsafe { geteuid() },
                pid: std::process::id() as i32,
            }]
        );
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn unauthorized_uid_with_own_0600_key_and_valid_hmac_is_rejected_before_runtime_or_backend() {
        use std::os::unix::fs::PermissionsExt as _;
        let profile = temp_profile("unauthorized-key");
        let secret = load_or_create_helper_secret(&profile).expect("own pairing key");
        let key_path = helper_key_path(&profile);
        let metadata = std::fs::metadata(&key_path).expect("key metadata");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::read(&key_path).expect("key bytes"),
            secret.to_raw_bytes()
        );

        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let socket = temp_socket("unauthorized");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind");
        let now = 5_000_000;

        let client_socket = socket.clone();
        let client_secret = secret.clone();
        let client = std::thread::spawn(move || {
            let envelope = HelperEnvelope::sign(
                &client_secret,
                HelperRequest::new(
                    HelperOperation::StartTransparentGateway,
                    "1.0.0",
                    "0.5.0",
                    "0.0.2",
                    "req-unauthorized",
                    now,
                ),
            )
            .expect("sign");
            let mut payload = envelope.encode_json().unwrap().into_bytes();
            payload.push(b'\n');
            let mut stream = UnixStream::connect(&client_socket).expect("connect");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.write_all(&payload);
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut response = String::new();
            let _ = stream.read_to_string(&mut response);
            response
        });

        let loader_calls = Arc::new(AtomicUsize::new(0));
        let backend_calls = Arc::new(AtomicUsize::new(0));
        let loader_calls_for_deps = loader_calls.clone();
        let backend_calls_for_deps = backend_calls.clone();
        let valid_secret = secret.clone();
        let deps = HelperServerDependencies {
            identity: identity.clone(),
            authorizer: Arc::new(DenyAllAuthorizer),
            secret_for_uid: Arc::new(move |_uid| {
                loader_calls_for_deps.fetch_add(1, Ordering::SeqCst);
                Ok(valid_secret.clone())
            }),
            backend_for_uid: Arc::new(move |_uid| {
                backend_calls_for_deps.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(TestBackend { running: false }) as Box<dyn HelperBackend>)
            }),
        };
        let sessions = empty_sessions();
        let error = accept_one(&listener, &deps, &sessions, now)
            .expect_err("unauthorized peer must be rejected");
        assert!(
            error.contains("not authorized"),
            "unexpected error: {error}"
        );
        let response = client.join().expect("client join");
        assert!(
            response.is_empty(),
            "unauthorized peer must not receive a signed response"
        );
        assert_eq!(loader_calls.load(Ordering::SeqCst), 0);
        assert_eq!(backend_calls.load(Ordering::SeqCst), 0);
        assert!(sessions.lock().expect("sessions").is_empty());
        let _ = std::fs::remove_file(&socket);
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn code_signature_authorization_rejects_adhoc_unsigned_and_mismatched_identities() {
        let team = "AB12CD34EF";
        let helper = CodeIdentity {
            identifier: "ProxyBotHelper".into(),
            team_id: Some(team.into()),
            flags: 0x10000,
        };
        let app = CodeIdentity {
            identifier: DESKTOP_BUNDLE_ID.into(),
            team_id: Some(team.into()),
            flags: 0x10000,
        };
        assert!(authorize_code_identity(&helper, &app).is_ok());
        let helper_bundle = CodeIdentity {
            identifier: "com.proxybot.desktop.helper".into(),
            ..helper.clone()
        };
        assert!(authorize_code_identity(&helper_bundle, &app).is_ok());

        for rejected_helper in [
            CodeIdentity {
                flags: helper.flags | SEC_CS_ADHOC,
                ..helper.clone()
            },
            CodeIdentity {
                flags: helper.flags | SEC_CS_LINKER_SIGNED,
                ..helper.clone()
            },
            CodeIdentity {
                team_id: None,
                ..helper.clone()
            },
            CodeIdentity {
                team_id: Some(String::new()),
                ..helper.clone()
            },
            CodeIdentity {
                identifier: "com.example.other".into(),
                ..helper.clone()
            },
        ] {
            assert!(
                authorize_code_identity(&rejected_helper, &app).is_err(),
                "helper identity must be rejected: {rejected_helper:?}"
            );
        }
        for rejected_peer in [
            CodeIdentity {
                flags: app.flags | SEC_CS_ADHOC,
                ..app.clone()
            },
            CodeIdentity {
                flags: app.flags | SEC_CS_LINKER_SIGNED,
                ..app.clone()
            },
            CodeIdentity {
                team_id: None,
                ..app.clone()
            },
            CodeIdentity {
                team_id: Some("ZZZZZZZZZZ".into()),
                ..app.clone()
            },
            CodeIdentity {
                identifier: "com.example.other".into(),
                ..app.clone()
            },
        ] {
            assert!(
                authorize_code_identity(&helper, &rejected_peer).is_err(),
                "peer identity must be rejected: {rejected_peer:?}"
            );
        }
    }

    #[test]
    fn system_authorizer_fails_closed_for_unsigned_or_adhoc_test_process() {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let result = SystemPeerAuthorizer.authorize(PeerCredentials {
            uid: unsafe { geteuid() },
            pid: std::process::id() as i32,
        });
        assert!(
            result.is_err(),
            "an unsigned/ad-hoc test process must never be authorized: {result:?}"
        );
    }

    #[test]
    fn pairing_key_change_after_session_is_rejected() {
        let secret_a = HelperSecret::from_slice(&[21u8; 32]).unwrap();
        let secret_b = HelperSecret::from_slice(&[22u8; 32]).unwrap();
        let current = Arc::new(Mutex::new(secret_a.clone()));
        let loader_current = current.clone();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let deps = HelperServerDependencies {
            identity: identity.clone(),
            authorizer: Arc::new(AllowAllAuthorizer),
            secret_for_uid: Arc::new(move |_uid| {
                Ok(loader_current.lock().expect("current key").clone())
            }),
            backend_for_uid: test_backend_for_uid(),
        };
        let (socket, shutdown, handle) =
            start_test_server("key-change", test_server_config(2, 4), deps);
        let versions = HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2");

        let first = helper_ipc_call_at(
            &socket,
            &secret_a,
            HelperOperation::QueryStatus,
            &versions,
            crate::host_service::current_unix_ms(),
        )
        .expect("initial authorized status");
        assert!(matches!(first, HelperOutcome::Status(_)));

        // Simulate replacing the pairing key file after the session was built.
        *current.lock().expect("current key") = secret_b.clone();
        for key in [&secret_a, &secret_b] {
            let result = helper_ipc_call_at(
                &socket,
                key,
                HelperOperation::QueryStatus,
                &versions,
                crate::host_service::current_unix_ms(),
            );
            assert!(
                result.is_err(),
                "a replaced pairing key must fail closed, not reuse the old session secret"
            );
        }
        stop_test_server(&socket, shutdown, handle);
    }

    #[test]
    fn slow_half_request_does_not_block_authorized_status() {
        let secret = HelperSecret::from_slice(&[12u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let deps = test_dependencies(
            &identity,
            Arc::new(AllowAllAuthorizer),
            secret.clone(),
            test_backend_for_uid(),
        );
        let (socket, shutdown, handle) =
            start_test_server("slow-status", test_server_config(2, 4), deps);

        let mut slow = UnixStream::connect(&socket).expect("slow connect");
        slow.write_all(b"{\"request\":{\"protocol_version\":1,\"helper_version\":\"1.0.0\"")
            .expect("write half request");
        std::thread::sleep(Duration::from_millis(100));

        let started = Instant::now();
        let outcome = helper_ipc_call_at(
            &socket,
            &secret,
            HelperOperation::QueryStatus,
            &HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2"),
            crate::host_service::current_unix_ms(),
        )
        .expect("authorized status during slow connection");
        let elapsed = started.elapsed();
        assert!(matches!(outcome, HelperOutcome::Status(_)));
        assert!(
            elapsed < Duration::from_secs(1),
            "authorized status took {elapsed:?} while a slow connection was open"
        );
        drop(slow);
        stop_test_server(&socket, shutdown, handle);
    }

    #[test]
    fn full_connection_capacity_rejects_quickly_and_recovers_after_release() {
        let secret = HelperSecret::from_slice(&[13u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let deps = test_dependencies(
            &identity,
            Arc::new(AllowAllAuthorizer),
            secret.clone(),
            test_backend_for_uid(),
        );
        let (socket, shutdown, handle) =
            start_test_server("capacity", test_server_config(1, 1), deps);
        let versions = HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2");

        let mut slow_one = UnixStream::connect(&socket).expect("first slow connect");
        slow_one
            .write_all(b"{\"request\":")
            .expect("slow one write");
        std::thread::sleep(Duration::from_millis(100));
        let mut slow_two = UnixStream::connect(&socket).expect("second slow connect");
        slow_two
            .write_all(b"{\"request\":")
            .expect("slow two write");
        std::thread::sleep(Duration::from_millis(100));

        let started = Instant::now();
        let rejected = helper_ipc_call_at(
            &socket,
            &secret,
            HelperOperation::QueryStatus,
            &versions,
            crate::host_service::current_unix_ms(),
        );
        let rejected_after = started.elapsed();
        assert!(
            rejected.is_err(),
            "over-capacity connection must not be served: {rejected:?}"
        );
        assert!(
            rejected_after < Duration::from_millis(750),
            "over-capacity rejection took {rejected_after:?}"
        );

        drop(slow_one);
        drop(slow_two);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut recovered = false;
        while Instant::now() < deadline {
            if matches!(
                helper_ipc_call_at(
                    &socket,
                    &secret,
                    HelperOperation::QueryStatus,
                    &versions,
                    crate::host_service::current_unix_ms(),
                ),
                Ok(HelperOutcome::Status(_))
            ) {
                recovered = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            recovered,
            "helper did not recover after slow connections were released"
        );
        stop_test_server(&socket, shutdown, handle);
    }

    fn run_concurrent_helper_calls(
        socket: &Path,
        secret: &HelperSecret,
        operation: HelperOperation,
        count: usize,
    ) -> Vec<Result<HelperOutcome, crate::host_service::HelperIpcFailure>> {
        let barrier = Arc::new(Barrier::new(count));
        let mut clients = Vec::with_capacity(count);
        for _ in 0..count {
            let socket = socket.to_path_buf();
            let secret = secret.clone();
            let barrier = barrier.clone();
            clients.push(std::thread::spawn(move || {
                barrier.wait();
                helper_ipc_call_at(
                    &socket,
                    &secret,
                    operation,
                    &HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2"),
                    crate::host_service::current_unix_ms(),
                )
            }));
        }
        clients
            .into_iter()
            .map(|client| client.join().expect("client thread"))
            .collect()
    }

    #[test]
    fn concurrent_start_and_stop_are_serialized_and_idempotent() {
        let secret = HelperSecret::from_slice(&[14u8; 32]).unwrap();
        let identity = HelperIdentity::new("1.0.0", "0.5.0");
        let counters = Arc::new(BackendCounters::default());
        let factory_counters = counters.clone();
        let backend_for_uid: Arc<
            dyn Fn(u32) -> Result<Box<dyn HelperBackend>, String> + Send + Sync,
        > = Arc::new(move |_uid| {
            Ok(Box::new(CountingBackend {
                counters: factory_counters.clone(),
                delay: Duration::from_millis(25),
            }) as Box<dyn HelperBackend>)
        });
        let deps = test_dependencies(
            &identity,
            Arc::new(AllowAllAuthorizer),
            secret.clone(),
            backend_for_uid,
        );
        let (socket, shutdown, handle) =
            start_test_server("concurrent", test_server_config(8, 32), deps);

        let starts = run_concurrent_helper_calls(
            &socket,
            &secret,
            HelperOperation::StartTransparentGateway,
            8,
        );
        let mut started = 0usize;
        let mut already_running = 0usize;
        for result in starts {
            match result.expect("start request must succeed") {
                HelperOutcome::Started => started += 1,
                HelperOutcome::AlreadyRunning => already_running += 1,
                other => panic!("unexpected start outcome: {other:?}"),
            }
        }
        assert_eq!((started, already_running), (1, 7));
        assert!(counters.running.load(Ordering::SeqCst));

        let stops = run_concurrent_helper_calls(
            &socket,
            &secret,
            HelperOperation::StopTransparentGateway,
            8,
        );
        let mut stopped = 0usize;
        let mut already_stopped = 0usize;
        for result in stops {
            match result.expect("stop request must succeed") {
                HelperOutcome::Stopped => stopped += 1,
                HelperOutcome::AlreadyStopped => already_stopped += 1,
                other => panic!("unexpected stop outcome: {other:?}"),
            }
        }
        assert_eq!((stopped, already_stopped), (1, 7));
        assert!(!counters.running.load(Ordering::SeqCst));
        assert_eq!(counters.start_calls.load(Ordering::SeqCst), 8);
        assert_eq!(counters.stop_calls.load(Ordering::SeqCst), 8);
        assert_eq!(counters.cleanup_calls.load(Ordering::SeqCst), 8);
        assert_eq!(
            counters.max_active_calls.load(Ordering::SeqCst),
            1,
            "per-uid backend calls must be serialized"
        );
        stop_test_server(&socket, shutdown, handle);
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

    fn selected_presets_json(device_id: &str, block_quic: bool) -> String {
        format!(
            r#"{{"schema_version":1,"block_quic":{block_quic},"device_scope":{{"kind":"selected","device_ids":["{device_id}"]}},"content_mode":"save_content"}}"#
        )
    }

    fn all_presets_json(block_quic: bool) -> String {
        format!(
            r#"{{"schema_version":1,"block_quic":{block_quic},"device_scope":{{"kind":"all"}},"content_mode":"save_content"}}"#
        )
    }

    fn snapshot_profile(
        name: &str,
    ) -> (
        PathBuf,
        proxybot_engine::Engine,
        proxybot_core::DeviceRecord,
        HelperSecret,
    ) {
        let dir = temp_profile(name);
        let engine = proxybot_engine::Engine::open(&dir.join("history.sqlite")).expect("engine");
        let observation = proxybot_engine::PeerObservation {
            transport: proxybot_core::DeviceTransport::SingBox,
            identity_source: proxybot_core::IdentitySource::TunSourceIp,
            confidence: proxybot_core::Confidence::Inferred,
            peer: proxybot_engine::ObservedPeer::TunSourceIp {
                client_ip: "192.168.3.190".parse().unwrap(),
                display_name: Some("Test phone".into()),
            },
            network: "lan".into(),
            generation: 1,
            instance_id: "helper-backend-test".into(),
        };
        let proxybot_core::DeviceResolution::Active(device) = engine
            .device_registry()
            .observe_observation(&observation, 1_000)
            .unwrap()
        else {
            panic!("TUN observation must register an active device");
        };
        let secret = HelperSecret::from_slice(&[21u8; 32]).unwrap();
        (dir, engine, device, secret)
    }

    fn snapshot_test_backend(
        dir: &Path,
        secret: &HelperSecret,
        captured: Arc<Mutex<Vec<proxybot_engine::gateway::run::StartOptions>>>,
    ) -> RealHelperBackend {
        let uid = std::fs::metadata(dir).unwrap().uid();
        let starter: Arc<
            dyn Fn(proxybot_engine::gateway::run::StartOptions) -> Result<(), HelperBackendError>
                + Send
                + Sync,
        > = Arc::new(move |options| {
            captured.lock().unwrap().push(options);
            Ok(())
        });
        RealHelperBackend::for_snapshot_test(
            dir.to_path_buf(),
            uid,
            secret.clone(),
            dir.join("helper-state"),
            starter,
        )
    }

    #[test]
    fn helper_backend_start_path_uses_verified_snapshot_shared_reconcile_and_fake_starter() {
        let (dir, engine, device, secret) = snapshot_profile("snapshot-start");
        write_presets(&dir, &selected_presets_json(&device.device_id, true));
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut backend = snapshot_test_backend(&dir, &secret, captured.clone());
        assert_eq!(
            backend.start_gateway().unwrap(),
            HelperStartOutcome::Started
        );
        {
            let calls = captured.lock().unwrap();
            assert_eq!(calls.len(), 1);
            let options = &calls[0];
            assert!(options.block_quic);
            let devices_path = crate::rules_presets::gateway_devices_path(&dir);
            assert_eq!(options.devices.as_deref(), Some(devices_path.as_path()));
            assert_eq!(
                options.host_program,
                PathBuf::from("/fake/Contents/Resources/bin/proxybot")
            );
            assert_eq!(
                options.singbox,
                Some(PathBuf::from("/fake/Contents/Resources/bin/sing-box"))
            );
            assert!(
                std::fs::read_to_string(&devices_path)
                    .unwrap()
                    .contains("192.168.3.190/32")
            );
        }

        // Address change through the persistent registry + a fresh signed
        // snapshot: the helper's public start path rewrites the devices file
        // and the fake starter receives the new /32 only.
        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.201", device.device_id],
            )
            .unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        assert_eq!(
            backend.start_gateway().unwrap(),
            HelperStartOutcome::Started
        );
        let devices_path = crate::rules_presets::gateway_devices_path(&dir);
        let text = std::fs::read_to_string(&devices_path).unwrap();
        assert!(text.contains("192.168.3.201/32"));
        assert!(!text.contains("192.168.3.190"));
        assert_eq!(captured.lock().unwrap().len(), 2);

        // All removes a stale file and passes no --devices.
        write_presets(&dir, &all_presets_json(false));
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        assert_eq!(
            backend.start_gateway().unwrap(),
            HelperStartOutcome::Started
        );
        let calls = captured.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(!calls[2].block_quic);
        assert!(calls[2].devices.is_none());
        assert!(!devices_path.exists());
        let _ = engine;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn helper_backend_start_path_rejects_revoked_stale_tampered_symlink_and_invalid_presets_without_starter()
     {
        // Revoked selected device with a fresh live snapshot.
        let (dir, engine, device, secret) = snapshot_profile("snapshot-revoked");
        write_presets(&dir, &selected_presets_json(&device.device_id, true));
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let _ = engine
            .device_registry()
            .revoke_device(&device.device_id)
            .unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut backend = snapshot_test_backend(&dir, &secret, captured.clone());
        assert!(backend.start_gateway().is_err());
        assert_eq!(captured.lock().unwrap().len(), 0);
        assert!(!crate::rules_presets::gateway_devices_path(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);

        // Stale snapshot after an address change without refreshing snapshot.
        let (dir, _engine, device, secret) = snapshot_profile("snapshot-stale");
        write_presets(&dir, &selected_presets_json(&device.device_id, true));
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut backend = snapshot_test_backend(&dir, &secret, captured.clone());
        assert_eq!(
            backend.start_gateway().unwrap(),
            HelperStartOutcome::Started
        );
        captured.lock().unwrap().clear();
        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.202", device.device_id],
            )
            .unwrap();
        assert!(backend.start_gateway().is_err());
        assert_eq!(captured.lock().unwrap().len(), 0);
        let devices_path = crate::rules_presets::gateway_devices_path(&dir);
        assert!(!devices_path.exists());
        // A fresh snapshot works again through the same public start path.
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        assert_eq!(
            backend.start_gateway().unwrap(),
            HelperStartOutcome::Started
        );
        assert!(
            std::fs::read_to_string(&devices_path)
                .unwrap()
                .contains("192.168.3.202/32")
        );
        captured.lock().unwrap().clear();

        // Tampered snapshot bytes.
        let snapshot_file = proxybot_engine::gateway::device_snapshot::snapshot_path(&dir);
        let text = std::fs::read_to_string(&snapshot_file).unwrap();
        std::fs::write(
            &snapshot_file,
            text.replace("192.168.3.202", "192.168.3.203"),
        )
        .unwrap();
        std::fs::set_permissions(&snapshot_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(backend.start_gateway().is_err());
        assert_eq!(captured.lock().unwrap().len(), 0);
        assert!(!devices_path.exists());

        // Snapshot symlink is rejected and never followed.
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let real = dir.join("rules/real-snapshot.json");
        std::fs::rename(&snapshot_file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &snapshot_file).unwrap();
        assert!(backend.start_gateway().is_err());
        assert_eq!(captured.lock().unwrap().len(), 0);
        std::fs::remove_file(&snapshot_file).unwrap();
        std::fs::rename(&real, &snapshot_file).unwrap();

        // Invalid presets with a structurally valid signed snapshot fail closed.
        write_presets(&dir, "not json");
        assert!(backend.start_gateway().is_err());
        assert_eq!(captured.lock().unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
