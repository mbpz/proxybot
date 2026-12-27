//! App classification rules loaded from YAML.
//!
//! The runtime owns parsing, persistence helpers and longest-suffix matching;
//! Lite's Web/CLI adapters delegate here and only keep the shared in-memory
//! lock for live capture classification.

use proxybot_core::{CoreError, RulesDocument};
use std::fs;
use std::path::Path;

pub const DEFAULT_RULES_YAML: &str = include_str!("../rules/apps.yaml");

#[derive(Debug, Clone, Default)]
pub struct Rules {
    document: RulesDocument,
}

fn internal(error: impl std::fmt::Display) -> CoreError {
    CoreError::Internal {
        message: error.to_string(),
    }
}

impl Rules {
    pub fn parse(yaml: &str) -> Result<Self, CoreError> {
        let document: RulesDocument =
            serde_yaml::from_str(yaml).map_err(|_| CoreError::InvalidRules {
                message: "parse rules YAML".into(),
            })?;
        Ok(Self { document })
    }

    /// Load user rules from `path`; fall back to the embedded defaults if the
    /// file is missing or invalid.
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => match Self::parse(&text) {
                Ok(rules) => rules,
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "invalid rules file; using built-in rules");
                    Self::parse(DEFAULT_RULES_YAML).unwrap_or_default()
                }
            },
            Err(_) => Self::parse(DEFAULT_RULES_YAML).unwrap_or_default(),
        }
    }

    pub fn ensure_file(path: &Path) -> Result<(), CoreError> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(internal)?;
            }
            fs::write(path, DEFAULT_RULES_YAML).map_err(internal)?;
        }
        Ok(())
    }

    /// Persist a validated YAML document to the active rules path.
    pub fn save(path: &Path, yaml: &str) -> Result<(), CoreError> {
        fs::write(path, yaml).map_err(internal)
    }

    pub fn to_yaml(&self) -> String {
        serde_yaml::to_string(&self.document).unwrap_or_else(|_| DEFAULT_RULES_YAML.to_string())
    }

    /// Longest domain suffix wins. Delegates to the shared core classifier.
    pub fn classify(&self, host: &str) -> Option<(String, &'static str)> {
        self.document.classify(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_classifies_and_preserves_yaml_document_shape() {
        let rules =
            Rules::parse("apps:\n  - app: WeChat\n    domains:\n      - wechat.com\n").unwrap();
        assert_eq!(
            rules.classify("api.wechat.com"),
            Some(("WeChat".into(), "rule"))
        );
        assert_eq!(rules.classify("example.test"), None);
        let yaml = rules.to_yaml();
        let parsed: RulesDocument = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed.apps.len(), 1);
        assert_eq!(parsed.apps[0].app, "WeChat");
    }

    #[test]
    fn invalid_yaml_maps_to_stable_invalid_rules_error() {
        let error = Rules::parse("apps: [not-an-object").unwrap_err();
        assert!(matches!(error, CoreError::InvalidRules { .. }));
        assert_eq!(error.kind(), proxybot_core::CoreErrorKind::InvalidInput);
        assert_eq!(error.to_string(), "invalid rules: parse rules YAML");
    }
}
