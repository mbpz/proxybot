//! Core error contract.
//!
//! The variants mirror the failures the Lite Web/CLI adapters already surface.
//! Messages with a wire equivalent keep the exact wording so an adapter can map
//! `kind()` to its own status code without changing the observed body.

use std::fmt;

/// Transport-neutral error class. Web adapters use it as the HTTP status map;
/// engine callers can branch on it without inspecting message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreErrorKind {
    InvalidInput,
    NotFound,
    Conflict,
    Unsupported,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// `GET /api/requests?cursor=` with a cursor that does not parse as `ts:id`.
    InvalidCursor,
    /// `/api/requests/{id}` has no row.
    RequestNotFound { id: i64 },
    /// `/api/registry/devices/{id}` has no row.
    DeviceNotFound { device_id: String },
    /// A rename would duplicate another device's display name.
    DisplayNameConflict { display_name: String },
    /// `MAX_DISPLAY_NAME_CHARS` / control-character rule.
    InvalidDisplayName { message: String },
    /// `MAX_NOTES_CHARS` / NUL rule.
    InvalidNotes { message: String },
    /// `PUT /api/rules` YAML parse failure.
    InvalidRules { message: String },
    /// `limit=0` on a HAR query (row-page limit clamps instead).
    InvalidLimit { message: String },
    /// The core knows the contract but this layer never owns the operation.
    Unsupported { feature: String },
}

impl CoreError {
    pub const fn kind(&self) -> CoreErrorKind {
        match self {
            Self::InvalidCursor
            | Self::InvalidDisplayName { .. }
            | Self::InvalidNotes { .. }
            | Self::InvalidRules { .. }
            | Self::InvalidLimit { .. } => CoreErrorKind::InvalidInput,
            Self::RequestNotFound { .. } | Self::DeviceNotFound { .. } => CoreErrorKind::NotFound,
            Self::DisplayNameConflict { .. } => CoreErrorKind::Conflict,
            Self::Unsupported { .. } => CoreErrorKind::Unsupported,
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCursor => f.write_str("invalid cursor"),
            Self::RequestNotFound { id } => write!(f, "request not found: {id}"),
            Self::DeviceNotFound { device_id } => write!(f, "device not found: {device_id}"),
            Self::DisplayNameConflict { display_name } => {
                write!(f, "display name already in use: {display_name}")
            }
            Self::InvalidDisplayName { message }
            | Self::InvalidNotes { message }
            | Self::InvalidRules { message }
            | Self::InvalidLimit { message } => f.write_str(message),
            Self::Unsupported { feature } => write!(f, "unsupported by core: {feature}"),
        }
    }
}

impl std::error::Error for CoreError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_matches_the_lite_adapter_classes() {
        assert_eq!(CoreError::InvalidCursor.kind(), CoreErrorKind::InvalidInput);
        assert_eq!(
            CoreError::DeviceNotFound {
                device_id: "dev_x".into()
            }
            .kind(),
            CoreErrorKind::NotFound
        );
        assert_eq!(
            CoreError::DisplayNameConflict {
                display_name: "Phone".into()
            }
            .kind(),
            CoreErrorKind::Conflict
        );
        assert_eq!(
            CoreError::Unsupported {
                feature: "daemon".into()
            }
            .kind(),
            CoreErrorKind::Unsupported
        );
    }

    #[test]
    fn wire_wording_is_preserved() {
        assert_eq!(CoreError::InvalidCursor.to_string(), "invalid cursor");
        assert_eq!(
            CoreError::RequestNotFound { id: 7 }.to_string(),
            "request not found: 7"
        );
        assert_eq!(
            CoreError::DeviceNotFound {
                device_id: "dev_1".into()
            }
            .to_string(),
            "device not found: dev_1"
        );
        assert_eq!(
            CoreError::DisplayNameConflict {
                display_name: "Phone".into()
            }
            .to_string(),
            "display name already in use: Phone"
        );
    }
}
