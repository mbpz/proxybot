//! Lite adapter re-exporting the engine-owned authenticated handoff runtime.

pub use proxybot_engine::gateway::handoff::*;

#[cfg(test)]
mod lite_adapter_tests {
    use super::*;
    use crate::wireguard_peer::{PeerStatus, WireGuardPeerManager, WireGuardServerConfig};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn lite_adapter_delegates_handoff_rotation_and_peer_revoke_to_engine() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-lite-gateway-adapter-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("handoff.json");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let signer = HandoffSigner::generate_instance_lifetime("lite-adapter", 1, "net").unwrap();
        signer.write_key_file(&key_file, None).unwrap();
        let token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.0.2.10".parse().unwrap(),
                None,
            ))
            .unwrap();
        assert!(HandoffVerifier::new(&key_file)
            .verify_token(&token, now)
            .is_ok());
        let rotated = HandoffSigner::generate_instance_lifetime("lite-adapter", 2, "net").unwrap();
        rotated.write_key_file(&key_file, None).unwrap();
        assert!(HandoffVerifier::new(&key_file)
            .verify_token(&token, now)
            .is_err());
        let new_token = rotated.sign(HandoffPeer::Unknown).unwrap();
        assert!(HandoffVerifier::new(&key_file)
            .verify_token(&new_token, now)
            .is_ok());

        let state_path = dir.join("wireguard").join("peers.json");
        let mut manager =
            WireGuardPeerManager::open_or_init(&state_path, WireGuardServerConfig::default())
                .unwrap();
        let delivery = manager.add_peer("Phone", Some("192.0.2.20")).unwrap();
        let public_key = delivery.peer().public_key.clone().unwrap();
        assert!(manager.is_public_key_authorized(&public_key));
        let revoked = manager.revoke_peer(&delivery.peer().id).unwrap();
        assert_eq!(revoked.status, PeerStatus::Revoked);
        assert!(!manager.is_public_key_authorized(&public_key));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
