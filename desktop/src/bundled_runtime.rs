//! Bundled Desktop runtime components (MIN-96).
//!
//! The Desktop distribution ships its own capture/CA/gateway/WireGuard
//! components inside `ProxyBot.app/Contents/Resources`:
//!
//! * `bin/proxybot` — the Lite CLI sidecar that implements the Gateway
//!   supervisor, the WireGuard daemon and the capture/CA services
//!   (`Resources/bin/proxybot`, also the Gateway host program);
//! * `bin/sing-box` — the pinned GPL-3.0 transparent-gateway runtime;
//! * `runtime/bundled-runtime.manifest.json` — component manifest with exact
//!   versions, architecture, sizes, SHA-256 digests and license references;
//! * `licenses/**` — the GPL-3.0 text, source offer and notices.
//!
//! The CA certificate/key and CA page are not separate resource files: they
//! are generated at runtime inside the leased profile by the engine embedded
//! in the app/sidecar (the CA HTML page is compiled in with `include_str!`).
//!
//! Ordinary Desktop paths resolve every component relative to the running
//! executable. They never search `PATH`, never read `PROXYBOT_SINGBOX_*` and
//! never tell the user to install an external program. A missing, tampered,
//! non-executable, wrong-architecture or version-mismatched component is an
//! *installation incomplete* condition (`INSTALL_INCOMPLETE_MESSAGE`); only
//! the detail is kept for advanced diagnostics.
//!
//! `RuntimeOverrides` exists only so tests can inject fake backend programs
//! explicitly. It is not populated from environment variables, settings or
//! user input and never appears in the UI.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// User-facing copy for any bundled runtime validation failure (MIN-94
/// `copy.err.*`). The detailed reason stays in [`RuntimeError::detail`].
pub const INSTALL_INCOMPLETE_MESSAGE: &str = "安装不完整，需要修复安装。";

/// Manifest location relative to `ProxyBot.app/Contents/Resources`.
pub const RUNTIME_MANIFEST_RELATIVE_PATH: &str = "runtime/bundled-runtime.manifest.json";
/// Bundled gateway host sidecar relative to `Contents/Resources`.
pub const GATEWAY_HOST_RELATIVE_PATH: &str = "bin/proxybot";
/// Bundled sing-box runtime relative to `Contents/Resources`.
pub const SINGBOX_RELATIVE_PATH: &str = "bin/sing-box";
pub const GATEWAY_HOST_COMPONENT_NAME: &str = "proxybot-gateway-host";
pub const SINGBOX_COMPONENT_NAME: &str = "sing-box";
pub const GATEWAY_HOST_KIND: &str = "gateway-host-sidecar";
pub const SINGBOX_KIND: &str = "capture-runtime";
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;
pub const PATHS_RELATIVE_TO: &str = "Contents/Resources";
pub const GATEWAY_HOST_LICENSE_ID: &str = "MIT";
pub const SINGBOX_LICENSE_ID: &str = "GPL-3.0-only";

/// Kind of a bundled runtime component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeComponentKind {
    GatewayHostSidecar,
    CaptureRuntime,
}

impl RuntimeComponentKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GatewayHostSidecar => GATEWAY_HOST_KIND,
            Self::CaptureRuntime => SINGBOX_KIND,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            GATEWAY_HOST_KIND => Some(Self::GatewayHostSidecar),
            SINGBOX_KIND => Some(Self::CaptureRuntime),
            _ => None,
        }
    }
}

/// License references for one bundled component. Paths are relative to
/// `Contents/Resources`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLicense {
    pub id: String,
    pub text: String,
    /// GPL-3.0 corresponding-source offer shipped with the app.
    pub source_offer: Option<String>,
}

/// One bundled runtime component as recorded in the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeComponent {
    pub name: String,
    pub kind: RuntimeComponentKind,
    pub version: String,
    pub revision: Option<String>,
    pub build_tags: Vec<String>,
    pub arch: String,
    pub sha256: String,
    pub bytes: u64,
    pub path: String,
    pub executable: bool,
    pub license: RuntimeLicense,
    pub provides: Vec<String>,
}

/// The packaged runtime manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeManifest {
    pub schema_version: u32,
    pub platform: String,
    pub arch: String,
    pub paths_relative_to: String,
    pub components: Vec<RuntimeComponent>,
}

impl RuntimeManifest {
    pub fn component(&self, name: &str) -> Option<&RuntimeComponent> {
        self.components
            .iter()
            .find(|component| component.name == name)
    }

    /// Validate internal coherence of the manifest (no host/filesystem
    /// checks). Required components and license policy are enforced here.
    pub fn validate_structure(&self) -> Result<(), RuntimeError> {
        if self.schema_version != SUPPORTED_SCHEMA_VERSION {
            return Err(runtime_error(
                RuntimeErrorKind::ManifestMalformed,
                None,
                format!(
                    "unsupported bundled runtime manifest schemaVersion {} (expected {})",
                    self.schema_version, SUPPORTED_SCHEMA_VERSION
                ),
            ));
        }
        if self.paths_relative_to != PATHS_RELATIVE_TO {
            return Err(runtime_error(
                RuntimeErrorKind::ManifestMalformed,
                None,
                format!("bundled runtime manifest pathsRelativeTo must be {PATHS_RELATIVE_TO}"),
            ));
        }
        if self.platform.is_empty() || self.arch.is_empty() {
            return Err(runtime_error(
                RuntimeErrorKind::ManifestMalformed,
                None,
                "bundled runtime manifest is missing platform/arch",
            ));
        }
        let mut names: Vec<&str> = Vec::new();
        let mut paths: Vec<&str> = Vec::new();
        for component in &self.components {
            if names.contains(&component.name.as_str()) {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    "duplicate bundled runtime component name",
                ));
            }
            names.push(&component.name);
            if paths.contains(&component.path.as_str()) {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    "duplicate bundled runtime component path",
                ));
            }
            paths.push(&component.path);
            if component.arch != self.arch {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    format!(
                        "component architecture {} differs from manifest architecture {}",
                        component.arch, self.arch
                    ),
                ));
            }
            if component.version.is_empty() {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    "component version is empty",
                ));
            }
            if !is_sha256_hex(&component.sha256) {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    "component sha256 is not a 64-character lowercase hex digest",
                ));
            }
            if component.bytes == 0 {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    "component bytes must be positive",
                ));
            }
            if !is_safe_relative_path(&component.path) {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    format!("unsafe component path {:?}", component.path),
                ));
            }
            if !is_safe_relative_path(&component.license.text) {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    format!("unsafe license text path {:?}", component.license.text),
                ));
            }
            if let Some(source_offer) = &component.license.source_offer
                && !is_safe_relative_path(source_offer)
            {
                return Err(runtime_error(
                    RuntimeErrorKind::ManifestMalformed,
                    Some(&component.name),
                    format!("unsafe source offer path {source_offer:?}"),
                ));
            }
            match component.kind {
                RuntimeComponentKind::GatewayHostSidecar => {
                    if component.license.id != GATEWAY_HOST_LICENSE_ID {
                        return Err(runtime_error(
                            RuntimeErrorKind::ManifestMalformed,
                            Some(&component.name),
                            format!(
                                "gateway host sidecar license must be {GATEWAY_HOST_LICENSE_ID}, got {:?}",
                                component.license.id
                            ),
                        ));
                    }
                }
                RuntimeComponentKind::CaptureRuntime => {
                    if !component.license.id.starts_with("GPL-3.0") {
                        return Err(runtime_error(
                            RuntimeErrorKind::ManifestMalformed,
                            Some(&component.name),
                            format!(
                                "capture runtime license must be GPL-3.0, got {:?}",
                                component.license.id
                            ),
                        ));
                    }
                    if component
                        .revision
                        .as_deref()
                        .is_none_or(|revision| revision.is_empty())
                    {
                        return Err(runtime_error(
                            RuntimeErrorKind::ManifestMalformed,
                            Some(&component.name),
                            "capture runtime is missing its pinned upstream revision",
                        ));
                    }
                    if component.build_tags.is_empty() {
                        return Err(runtime_error(
                            RuntimeErrorKind::ManifestMalformed,
                            Some(&component.name),
                            "capture runtime is missing its pinned build tags",
                        ));
                    }
                    if component.license.source_offer.is_none() {
                        return Err(runtime_error(
                            RuntimeErrorKind::ManifestMalformed,
                            Some(&component.name),
                            "GPL-3.0 capture runtime is missing its corresponding-source offer",
                        ));
                    }
                }
            }
        }
        let gateway = self.component(GATEWAY_HOST_COMPONENT_NAME);
        match gateway {
            Some(component) if component.kind == RuntimeComponentKind::GatewayHostSidecar => {}
            _ => {
                return Err(runtime_error(
                    RuntimeErrorKind::ComponentMissing,
                    Some(GATEWAY_HOST_COMPONENT_NAME),
                    "bundled runtime manifest does not declare the gateway host sidecar",
                ));
            }
        }
        let singbox = self.component(SINGBOX_COMPONENT_NAME);
        match singbox {
            Some(component) if component.kind == RuntimeComponentKind::CaptureRuntime => {}
            _ => {
                return Err(runtime_error(
                    RuntimeErrorKind::ComponentMissing,
                    Some(SINGBOX_COMPONENT_NAME),
                    "bundled runtime manifest does not declare the sing-box capture runtime",
                ));
            }
        }
        Ok(())
    }

    /// Parse and structurally validate a packaged runtime manifest.
    pub fn parse(text: &str) -> Result<Self, RuntimeError> {
        let root = parse_json(text).map_err(|detail| {
            runtime_error(
                RuntimeErrorKind::ManifestMalformed,
                None,
                format!("bundled runtime manifest is not valid JSON: {detail}"),
            )
        })?;
        let schema_version = root
            .get("schemaVersion")
            .and_then(Json::as_u64)
            .ok_or_else(|| manifest_field_error("schemaVersion"))?;
        if schema_version != SUPPORTED_SCHEMA_VERSION as u64 {
            return Err(runtime_error(
                RuntimeErrorKind::ManifestMalformed,
                None,
                format!("unsupported bundled runtime manifest schemaVersion {schema_version}"),
            ));
        }
        let platform = required_string(&root, "platform")?;
        let arch = required_string(&root, "arch")?;
        let paths_relative_to = required_string(&root, "pathsRelativeTo")?;
        let raw_components = root
            .get("components")
            .and_then(Json::as_array)
            .ok_or_else(|| manifest_field_error("components"))?;
        if raw_components.is_empty() {
            return Err(runtime_error(
                RuntimeErrorKind::ComponentMissing,
                None,
                "bundled runtime manifest declares no components",
            ));
        }
        let mut components = Vec::with_capacity(raw_components.len());
        for raw in raw_components {
            components.push(parse_component(raw)?);
        }
        let manifest = Self {
            schema_version: schema_version as u32,
            platform,
            arch,
            paths_relative_to,
            components,
        };
        manifest.validate_structure()?;
        Ok(manifest)
    }
}

fn parse_component(root: &Json) -> Result<RuntimeComponent, RuntimeError> {
    let name = required_string(root, "name")?;
    let kind_raw = required_string(root, "kind")?;
    let kind = RuntimeComponentKind::parse(&kind_raw).ok_or_else(|| {
        runtime_error(
            RuntimeErrorKind::ManifestMalformed,
            Some(&name),
            format!("unknown bundled runtime component kind {kind_raw:?}"),
        )
    })?;
    let version = required_string(root, "version")?;
    let arch = required_string(root, "arch")?;
    let sha256 = required_string(root, "sha256")?;
    let bytes = root
        .get("bytes")
        .and_then(Json::as_u64)
        .ok_or_else(|| field_error(&name, "bytes"))?;
    let path = required_string(root, "path")?;
    let executable = root
        .get("executable")
        .and_then(Json::as_bool)
        .ok_or_else(|| field_error(&name, "executable"))?;
    let license_raw = root
        .get("license")
        .ok_or_else(|| field_error(&name, "license"))?;
    let license_id =
        required_string(license_raw, "id").map_err(|_| field_error(&name, "license.id"))?;
    let license_text =
        required_string(license_raw, "text").map_err(|_| field_error(&name, "license.text"))?;
    let source_offer = optional_string(license_raw, "sourceOffer")
        .map_err(|_| field_error(&name, "license.sourceOffer"))?;
    let revision = optional_string(root, "revision").map_err(|_| field_error(&name, "revision"))?;
    let build_tags =
        optional_string_array(root, "buildTags").map_err(|_| field_error(&name, "buildTags"))?;
    let provides =
        optional_string_array(root, "provides").map_err(|_| field_error(&name, "provides"))?;
    Ok(RuntimeComponent {
        name,
        kind,
        version,
        revision,
        build_tags,
        arch,
        sha256,
        bytes,
        path,
        executable,
        license: RuntimeLicense {
            id: license_id,
            text: license_text,
            source_offer,
        },
        provides,
    })
}

fn required_string(root: &Json, key: &str) -> Result<String, RuntimeError> {
    root.get(key)
        .and_then(Json::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| manifest_field_error(key))
}

fn optional_string(root: &Json, key: &str) -> Result<Option<String>, String> {
    match root.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(|text| Some(text.to_string()))
            .ok_or_else(|| format!("field {key:?} is not a string")),
    }
}

fn optional_string_array(root: &Json, key: &str) -> Result<Vec<String>, String> {
    match root.get(key) {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(value) => {
            let array = value
                .as_array()
                .ok_or_else(|| format!("field {key:?} is not an array"))?;
            let mut out = Vec::with_capacity(array.len());
            for item in array {
                let text = item
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| format!("field {key:?} contains a non-string or empty entry"))?;
                out.push(text.to_string());
            }
            Ok(out)
        }
    }
}

fn manifest_field_error(key: &str) -> RuntimeError {
    runtime_error(
        RuntimeErrorKind::ManifestMalformed,
        None,
        format!("bundled runtime manifest field {key:?} is missing or invalid"),
    )
}

fn field_error(component: &str, key: &str) -> RuntimeError {
    runtime_error(
        RuntimeErrorKind::ManifestMalformed,
        Some(component),
        format!("component field {key:?} is missing or invalid"),
    )
}

/// Failure classification for bundled runtime validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeErrorKind {
    ManifestMissing,
    ManifestUnreadable,
    ManifestMalformed,
    ComponentMissing,
    PlatformMismatch,
    ResourceMissing,
    ResourceNotRegular,
    NotExecutable,
    WrongArchitecture,
    SizeMismatch,
    ChecksumMismatch,
    LicenseMissing,
    SourceOfferMissing,
    VersionProbeFailed,
    VersionMismatch,
}

impl RuntimeErrorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ManifestMissing => "manifest_missing",
            Self::ManifestUnreadable => "manifest_unreadable",
            Self::ManifestMalformed => "manifest_malformed",
            Self::ComponentMissing => "component_missing",
            Self::PlatformMismatch => "platform_mismatch",
            Self::ResourceMissing => "resource_missing",
            Self::ResourceNotRegular => "resource_not_regular",
            Self::NotExecutable => "not_executable",
            Self::WrongArchitecture => "wrong_architecture",
            Self::SizeMismatch => "size_mismatch",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::LicenseMissing => "license_missing",
            Self::SourceOfferMissing => "source_offer_missing",
            Self::VersionProbeFailed => "version_probe_failed",
            Self::VersionMismatch => "version_mismatch",
        }
    }
}

/// A bundled runtime failure. `detail` is technical (advanced diagnostics);
/// `user_message()` is the only user-facing copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    pub kind: RuntimeErrorKind,
    pub component: Option<String>,
    pub detail: String,
}

impl RuntimeError {
    pub fn user_message(&self) -> &'static str {
        INSTALL_INCOMPLETE_MESSAGE
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for RuntimeError {}

fn runtime_error(
    kind: RuntimeErrorKind,
    component: Option<&str>,
    detail: impl Into<String>,
) -> RuntimeError {
    let detail = detail.into();
    let detail = match component {
        Some(name) => format!("{name}: {detail}"),
        None => detail,
    };
    RuntimeError {
        kind,
        component: component.map(str::to_string),
        detail,
    }
}

fn malformed_path(component: &str, key: &str) -> RuntimeError {
    runtime_error(
        RuntimeErrorKind::ManifestMalformed,
        Some(component),
        format!("component field {key:?} is not a safe relative resource path"),
    )
}

fn is_safe_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('/')
        && !value.contains('\\')
        && !value.contains(':')
        && !value.contains('\0')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn safe_join(root: &Path, relative: &str) -> Option<PathBuf> {
    if !is_safe_relative_path(relative) {
        return None;
    }
    Some(root.join(relative))
}

/// Explicit test-only injection of fake backend programs. Ordinary Desktop
/// code constructs the default (empty) overrides; nothing here is read from
/// environment variables, settings or user input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeOverrides {
    /// Test fixture root standing in for `ProxyBot.app/Contents/Resources`.
    pub resources_root: Option<PathBuf>,
    /// Explicit fake gateway host sidecar (skips integrity checks).
    pub gateway_host_program: Option<PathBuf>,
    /// Explicit fake sing-box runtime (skips integrity checks).
    pub singbox_program: Option<PathBuf>,
}

impl RuntimeOverrides {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn with_resources_root(mut self, root: PathBuf) -> Self {
        self.resources_root = Some(root);
        self
    }

    pub fn with_gateway_host_program(mut self, program: PathBuf) -> Self {
        self.gateway_host_program = Some(program);
        self
    }

    pub fn with_singbox_program(mut self, program: PathBuf) -> Self {
        self.singbox_program = Some(program);
        self
    }
}

/// Location of the bundled resources directory and manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLocation {
    pub resources_root: PathBuf,
    pub manifest_path: PathBuf,
}

impl RuntimeLocation {
    pub fn from_resources_root(resources_root: PathBuf) -> Self {
        let manifest_path = resources_root.join(RUNTIME_MANIFEST_RELATIVE_PATH);
        Self {
            resources_root,
            manifest_path,
        }
    }

    /// `ProxyBot.app/Contents/MacOS/ProxyBot` ->
    /// `ProxyBot.app/Contents/Resources`.
    pub fn from_executable(executable: &Path) -> Option<Self> {
        let contents = executable.parent()?.parent()?;
        Some(Self::from_resources_root(contents.join("Resources")))
    }

    fn resolve(overrides: &RuntimeOverrides) -> Result<Self, RuntimeError> {
        if let Some(root) = &overrides.resources_root {
            return Ok(Self::from_resources_root(root.clone()));
        }
        let executable = std::env::current_exe().map_err(|error| {
            runtime_error(
                RuntimeErrorKind::ManifestMissing,
                None,
                format!(
                    "cannot resolve the running executable for bundled runtime lookup: {error}"
                ),
            )
        })?;
        Self::from_executable(&executable).ok_or_else(|| {
            runtime_error(
                RuntimeErrorKind::ManifestMissing,
                None,
                "running executable has no packaged Contents/Resources directory",
            )
        })
    }
}

/// Fully resolved and validated bundled runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRuntime {
    pub location: RuntimeLocation,
    pub manifest: RuntimeManifest,
    pub gateway_host_program: PathBuf,
    pub singbox_program: PathBuf,
}

/// Resolve and validate the packaged runtime from its executable-relative
/// resources directory. Explicit component overrides bypass that component's
/// integrity/version checks and exist for test fake backends only.
pub fn resolve_installed_runtime(
    overrides: &RuntimeOverrides,
) -> Result<ResolvedRuntime, RuntimeError> {
    let location = RuntimeLocation::resolve(overrides)?;
    let text = std::fs::read_to_string(&location.manifest_path).map_err(|error| {
        let kind = if error.kind() == std::io::ErrorKind::NotFound {
            RuntimeErrorKind::ManifestMissing
        } else {
            RuntimeErrorKind::ManifestUnreadable
        };
        runtime_error(
            kind,
            None,
            format!(
                "bundled runtime manifest is unavailable at {}: {error}",
                RUNTIME_MANIFEST_RELATIVE_PATH
            ),
        )
    })?;
    let manifest = RuntimeManifest::parse(&text)?;
    if manifest.platform != host_platform() {
        return Err(runtime_error(
            RuntimeErrorKind::PlatformMismatch,
            None,
            format!(
                "bundled runtime platform {} does not match this host {}",
                manifest.platform,
                host_platform()
            ),
        ));
    }
    if manifest.arch != host_arch() {
        return Err(runtime_error(
            RuntimeErrorKind::WrongArchitecture,
            None,
            format!(
                "bundled runtime architecture {} does not match this host {}",
                manifest.arch,
                host_arch()
            ),
        ));
    }
    let gateway_component = manifest
        .component(GATEWAY_HOST_COMPONENT_NAME)
        .ok_or_else(|| {
            runtime_error(
                RuntimeErrorKind::ComponentMissing,
                Some(GATEWAY_HOST_COMPONENT_NAME),
                "bundled runtime manifest does not declare the gateway host sidecar",
            )
        })?;
    let singbox_component = manifest.component(SINGBOX_COMPONENT_NAME).ok_or_else(|| {
        runtime_error(
            RuntimeErrorKind::ComponentMissing,
            Some(SINGBOX_COMPONENT_NAME),
            "bundled runtime manifest does not declare the sing-box capture runtime",
        )
    })?;
    let gateway_override = overrides.gateway_host_program.clone();
    let singbox_override = overrides.singbox_program.clone();
    let gateway_host_program = match gateway_override {
        Some(path) => validate_override_program(&path, &gateway_component.name)?,
        None => validate_component(&location, &manifest, gateway_component)?,
    };
    let singbox_program = match singbox_override {
        Some(path) => validate_override_program(&path, &singbox_component.name)?,
        None => validate_component(&location, &manifest, singbox_component)?,
    };
    Ok(ResolvedRuntime {
        location,
        manifest,
        gateway_host_program,
        singbox_program,
    })
}

/// Resolve the gateway host sidecar. Ordinary path: validated bundled
/// `Contents/Resources/bin/proxybot`. Explicit test override: that file only.
pub fn resolve_gateway_host_program(overrides: &RuntimeOverrides) -> Result<PathBuf, RuntimeError> {
    if let Some(path) = &overrides.gateway_host_program {
        return validate_override_program(path, GATEWAY_HOST_COMPONENT_NAME);
    }
    resolve_installed_runtime(overrides).map(|runtime| runtime.gateway_host_program)
}

/// Resolve the sing-box runtime. Ordinary path: validated bundled
/// `Contents/Resources/bin/sing-box`. Explicit test override: that file only.
pub fn resolve_singbox_program(overrides: &RuntimeOverrides) -> Result<PathBuf, RuntimeError> {
    if let Some(path) = &overrides.singbox_program {
        return validate_override_program(path, SINGBOX_COMPONENT_NAME);
    }
    resolve_installed_runtime(overrides).map(|runtime| runtime.singbox_program)
}

fn validate_override_program(path: &Path, name: &str) -> Result<PathBuf, RuntimeError> {
    let metadata = std::fs::metadata(path).map_err(|_| {
        runtime_error(
            RuntimeErrorKind::ResourceMissing,
            Some(name),
            "explicit test runtime program is missing",
        )
    })?;
    if !metadata.is_file() {
        return Err(runtime_error(
            RuntimeErrorKind::ResourceNotRegular,
            Some(name),
            "explicit test runtime program is not a regular file",
        ));
    }
    if !is_executable(&metadata) {
        return Err(runtime_error(
            RuntimeErrorKind::NotExecutable,
            Some(name),
            "explicit test runtime program is not executable",
        ));
    }
    Ok(path.to_path_buf())
}

fn validate_component(
    location: &RuntimeLocation,
    manifest: &RuntimeManifest,
    component: &RuntimeComponent,
) -> Result<PathBuf, RuntimeError> {
    let path = validate_component_integrity(location, manifest, component)?;
    probe_component_version(component, &path)?;
    Ok(path)
}

/// Existence, regular-file, executable, architecture, license, size and
/// SHA-256 checks (no subprocess).
fn validate_component_integrity(
    location: &RuntimeLocation,
    manifest: &RuntimeManifest,
    component: &RuntimeComponent,
) -> Result<PathBuf, RuntimeError> {
    let name = component.name.as_str();
    let path = safe_join(&location.resources_root, &component.path)
        .ok_or_else(|| malformed_path(name, "path"))?;
    let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
        let kind = RuntimeErrorKind::ResourceMissing;
        let reason = if error.kind() == std::io::ErrorKind::NotFound {
            "bundled resource is missing".to_string()
        } else {
            format!("cannot inspect bundled resource: {error}")
        };
        runtime_error(kind, Some(name), format!("{reason} at {}", component.path))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(runtime_error(
            RuntimeErrorKind::ResourceNotRegular,
            Some(name),
            format!("bundled resource {} is not a regular file", component.path),
        ));
    }
    if component.executable && !is_executable(&metadata) {
        return Err(runtime_error(
            RuntimeErrorKind::NotExecutable,
            Some(name),
            format!("bundled resource {} is not executable", component.path),
        ));
    }
    validate_architecture(&path, name, component, &manifest.arch)?;
    validate_license_files(location, component)?;
    if metadata.len() != component.bytes {
        return Err(runtime_error(
            RuntimeErrorKind::SizeMismatch,
            Some(name),
            format!(
                "bundled resource {} size {} differs from manifest {}",
                component.path,
                metadata.len(),
                component.bytes
            ),
        ));
    }
    let data = std::fs::read(&path).map_err(|error| {
        runtime_error(
            RuntimeErrorKind::ResourceMissing,
            Some(name),
            format!("cannot read bundled resource {}: {error}", component.path),
        )
    })?;
    if sha256_hex(&data) != component.sha256 {
        return Err(runtime_error(
            RuntimeErrorKind::ChecksumMismatch,
            Some(name),
            format!(
                "bundled resource {} sha256 differs from the manifest",
                component.path
            ),
        ));
    }
    Ok(path)
}

fn validate_license_files(
    location: &RuntimeLocation,
    component: &RuntimeComponent,
) -> Result<(), RuntimeError> {
    let name = component.name.as_str();
    let text_path = safe_join(&location.resources_root, &component.license.text)
        .ok_or_else(|| malformed_path(name, "license.text"))?;
    let text_ok = std::fs::metadata(&text_path)
        .map(|metadata| metadata.is_file() && metadata.len() > 0)
        .unwrap_or(false);
    if !text_ok {
        return Err(runtime_error(
            RuntimeErrorKind::LicenseMissing,
            Some(name),
            format!(
                "bundled license text {} is missing or empty",
                component.license.text
            ),
        ));
    }
    if let Some(source_offer) = &component.license.source_offer {
        let offer_path = safe_join(&location.resources_root, source_offer)
            .ok_or_else(|| malformed_path(name, "license.sourceOffer"))?;
        let offer_ok = std::fs::metadata(&offer_path)
            .map(|metadata| metadata.is_file() && metadata.len() > 0)
            .unwrap_or(false);
        if !offer_ok {
            return Err(runtime_error(
                RuntimeErrorKind::SourceOfferMissing,
                Some(name),
                format!("source offer {source_offer} is missing or empty"),
            ));
        }
    }
    Ok(())
}

fn validate_architecture(
    path: &Path,
    name: &str,
    component: &RuntimeComponent,
    manifest_arch: &str,
) -> Result<(), RuntimeError> {
    if manifest_arch != component.arch || component.arch != host_arch() {
        return Err(runtime_error(
            RuntimeErrorKind::WrongArchitecture,
            Some(name),
            format!(
                "bundled resource architecture {} does not match host {} (manifest {})",
                component.arch,
                host_arch(),
                manifest_arch
            ),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::Read;
        let mut file = std::fs::File::open(path).map_err(|error| {
            runtime_error(
                RuntimeErrorKind::ResourceMissing,
                Some(name),
                format!("cannot open bundled resource for architecture check: {error}"),
            )
        })?;
        let mut header = [0u8; 32];
        file.read_exact(&mut header).map_err(|_| {
            runtime_error(
                RuntimeErrorKind::WrongArchitecture,
                Some(name),
                "bundled resource is too small to be a thin 64-bit Mach-O executable",
            )
        })?;
        let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        if magic != 0xfeed_facf {
            return Err(runtime_error(
                RuntimeErrorKind::WrongArchitecture,
                Some(name),
                "bundled resource is not a thin 64-bit little-endian Mach-O executable",
            ));
        }
        let cputype = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let expected = match component.arch.as_str() {
            "arm64" => 0x0100_000c,
            "x64" => 0x0100_0007,
            _ => {
                return Err(runtime_error(
                    RuntimeErrorKind::WrongArchitecture,
                    Some(name),
                    "unsupported Mach-O architecture in bundled runtime manifest",
                ));
            }
        };
        if cputype != expected {
            return Err(runtime_error(
                RuntimeErrorKind::WrongArchitecture,
                Some(name),
                format!(
                    "bundled resource Mach-O cputype 0x{cputype:08x} does not match declared architecture {}",
                    component.arch
                ),
            ));
        }
        let filetype = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if filetype != 2 {
            return Err(runtime_error(
                RuntimeErrorKind::WrongArchitecture,
                Some(name),
                "bundled resource is not a Mach-O executable (expected MH_EXECUTE)",
            ));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
    Ok(())
}

fn is_executable(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        true
    }
}

/// Host architecture label used by the manifest (`arm64`/`x64`/`arm`).
pub fn host_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        "unknown"
    }
}

/// Host platform label used by the manifest (`macos`/`windows`/`linux`).
pub fn host_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

fn probe_component_version(component: &RuntimeComponent, path: &Path) -> Result<(), RuntimeError> {
    let args: &[&str] = match component.kind {
        RuntimeComponentKind::GatewayHostSidecar => &["--version"],
        RuntimeComponentKind::CaptureRuntime => &["version"],
    };
    let output = Command::new(path).args(args).output().map_err(|error| {
        runtime_error(
            RuntimeErrorKind::VersionProbeFailed,
            Some(&component.name),
            format!("cannot run bundled component version probe: {error}"),
        )
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if !output.status.success() {
        let trimmed: String = combined.trim().chars().take(240).collect();
        return Err(runtime_error(
            RuntimeErrorKind::VersionProbeFailed,
            Some(&component.name),
            format!("version probe exited with {}: {trimmed}", output.status),
        ));
    }
    verify_version_output(component, &combined)
}

/// Pure version-output check so tests can exercise mismatch handling without
/// executing a real binary.
fn verify_version_output(component: &RuntimeComponent, output: &str) -> Result<(), RuntimeError> {
    let tokens: Vec<&str> = output.split_whitespace().collect();
    let version_matches = tokens
        .iter()
        .any(|token| token.trim_end_matches(',') == component.version);
    if !version_matches {
        return Err(runtime_error(
            RuntimeErrorKind::VersionMismatch,
            Some(&component.name),
            format!(
                "bundled component version output does not report expected version {}",
                component.version
            ),
        ));
    }
    if let Some(revision) = &component.revision
        && !output.contains(revision.as_str())
    {
        return Err(runtime_error(
            RuntimeErrorKind::VersionMismatch,
            Some(&component.name),
            format!(
                "bundled component version output does not report expected revision {revision}"
            ),
        ));
    }
    if component.kind == RuntimeComponentKind::CaptureRuntime {
        let tags_line = output
            .lines()
            .find(|line| line.trim_start().starts_with("Tags:"))
            .ok_or_else(|| {
                runtime_error(
                    RuntimeErrorKind::VersionMismatch,
                    Some(&component.name),
                    "bundled component version output does not report build tags",
                )
            })?;
        let reported: Vec<&str> = tags_line
            .split_once(':')
            .map(|(_, rest)| rest)
            .unwrap_or("")
            .split(|character: char| character == ',' || character.is_whitespace())
            .filter(|tag| !tag.is_empty())
            .collect();
        for expected in &component.build_tags {
            if !reported.contains(&expected.as_str()) {
                return Err(runtime_error(
                    RuntimeErrorKind::VersionMismatch,
                    Some(&component.name),
                    format!("bundled component is missing required build tag {expected}"),
                ));
            }
        }
    }
    Ok(())
}

// --- Minimal JSON parser (desktop has no direct serde_json dependency) ----------

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(entry_key, _)| entry_key == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(value) => Some(value),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(value)
                if value.is_finite()
                    && *value >= 0.0
                    && value.fract() == 0.0
                    && *value <= u64::MAX as f64 =>
            {
                Some(*value as u64)
            }
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(values) => Some(values),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    input: &'a [u8],
    pos: usize,
}

fn parse_json(text: &str) -> Result<Json, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = JsonParser {
        input: text.as_bytes(),
        pos: 0,
    };
    let value = parser.value()?;
    parser.whitespace();
    if parser.pos != parser.input.len() {
        return Err(format!("trailing data at byte {}", parser.pos));
    }
    Ok(value)
}

impl JsonParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn next(&mut self) -> Result<u8, String> {
        let byte = self
            .peek()
            .ok_or_else(|| "unexpected end of JSON".to_string())?;
        self.pos += 1;
        Ok(byte)
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.whitespace();
        match self
            .peek()
            .ok_or_else(|| "unexpected end of JSON".to_string())?
        {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => self.string().map(Json::String),
            b't' => self.literal("true", Json::Bool(true)),
            b'f' => self.literal("false", Json::Bool(false)),
            b'n' => self.literal("null", Json::Null),
            b'-' | b'0'..=b'9' => self.number(),
            other => Err(format!(
                "unexpected byte 0x{other:02x} at offset {}",
                self.pos
            )),
        }
    }

    fn literal(&mut self, text: &str, value: Json) -> Result<Json, String> {
        if self.input[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at offset {}", self.pos))
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.pos += 1; // {
        let mut entries = Vec::new();
        self.whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.whitespace();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key at offset {}", self.pos));
            }
            let key = self.string()?;
            self.whitespace();
            if self.next()? != b':' {
                return Err(format!("expected ':' at offset {}", self.pos));
            }
            let value = self.value()?;
            entries.push((key, value));
            self.whitespace();
            match self.next()? {
                b',' => continue,
                b'}' => return Ok(Json::Object(entries)),
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.pos += 1; // [
        let mut values = Vec::new();
        self.whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(values));
        }
        loop {
            values.push(self.value()?);
            self.whitespace();
            match self.next()? {
                b',' => continue,
                b']' => return Ok(Json::Array(values)),
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.next()? != b'"' {
            return Err(format!("expected string at offset {}", self.pos));
        }
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = self.next()?;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escaped = self.next()?;
                    match escaped {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let codepoint = if (0xd800..=0xdbff).contains(&first) {
                                if self.next()? != b'\\' || self.next()? != b'u' {
                                    return Err("invalid unicode surrogate pair".to_string());
                                }
                                let second = self.hex4()?;
                                if !(0xdc00..=0xdfff).contains(&second) {
                                    return Err("invalid unicode surrogate pair".to_string());
                                }
                                0x10000
                                    + (((first as u32 - 0xd800) << 10) | (second as u32 - 0xdc00))
                            } else {
                                first as u32
                            };
                            let character = char::from_u32(codepoint)
                                .ok_or_else(|| "invalid unicode escape".to_string())?;
                            let mut buffer = [0u8; 4];
                            out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                        }
                        other => {
                            return Err(format!(
                                "invalid string escape 0x{other:02x} at offset {}",
                                self.pos
                            ));
                        }
                    }
                }
                byte if byte < 0x20 => {
                    return Err(format!(
                        "control character in string at offset {}",
                        self.pos
                    ));
                }
                byte => out.push(byte),
            }
        }
        String::from_utf8(out).map_err(|_| format!("invalid UTF-8 string at offset {}", self.pos))
    }

    fn hex4(&mut self) -> Result<u16, String> {
        let mut value = 0u16;
        for _ in 0..4 {
            let byte = self.next()?;
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err("invalid unicode escape".to_string()),
            };
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while matches!(
            self.peek(),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.input[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        let value: f64 = text
            .parse()
            .map_err(|_| format!("invalid number at offset {start}"))?;
        Ok(Json::Number(value))
    }
}

impl std::fmt::Display for Json {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Json::Null => formatter.write_str("null"),
            Json::Bool(value) => write!(formatter, "{value}"),
            Json::Number(value) => write!(formatter, "{value}"),
            Json::String(value) => write!(formatter, "{value:?}"),
            Json::Array(_) | Json::Object(_) => formatter.write_str("<json>"),
        }
    }
}

// --- SHA-256 (desktop has no direct sha2 dependency) ---------------------------

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut hash: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_length = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_length.to_be_bytes());
    let mut schedule = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (index, word) in schedule.iter_mut().take(16).enumerate() {
            let offset = index * 4;
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(schedule[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        hash[0] = hash[0].wrapping_add(a);
        hash[1] = hash[1].wrapping_add(b);
        hash[2] = hash[2].wrapping_add(c);
        hash[3] = hash[3].wrapping_add(d);
        hash[4] = hash[4].wrapping_add(e);
        hash[5] = hash[5].wrapping_add(f);
        hash[6] = hash[6].wrapping_add(g);
        hash[7] = hash[7].wrapping_add(h);
    }
    let mut out = String::with_capacity(64);
    for word in hash {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-min96-{label}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp fixture dir");
            Self(path)
        }

        fn write(&self, relative: &str, data: &[u8], mode: u32) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create fixture parent");
            }
            fs::write(&path, data).expect("write fixture file");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                    .expect("set fixture mode");
            }
            #[cfg(not(unix))]
            {
                let _ = mode;
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn macho_header(arch: &str, salt: u8) -> Vec<u8> {
        let cputype: u32 = match arch {
            "arm64" => 0x0100_000c,
            "x64" => 0x0100_0007,
            other => panic!("unsupported fixture arch {other}"),
        };
        let mut header = vec![0u8; 64];
        header[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        header[4..8].copy_from_slice(&cputype.to_le_bytes());
        header[12..16].copy_from_slice(&2u32.to_le_bytes());
        header[32] = salt;
        header
    }

    fn manifest_json(
        arch: &str,
        host_version: &str,
        host_bytes: &[u8],
        singbox_bytes: &[u8],
    ) -> String {
        format!(
            r#"{{
  "schemaVersion": 1,
  "platform": "{platform}",
  "arch": "{arch}",
  "pathsRelativeTo": "Contents/Resources",
  "components": [
    {{
      "name": "{host_name}",
      "kind": "{host_kind}",
      "version": "{host_version}",
      "arch": "{arch}",
      "sha256": "{host_sha}",
      "bytes": {host_len},
      "path": "bin/proxybot",
      "executable": true,
      "license": {{ "id": "MIT", "text": "LICENSE" }},
      "provides": ["gateway-supervisor", "wireguard-daemon", "capture-runtime", "ca-service"]
    }},
    {{
      "name": "{singbox_name}",
      "kind": "{singbox_kind}",
      "version": "1.14.4",
      "revision": "c005f35300ce76427dc285481ec5695f5b179cd2",
      "buildTags": ["with_gvisor", "with_quic"],
      "arch": "{arch}",
      "sha256": "{singbox_sha}",
      "bytes": {singbox_len},
      "path": "bin/sing-box",
      "executable": true,
      "license": {{
        "id": "GPL-3.0-only",
        "text": "licenses/SING-BOX-GPL-3.0.txt",
        "sourceOffer": "licenses/SING-BOX-SOURCE-OFFER.md"
      }},
      "provides": ["transparent-gateway", "tun", "sing-box-config-check"]
    }}
  ]
}}"#,
            platform = host_platform(),
            host_name = GATEWAY_HOST_COMPONENT_NAME,
            host_kind = GATEWAY_HOST_KIND,
            host_sha = sha256_hex(host_bytes),
            host_len = host_bytes.len(),
            singbox_name = SINGBOX_COMPONENT_NAME,
            singbox_kind = SINGBOX_KIND,
            singbox_sha = sha256_hex(singbox_bytes),
            singbox_len = singbox_bytes.len(),
        )
    }

    fn write_runtime_fixture(
        root: &TempDir,
        arch: &str,
        host_version: &str,
        host_bytes: &[u8],
        singbox_bytes: &[u8],
    ) {
        root.write("bin/proxybot", host_bytes, 0o755);
        root.write("bin/sing-box", singbox_bytes, 0o755);
        root.write("LICENSE", b"MIT License\n", 0o644);
        root.write("licenses/SING-BOX-GPL-3.0.txt", b"GPL-3.0 text\n", 0o644);
        root.write(
            "licenses/SING-BOX-SOURCE-OFFER.md",
            b"source offer\n",
            0o644,
        );
        root.write(
            RUNTIME_MANIFEST_RELATIVE_PATH,
            manifest_json(arch, host_version, host_bytes, singbox_bytes).as_bytes(),
            0o644,
        );
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn location_is_derived_from_packaged_executable() {
        let location = RuntimeLocation::from_executable(Path::new(
            "/Applications/ProxyBot.app/Contents/MacOS/ProxyBot",
        ))
        .expect("packaged executable location");
        assert_eq!(
            location.resources_root,
            PathBuf::from("/Applications/ProxyBot.app/Contents/Resources")
        );
        assert_eq!(
            location.manifest_path,
            PathBuf::from(
                "/Applications/ProxyBot.app/Contents/Resources/runtime/bundled-runtime.manifest.json"
            )
        );
        assert!(RuntimeLocation::from_executable(Path::new("/ProxyBot")).is_none());
    }

    #[test]
    fn manifest_parses_components_and_rejects_missing_required_component() {
        let host = b"host-fake";
        let singbox = b"singbox-fake";
        let text = manifest_json(host_arch(), "0.0.2", host, singbox);
        let manifest = RuntimeManifest::parse(&text).expect("valid manifest");
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.components.len(), 2);
        let host_component = manifest
            .component(GATEWAY_HOST_COMPONENT_NAME)
            .expect("host component");
        assert_eq!(
            host_component.kind,
            RuntimeComponentKind::GatewayHostSidecar
        );
        assert_eq!(host_component.sha256, sha256_hex(host));
        assert_eq!(host_component.bytes, host.len() as u64);
        let singbox_component = manifest
            .component(SINGBOX_COMPONENT_NAME)
            .expect("sing-box component");
        assert_eq!(singbox_component.kind, RuntimeComponentKind::CaptureRuntime);
        assert_eq!(
            singbox_component.revision.as_deref(),
            Some("c005f35300ce76427dc285481ec5695f5b179cd2")
        );
        assert_eq!(
            singbox_component.build_tags,
            vec!["with_gvisor".to_string(), "with_quic".to_string()]
        );
        assert_eq!(singbox_component.license.id, "GPL-3.0-only");
        assert!(singbox_component.license.source_offer.is_some());
        assert!(singbox_component.provides.contains(&"tun".to_string()));

        let without_singbox = text.replace(SINGBOX_COMPONENT_NAME, "not-sing-box");
        let error = RuntimeManifest::parse(&without_singbox).expect_err("missing required");
        assert_eq!(error.kind, RuntimeErrorKind::ComponentMissing);
        assert_eq!(error.user_message(), INSTALL_INCOMPLETE_MESSAGE);
    }

    #[test]
    fn manifest_rejects_bad_sha_and_unsafe_paths() {
        let host = b"host-fake";
        let singbox = b"singbox-fake";
        let text = manifest_json(host_arch(), "0.0.2", host, singbox);
        let bad_sha = text.replace(&sha256_hex(host), &"g".repeat(64));
        let error = RuntimeManifest::parse(&bad_sha).expect_err("invalid sha in manifest");
        assert_eq!(error.kind, RuntimeErrorKind::ManifestMalformed);

        let traversal = text.replace("\"path\": \"bin/proxybot\"", "\"path\": \"../proxybot\"");
        let error = RuntimeManifest::parse(&traversal).expect_err("path traversal");
        assert_eq!(error.kind, RuntimeErrorKind::ManifestMalformed);

        let missing_offer = text.replace(
            ",\n        \"sourceOffer\": \"licenses/SING-BOX-SOURCE-OFFER.md\"",
            "",
        );
        let error = RuntimeManifest::parse(&missing_offer).expect_err("GPL source offer");
        assert_eq!(error.kind, RuntimeErrorKind::ManifestMalformed);

        let not_gpl = text.replace("\"GPL-3.0-only\"", "\"MIT\"");
        let error = RuntimeManifest::parse(&not_gpl).expect_err("GPL license id");
        assert_eq!(error.kind, RuntimeErrorKind::ManifestMalformed);

        assert!(RuntimeManifest::parse("{not json").is_err());
    }

    #[test]
    fn valid_fixture_passes_integrity_checks() {
        let arch = host_arch();
        let root = TempDir::new("integrity-ok");
        let host = macho_header(arch, 1);
        let singbox = macho_header(arch, 2);
        write_runtime_fixture(&root, arch, "0.0.2", &host, &singbox);
        let location = RuntimeLocation::from_resources_root(root.0.clone());
        let manifest = RuntimeManifest::parse(&manifest_json(arch, "0.0.2", &host, &singbox))
            .expect("manifest");
        let gateway = manifest
            .component(GATEWAY_HOST_COMPONENT_NAME)
            .expect("host");
        let singbox_component = manifest.component(SINGBOX_COMPONENT_NAME).expect("singbox");
        let path =
            validate_component_integrity(&location, &manifest, gateway).expect("gateway integrity");
        assert_eq!(path, root.0.join("bin/proxybot"));
        validate_component_integrity(&location, &manifest, singbox_component)
            .expect("singbox integrity");
    }

    #[test]
    fn missing_tampered_non_executable_and_wrong_arch_are_rejected() {
        let arch = host_arch();
        let host = macho_header(arch, 1);
        let singbox = macho_header(arch, 2);
        let manifest = RuntimeManifest::parse(&manifest_json(arch, "0.0.2", &host, &singbox))
            .expect("manifest");
        let gateway = manifest
            .component(GATEWAY_HOST_COMPONENT_NAME)
            .expect("host");

        // Missing license text (component binary still present).
        let missing_root = TempDir::new("missing");
        write_runtime_fixture(&missing_root, arch, "0.0.2", &host, &singbox);
        let missing_location = RuntimeLocation::from_resources_root(missing_root.0.clone());
        fs::remove_file(missing_root.0.join("licenses/SING-BOX-GPL-3.0.txt"))
            .expect("remove license fixture");
        let error = validate_component_integrity(
            &missing_location,
            &manifest,
            manifest.component(SINGBOX_COMPONENT_NAME).expect("singbox"),
        )
        .expect_err("missing license");
        assert_eq!(error.kind, RuntimeErrorKind::LicenseMissing);

        // Missing component file.
        fs::remove_file(missing_root.0.join("bin/sing-box")).expect("remove fixture");
        let error = validate_component_integrity(
            &missing_location,
            &manifest,
            manifest.component(SINGBOX_COMPONENT_NAME).expect("singbox"),
        )
        .expect_err("missing component");
        assert_eq!(error.kind, RuntimeErrorKind::ResourceMissing);
        assert_eq!(error.user_message(), INSTALL_INCOMPLETE_MESSAGE);

        // Tampered bytes (size unchanged, content changed).
        let tampered_root = TempDir::new("tampered");
        let mut tampered_host = host.clone();
        tampered_host[32] ^= 0xff;
        write_runtime_fixture(&tampered_root, arch, "0.0.2", &tampered_host, &singbox);
        let tampered_location = RuntimeLocation::from_resources_root(tampered_root.0.clone());
        let error = validate_component_integrity(&tampered_location, &manifest, gateway)
            .expect_err("tampered component");
        assert_eq!(error.kind, RuntimeErrorKind::ChecksumMismatch);

        // Non-executable component.
        let non_exec_root = TempDir::new("non-exec");
        write_runtime_fixture(&non_exec_root, arch, "0.0.2", &host, &singbox);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                non_exec_root.0.join("bin/proxybot"),
                fs::Permissions::from_mode(0o644),
            )
            .expect("drop executable bit");
        }
        let non_exec_location = RuntimeLocation::from_resources_root(non_exec_root.0.clone());
        let error = validate_component_integrity(&non_exec_location, &manifest, gateway)
            .expect_err("non-executable component");
        assert_eq!(error.kind, RuntimeErrorKind::NotExecutable);

        // Wrong architecture in the manifest.
        let other_arch = if arch == "arm64" { "x64" } else { "arm64" };
        let wrong_root = TempDir::new("wrong-arch");
        wrong_root.write(
            RUNTIME_MANIFEST_RELATIVE_PATH,
            manifest_json(other_arch, "0.0.2", &host, &singbox).as_bytes(),
            0o644,
        );
        let error = resolve_installed_runtime(
            &RuntimeOverrides::none().with_resources_root(wrong_root.0.clone()),
        )
        .expect_err("wrong architecture must fail before component checks");
        assert_eq!(error.kind, RuntimeErrorKind::WrongArchitecture);

        // A script is not a Mach-O executable on macOS.
        #[cfg(target_os = "macos")]
        {
            let script_root = TempDir::new("script");
            let script = b"#!/bin/sh\necho 'proxybot 0.0.2'\n";
            write_runtime_fixture(&script_root, arch, "0.0.2", script, &singbox);
            let script_manifest =
                RuntimeManifest::parse(&manifest_json(arch, "0.0.2", script, &singbox))
                    .expect("script manifest");
            let script_location = RuntimeLocation::from_resources_root(script_root.0.clone());
            let error = validate_component_integrity(
                &script_location,
                &script_manifest,
                script_manifest
                    .component(GATEWAY_HOST_COMPONENT_NAME)
                    .expect("host"),
            )
            .expect_err("script must be rejected as non-Mach-O");
            assert_eq!(error.kind, RuntimeErrorKind::WrongArchitecture);
        }
    }

    #[test]
    fn explicit_overrides_bypass_bundled_manifest_for_fake_backends() {
        let root = TempDir::new("override");
        let fake_host = root.0.join("fake-host");
        let fake_singbox = root.0.join("fake-singbox");
        root.write("fake-host", b"#!/bin/sh\nexit 0\n", 0o755);
        root.write("fake-singbox", b"#!/bin/sh\nexit 0\n", 0o755);
        let overrides = RuntimeOverrides::none()
            .with_gateway_host_program(fake_host.clone())
            .with_singbox_program(fake_singbox.clone());
        assert_eq!(
            resolve_gateway_host_program(&overrides).expect("host override"),
            fake_host
        );
        assert_eq!(
            resolve_singbox_program(&overrides).expect("singbox override"),
            fake_singbox
        );
        // No manifest is consulted when the component itself is overridden.
        assert!(overrides.resources_root.is_none());

        let missing =
            RuntimeOverrides::none().with_gateway_host_program(root.0.join("missing-fake-host"));
        let error = resolve_gateway_host_program(&missing).expect_err("missing fake");
        assert_eq!(error.kind, RuntimeErrorKind::ResourceMissing);
    }

    #[test]
    fn ordinary_resolution_without_resources_reports_install_incomplete() {
        let overrides = RuntimeOverrides::none();
        // Development binaries have no packaged Contents/Resources directory.
        if RuntimeLocation::from_executable(&std::env::current_exe().expect("current exe"))
            .map(|location| location.manifest_path.exists())
            .unwrap_or(false)
        {
            return;
        }
        let error = resolve_singbox_program(&overrides).expect_err("no bundled manifest");
        assert_eq!(error.kind, RuntimeErrorKind::ManifestMissing);
        assert_eq!(error.user_message(), INSTALL_INCOMPLETE_MESSAGE);
        assert!(!error.detail().contains("PROXYBOT_SINGBOX"));
        assert!(!error.detail().contains("PATH"));
    }

    #[test]
    fn version_output_must_match_version_revision_and_build_tags() {
        let arch = host_arch();
        let manifest = RuntimeManifest::parse(&manifest_json(arch, "0.0.2", b"host", b"singbox"))
            .expect("manifest");
        let singbox = manifest.component(SINGBOX_COMPONENT_NAME).expect("singbox");
        let good = "sing-box version 1.14.4\nEnvironment: darwin/arm64\nRevision: c005f35300ce76427dc285481ec5695f5b179cd2\nGo version: go1.26.10\nTags: with_gvisor,with_quic,other\n";
        verify_version_output(singbox, good).expect("matching version output");

        let wrong_version = good.replace("1.14.4", "1.15.0");
        let error = verify_version_output(singbox, &wrong_version).expect_err("version mismatch");
        assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);

        let wrong_revision = good.replace("c005f35300ce76427dc285481ec5695f5b179cd2", "deadbeef");
        let error = verify_version_output(singbox, &wrong_revision).expect_err("revision mismatch");
        assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);

        let missing_tag = good.replace("with_gvisor,with_quic,other", "with_quic,other");
        let error = verify_version_output(singbox, &missing_tag).expect_err("tag mismatch");
        assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);

        let no_tags =
            "sing-box version 1.14.4\nRevision: c005f35300ce76427dc285481ec5695f5b179cd2\n";
        let error = verify_version_output(singbox, no_tags).expect_err("missing tags line");
        assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);

        let gateway = manifest
            .component(GATEWAY_HOST_COMPONENT_NAME)
            .expect("host");
        verify_version_output(gateway, "proxybot 0.0.2\n").expect("host version");
        let error = verify_version_output(gateway, "proxybot 0.0.1\n").expect_err("host mismatch");
        assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);
    }

    #[test]
    fn version_probe_executes_explicit_bundled_program_on_unix() {
        #[cfg(unix)]
        {
            let root = TempDir::new("probe");
            root.write("bin/proxybot", b"#!/bin/sh\necho 'proxybot 0.0.2'\n", 0o755);
            let arch = host_arch();
            let manifest = RuntimeManifest::parse(&manifest_json(arch, "0.0.2", b"host", b"sb"))
                .expect("manifest");
            let host = manifest
                .component(GATEWAY_HOST_COMPONENT_NAME)
                .expect("host");
            probe_component_version(host, &root.0.join("bin/proxybot"))
                .expect("matching version probe");
            root.write("bin/proxybot", b"#!/bin/sh\necho 'proxybot 9.9.9'\n", 0o755);
            let error = probe_component_version(host, &root.0.join("bin/proxybot"))
                .expect_err("wrong version probe");
            assert_eq!(error.kind, RuntimeErrorKind::VersionMismatch);
        }
    }
}
