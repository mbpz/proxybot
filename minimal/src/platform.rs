//! Lite platform shim over `proxybot-engine`'s platform helpers.

pub(crate) use proxybot_engine::platform::configure_ps_command;
pub use proxybot_engine::platform::{
    data_dir, lan_ip, legacy_profile_warnings, open_browser, passthrough_path,
};
