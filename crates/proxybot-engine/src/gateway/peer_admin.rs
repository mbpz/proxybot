//! Typed, portable WireGuard peer administration facade for UI adapters.
//!
//! This module is intentionally thin: `WireGuardPeerManager` remains the
//! single source of truth for keys, state permissions, endpoint hints and
//! one-time device deliveries. The admin facade only makes the operation
//! vocabulary explicit for Engine/bridge adapters and requires confirmation
//! for state-changing/secret-producing operations.
//!
//! Security properties:
//! * No manager or delivery is cached globally; each call opens/validates the
//!   state file, so revoked keys and state-file permission failures are seen
//!   immediately.
//! * Device private keys/configs/QR payloads are returned only inside the
//!   non-serializable, zeroizing, drop-redacted `PeerDelivery` for an explicit
//!   `Add` / `Reissue` / `RotateKey` command. Summaries and errors never carry
//!   device secrets.
//! * There is no arbitrary process-management operation here; this is peer
//!   state/config administration only.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::gateway::wireguard_peer::{
    EndpointChangeHint, PeerDelivery, PeerSummary, ServerRotation, WireGuardError,
    WireGuardPeerManager, WireGuardServerConfig,
};

/// Explicit peer administration command. `Add`, `Revoke`, `Reissue`,
/// `RotateKey` and `RotateServer` require `confirmed = true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerAdminCommand {
    List,
    Add { name: String },
    Rename { id: String, name: String },
    Revoke { id: String },
    Reissue { id: String },
    RotateKey { id: String },
    RotateServer,
    EndpointHints,
}

impl PeerAdminCommand {
    pub const fn requires_confirmation(&self) -> bool {
        matches!(
            self,
            Self::Add { .. }
                | Self::Revoke { .. }
                | Self::Reissue { .. }
                | Self::RotateKey { .. }
                | Self::RotateServer
        )
    }

    pub const fn action_name(&self) -> &'static str {
        match self {
            Self::List => "peer list",
            Self::Add { .. } => "peer add",
            Self::Rename { .. } => "peer rename",
            Self::Revoke { .. } => "peer revoke",
            Self::Reissue { .. } => "peer reissue",
            Self::RotateKey { .. } => "peer rotate-key",
            Self::RotateServer => "peer rotate-server",
            Self::EndpointHints => "peer endpoint-hints",
        }
    }
}

/// One-time secret deliveries use `PeerDelivery` directly and never derive
/// `Clone`/`Serialize`; `Debug` for that type redacts private key/config/QR.
#[derive(Debug)]
pub enum PeerAdminResponse {
    Peers(Vec<PeerSummary>),
    Peer(PeerSummary),
    Delivery(PeerDelivery),
    ServerRotation(ServerRotation),
    EndpointHints(Vec<EndpointChangeHint>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerAdminError {
    WireGuard(WireGuardError),
    ConfirmationRequired { action: String },
}

impl fmt::Display for PeerAdminError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WireGuard(error) => write!(f, "{error}"),
            Self::ConfirmationRequired { action } => {
                write!(f, "explicit confirmation is required for {action}")
            }
        }
    }
}

impl std::error::Error for PeerAdminError {}

impl From<WireGuardError> for PeerAdminError {
    fn from(error: WireGuardError) -> Self {
        Self::WireGuard(error)
    }
}

/// Explicit state-file-bound peer admin. Construct one per adapter with a
/// profile-scoped path; do not hold secrets here.
#[derive(Debug, Clone)]
pub struct GatewayPeerAdmin {
    state_path: PathBuf,
    init_config: WireGuardServerConfig,
}

impl GatewayPeerAdmin {
    pub fn new(state_path: impl Into<PathBuf>, init_config: WireGuardServerConfig) -> Self {
        Self {
            state_path: state_path.into(),
            init_config,
        }
    }

    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    fn open_existing(&self) -> Result<WireGuardPeerManager, PeerAdminError> {
        Ok(WireGuardPeerManager::open_existing(&self.state_path)?)
    }

    fn open_for_add(&self) -> Result<WireGuardPeerManager, PeerAdminError> {
        if self.state_path.exists() {
            self.open_existing()
        } else {
            Ok(WireGuardPeerManager::open_or_init(
                &self.state_path,
                self.init_config.clone(),
            )?)
        }
    }

    /// Execute one explicit peer operation. `confirmed` must be true for
    /// commands that mutate peer/server key state or produce a one-time secret;
    /// `List` on a not-yet-initialized state returns an empty list.
    pub fn execute(
        &self,
        command: PeerAdminCommand,
        current_lan_ip: Option<&str>,
        confirmed: bool,
    ) -> Result<PeerAdminResponse, PeerAdminError> {
        if command.requires_confirmation() && !confirmed {
            return Err(PeerAdminError::ConfirmationRequired {
                action: command.action_name().into(),
            });
        }
        match command {
            PeerAdminCommand::List => {
                if !self.state_path.exists() {
                    return Ok(PeerAdminResponse::Peers(Vec::new()));
                }
                let manager = self.open_existing()?;
                Ok(PeerAdminResponse::Peers(manager.list_peers()))
            }
            PeerAdminCommand::Add { name } => {
                let mut manager = self.open_for_add()?;
                let delivery = manager.add_peer(&name, current_lan_ip)?;
                Ok(PeerAdminResponse::Delivery(delivery))
            }
            PeerAdminCommand::Rename { id, name } => {
                let mut manager = self.open_existing()?;
                let peer = manager.rename_peer(&id, &name)?;
                Ok(PeerAdminResponse::Peer(peer))
            }
            PeerAdminCommand::Revoke { id } => {
                let mut manager = self.open_existing()?;
                let peer = manager.revoke_peer(&id)?;
                Ok(PeerAdminResponse::Peer(peer))
            }
            PeerAdminCommand::Reissue { id } => {
                let mut manager = self.open_existing()?;
                let delivery = manager.reissue_peer(&id, current_lan_ip)?;
                Ok(PeerAdminResponse::Delivery(delivery))
            }
            PeerAdminCommand::RotateKey { id } => {
                let mut manager = self.open_existing()?;
                let delivery = manager.rotate_peer_key(&id, current_lan_ip)?;
                Ok(PeerAdminResponse::Delivery(delivery))
            }
            PeerAdminCommand::RotateServer => {
                let mut manager = self.open_existing()?;
                let rotation = manager.rotate_server_key()?;
                Ok(PeerAdminResponse::ServerRotation(rotation))
            }
            PeerAdminCommand::EndpointHints => {
                if !self.state_path.exists() {
                    return Ok(PeerAdminResponse::EndpointHints(Vec::new()));
                }
                let manager = self.open_existing()?;
                let hints = manager.endpoint_change_hints(current_lan_ip)?;
                Ok(PeerAdminResponse::EndpointHints(hints))
            }
        }
    }
}
