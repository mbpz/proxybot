//! User-facing rule presets backed by real engine policy (MIN-99).
//!
//! The Rules page may only present presets that actually take effect on the
//! selected transport. This module owns:
//!
//! * the persisted preset document (`<profile>/rules/presets.json`), with
//!   strict validation, explicit defaults and atomic writes;
//! * the honest capability catalog (`RulePreset` entries with readable name,
//!   description, scope, limitation, support flag and rejection reason);
//! * the mapping from presets to real engine inputs:
//!   - `block_quic` → `StartOptions.block_quic` / gateway `--block-quic`
//!     (sing-box gateway only; WireGuard always blocks UDP/QUIC; the HTTP
//!     proxy cannot block QUIC and rejects the preset);
//!   - `device_scope` → the profile-owned gateway `--devices` file generated
//!     from selected registry device ids (sing-box gateway only; this is
//!     per-device attribution, not a firewall allow-list — unlisted devices
//!     are still proxied);
//!   - `content_mode` → `Rules::set_metadata_only` consumed by the HTTP
//!     capture handler (`crates/proxybot-engine/src/runtime/capture.rs`),
//!     which stops persisting request/response bodies and WebSocket payloads
//!     while forwarding traffic unchanged. Gateway/WireGuard traffic handed
//!     to the local capture proxy shares this handler; their L3/L4 flow
//!     evidence is always metadata-only regardless of this switch;
//!   - application/domain rules are label-only (`Rules::classify`): they do
//!     not change routing and no bypass/直通 switch is exposed.
//!
//! Secrets are never part of the model: only booleans, a content-mode enum
//! and registry device ids (validated as short, control-free identifiers)
//! are persisted. The desktop crate has no direct serde dependency, so the
//! tiny fixed-shape JSON codec below is implemented with std only; unknown
//! or malformed fields fail loudly instead of being silently ignored.

use proxybot_core::{DeviceRecord, TransportId};
use proxybot_engine::rules::Rules;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current persisted document version. A file with any other version is
/// rejected rather than guessed at.
pub const SCHEMA_VERSION: u32 = 1;

/// Profile-relative path of the persisted preset document.
pub const PRESETS_RELATIVE: &str = "rules/presets.json";
/// Profile-relative path of the generated gateway `--devices` file. It is
/// derived from the selected device ids and is not user-editable state.
pub const GATEWAY_DEVICES_RELATIVE: &str = "rules/gateway-devices.json";

/// Maximum number of explicitly selected devices.
pub const MAX_SELECTED_DEVICES: usize = 200;
/// Maximum length (characters) of a single registry device id.
pub const MAX_DEVICE_ID_CHARS: usize = 128;

/// The user-visible mode whose rules are being applied.
///
/// `HttpProxy` is the explicit HTTP proxy; `GatewaySingBox` is the LAN
/// transparent gateway; `GatewayWireGuard` is the WireGuard gateway. The
/// gateway variants map 1:1 to `proxybot_core::TransportId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleTransport {
    HttpProxy,
    GatewaySingBox,
    GatewayWireGuard,
}

impl RuleTransport {
    /// Stable machine key for logs/state; not user-facing copy.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpProxy => "http_proxy",
            Self::GatewaySingBox => "gateway_singbox",
            Self::GatewayWireGuard => "gateway_wireguard",
        }
    }

    /// Map a gateway transport id to its rule transport.
    pub const fn from_gateway(transport: TransportId) -> Self {
        match transport {
            TransportId::SingBox => Self::GatewaySingBox,
            TransportId::WireGuard => Self::GatewayWireGuard,
        }
    }

    /// User-readable mode label (product copy, no engine module names).
    pub const fn label(self) -> &'static str {
        match self {
            Self::HttpProxy => "HTTP 代理",
            Self::GatewaySingBox => "局域网透明网关",
            Self::GatewayWireGuard => "WireGuard（跨网络接入）",
        }
    }
}

/// Device scope of a gateway start.
///
/// `All` is the default (no per-device file). `Selected` lists registry device
/// ids; on the sing-box gateway these become a `--devices` file so each
/// selected device gets its own signed attribution, matching the user's
/// selection. This is attribution, not traffic filtering: unlisted devices are
/// still proxied by the gateway through the generic path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceScope {
    All,
    Selected { device_ids: Vec<String> },
}

impl DeviceScope {
    /// Validate device ids for persistence and for the generated device file.
    ///
    /// Registry ids are opaque identifiers, so any printable non-whitespace
    /// character is accepted; control characters, NUL, surrounding/embedded
    /// whitespace, duplicates, empty selections and overlong ids are rejected.
    /// No secret material is ever stored here.
    pub fn validate(&self) -> Result<(), PresetsError> {
        let DeviceScope::Selected { device_ids } = self else {
            return Ok(());
        };
        if device_ids.is_empty() {
            return Err(PresetsError::Invalid {
                message: "指定设备范围至少需要选择一台设备；整台设备请使用“整台设备”".into(),
            });
        }
        if device_ids.len() > MAX_SELECTED_DEVICES {
            return Err(PresetsError::Invalid {
                message: format!(
                    "指定设备范围最多支持 {MAX_SELECTED_DEVICES} 台设备（当前 {} 台）",
                    device_ids.len()
                ),
            });
        }
        let mut seen = BTreeSet::new();
        for id in device_ids {
            if id.is_empty() {
                return Err(PresetsError::Invalid {
                    message: "设备 ID 不能为空".into(),
                });
            }
            if id.chars().count() > MAX_DEVICE_ID_CHARS {
                return Err(PresetsError::Invalid {
                    message: format!("设备 ID 过长（最多 {MAX_DEVICE_ID_CHARS} 个字符）"),
                });
            }
            if id.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(PresetsError::Invalid {
                    message: "设备 ID 不能包含空白或控制字符".into(),
                });
            }
            if !seen.insert(id.as_str()) {
                return Err(PresetsError::Invalid {
                    message: format!("设备 ID 重复：{id}"),
                });
            }
        }
        Ok(())
    }
}

/// Whether captured HTTP(S) content is persisted.
///
/// Default is `SaveContent`, preserving the historical HTTP proxy behavior.
/// `MetadataOnly` sets `Rules::metadata_only` on the capture runtime: request
/// bodies, response bodies and WebSocket payloads are not stored; methods,
/// URLs, headers, status codes and timings still are. Already-stored history
/// is never deleted by switching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentMode {
    SaveContent,
    MetadataOnly,
}

impl ContentMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SaveContent => "save_content",
            Self::MetadataOnly => "metadata_only",
        }
    }
}

/// Identity of one user-facing preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetId {
    BlockQuic,
    DeviceScope,
    AppClassification,
    ContentMode,
}

impl PresetId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BlockQuic => "block_quic",
            Self::DeviceScope => "device_scope",
            Self::AppClassification => "app_classification",
            Self::ContentMode => "content_mode",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BlockQuic => "阻断 QUIC",
            Self::DeviceScope => "设备范围",
            Self::AppClassification => "应用标签归类",
            Self::ContentMode => "只记录元数据",
        }
    }
}

/// Effective state of a preset on the current transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetState {
    /// Toggleable and currently enabled (for `DeviceScope`: a specific
    /// device selection is active).
    On,
    /// Toggleable and currently disabled (for `DeviceScope`: whole-device /
    /// all devices, i.e. no specific selection).
    Off,
    /// Always applied by the backend and not toggleable (e.g. WireGuard
    /// always blocks UDP/QUIC; app classification is always label-only).
    FixedOn,
    /// Not available on this transport. The preset must not be presented as
    /// a switch that can succeed; `RulePreset::reason` explains why.
    Unsupported,
}

impl PresetState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::FixedOn => "fixed_on",
            Self::Unsupported => "unsupported",
        }
    }
}

/// One preset as presented to the user. Every field is authored from real
/// backend behavior; nothing here claims a capability the engine lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePreset {
    pub id: PresetId,
    /// User-readable name.
    pub name: String,
    /// User-readable description of what the preset does.
    pub description: String,
    /// Where the preset applies (transport / connection scope).
    pub scope: String,
    /// Honest limitations of the capability.
    pub limitation: String,
    /// Whether the current backend supports the preset at all.
    pub supported: bool,
    /// Whether the user may toggle/select it on the current transport.
    /// `false` for fixed behavior and unsupported presets.
    pub toggleable: bool,
    /// Current effective state on the current transport.
    pub state: PresetState,
    /// Current effective value in user-readable form.
    pub current: String,
    /// Why the preset is unsupported or fixed. `None` when it is a normal
    /// toggleable preset.
    pub reason: Option<String>,
}

/// A non-fatal note produced while applying presets (for example: "takes
/// effect after restarting the gateway", or "fixed on this transport").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetNotice {
    pub preset: PresetId,
    pub message: String,
}

/// Persisted preset document plus the transport mapping.
///
/// Explicit defaults (also used when the file does not exist yet):
/// * `schema_version = 1`
/// * `block_quic = false`
/// * `device_scope = All` (整台设备)
/// * `content_mode = SaveContent` (保存请求/响应体，保持原有行为)
///
/// A present file must contain all four fields; unknown fields, duplicate
/// fields, wrong types, invalid values and unsupported versions are rejected
/// (never silently ignored or merged).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesPresets {
    pub schema_version: u32,
    pub block_quic: bool,
    pub device_scope: DeviceScope,
    pub content_mode: ContentMode,
}

impl Default for RulesPresets {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            block_quic: false,
            device_scope: DeviceScope::All,
            content_mode: ContentMode::SaveContent,
        }
    }
}

/// A registry device that can be named in the gateway `--devices` file. Built
/// by the host adapter from `Query::ListDevices` (`DeviceRecord::device_id`
/// and `source_ip`); only active sing-box devices with an IPv4 LAN address
/// should be offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceTarget {
    pub device_id: String,
    pub source_ip: String,
}

impl DeviceTarget {
    pub fn new(device_id: impl Into<String>, source_ip: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            source_ip: source_ip.into(),
        }
    }

    /// Build the selectable targets from the engine registry snapshot
    /// (`Query::ListDevices`): only active sing-box devices with an IPv4 LAN
    /// source address can be named in the gateway `--devices` file.
    /// WireGuard peers, revoked devices and address-less records are excluded
    /// rather than guessed at.
    pub fn from_device_records(records: &[proxybot_core::DeviceRecord]) -> Vec<Self> {
        records
            .iter()
            .filter(|record| {
                record.transport == proxybot_core::DeviceTransport::SingBox
                    && record.status == proxybot_core::DeviceStatus::Active
            })
            .filter_map(|record| match record.source_ip {
                Some(std::net::IpAddr::V4(ip)) => {
                    Some(Self::new(record.device_id.clone(), ip.to_string()))
                }
                _ => None,
            })
            .collect()
    }
}

/// Exact inputs for `StartOptions.{block_quic, devices}` derived from the
/// validated presets on a gateway transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayStartInputs {
    /// `StartOptions.block_quic` / `--block-quic` (sing-box gateway only).
    pub block_quic: bool,
    /// `StartOptions.devices` / `--devices`; `Some` only when the effective
    /// scope is `Selected` on the sing-box gateway and the generated file
    /// exists.
    pub devices: Option<PathBuf>,
}

/// Presets validated against one transport, with effective values (never a
/// requested value the transport cannot honor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedPresets {
    pub transport: RuleTransport,
    /// Effective `--block-quic` input: the persisted flag on the sing-box
    /// gateway, always `false` elsewhere (WireGuard blocks UDP/QUIC itself;
    /// the HTTP proxy cannot block QUIC and rejects the flag).
    pub block_quic: bool,
    /// Effective device scope (never `Selected` outside the sing-box gateway).
    pub device_scope: DeviceScope,
    /// Effective content mode for the local capture handler.
    pub content_mode: ContentMode,
    /// Non-fatal truthful notes about fixed/restart behavior.
    pub notices: Vec<PresetNotice>,
}

impl AppliedPresets {
    /// True when the capture handler must not persist bodies/content.
    pub fn metadata_only(&self) -> bool {
        self.content_mode == ContentMode::MetadataOnly
    }

    /// Apply the content switch to the shared runtime `Rules` value passed to
    /// `RuntimeConfig::new` (or reached through `CaptureRuntime::capture_state`).
    /// The flag is read per request, so subsequent requests pick it up
    /// without restarting the proxy.
    pub fn apply_to_rules(&self, rules: &mut Rules) {
        rules.set_metadata_only(self.metadata_only());
    }
}

/// Errors from loading, validating, saving or applying rule presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetsError {
    /// Read/write failure for a concrete path.
    Io { path: PathBuf, message: String },
    /// The document (or a value) is malformed or fails validation.
    Invalid { message: String },
    /// The file declares a schema version this build does not understand.
    UnsupportedVersion { found: i64 },
    /// A requested preset cannot take effect on the selected transport.
    Unsupported {
        preset: PresetId,
        transport: RuleTransport,
        reason: String,
    },
}

impl fmt::Display for PresetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, message } => {
                write!(f, "读写规则预设失败（{}）：{message}", path.display())
            }
            Self::Invalid { message } => write!(f, "规则预设无效：{message}"),
            Self::UnsupportedVersion { found } => write!(
                f,
                "规则预设文件版本 {found} 不受支持（当前只支持版本 {SCHEMA_VERSION}）"
            ),
            Self::Unsupported {
                preset,
                transport,
                reason,
            } => write!(
                f,
                "规则预设“{}”在当前模式（{}）不可用：{reason}",
                preset.label(),
                transport.label()
            ),
        }
    }
}

impl std::error::Error for PresetsError {}

/// `<data_dir>/rules/presets.json`
pub fn presets_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rules").join("presets.json")
}

/// `<data_dir>/rules/gateway-devices.json`
pub fn gateway_devices_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rules").join("gateway-devices.json")
}

impl RulesPresets {
    /// Validate the document shape and device scope.
    pub fn validate(&self) -> Result<(), PresetsError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(PresetsError::UnsupportedVersion {
                found: self.schema_version as i64,
            });
        }
        self.device_scope.validate()?;
        Ok(())
    }

    /// Load presets from `<data_dir>/rules/presets.json`.
    ///
    /// * Missing file → explicit defaults (`Ok(RulesPresets::default())`).
    /// * Unreadable file → `Err(PresetsError::Io)`.
    /// * Malformed JSON, unknown/duplicate/missing fields, invalid values or
    ///   unsupported version → `Err` (never silently replaced by defaults).
    pub fn load(data_dir: &Path) -> Result<Self, PresetsError> {
        let path = presets_path(data_dir);
        match fs::read_to_string(&path) {
            Ok(text) => Self::from_json(&text).map_err(|error| match error {
                PresetsError::Invalid { message } => PresetsError::Invalid {
                    message: format!("{message}（文件：{}）", path.display()),
                },
                other => other,
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(PresetsError::Io {
                path,
                message: error.to_string(),
            }),
        }
    }

    /// Validate and atomically write `<data_dir>/rules/presets.json`
    /// (temp file in the same directory + fsync + rename). The old file is
    /// left intact if validation or writing fails.
    pub fn save(&self, data_dir: &Path) -> Result<(), PresetsError> {
        self.validate()?;
        write_atomic(&presets_path(data_dir), self.to_json().as_bytes())
    }

    /// Serialize the documented JSON shape (stable field names, pretty
    /// printed, trailing newline).
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        out.push_str(&format!("  \"schema_version\": {},\n", self.schema_version));
        out.push_str(&format!("  \"block_quic\": {},\n", self.block_quic));
        match &self.device_scope {
            DeviceScope::All => {
                out.push_str("  \"device_scope\": {\n    \"kind\": \"all\"\n  },\n");
            }
            DeviceScope::Selected { device_ids } => {
                out.push_str("  \"device_scope\": {\n    \"kind\": \"selected\",\n");
                out.push_str("    \"device_ids\": [");
                for (index, id) in device_ids.iter().enumerate() {
                    if index == 0 {
                        out.push('\n');
                    }
                    out.push_str("      ");
                    out.push_str(&json_string(id));
                    if index + 1 < device_ids.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str("    ]\n  },\n");
            }
        }
        out.push_str(&format!(
            "  \"content_mode\": \"{}\"\n",
            self.content_mode.as_str()
        ));
        out.push_str("}\n");
        out
    }

    /// Parse and validate the persisted JSON shape. Strict: unknown fields,
    /// duplicate fields, missing fields and wrong types are errors.
    pub fn from_json(text: &str) -> Result<Self, PresetsError> {
        let root =
            JsonParser::new(text)
                .parse_document()
                .map_err(|message| PresetsError::Invalid {
                    message: format!("规则预设文件不是有效的 JSON：{message}"),
                })?;
        let JsonValue::Object(entries) = root else {
            return Err(PresetsError::Invalid {
                message: "规则预设文件的根必须是 JSON 对象".into(),
            });
        };
        let mut schema_version: Option<i64> = None;
        let mut block_quic: Option<bool> = None;
        let mut device_scope: Option<DeviceScope> = None;
        let mut content_mode: Option<ContentMode> = None;
        for (key, value) in entries {
            match key.as_str() {
                "schema_version" => {
                    let JsonValue::Number(number) = value else {
                        return Err(PresetsError::Invalid {
                            message: "schema_version 必须是整数".into(),
                        });
                    };
                    schema_version = Some(number);
                }
                "block_quic" => {
                    let JsonValue::Bool(flag) = value else {
                        return Err(PresetsError::Invalid {
                            message: "block_quic 必须是布尔值".into(),
                        });
                    };
                    block_quic = Some(flag);
                }
                "device_scope" => {
                    device_scope = Some(parse_device_scope(value)?);
                }
                "content_mode" => {
                    let JsonValue::String(value) = value else {
                        return Err(PresetsError::Invalid {
                            message: "content_mode 必须是字符串".into(),
                        });
                    };
                    content_mode = Some(match value.as_str() {
                        "save_content" => ContentMode::SaveContent,
                        "metadata_only" => ContentMode::MetadataOnly,
                        other => {
                            return Err(PresetsError::Invalid {
                                message: format!(
                                    "未知的 content_mode 值 {other:?}；只支持 save_content / metadata_only"
                                ),
                            });
                        }
                    });
                }
                other => {
                    return Err(PresetsError::Invalid {
                        message: format!(
                            "规则预设文件包含未知字段 {other:?}；为避免静默忽略，已拒绝加载"
                        ),
                    });
                }
            }
        }
        let schema_version = schema_version.ok_or_else(|| PresetsError::Invalid {
            message: "规则预设文件缺少字段 schema_version".into(),
        })?;
        if schema_version != SCHEMA_VERSION as i64 {
            return Err(PresetsError::UnsupportedVersion {
                found: schema_version,
            });
        }
        let block_quic = block_quic.ok_or_else(|| PresetsError::Invalid {
            message: "规则预设文件缺少字段 block_quic".into(),
        })?;
        let device_scope = device_scope.ok_or_else(|| PresetsError::Invalid {
            message: "规则预设文件缺少字段 device_scope".into(),
        })?;
        let content_mode = content_mode.ok_or_else(|| PresetsError::Invalid {
            message: "规则预设文件缺少字段 content_mode".into(),
        })?;
        let presets = Self {
            schema_version: SCHEMA_VERSION,
            block_quic,
            device_scope,
            content_mode,
        };
        presets.validate()?;
        Ok(presets)
    }

    /// Honest preset catalog for the selected transport. Always returns the
    /// four presets (block QUIC, device scope, app classification, content
    /// mode) with their real support/state/limitations.
    pub fn catalog(&self, transport: RuleTransport) -> Vec<RulePreset> {
        vec![
            self.block_quic_preset(transport),
            self.device_scope_preset(transport),
            self.app_classification_preset(),
            self.content_mode_preset(transport),
        ]
    }

    fn block_quic_preset(&self, transport: RuleTransport) -> RulePreset {
        let (state, supported, toggleable, reason) = match transport {
            RuleTransport::HttpProxy => (
                PresetState::Unsupported,
                false,
                false,
                Some(
                    "当前模式（HTTP 代理）无法阻断 QUIC：代理只处理主动指向本机的 TCP 请求，\
                     应用直连的 UDP/QUIC 不经过代理。要阻断 QUIC 请改用局域网透明网关。"
                        .into(),
                ),
            ),
            RuleTransport::GatewayWireGuard => (
                PresetState::FixedOn,
                true,
                false,
                Some(
                    "WireGuard 传输始终阻断 UDP/QUIC（失败关闭策略），该行为固定生效，无法关闭。"
                        .into(),
                ),
            ),
            RuleTransport::GatewaySingBox => (
                if self.block_quic {
                    PresetState::On
                } else {
                    PresetState::Off
                },
                true,
                true,
                None,
            ),
        };
        let (scope, limitation) = match transport {
            RuleTransport::HttpProxy => (
                "不适用（HTTP 代理只处理 TCP 请求）",
                "HTTP 代理无法阻断 QUIC；不会把该项显示为已生效。",
            ),
            RuleTransport::GatewaySingBox => (
                "局域网透明网关的新建连接（重启网关后生效）",
                "只阻断 UDP 443 的 QUIC；应用是否回退到 TCP 由应用决定，不能保证；\
                 不解密 QUIC 内容；修改后需要重启网关才能生效。",
            ),
            RuleTransport::GatewayWireGuard => (
                "WireGuard 接入的全部设备（固定生效）",
                "WireGuard 始终阻断 UDP 443 的 QUIC 和其他 UDP（失败关闭），\
                 这是固定行为，不受开关控制。",
            ),
        };
        RulePreset {
            id: PresetId::BlockQuic,
            name: "阻断 QUIC（尝试回退到 HTTPS over TCP）".into(),
            description: "阻止 UDP 443 的 QUIC 流量，让支持回退的应用改用 TCP，\
                          使它的 HTTPS 请求有机会进入捕获。"
                .into(),
            scope: scope.into(),
            limitation: limitation.into(),
            supported,
            toggleable,
            state,
            current: state_text(state),
            reason,
        }
    }

    fn device_scope_preset(&self, transport: RuleTransport) -> RulePreset {
        let (state, supported, toggleable, current, reason) = match transport {
            RuleTransport::HttpProxy => (
                PresetState::Unsupported,
                false,
                false,
                "不适用".to_string(),
                Some("HTTP 代理只处理主动把代理指向本机的客户端，无法按设备范围控制。".into()),
            ),
            RuleTransport::GatewayWireGuard => (
                PresetState::Unsupported,
                false,
                false,
                "不适用".to_string(),
                Some(
                    "WireGuard 的设备范围由已授权对端（VPN 配置）决定，不支持按设备范围选择。"
                        .into(),
                ),
            ),
            RuleTransport::GatewaySingBox => match &self.device_scope {
                DeviceScope::All => (
                    PresetState::Off,
                    true,
                    true,
                    "整台设备（全部接入设备）".to_string(),
                    None,
                ),
                DeviceScope::Selected { device_ids } => (
                    PresetState::On,
                    true,
                    true,
                    format!("已指定 {} 台设备", device_ids.len()),
                    None,
                ),
            },
        };
        RulePreset {
            id: PresetId::DeviceScope,
            name: "设备归属范围（整台设备 / 指定设备）".into(),
            description: "选择整台设备（所有接入设备）或指定设备。指定设备会为所选设备生成\
                          独立的设备归属，让捕获记录归到对应设备。"
                .into(),
            scope: match transport {
                RuleTransport::HttpProxy => "不适用",
                RuleTransport::GatewayWireGuard => "不适用",
                RuleTransport::GatewaySingBox => "局域网透明网关的新建连接（重启网关后生效）",
            }
            .into(),
            limitation: match transport {
                RuleTransport::HttpProxy | RuleTransport::GatewayWireGuard => {
                    "只有局域网透明网关支持按设备范围；当前模式不提供设备范围选择。"
                }
                RuleTransport::GatewaySingBox => {
                    "只影响设备归属：未列出的设备仍会被网关处理，只是不会归到指定设备；\
                     这不是拦截/放行名单；修改后需要重启网关才能生效。"
                }
            }
            .into(),
            supported,
            toggleable,
            state,
            current,
            reason,
        }
    }

    fn app_classification_preset(&self) -> RulePreset {
        RulePreset {
            id: PresetId::AppClassification,
            name: "应用标签归类（仅标记，不改路由）".into(),
            description: "按域名把捕获到的请求标记为对应应用。它只给记录打标签，\
                          不改变任何流量的路由，也不提供直通或绕过。"
                .into(),
            scope: "所有经本机捕获代理处理的 HTTP/HTTPS 请求".into(),
            limitation: "只按规则文件（rules/apps.yaml）归类域名；未匹配的域名不会归类；\
                         不按应用跳过或直通流量，不能用来绕过任何内容。"
                .into(),
            supported: true,
            toggleable: false,
            state: PresetState::FixedOn,
            current: "始终归类（仅标签）".into(),
            reason: None,
        }
    }

    fn content_mode_preset(&self, transport: RuleTransport) -> RulePreset {
        let metadata_only = self.content_mode == ContentMode::MetadataOnly;
        let (scope, limitation) = match transport {
            RuleTransport::HttpProxy => (
                "本机 HTTP 代理捕获层保存的请求/响应体与 WebSocket 负载",
                "关闭时（默认）按原有行为保存请求/响应体；开启后新处理的请求只保存方法、\
                 域名、路径、状态码、头等元数据，不再保存请求体、响应体与 WebSocket 负载，\
                 转发不受影响；已保存的历史记录不会自动删除；\
                 HTTPS 内容只有在设备信任证书且未被证书固定时才会被捕获。",
            ),
            RuleTransport::GatewaySingBox => (
                "本机捕获代理保存的 HTTP/HTTPS 请求/响应体与 WebSocket 负载\
                 （局域网透明网关转交给本机代理的流量同样生效）",
                "透明网关的底层流量记录始终只有连接元数据、不包含内容，不受此开关影响；\
                 此开关控制本机捕获代理保存的 HTTP/HTTPS 请求体、响应体与 WebSocket 负载；\
                 开启后已保存的历史记录不会自动删除；修改后对新请求生效，重启后保持。",
            ),
            RuleTransport::GatewayWireGuard => (
                "本机捕获代理保存的 HTTP/HTTPS 请求/响应体与 WebSocket 负载\
                 （WireGuard 转交给本机代理的 TCP 80/443 流量同样生效）",
                "WireGuard 的底层流量记录始终只有连接元数据、不包含内容，且始终阻断 UDP/QUIC，\
                 不受此开关影响；此开关控制本机捕获代理保存的请求体、响应体与 WebSocket 负载；\
                 开启后已保存的历史记录不会自动删除。",
            ),
        };
        RulePreset {
            id: PresetId::ContentMode,
            name: "只记录元数据（不保存请求/响应体）".into(),
            description: "开启后只保存方法、域名、路径、状态码、头等元数据，\
                          不保存请求体、响应体与 WebSocket 负载；流量转发不受影响。"
                .into(),
            scope: scope.into(),
            limitation: limitation.into(),
            supported: true,
            toggleable: true,
            state: if metadata_only {
                PresetState::On
            } else {
                PresetState::Off
            },
            current: if metadata_only {
                "仅元数据（不保存请求/响应体）".into()
            } else {
                "保存请求/响应体（默认）".into()
            },
            reason: None,
        }
    }

    /// Strictly validate the requested presets against a transport.
    ///
    /// Returns `Err(PresetsError::Unsupported { .. })` when an enabled preset
    /// cannot actually take effect on that transport:
    /// * `block_quic = true` on the HTTP proxy;
    /// * `device_scope = Selected(..)` anywhere except the sing-box gateway.
    ///
    /// Accepted-but-fixed behavior (WireGuard always blocking UDP/QUIC) is
    /// reported through `AppliedPresets::notices`, never as a toggleable
    /// value. `content_mode` is real on every transport because they all hand
    /// HTTP(S) traffic to the same capture handler that reads the switch.
    pub fn apply(&self, transport: RuleTransport) -> Result<AppliedPresets, PresetsError> {
        self.validate()?;
        let mut notices = Vec::new();
        match transport {
            RuleTransport::HttpProxy => {
                if self.block_quic {
                    return Err(PresetsError::Unsupported {
                        preset: PresetId::BlockQuic,
                        transport,
                        reason: "当前模式（HTTP 代理）无法阻断 QUIC：代理只处理主动指向本机的 TCP 请求，\
                                 应用直连的 UDP/QUIC 不经过代理。"
                            .into(),
                    });
                }
            }
            RuleTransport::GatewaySingBox => {
                if self.block_quic {
                    notices.push(PresetNotice {
                        preset: PresetId::BlockQuic,
                        message: "阻断 QUIC 在下次启动/重启网关后生效（只阻断 UDP 443，\
                                  不保证应用回退）"
                            .into(),
                    });
                }
            }
            RuleTransport::GatewayWireGuard => {
                notices.push(PresetNotice {
                    preset: PresetId::BlockQuic,
                    message: "WireGuard 始终阻断 UDP/QUIC（失败关闭策略），\
                              无需也无法通过开关改变"
                        .into(),
                });
            }
        }
        let device_scope = match (&self.device_scope, transport) {
            (DeviceScope::All, _) => DeviceScope::All,
            (DeviceScope::Selected { .. }, RuleTransport::GatewaySingBox) => {
                notices.push(PresetNotice {
                    preset: PresetId::DeviceScope,
                    message: "设备范围在下次启动/重启网关后生效；未列出的设备仍会被网关处理，\
                              只是不会归到指定设备（不是拦截/放行名单）"
                        .into(),
                });
                self.device_scope.clone()
            }
            (DeviceScope::Selected { .. }, _) => {
                return Err(PresetsError::Unsupported {
                    preset: PresetId::DeviceScope,
                    transport,
                    reason: "只有局域网透明网关支持按设备归属（per-device 归属文件）；\
                             HTTP 代理与 WireGuard 不支持指定设备范围。"
                        .into(),
                });
            }
        };
        let block_quic = match transport {
            RuleTransport::GatewaySingBox => self.block_quic,
            RuleTransport::HttpProxy | RuleTransport::GatewayWireGuard => false,
        };
        Ok(AppliedPresets {
            transport,
            block_quic,
            device_scope,
            content_mode: self.content_mode,
            notices,
        })
    }

    /// Apply the content-capture switch to the runtime `Rules` value shared
    /// with the capture handler. Call this before building `RuntimeConfig`
    /// (and again whenever the preset is saved while the proxy is running).
    /// Only `content_mode` is involved, so unsupported gateway-policy presets
    /// never block proxy startup.
    pub fn apply_capture_policy(&self, rules: &mut Rules) {
        rules.set_metadata_only(self.content_mode == ContentMode::MetadataOnly);
    }

    /// Produce the exact `StartOptions.{block_quic, devices}` inputs for a
    /// gateway start.
    ///
    /// * Strictly validates the presets for `transport` (unsupported presets
    ///   are errors, never ignored).
    /// * For the sing-box gateway with `Selected` device scope, the generated
    ///   devices file must already exist at `devices_path` (see
    ///   [`RulesPresets::write_gateway_devices_file`]); otherwise this returns
    ///   an error instead of silently starting with whole-device scope.
    /// * WireGuard/HTTP proxy never receive a devices file and never receive
    ///   `block_quic = true`; the daemon's fixed policy is independent.
    pub fn gateway_start_inputs(
        &self,
        transport: RuleTransport,
        devices_path: &Path,
    ) -> Result<GatewayStartInputs, PresetsError> {
        let applied = self.apply(transport)?;
        let devices = match (transport, &applied.device_scope) {
            (RuleTransport::GatewaySingBox, DeviceScope::Selected { .. }) => {
                if !devices_path.is_file() {
                    return Err(PresetsError::Invalid {
                        message: format!(
                            "已选择指定设备，但设备范围文件 {} 不存在；请先保存/应用规则预设以生成该文件",
                            devices_path.display()
                        ),
                    });
                }
                // The engine's own `--devices` loader is the single validator
                // the supervisor uses. A corrupt/empty/overlapping file must
                // fail the start instead of silently falling back to the
                // whole-device/default config.
                if let Err(error) =
                    proxybot_engine::gateway::singbox_config::load_devices(devices_path)
                {
                    return Err(PresetsError::Invalid {
                        message: format!(
                            "设备范围文件 {} 无法被网关读取：{error}",
                            devices_path.display()
                        ),
                    });
                }
                Some(devices_path.to_path_buf())
            }
            _ => None,
        };
        Ok(GatewayStartInputs {
            block_quic: applied.block_quic,
            devices,
        })
    }

    /// Write (or remove) the profile-owned gateway `--devices` file according
    /// to the effective device scope.
    ///
    /// * `Selected` on the sing-box gateway: resolves each selected device id
    ///   against `targets`, requires a valid non-loopback/non-multicast IPv4
    ///   `source_ip` per device (no overlapping addresses), and atomically
    ///   writes `{"devices":[{"device_key":"dN","source_ip_cidr":"IP/32","client_ip":"IP"},...]}`.
    ///   Returns `Some(devices_path)`.
    /// * `All` (or any transport that does not use a devices file): removes a
    ///   stale file at `devices_path` so a previous selection can never keep
    ///   applying, and returns `None`.
    ///
    /// Only device ids and LAN addresses from the caller's registry snapshot
    /// are written; no keys or secrets.
    pub fn write_gateway_devices_file(
        &self,
        transport: RuleTransport,
        targets: &[DeviceTarget],
        devices_path: &Path,
    ) -> Result<Option<PathBuf>, PresetsError> {
        let applied = self.apply(transport)?;
        let DeviceScope::Selected { device_ids } = &applied.device_scope else {
            remove_file_if_exists(devices_path)?;
            return Ok(None);
        };
        // `apply` guarantees Selected only survives on the sing-box gateway.
        debug_assert_eq!(transport, RuleTransport::GatewaySingBox);
        match render_gateway_devices_json(device_ids, targets) {
            Ok(json) => {
                write_atomic(devices_path, json.as_bytes())?;
                Ok(Some(devices_path.to_path_buf()))
            }
            Err(error) => {
                // The persisted selection can no longer be represented by the
                // current device registry (revoked/removed device, unusable or
                // duplicate address). Remove any previous devices file so a
                // stale selection cannot keep applying; the error tells the
                // caller the selection must be fixed or reset to All.
                remove_file_if_exists(devices_path)?;
                Err(error)
            }
        }
    }

    /// Reconcile the profile-owned gateway devices file with a fresh device
    /// registry snapshot before a gateway start or rule save.
    ///
    /// * `All` (or a transport without a devices file) removes a stale file.
    /// * `Selected` rebuilds it from the current active sing-box IPv4 devices:
    ///   an address change rewrites the file with the new `/32` source CIDR,
    ///   while a selected device that was revoked, removed or has no usable
    ///   address makes this return an error and removes the stale file so it
    ///   cannot silently keep applying.
    ///
    /// Only device ids and current LAN addresses from the caller's fresh
    /// `DeviceRecord` snapshot are written; no keys or secrets.
    pub fn reconcile_gateway_devices_file(
        &self,
        transport: RuleTransport,
        records: &[DeviceRecord],
        devices_path: &Path,
    ) -> Result<Option<PathBuf>, PresetsError> {
        let targets = DeviceTarget::from_device_records(records);
        self.write_gateway_devices_file(transport, &targets, devices_path)
    }

    /// The single direct/helper gateway-start reconciliation flow (MIN-99):
    /// rebuild/remove the profile `--devices` file from one immutable device
    /// registry snapshot, then validate the exact start inputs the supervisor
    /// will consume. Both the direct engine backend and the privileged helper
    /// call this method; an invalid/stale snapshot must be rejected by the
    /// caller before reaching here.
    pub fn reconcile_singbox_start_inputs(
        &self,
        data_dir: &Path,
        records: &[DeviceRecord],
    ) -> Result<GatewayStartInputs, PresetsError> {
        let transport = RuleTransport::GatewaySingBox;
        let devices_path = gateway_devices_path(data_dir);
        self.reconcile_gateway_devices_file(transport, records, &devices_path)?;
        self.gateway_start_inputs(transport, &devices_path)
    }

    /// Pure in-memory validation/normalization of the `--devices` payload for
    /// one registry snapshot. No filesystem write/remove is performed. The
    /// helper uses this and writes the resulting bytes only into its own
    /// root-owned state directory; the non-privileged app uses the same
    /// renderer when maintaining its profile `gateway-devices.json`.
    pub fn render_gateway_devices_for_records(
        &self,
        transport: RuleTransport,
        records: &[DeviceRecord],
    ) -> Result<Option<String>, PresetsError> {
        let applied = self.apply(transport)?;
        let DeviceScope::Selected { device_ids } = &applied.device_scope else {
            return Ok(None);
        };
        debug_assert_eq!(transport, RuleTransport::GatewaySingBox);
        let targets = DeviceTarget::from_device_records(records);
        render_gateway_devices_json(device_ids, &targets).map(Some)
    }
}

fn render_gateway_devices_json(
    device_ids: &[String],
    targets: &[DeviceTarget],
) -> Result<String, PresetsError> {
    let mut entries: Vec<(String, Ipv4Addr)> = Vec::new();
    for (index, id) in device_ids.iter().enumerate() {
        let target = targets
            .iter()
            .find(|target| &target.device_id == id)
            .ok_or_else(|| PresetsError::Invalid {
                message: format!(
                    "所选设备 {id} 不在当前设备列表中（可能已被移除或尚未注册）；请重新选择设备"
                ),
            })?;
        let ip: Ipv4Addr = target
            .source_ip
            .parse()
            .map_err(|_| PresetsError::Invalid {
                message: format!(
                    "所选设备 {id} 的局域网地址 {:?} 不是有效的 IPv4 地址；无法生成设备范围",
                    target.source_ip
                ),
            })?;
        if ip.is_unspecified() || ip.is_loopback() || ip.is_broadcast() || ip.is_multicast() {
            return Err(PresetsError::Invalid {
                message: format!(
                    "所选设备 {id} 的地址 {ip} 不是可用的局域网设备地址；无法生成设备范围"
                ),
            });
        }
        if entries.iter().any(|(_, existing)| *existing == ip) {
            return Err(PresetsError::Invalid {
                message: format!("所选设备 {id} 与其他所选设备使用了相同的局域网地址 {ip}"),
            });
        }
        entries.push((format!("d{}", index + 1), ip));
    }
    let mut json = String::from("{\"devices\":[");
    for (index, (key, ip)) in entries.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push_str("{\"device_key\":");
        json.push_str(&json_string(key));
        json.push_str(",\"source_ip_cidr\":");
        json.push_str(&json_string(&format!("{ip}/32")));
        json.push_str(",\"client_ip\":");
        json.push_str(&json_string(&ip.to_string()));
        json.push('}');
    }
    json.push_str("]}\n");
    Ok(json)
}

fn state_text(state: PresetState) -> String {
    match state {
        PresetState::On => "已开启",
        PresetState::Off => "已关闭",
        PresetState::FixedOn => "始终生效（固定）",
        PresetState::Unsupported => "不可用",
    }
    .to_string()
}

fn parse_device_scope(value: JsonValue) -> Result<DeviceScope, PresetsError> {
    let JsonValue::Object(entries) = value else {
        return Err(PresetsError::Invalid {
            message: "device_scope 必须是 JSON 对象".into(),
        });
    };
    let mut kind: Option<String> = None;
    let mut device_ids: Option<Vec<String>> = None;
    for (key, value) in entries {
        match key.as_str() {
            "kind" => {
                let JsonValue::String(value) = value else {
                    return Err(PresetsError::Invalid {
                        message: "device_scope.kind 必须是字符串".into(),
                    });
                };
                kind = Some(value);
            }
            "device_ids" => {
                let JsonValue::Array(items) = value else {
                    return Err(PresetsError::Invalid {
                        message: "device_scope.device_ids 必须是字符串数组".into(),
                    });
                };
                let mut ids = Vec::with_capacity(items.len());
                for item in items {
                    let JsonValue::String(id) = item else {
                        return Err(PresetsError::Invalid {
                            message: "device_scope.device_ids 的每一项都必须是字符串".into(),
                        });
                    };
                    ids.push(id);
                }
                device_ids = Some(ids);
            }
            other => {
                return Err(PresetsError::Invalid {
                    message: format!(
                        "device_scope 包含未知字段 {other:?}；为避免静默忽略，已拒绝加载"
                    ),
                });
            }
        }
    }
    let kind = kind.ok_or_else(|| PresetsError::Invalid {
        message: "device_scope 缺少字段 kind".into(),
    })?;
    match kind.as_str() {
        "all" => {
            if device_ids.is_some() {
                return Err(PresetsError::Invalid {
                    message: "device_scope.kind 为 all 时不能同时提供 device_ids".into(),
                });
            }
            Ok(DeviceScope::All)
        }
        "selected" => {
            let device_ids = device_ids.ok_or_else(|| PresetsError::Invalid {
                message: "device_scope.kind 为 selected 时必须提供 device_ids".into(),
            })?;
            Ok(DeviceScope::Selected { device_ids })
        }
        other => Err(PresetsError::Invalid {
            message: format!("未知的 device_scope.kind 值 {other:?}；只支持 all / selected"),
        }),
    }
}

fn remove_file_if_exists(path: &Path) -> Result<(), PresetsError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PresetsError::Io {
            path: path.to_path_buf(),
            message: error.to_string(),
        }),
    }
}

/// Atomic same-directory write: temp file + fsync + rename. Leaves the old
/// file in place on any failure and always cleans up the temp file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PresetsError> {
    let Some(parent) = path.parent() else {
        return Err(PresetsError::Io {
            path: path.to_path_buf(),
            message: "目标路径没有父目录".into(),
        });
    };
    fs::create_dir_all(parent).map_err(|error| PresetsError::Io {
        path: parent.to_path_buf(),
        message: error.to_string(),
    })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| PresetsError::Io {
            path: path.to_path_buf(),
            message: "目标路径没有有效文件名".into(),
        })?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp = parent.join(format!(".{file_name}.tmp-{}-{nanos}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        // `create_new` refuses an existing path or a symlink planted at the
        // temporary name; the atomic rename replaces the destination entry
        // itself and never follows a destination symlink.
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o644);
        }
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        if let Ok(directory) = fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(PresetsError::Io {
            path: path.to_path_buf(),
            message: error.to_string(),
        });
    }
    Ok(())
}

/// Escape a string as a JSON string literal (quoted).
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Minimal JSON value for the fixed preset document shape (std-only; the
/// desktop crate has no direct serde dependency).
#[derive(Debug, Clone, PartialEq, Eq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(i64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn parse_document(mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("文件末尾存在多余内容（位置 {}）", self.pos));
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(byte)
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.next_byte() {
            Some(byte) if byte == expected => Ok(()),
            Some(byte) => Err(format!(
                "位置 {} 处期望 {:?}，实际是 {:?}",
                self.pos, expected as char, byte as char
            )),
            None => Err("文件提前结束".into()),
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => Ok(JsonValue::String(self.parse_string()?)),
            Some(b't') => {
                self.expect_literal("true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_literal("false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_literal("null")?;
                Ok(JsonValue::Null)
            }
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(_) => Err(format!("位置 {} 处的字符无效", self.pos)),
            None => Err("文件提前结束".into()),
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), String> {
        let end = self.pos + literal.len();
        if self.bytes.get(self.pos..end) == Some(literal.as_bytes()) {
            self.pos = end;
            Ok(())
        } else {
            Err(format!("位置 {} 处无法识别的字面量", self.pos))
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return Err(format!("位置 {start} 处的数字无效"));
        }
        if matches!(self.peek(), Some(b'.') | Some(b'e') | Some(b'E')) {
            return Err(format!("位置 {start} 处只支持整数字段"));
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "文件不是有效的 UTF-8".to_string())?;
        let number = text
            .parse::<i64>()
            .map_err(|_| format!("位置 {start} 处的整数超出范围"))?;
        Ok(JsonValue::Number(number))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.next_byte() {
                Some(b'"') => return Ok(out),
                Some(b'\\') => {
                    let escape = self.next_byte().ok_or("字符串转义不完整")?;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let high = self.parse_hex4()?;
                            let code = if (0xD800..=0xDBFF).contains(&high) {
                                if self.next_byte() != Some(b'\\') || self.next_byte() != Some(b'u')
                                {
                                    return Err("无效的 Unicode 代理对".into());
                                }
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("无效的 Unicode 代理对".into());
                                }
                                0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                            } else {
                                high
                            };
                            let ch = char::from_u32(code)
                                .ok_or_else(|| "无效的 Unicode 转义".to_string())?;
                            out.push(ch);
                        }
                        _ => return Err(format!("不支持的字符串转义 \\{}", escape as char)),
                    }
                }
                Some(byte) if byte < 0x20 => {
                    return Err("字符串中包含未转义的控制字符".into());
                }
                Some(_) => {
                    // Step back and decode one UTF-8 scalar from the input.
                    self.pos -= 1;
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "文件不是有效的 UTF-8".to_string())?;
                    let ch = rest.chars().next().ok_or("字符串提前结束")?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
                None => return Err("字符串未闭合".into()),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let end = self.pos + 4;
        let slice = self.bytes.get(self.pos..end).ok_or("Unicode 转义不完整")?;
        let text = std::str::from_utf8(slice).map_err(|_| "Unicode 转义无效".to_string())?;
        let value = u32::from_str_radix(text, 16).map_err(|_| "Unicode 转义无效".to_string())?;
        self.pos = end;
        Ok(value)
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.expect(b'{')?;
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("位置 {} 处对象的键必须是字符串", self.pos));
            }
            let key = self.parse_string()?;
            if entries.iter().any(|(existing, _)| existing == &key) {
                return Err(format!("对象包含重复字段 {key:?}"));
            }
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => return Ok(JsonValue::Object(entries)),
                _ => return Err("对象缺少逗号或右花括号".into()),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => return Ok(JsonValue::Array(items)),
                _ => return Err("数组缺少逗号或右方括号".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "proxybot-rules-presets-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn selected(ids: &[&str]) -> DeviceScope {
        DeviceScope::Selected {
            device_ids: ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn defaults_are_explicit_and_missing_file_loads_defaults() {
        let defaults = RulesPresets::default();
        assert_eq!(defaults.schema_version, 1);
        assert!(!defaults.block_quic);
        assert_eq!(defaults.device_scope, DeviceScope::All);
        assert_eq!(defaults.content_mode, ContentMode::SaveContent);

        let dir = temp_dir("defaults");
        assert!(!presets_path(&dir).exists());
        let loaded = RulesPresets::load(&dir).unwrap();
        assert_eq!(loaded, defaults);
        // Loading defaults must not create the file as a side effect.
        assert!(!presets_path(&dir).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_round_trip_preserves_all_fields() {
        let presets = RulesPresets {
            block_quic: true,
            device_scope: selected(&["singbox:tun:lan:inst:1:192.168.3.190", "dev-b"]),
            content_mode: ContentMode::MetadataOnly,
            ..RulesPresets::default()
        };
        presets.validate().unwrap();
        let json = presets.to_json();
        assert!(json.contains("\"schema_version\": 1"));
        assert!(json.contains("\"block_quic\": true"));
        assert!(json.contains("\"kind\": \"selected\""));
        assert!(json.contains("\"content_mode\": \"metadata_only\""));
        let parsed = RulesPresets::from_json(&json).unwrap();
        assert_eq!(parsed, presets);

        let dir = temp_dir("roundtrip");
        presets.save(&dir).unwrap();
        assert!(presets_path(&dir).is_file());
        // No temp files left behind.
        let entries: Vec<_> = fs::read_dir(dir.join("rules"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["presets.json".to_string()]);
        assert_eq!(RulesPresets::load(&dir).unwrap(), presets);

        // Whole-device default round-trips too.
        let all = RulesPresets::default();
        assert_eq!(RulesPresets::from_json(&all.to_json()).unwrap(), all);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_unknown_and_incomplete_preference_files_fail_loudly() {
        // Unknown top-level field.
        let unknown = RulesPresets::default().to_json().replacen(
            "\"schema_version\": 1,",
            "\"schema_version\": 1, \"bypass\": true,",
            1,
        );
        let error = RulesPresets::from_json(&unknown).unwrap_err();
        assert!(matches!(error, PresetsError::Invalid { .. }));
        assert!(error.to_string().contains("bypass"));

        // Unknown nested field.
        let nested = RulesPresets::default().to_json().replacen(
            "\"kind\": \"all\"",
            "\"kind\": \"all\", \"bypass\": true",
            1,
        );
        assert!(matches!(
            RulesPresets::from_json(&nested),
            Err(PresetsError::Invalid { .. })
        ));

        // Empty selection is invalid.
        let empty_selected = r#"{
            "schema_version": 1,
            "block_quic": false,
            "device_scope": {"kind": "selected", "device_ids": []},
            "content_mode": "save_content"
        }"#;
        assert!(matches!(
            RulesPresets::from_json(empty_selected),
            Err(PresetsError::Invalid { .. })
        ));

        // Duplicate, missing, wrong-typed and trailing data.
        let duplicate = r#"{"schema_version":1,"schema_version":1,"block_quic":false,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#;
        assert!(RulesPresets::from_json(duplicate).is_err());
        assert!(RulesPresets::from_json(r#"{"schema_version":1}"#).is_err());
        assert!(
            RulesPresets::from_json(r#"{"schema_version":"1","block_quic":false,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#).is_err()
        );
        assert!(
            RulesPresets::from_json(r#"{"schema_version":1,"block_quic":false,"device_scope":{"kind":"all"},"content_mode":"save_content"} trailing"#).is_err()
        );
        assert!(RulesPresets::from_json("not json").is_err());
        assert!(RulesPresets::from_json("[]").is_err());

        // Unsupported schema version.
        let future = r#"{"schema_version":2,"block_quic":false,"device_scope":{"kind":"all"},"content_mode":"save_content"}"#;
        assert_eq!(
            RulesPresets::from_json(future).unwrap_err(),
            PresetsError::UnsupportedVersion { found: 2 }
        );

        // Corrupt file on disk is reported, not silently replaced with defaults.
        let dir = temp_dir("corrupt");
        fs::create_dir_all(dir.join("rules")).unwrap();
        fs::write(presets_path(&dir), "{ broken").unwrap();
        assert!(matches!(
            RulesPresets::load(&dir),
            Err(PresetsError::Invalid { .. })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_device_ids_are_rejected_before_persistence_or_use() {
        let dir = temp_dir("invalid-ids");
        for bad in [
            selected(&[]),
            selected(&["dev-a", "dev-a"]),
            selected(&["has space"]),
            selected(&["has\nnewline"]),
            selected(&["nul\u{0000}byte"]),
            selected(&[&"x".repeat(MAX_DEVICE_ID_CHARS + 1)]),
            selected(&[""]),
        ] {
            let presets = RulesPresets {
                device_scope: bad,
                ..RulesPresets::default()
            };
            assert!(
                matches!(presets.validate(), Err(PresetsError::Invalid { .. })),
                "invalid device scope must fail validation"
            );
            assert!(presets.apply(RuleTransport::GatewaySingBox).is_err());
            assert!(presets.save(&dir).is_err());
            assert!(!presets_path(&dir).exists());
        }
        let too_many: Vec<String> = (0..=MAX_SELECTED_DEVICES)
            .map(|index| format!("dev-{index}"))
            .collect();
        let presets = RulesPresets {
            device_scope: DeviceScope::Selected {
                device_ids: too_many,
            },
            ..RulesPresets::default()
        };
        assert!(matches!(
            presets.validate(),
            Err(PresetsError::Invalid { .. })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_presets_are_rejected_per_transport_and_fixed_behavior_is_reported() {
        let quic = RulesPresets {
            block_quic: true,
            ..RulesPresets::default()
        };
        // HTTP proxy cannot block QUIC: strict rejection, never a fake success.
        let error = quic.apply(RuleTransport::HttpProxy).unwrap_err();
        assert!(matches!(
            error,
            PresetsError::Unsupported {
                preset: PresetId::BlockQuic,
                transport: RuleTransport::HttpProxy,
                ..
            }
        ));
        // Sing-box gateway applies the real --block-quic flag.
        let applied = quic.apply(RuleTransport::GatewaySingBox).unwrap();
        assert!(applied.block_quic);
        assert!(
            applied
                .notices
                .iter()
                .any(|n| n.preset == PresetId::BlockQuic)
        );
        let inputs = quic
            .gateway_start_inputs(
                RuleTransport::GatewaySingBox,
                &gateway_devices_path(&temp_dir("unused")),
            )
            .unwrap();
        assert!(inputs.block_quic);
        assert_eq!(inputs.devices, None);
        // WireGuard always blocks UDP/QUIC independently of the flag.
        let applied = quic.apply(RuleTransport::GatewayWireGuard).unwrap();
        assert!(
            !applied.block_quic,
            "WireGuard must not claim a toggleable --block-quic"
        );
        assert!(
            applied
                .notices
                .iter()
                .any(|n| n.preset == PresetId::BlockQuic && n.message.contains("始终阻断"))
        );
        let inputs = quic
            .gateway_start_inputs(
                RuleTransport::GatewayWireGuard,
                &gateway_devices_path(&temp_dir("unused")),
            )
            .unwrap();
        assert!(!inputs.block_quic);
        assert_eq!(inputs.devices, None);
        // Defaults apply cleanly everywhere.
        let defaults = RulesPresets::default();
        for transport in [
            RuleTransport::HttpProxy,
            RuleTransport::GatewaySingBox,
            RuleTransport::GatewayWireGuard,
        ] {
            assert!(defaults.apply(transport).is_ok());
        }

        // Selected device scope is only real on the sing-box gateway.
        let scoped = RulesPresets {
            device_scope: selected(&["dev-a"]),
            ..RulesPresets::default()
        };
        for transport in [RuleTransport::HttpProxy, RuleTransport::GatewayWireGuard] {
            let error = scoped.apply(transport).unwrap_err();
            assert!(matches!(
                error,
                PresetsError::Unsupported {
                    preset: PresetId::DeviceScope,
                    ..
                }
            ));
        }
        assert!(scoped.apply(RuleTransport::GatewaySingBox).is_ok());
    }

    #[test]
    fn device_scope_selected_generates_real_gateway_devices_file() {
        let dir = temp_dir("devices");
        let devices_path = gateway_devices_path(&dir);
        let presets = RulesPresets {
            block_quic: true,
            device_scope: selected(&["dev-a", "dev-b"]),
            ..RulesPresets::default()
        };
        let targets = vec![
            DeviceTarget::new("dev-a", "192.168.3.190"),
            DeviceTarget::new("dev-b", "192.168.3.191"),
            DeviceTarget::new("unselected", "192.168.3.192"),
        ];
        let written = presets
            .write_gateway_devices_file(RuleTransport::GatewaySingBox, &targets, &devices_path)
            .unwrap();
        assert_eq!(written, Some(devices_path.clone()));
        let text = fs::read_to_string(&devices_path).unwrap();
        assert_eq!(
            text,
            "{\"devices\":[{\"device_key\":\"d1\",\"source_ip_cidr\":\"192.168.3.190/32\",\"client_ip\":\"192.168.3.190\"},{\"device_key\":\"d2\",\"source_ip_cidr\":\"192.168.3.191/32\",\"client_ip\":\"192.168.3.191\"}]}\n"
        );
        assert!(
            !text.contains("192.168.3.192"),
            "unselected devices are not written"
        );

        // The generated file is a valid `--devices` document: parse it with
        // the same JSON codec shape the engine expects.
        let parsed = JsonParser::new(&text).parse_document().unwrap();
        let JsonValue::Object(root) = parsed else {
            panic!("root object")
        };
        let devices = root
            .into_iter()
            .find(|(key, _)| key == "devices")
            .map(|(_, value)| value)
            .unwrap();
        let JsonValue::Array(devices) = devices else {
            panic!("devices array")
        };
        assert_eq!(devices.len(), 2);

        // gateway_start_inputs needs the file to exist and returns it.
        let inputs = presets
            .gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
            .unwrap();
        assert_eq!(
            inputs,
            GatewayStartInputs {
                block_quic: true,
                devices: Some(devices_path.clone()),
            }
        );

        // Without the generated file, starting would silently fall back to
        // whole-device scope; refuse instead.
        let missing_path = dir.join("rules").join("missing-devices.json");
        assert!(matches!(
            presets.gateway_start_inputs(RuleTransport::GatewaySingBox, &missing_path),
            Err(PresetsError::Invalid { .. })
        ));

        // Unknown selected id, bad address, loopback and duplicates fail.
        let missing_target = vec![DeviceTarget::new("dev-a", "192.168.3.190")];
        assert!(
            presets
                .write_gateway_devices_file(
                    RuleTransport::GatewaySingBox,
                    &missing_target,
                    &devices_path
                )
                .is_err()
        );
        for bad_ip in [
            "not-an-ip",
            "192.168.3.190/24",
            "::1",
            "127.0.0.1",
            "0.0.0.0",
        ] {
            let bad = vec![
                DeviceTarget::new("dev-a", bad_ip),
                DeviceTarget::new("dev-b", "192.168.3.191"),
            ];
            assert!(
                presets
                    .write_gateway_devices_file(RuleTransport::GatewaySingBox, &bad, &devices_path)
                    .is_err(),
                "address {bad_ip} must be rejected"
            );
        }
        let duplicate_ip = vec![
            DeviceTarget::new("dev-a", "192.168.3.190"),
            DeviceTarget::new("dev-b", "192.168.3.190"),
        ];
        assert!(
            presets
                .write_gateway_devices_file(
                    RuleTransport::GatewaySingBox,
                    &duplicate_ip,
                    &devices_path
                )
                .is_err()
        );

        // Switching back to whole-device removes the stale file so the old
        // selection cannot keep applying.
        let all = RulesPresets::default();
        assert_eq!(
            all.write_gateway_devices_file(RuleTransport::GatewaySingBox, &targets, &devices_path)
                .unwrap(),
            None
        );
        assert!(!devices_path.exists());
        let inputs = all
            .gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
            .unwrap();
        assert_eq!(inputs.devices, None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Real engine registry path: active TUN device records drive the generated
    /// `--devices` file, an address change rewrites it with the new address,
    /// and a revoked/removed selection fails closed (the stale file is removed
    /// and gateway start inputs refuse) instead of keeping the old selection.
    #[test]
    fn revoked_removed_or_readdressed_selected_devices_fail_closed_and_refresh_real_gateway_devices()
     {
        use proxybot_core::{
            Confidence, DeviceResolution, DeviceStatus, DeviceTransport, IdentitySource,
        };
        use proxybot_engine::{Engine, ObservedPeer, PeerObservation};

        let dir = temp_dir("reconcile");
        let devices_path = gateway_devices_path(&dir);
        let engine = Engine::open(&dir.join("history.sqlite")).unwrap();
        let registry = engine.device_registry();
        let observation = PeerObservation {
            transport: DeviceTransport::SingBox,
            identity_source: IdentitySource::TunSourceIp,
            confidence: Confidence::Inferred,
            peer: ObservedPeer::TunSourceIp {
                client_ip: "192.168.3.190".parse().unwrap(),
                display_name: Some("Test phone".into()),
            },
            network: "lan".into(),
            generation: 1,
            instance_id: "min99-instance".into(),
        };
        let DeviceResolution::Active(device) =
            registry.observe_observation(&observation, 1_000).unwrap()
        else {
            panic!("active TUN observation must register a device");
        };
        assert_eq!(device.source_ip, Some("192.168.3.190".parse().unwrap()));
        let presets = RulesPresets {
            block_quic: true,
            device_scope: selected(&[&device.device_id]),
            ..RulesPresets::default()
        };

        // 1. Fresh engine registry snapshot -> real `--devices` file.
        let records = registry.list_devices().unwrap();
        let written = presets
            .reconcile_gateway_devices_file(RuleTransport::GatewaySingBox, &records, &devices_path)
            .unwrap();
        assert_eq!(written, Some(devices_path.clone()));
        let text = fs::read_to_string(&devices_path).unwrap();
        assert!(text.contains("192.168.3.190/32"));
        assert!(text.contains("\"device_key\":\"d1\""));
        // The engine's own loader (the supervisor's `--devices` validator) and
        // config builder accept the generated file and place the device rule
        // plus block_quic reject rule into the real sing-box config.
        let loaded = proxybot_engine::gateway::singbox_config::load_devices(&devices_path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].device_key, "d1");
        assert_eq!(loaded[0].source_ip_cidr, "192.168.3.190/32");
        let handoff = proxybot_engine::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "min99-rules",
            1,
            "lan/192.168.3.1/192.168.3.0/24",
        )
        .unwrap();
        let config = proxybot_engine::gateway::singbox_config::build_config_devices(
            "127.0.0.1:8088",
            "utun9",
            "127.0.0.1:8089",
            true,
            &loaded,
            &handoff,
        )
        .unwrap();
        let rules = config["route"]["rules"].as_array().unwrap();
        assert!(rules.iter().any(|rule| {
            rule["outbound"].as_str() == Some("proxybot-device-d1")
                && rule["source_ip_cidr"][0].as_str() == Some("192.168.3.190/32")
        }));
        assert!(rules.iter().any(|rule| {
            rule["network"][0].as_str() == Some("udp")
                && rule["port"].as_u64() == Some(443)
                && rule["action"].as_str() == Some("reject")
        }));
        assert_eq!(
            presets
                .gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
                .unwrap(),
            GatewayStartInputs {
                block_quic: true,
                devices: Some(devices_path.clone()),
            }
        );

        // 2. Address change for the same selected device id: the refreshed
        // registry snapshot rewrites the file with the new /32 and no stale IP.
        let mut moved = device.clone();
        moved.source_ip = Some("192.168.3.201".parse().unwrap());
        let written = presets
            .reconcile_gateway_devices_file(
                RuleTransport::GatewaySingBox,
                std::slice::from_ref(&moved),
                &devices_path,
            )
            .unwrap();
        assert_eq!(written, Some(devices_path.clone()));
        let text = fs::read_to_string(&devices_path).unwrap();
        assert!(text.contains("192.168.3.201/32"));
        assert!(!text.contains("192.168.3.190"));
        let loaded = proxybot_engine::gateway::singbox_config::load_devices(&devices_path).unwrap();
        assert_eq!(loaded[0].source_ip_cidr, "192.168.3.201/32");

        // 3. Revocation through the real registry API: the selected device is
        // no longer an active target, reconciliation fails and the stale file
        // is removed; gateway start refuses instead of using the old IP.
        let revoked = registry.revoke_device(&device.device_id).unwrap();
        assert_eq!(revoked.status, DeviceStatus::Revoked);
        let records = registry.list_devices().unwrap();
        let error = presets
            .reconcile_gateway_devices_file(RuleTransport::GatewaySingBox, &records, &devices_path)
            .unwrap_err();
        assert!(matches!(error, PresetsError::Invalid { .. }));
        assert!(
            !devices_path.exists(),
            "revoked selection must remove the stale devices file"
        );
        assert!(
            presets
                .gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
                .is_err()
        );

        // 4. Removal through the real registry API: a previously generated
        // file is removed and the selection fails closed once the record is gone.
        presets
            .write_gateway_devices_file(
                RuleTransport::GatewaySingBox,
                &[DeviceTarget::new(device.device_id.clone(), "192.168.3.201")],
                &devices_path,
            )
            .unwrap();
        assert!(devices_path.exists());
        assert!(registry.delete_device(&device.device_id).unwrap());
        let records = registry.list_devices().unwrap();
        assert!(records.is_empty());
        assert!(
            presets
                .reconcile_gateway_devices_file(
                    RuleTransport::GatewaySingBox,
                    &records,
                    &devices_path
                )
                .is_err()
        );
        assert!(
            !devices_path.exists(),
            "removed selection must remove the stale devices file"
        );

        // 5. Switching back to All with fresh active records removes any
        // previously generated file; start inputs then carry no devices file.
        let DeviceResolution::Active(fresh) =
            registry.observe_observation(&observation, 2_000).unwrap()
        else {
            panic!("re-observed TUN device must be active");
        };
        let selected_again = RulesPresets {
            device_scope: selected(&[&fresh.device_id]),
            ..RulesPresets::default()
        };
        let records = registry.list_devices().unwrap();
        assert_eq!(
            selected_again
                .reconcile_gateway_devices_file(
                    RuleTransport::GatewaySingBox,
                    &records,
                    &devices_path
                )
                .unwrap(),
            Some(devices_path.clone())
        );
        assert!(devices_path.exists());
        let all = RulesPresets::default();
        assert_eq!(
            all.reconcile_gateway_devices_file(
                RuleTransport::GatewaySingBox,
                &records,
                &devices_path
            )
            .unwrap(),
            None
        );
        assert!(!devices_path.exists());
        assert_eq!(
            all.gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path)
                .unwrap()
                .devices,
            None
        );

        // 6. A corrupt devices file is rejected by start inputs using the
        // engine's own `--devices` validator, never silently treated as All.
        fs::write(&devices_path, "{ corrupt").unwrap();
        assert!(matches!(
            selected_again.gateway_start_inputs(RuleTransport::GatewaySingBox, &devices_path),
            Err(PresetsError::Invalid { .. })
        ));

        let _ = engine.shutdown();
        let _ = engine.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_only_preset_really_switches_the_runtime_rules() {
        // Default: bodies are saved (existing behavior).
        let mut rules = Rules::default();
        assert!(!rules.metadata_only());
        RulesPresets::default().apply_capture_policy(&mut rules);
        assert!(!rules.metadata_only());

        // Content mode is real on every transport: all of them hand HTTP(S)
        // traffic to the same capture handler that reads the switch.
        let presets = RulesPresets {
            content_mode: ContentMode::MetadataOnly,
            ..RulesPresets::default()
        };
        for transport in [
            RuleTransport::HttpProxy,
            RuleTransport::GatewaySingBox,
            RuleTransport::GatewayWireGuard,
        ] {
            let applied = presets.apply(transport).unwrap();
            assert!(applied.metadata_only());
            let mut transport_rules = Rules::default();
            applied.apply_to_rules(&mut transport_rules);
            assert!(transport_rules.metadata_only(), "{transport:?}");
        }

        // The convenience helper sets the same runtime flag.
        presets.apply_capture_policy(&mut rules);
        assert!(rules.metadata_only());
        // A restart with the same presets re-applies it; classification still
        // works from the shared rules document.
        let mut reloaded = Rules::default();
        presets.apply_capture_policy(&mut reloaded);
        assert!(reloaded.metadata_only());
        // Saving/loading the preset round-trips the content mode.
        let dir = temp_dir("metadata");
        presets.save(&dir).unwrap();
        assert_eq!(
            RulesPresets::load(&dir).unwrap().content_mode,
            ContentMode::MetadataOnly
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_reports_truthful_support_and_never_exposes_fake_bypass() {
        let defaults = RulesPresets::default();
        for transport in [
            RuleTransport::HttpProxy,
            RuleTransport::GatewaySingBox,
            RuleTransport::GatewayWireGuard,
        ] {
            let catalog = defaults.catalog(transport);
            assert_eq!(catalog.len(), 4);
            let ids: Vec<_> = catalog.iter().map(|preset| preset.id).collect();
            assert_eq!(
                ids,
                vec![
                    PresetId::BlockQuic,
                    PresetId::DeviceScope,
                    PresetId::AppClassification,
                    PresetId::ContentMode
                ]
            );
            for preset in &catalog {
                assert!(!preset.name.is_empty());
                assert!(!preset.description.is_empty());
                assert!(!preset.scope.is_empty());
                assert!(!preset.limitation.is_empty());
                assert!(!preset.current.is_empty());
            }
            // App/domain rules are label-only: fixed, not a toggle, no bypass.
            let app = catalog
                .iter()
                .find(|preset| preset.id == PresetId::AppClassification)
                .unwrap();
            assert!(app.supported);
            assert!(!app.toggleable);
            assert_eq!(app.state, PresetState::FixedOn);
            assert!(app.limitation.contains("不改变") || app.limitation.contains("不按应用"));
            assert!(app.description.contains("不提供直通"));
            // Content mode is a real toggle on every transport.
            let content = catalog
                .iter()
                .find(|preset| preset.id == PresetId::ContentMode)
                .unwrap();
            assert!(content.supported && content.toggleable);
            assert_eq!(content.state, PresetState::Off);
            assert!(content.limitation.contains("元数据"));
        }

        // HTTP proxy: QUIC and device scope are unavailable with honest reasons.
        let http = defaults.catalog(RuleTransport::HttpProxy);
        let quic = http.iter().find(|p| p.id == PresetId::BlockQuic).unwrap();
        assert!(!quic.supported && !quic.toggleable);
        assert_eq!(quic.state, PresetState::Unsupported);
        assert!(
            quic.reason
                .as_deref()
                .unwrap_or("")
                .contains("无法阻断 QUIC")
        );
        let scope = http.iter().find(|p| p.id == PresetId::DeviceScope).unwrap();
        assert!(!scope.supported && !scope.toggleable);
        assert_eq!(scope.state, PresetState::Unsupported);

        // Sing-box gateway: QUIC toggle reflects the persisted flag.
        let enabled = RulesPresets {
            block_quic: true,
            device_scope: selected(&["dev-a", "dev-b"]),
            content_mode: ContentMode::MetadataOnly,
            ..RulesPresets::default()
        };
        let singbox = enabled.catalog(RuleTransport::GatewaySingBox);
        let quic = singbox
            .iter()
            .find(|p| p.id == PresetId::BlockQuic)
            .unwrap();
        assert!(quic.supported && quic.toggleable);
        assert_eq!(quic.state, PresetState::On);
        let scope = singbox
            .iter()
            .find(|p| p.id == PresetId::DeviceScope)
            .unwrap();
        assert!(scope.supported && scope.toggleable);
        assert_eq!(scope.state, PresetState::On);
        assert!(scope.current.contains("2"));
        assert!(scope.limitation.contains("不是拦截/放行名单"));
        let content = singbox
            .iter()
            .find(|p| p.id == PresetId::ContentMode)
            .unwrap();
        assert_eq!(content.state, PresetState::On);
        assert!(content.limitation.contains("始终只有连接元数据"));

        // WireGuard: QUIC is fixed-on and not toggleable; device scope is
        // unavailable; content switch still maps to the capture handler while
        // the fixed metadata-only flow evidence is stated.
        let wireguard = enabled.catalog(RuleTransport::GatewayWireGuard);
        let quic = wireguard
            .iter()
            .find(|p| p.id == PresetId::BlockQuic)
            .unwrap();
        assert!(quic.supported && !quic.toggleable);
        assert_eq!(quic.state, PresetState::FixedOn);
        assert!(quic.reason.as_deref().unwrap_or("").contains("始终阻断"));
        let scope = wireguard
            .iter()
            .find(|p| p.id == PresetId::DeviceScope)
            .unwrap();
        assert!(!scope.supported && !scope.toggleable);
        let content = wireguard
            .iter()
            .find(|p| p.id == PresetId::ContentMode)
            .unwrap();
        assert!(content.supported && content.toggleable);
        assert!(content.limitation.contains("始终只有连接元数据"));
        assert!(content.limitation.contains("始终阻断 UDP/QUIC"));
    }

    #[test]
    fn rule_transport_maps_gateway_ids_and_labels() {
        assert_eq!(
            RuleTransport::from_gateway(TransportId::SingBox),
            RuleTransport::GatewaySingBox
        );
        assert_eq!(
            RuleTransport::from_gateway(TransportId::WireGuard),
            RuleTransport::GatewayWireGuard
        );
        assert_eq!(RuleTransport::HttpProxy.as_str(), "http_proxy");
        assert_eq!(RuleTransport::GatewaySingBox.as_str(), "gateway_singbox");
        assert_eq!(
            RuleTransport::GatewayWireGuard.as_str(),
            "gateway_wireguard"
        );
        // Product copy avoids engine module names.
        for transport in [
            RuleTransport::HttpProxy,
            RuleTransport::GatewaySingBox,
            RuleTransport::GatewayWireGuard,
        ] {
            let label = transport.label();
            for forbidden in ["sing-box", "SingBox", "TUN", "pf", "LaunchDaemon"] {
                assert!(!label.contains(forbidden), "{label} contains {forbidden}");
            }
        }
    }

    #[test]
    fn device_targets_only_include_active_singbox_devices_with_ipv4() {
        use proxybot_core::{DeviceRecord, DeviceStatus, DeviceTransport};
        fn record(
            id: &str,
            transport: DeviceTransport,
            status: DeviceStatus,
            source_ip: Option<&str>,
        ) -> DeviceRecord {
            DeviceRecord {
                device_id: id.into(),
                transport,
                identity_source: "tun_source_ip".into(),
                confidence: "inferred".into(),
                public_key: None,
                tunnel_addr: None,
                source_ip: source_ip.map(|ip| ip.parse().unwrap()),
                display_name: id.into(),
                notes: String::new(),
                status,
                network: None,
                generation: None,
                instance_id: None,
                first_seen_at_ms: 0,
                last_seen_at_ms: 0,
                last_session_at_ms: None,
                session_count: 0,
                revoked_at_ms: None,
                created_at_ms: 0,
                updated_at_ms: 0,
            }
        }
        let records = vec![
            record(
                "singbox:tun:ok",
                DeviceTransport::SingBox,
                DeviceStatus::Active,
                Some("192.168.3.190"),
            ),
            record(
                "singbox:tun:revoked",
                DeviceTransport::SingBox,
                DeviceStatus::Revoked,
                Some("192.168.3.191"),
            ),
            record(
                "singbox:tun:no-ip",
                DeviceTransport::SingBox,
                DeviceStatus::Active,
                None,
            ),
            record(
                "wireguard:peer",
                DeviceTransport::WireGuard,
                DeviceStatus::Active,
                Some("10.7.0.10"),
            ),
        ];
        let targets = DeviceTarget::from_device_records(&records);
        assert_eq!(
            targets,
            vec![DeviceTarget::new("singbox:tun:ok", "192.168.3.190")]
        );
    }

    #[test]
    fn preset_files_never_store_secrets_or_unexpected_fields() {
        let presets = RulesPresets {
            block_quic: true,
            device_scope: selected(&["dev-a"]),
            content_mode: ContentMode::MetadataOnly,
            ..RulesPresets::default()
        };
        let json = presets.to_json();
        let parsed = JsonParser::new(&json).parse_document().unwrap();
        let JsonValue::Object(entries) = parsed else {
            panic!("root object")
        };
        let keys: Vec<_> = entries.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "schema_version",
                "block_quic",
                "device_scope",
                "content_mode"
            ]
        );
        for secret in [
            "private_key",
            "public_key",
            "secret",
            "token",
            "password",
            "passphrase",
        ] {
            assert!(
                !json.contains(secret),
                "preset JSON must not contain {secret}"
            );
        }
    }
}
