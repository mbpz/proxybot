//! Navigation contract and placeholder metadata for the D3 production shell.

/// Top-level shell destinations. D4/D5 fill their bodies; D3 keeps typed placeholders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavRoute {
    Traffic,
    Devices,
    Gateway,
    Setup,
}

impl NavRoute {
    pub const ALL: [Self; 4] = [Self::Traffic, Self::Devices, Self::Gateway, Self::Setup];

    pub fn id(self) -> &'static str {
        match self {
            Self::Traffic => "traffic",
            Self::Devices => "devices",
            Self::Gateway => "gateway",
            Self::Setup => "setup",
        }
    }

    pub fn nav_key(self) -> &'static str {
        match self {
            Self::Traffic => "nav-traffic",
            Self::Devices => "nav-devices",
            Self::Gateway => "nav-gateway",
            Self::Setup => "nav-setup",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Traffic => "Traffic · 流量",
            Self::Devices => "Devices · 设备",
            Self::Gateway => "Gateway · 网关",
            Self::Setup => "Setup · 设置与诊断",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Traffic => "流量",
            Self::Devices => "设备",
            Self::Gateway => "网关",
            Self::Setup => "设置",
        }
    }

    pub fn shell_summary(self) -> &'static str {
        match self {
            Self::Traffic => "流量记录与实时捕获",
            Self::Devices => "设备与来源摘要",
            Self::Gateway => "网关状态与兼容性检查",
            Self::Setup => "代理设置、公开 CA 与诊断信息",
        }
    }

    /// Routes whose first full-body build exceeds the 60Hz input→frame budget on the
    /// release reference host (measured: Gateway ≈ 40ms, Setup ≈ 38ms cold; Devices
    /// ≈ 14ms and Traffic already fit). Only these paint a one-frame route shell; the
    /// other routes render their complete page on the input's own frame.
    pub fn defers_page_body(self) -> bool {
        matches!(self, Self::Gateway | Self::Setup)
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|route| route.id() == id)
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
        for route in NavRoute::ALL {
            assert_eq!(NavRoute::from_id(route.id()), Some(route));
        }
        assert_eq!(NavRoute::from_id("missing"), None);
    }

    #[test]
    fn only_heavy_pages_defer_and_shell_summary_is_user_facing() {
        for route in NavRoute::ALL {
            let summary = route.shell_summary();
            assert!(!summary.is_empty());
            for internal in ["D4", "D5", "typed bridge", "留待", "profile 租约"] {
                assert!(
                    !summary.contains(internal),
                    "{route:?} shell summary contains internal placeholder text {internal:?}: {summary}"
                );
            }
        }
        let deferred: Vec<NavRoute> = NavRoute::ALL
            .into_iter()
            .filter(|route| route.defers_page_body())
            .collect();
        assert_eq!(deferred, vec![NavRoute::Gateway, NavRoute::Setup]);
        assert_eq!(NavRoute::Gateway.shell_summary(), "网关状态与兼容性检查");
        assert_eq!(
            NavRoute::Setup.shell_summary(),
            "代理设置、公开 CA 与诊断信息"
        );
    }
}
