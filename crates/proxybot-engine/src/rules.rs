//! App classification rules loaded from YAML.
//!
//! The runtime owns parsing, persistence helpers and longest-suffix matching;
//! Lite's Web/CLI adapters delegate here and only keep the shared in-memory
//! lock for live capture classification.

use proxybot_core::{CoreError, RulesDocument};
use std::fs;
use std::path::Path;

pub const DEFAULT_RULES_YAML: &str = include_str!("../rules/apps.yaml");
/// Canonical shared-profile rules file used by both Lite and Desktop.
pub const PROFILE_RULES_FILE: &str = "apps.yaml";
/// Legacy Desktop-only rules filename from earlier isolated Desktop profiles.
pub const LEGACY_DESKTOP_RULES_FILE: &str = "rules.yaml";

/// Result of reconciling the canonical shared rules file with the legacy
/// Desktop-only filename. No rules are ever merged or overwritten silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProfileRulesMigration {
    /// `rules/rules.yaml` was renamed to `rules/apps.yaml` because the
    /// canonical file did not exist yet.
    pub migrated_from_legacy: bool,
    /// Both files existed; the canonical `rules/apps.yaml` stays active and
    /// the legacy file is left untouched for explicit user review.
    pub ignored_legacy: bool,
}

/// Canonical shared-profile rules path (`<profile>/rules/apps.yaml`).
pub fn profile_rules_path(profile_dir: &Path) -> std::path::PathBuf {
    profile_dir.join("rules").join(PROFILE_RULES_FILE)
}

/// Ensure the canonical shared rules file exists. A profile created by an
/// older Desktop build with `rules/rules.yaml` is migrated by renaming that
/// non-secret file to the canonical `rules/apps.yaml` when the canonical file
/// is absent. If both exist, the canonical file wins and the legacy file is
/// left untouched (reported through [`ProfileRulesMigration::ignored_legacy`]).
pub fn ensure_profile_rules(
    profile_dir: &Path,
) -> Result<(std::path::PathBuf, ProfileRulesMigration), CoreError> {
    let canonical = profile_rules_path(profile_dir);
    let legacy = profile_dir.join("rules").join(LEGACY_DESKTOP_RULES_FILE);
    let mut migration = ProfileRulesMigration::default();
    if !canonical.exists() && legacy.exists() {
        fs::rename(&legacy, &canonical).map_err(|error| {
            internal(format!(
                "migrate legacy Desktop rules {} to {}: {error}",
                legacy.display(),
                canonical.display()
            ))
        })?;
        migration.migrated_from_legacy = true;
    } else if canonical.exists() && legacy.exists() {
        migration.ignored_legacy = true;
    }
    Rules::ensure_file(&canonical)?;
    Ok((canonical, migration))
}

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

    #[test]
    fn shared_profile_rules_migrate_legacy_desktop_filename_without_overwrite() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-engine-rules-migration-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let rules_dir = dir.join("rules");
        fs::create_dir_all(&rules_dir).unwrap();
        let custom = "apps:\n  - app: Custom\n    domains:\n      - custom.test\n";
        fs::write(dir.join("rules/rules.yaml"), custom).unwrap();
        let (canonical, migration) = ensure_profile_rules(&dir).unwrap();
        assert_eq!(canonical, dir.join("rules/apps.yaml"));
        assert!(migration.migrated_from_legacy);
        assert!(!migration.ignored_legacy);
        assert_eq!(fs::read_to_string(&canonical).unwrap(), custom);
        assert!(!dir.join("rules/rules.yaml").exists());

        // Both present: canonical wins, legacy untouched.
        fs::write(dir.join("rules/rules.yaml"), "apps: []\n").unwrap();
        let (_, migration) = ensure_profile_rules(&dir).unwrap();
        assert!(!migration.migrated_from_legacy);
        assert!(migration.ignored_legacy);
        assert_eq!(fs::read_to_string(&canonical).unwrap(), custom);
        assert_eq!(
            fs::read_to_string(dir.join("rules/rules.yaml")).unwrap(),
            "apps: []\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
