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

    pub fn placeholder_summary(self) -> &'static str {
        match self {
            Self::Traffic => {
                "流量列表（真实 Engine 快照）：元数据虚拟列表，不包含请求/响应 Body 或认证头。"
            }
            Self::Devices => {
                "设备/Sources（真实 Engine 快照）：仅展示脱敏摘要，不展示私钥或 Peer 配置。"
            }
            Self::Gateway => {
                "Gateway 状态（真实 Engine 查询）：完整控制留待 D4/D5，危险操作走 typed bridge。"
            }
            Self::Setup => "设置与诊断：profile 租约边界、CA/代理信息摘要与脱敏诊断复制。",
        }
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
}
