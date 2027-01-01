//! Navigation contract and placeholder metadata for the product shell.
//!
//! The primary navigation is task-oriented: 首页 / 设备 / 网络活动 / 规则 / 设置.
//! Advanced diagnostics (legacy Gateway/doctor/peer/lease/flow views) live on a
//! separate, on-demand destination and are never part of the primary list.

/// Top-level shell destinations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavRoute {
    Home,
    Devices,
    /// Network activity (formerly "Traffic").
    Traffic,
    Rules,
    Setup,
    /// Advanced diagnostics (formerly "Gateway" + Setup diagnostics).
    Gateway,
}

/// Public product name used by new code/tests.
pub const HOME: NavRoute = NavRoute::Home;
pub const ACTIVITY: NavRoute = NavRoute::Traffic;
pub const SETTINGS: NavRoute = NavRoute::Setup;
pub const ADVANCED: NavRoute = NavRoute::Gateway;

impl NavRoute {
    /// Primary navigation shown in the sidebar, in product order.
    pub const PRIMARY: [Self; 5] = [
        Self::Home,
        Self::Devices,
        Self::Traffic,
        Self::Rules,
        Self::Setup,
    ];

    /// Every destination including the secondary advanced diagnostics entry.
    pub const ALL: [Self; 6] = [
        Self::Home,
        Self::Devices,
        Self::Traffic,
        Self::Rules,
        Self::Setup,
        Self::Gateway,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Devices => "devices",
            Self::Traffic => "activity",
            Self::Rules => "rules",
            Self::Setup => "settings",
            Self::Gateway => "advanced",
        }
    }

    pub fn nav_key(self) -> &'static str {
        match self {
            Self::Home => "nav-home",
            Self::Devices => "nav-devices",
            Self::Traffic => "nav-activity",
            Self::Rules => "nav-rules",
            Self::Setup => "nav-settings",
            Self::Gateway => "nav-advanced",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "首页",
            Self::Devices => "设备",
            Self::Traffic => "网络活动",
            Self::Rules => "规则",
            Self::Setup => "设置",
            Self::Gateway => "高级诊断",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Home => "首页",
            Self::Devices => "设备",
            Self::Traffic => "活动",
            Self::Rules => "规则",
            Self::Setup => "设置",
            Self::Gateway => "诊断",
        }
    }

    pub fn shell_summary(self) -> &'static str {
        match self {
            Self::Home => "当前状态与下一步操作",
            Self::Devices => "已接入设备与添加设备",
            Self::Traffic => "设备访问记录与结果",
            Self::Rules => "流量范围与生效规则",
            Self::Setup => "端口、证书、后台运行与恢复",
            Self::Gateway => "技术信息与高级诊断",
        }
    }

    /// Routes whose first full-body build exceeds the 60Hz input→frame budget on the
    /// release reference host; only these paint a one-frame route shell.
    pub fn defers_page_body(self) -> bool {
        matches!(self, Self::Gateway | Self::Setup)
    }

    /// Resolve an id or a legacy id. Old deep links remain accepted so existing
    /// diagnostics scripts keep working, while the UI only renders new keys.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "home" => Some(Self::Home),
            "devices" => Some(Self::Devices),
            "activity" | "traffic" => Some(Self::Traffic),
            "rules" => Some(Self::Rules),
            "settings" | "setup" => Some(Self::Setup),
            "advanced" | "gateway" => Some(Self::Gateway),
            _ => None,
        }
    }

    /// Legacy route names that may still appear in deep links / scripts.
    pub fn legacy_from_id(id: &str) -> Option<Self> {
        match id {
            "traffic" => Some(Self::Traffic),
            "gateway" => Some(Self::Gateway),
            "setup" => Some(Self::Setup),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_keys_are_unique_and_round_trip() {
        let mut keys: Vec<&str> = NavRoute::ALL.iter().map(|r| r.nav_key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), NavRoute::ALL.len());
        let mut ids: Vec<&str> = NavRoute::ALL.iter().map(|r| r.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), NavRoute::ALL.len());
        for route in NavRoute::ALL {
            assert_eq!(NavRoute::from_id(route.id()), Some(route));
        }
        assert_eq!(NavRoute::from_id("traffic"), Some(NavRoute::Traffic));
        assert_eq!(NavRoute::from_id("gateway"), Some(NavRoute::Gateway));
        assert_eq!(NavRoute::from_id("setup"), Some(NavRoute::Setup));
        assert_eq!(NavRoute::from_id("missing"), None);
    }

    #[test]
    fn primary_navigation_is_task_oriented_and_user_facing() {
        let labels: Vec<&str> = NavRoute::PRIMARY
            .iter()
            .map(|route| route.title())
            .collect();
        assert_eq!(labels, vec!["首页", "设备", "网络活动", "规则", "设置"]);
        assert_eq!(NavRoute::PRIMARY.len(), 5);
        assert_eq!(NavRoute::ALL.len(), 6);
        assert_eq!(NavRoute::ALL[5], NavRoute::Gateway);
        for route in NavRoute::ALL {
            let summary = route.shell_summary();
            assert!(!summary.is_empty());
            for internal in [
                "D4",
                "D5",
                "typed bridge",
                "留待",
                "profile 租约",
                "桥接",
                "doctor",
                "lease",
                "Traffic",
                "Gateway",
                "Setup",
            ] {
                assert!(
                    !summary.contains(internal),
                    "{route:?} shell summary contains internal placeholder text {internal:?}: {summary}"
                );
            }
            for internal in ["Traffic", "Gateway", "Setup", "doctor", "lease"] {
                assert!(
                    !route.title().contains(internal),
                    "{route:?} title leaks internal term {internal:?}"
                );
                assert!(
                    !route.short_label().contains(internal),
                    "{route:?} label leaks internal term {internal:?}"
                );
            }
        }
        let deferred: Vec<NavRoute> = NavRoute::ALL
            .into_iter()
            .filter(|route| route.defers_page_body())
            .collect();
        assert_eq!(deferred, vec![NavRoute::Setup, NavRoute::Gateway]);
        assert_eq!(NavRoute::Gateway.title(), "高级诊断");
    }
}
