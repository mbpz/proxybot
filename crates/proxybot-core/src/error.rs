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
    /// The engine is cancelling/cancelled, has been closed, or its bounded
    /// request queue is currently full (backpressure rejection).
    Unavailable,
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
    /// A dangerous typed action was submitted without explicit confirmation.
    ConfirmationRequired { action: String },
    /// `PUT /api/rules` YAML parse failure. `message` is the underlying detail;
    /// `Display` prepends the Lite wire prefix `invalid rules: `.
    InvalidRules { message: String },
    /// `limit=0` on a HAR query (row-page limit clamps instead). `Display` is
    /// the Lite wire text supplied by the adapter (`limit must be positive`).
    InvalidLimit { message: String },
    /// An adapter-level failure that has no narrower domain class (HTTP 500 in
    /// Lite's `internal_error`); `Display` is the original message.
    Internal { message: String },
    /// The core knows the contract but this layer never owns the operation.
    Unsupported { feature: String },
    /// Engine shutdown/cancellation was requested before this operation ran.
    Cancelled,
    /// Engine has been closed and no longer accepts operations.
    Closed,
    /// The bounded engine request queue is full; the operation was rejected
    /// without blocking so capture callers cannot accumulate unbounded work.
    Busy { capacity: usize },
}

impl CoreError {
    pub const fn kind(&self) -> CoreErrorKind {
        match self {
            Self::InvalidCursor
            | Self::InvalidDisplayName { .. }
            | Self::InvalidNotes { .. }
            | Self::ConfirmationRequired { .. }
            | Self::InvalidRules { .. }
            | Self::InvalidLimit { .. } => CoreErrorKind::InvalidInput,
            Self::RequestNotFound { .. } | Self::DeviceNotFound { .. } => CoreErrorKind::NotFound,
            Self::DisplayNameConflict { .. } => CoreErrorKind::Conflict,
            Self::Unsupported { .. } => CoreErrorKind::Unsupported,
            Self::Cancelled | Self::Closed | Self::Busy { .. } => CoreErrorKind::Unavailable,
            Self::Internal { .. } => CoreErrorKind::Internal,
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCursor => f.write_str("invalid cursor"),
            Self::RequestNotFound { .. } => f.write_str("request not found"),
            Self::DeviceNotFound { device_id } => write!(f, "device not found: {device_id}"),
            Self::DisplayNameConflict { display_name } => {
                write!(f, "display name already in use: {display_name}")
            }
            Self::InvalidDisplayName { message }
            | Self::InvalidNotes { message }
            | Self::InvalidLimit { message }
            | Self::Internal { message } => f.write_str(message),
            Self::ConfirmationRequired { action } => {
                write!(f, "explicit confirmation is required for {action}")
            }
            Self::InvalidRules { message } => write!(f, "invalid rules: {message}"),
            Self::Unsupported { feature } => write!(f, "unsupported by core: {feature}"),
            Self::Cancelled => f.write_str("engine cancelled"),
            Self::Closed => f.write_str("engine closed"),
            Self::Busy { capacity } => {
                write!(f, "engine busy: request queue full (capacity {capacity})")
            }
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
        assert_eq!(
            CoreError::Internal {
                message: "boom".into()
            }
            .kind(),
            CoreErrorKind::Internal
        );
        assert_eq!(CoreError::Cancelled.kind(), CoreErrorKind::Unavailable);
        assert_eq!(CoreError::Closed.kind(), CoreErrorKind::Unavailable);
        assert_eq!(
            CoreError::Busy { capacity: 64 }.kind(),
            CoreErrorKind::Unavailable
        );
    }

    #[test]
    fn wire_wording_is_preserved() {
        assert_eq!(CoreError::InvalidCursor.to_string(), "invalid cursor");
        assert_eq!(
            CoreError::RequestNotFound { id: 7 }.to_string(),
            "request not found"
        );
        assert_eq!(
            CoreError::InvalidRules {
                message: "parse rules YAML".into()
            }
            .to_string(),
            "invalid rules: parse rules YAML"
        );
        assert_eq!(
            CoreError::InvalidLimit {
                message: "limit must be positive".into()
            }
            .to_string(),
            "limit must be positive"
        );
        assert_eq!(
            CoreError::Internal {
                message: "boom".into()
            }
            .to_string(),
            "boom"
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
        assert_eq!(CoreError::Cancelled.to_string(), "engine cancelled");
        assert_eq!(CoreError::Closed.to_string(), "engine closed");
        assert_eq!(
            CoreError::Busy { capacity: 64 }.to_string(),
            "engine busy: request queue full (capacity 64)"
        );
    }
}
