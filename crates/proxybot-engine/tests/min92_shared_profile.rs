//! MIN-92 Lite/Desktop shared profile, CA, history, rules and migration tests.

use proxybot_core::{ListFilter, Query, QueryResponse};
use proxybot_engine::runtime::ca::{certificate_fingerprint_sha256, load_or_create};
use proxybot_engine::store::Captured;
use proxybot_engine::{
    ensure_profile_rules, profile_rules_path, Engine, EngineConfig, ProfileCapability,
    ProfileClient, ProfileError, ProfileLease, ProfileMetadata, ProfilePorts, Rules, SchemaError,
    SCHEMA_METADATA_TABLE,
};
use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    dir: PathBuf,
}

impl TempEnv {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-min92-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("history.sqlite")
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn captured(path: &str) -> Captured {
    Captured {
        ts_ms: 1_000,
        client_ip: Some("127.0.0.1".into()),
        source_type: "local_proxy".into(),
        peer_ip: None,
        device_id: None,
        connection_id: None,
        identity_source: "unknown".into(),
        confidence: "unknown".into(),
        scheme: "http".into(),
        method: "GET".into(),
        host: "shared.test".into(),
        path: path.into(),
        status: Some(200),
        duration_ms: Some(5),
        app: None,
        app_source: None,
        req_headers: Vec::new(),
        req_body: None,
        req_truncated: false,
        req_body_state: "complete".into(),
        resp_headers: Vec::new(),
        resp_body: None,
        resp_truncated: false,
        content_type: None,
        error: None,
    }
}

fn lite_metadata(
    lease: &ProfileLease,
    schema: proxybot_engine::SchemaGeneration,
    fingerprint: &str,
) -> ProfileMetadata {
    ProfileMetadata::for_lease(
        lease,
        "min92-test",
        schema,
        [
            ProfileCapability::Proxy,
            ProfileCapability::Transparent,
            ProfileCapability::TlsMitm,
            ProfileCapability::WebUi,
            ProfileCapability::DeviceCaPage,
        ],
        ProfilePorts {
            proxy: 8088,
            transparent: 8089,
            web: 8899,
            ca: 8090,
        },
        "http://127.0.0.1:8899",
    )
    .with_client(ProfileClient::Lite)
    .with_ca_fingerprint(fingerprint)
}

fn desktop_metadata(
    lease: &ProfileLease,
    schema: proxybot_engine::SchemaGeneration,
    fingerprint: &str,
) -> ProfileMetadata {
    ProfileMetadata::for_lease(
        lease,
        "min92-test",
        schema,
        [
            ProfileCapability::Proxy,
            ProfileCapability::Transparent,
            ProfileCapability::TlsMitm,
        ],
        ProfilePorts {
            proxy: 8088,
            transparent: 8089,
            web: 0,
            ca: 0,
        },
        "",
    )
    .with_client(ProfileClient::Desktop)
    .with_ca_fingerprint(fingerprint)
}

fn request_paths(engine: &Engine) -> Vec<String> {
    let QueryResponse::Requests(page) = engine
        .query(Query::ListRequests {
            filter: ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected requests page");
    };
    page.items.into_iter().map(|item| item.path).collect()
}

fn finish_engine(engine: Engine) {
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);
}

#[test]
fn sequential_lite_and_desktop_owners_share_ca_history_and_rules() {
    let env = TempEnv::new("sequential");
    let (rules_path, _) = ensure_profile_rules(&env.dir).unwrap();
    let custom_rules = "apps:\n  - app: Shared\n    domains:\n      - shared.test\n";
    fs::write(&rules_path, custom_rules).unwrap();

    // Lite creates the official shared profile (CA, schema, history, rules).
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-lite"),
        lease.clone(),
    )
    .unwrap();
    engine.record_request(&captured("/shared/history")).unwrap();
    let ca = load_or_create(&env.dir).unwrap();
    let fingerprint = ca.fingerprint_sha256().unwrap();
    assert_eq!(
        certificate_fingerprint_sha256(&ca.cert_pem).unwrap(),
        fingerprint
    );
    let ca_pem_before = fs::read(env.dir.join("ca.pem")).unwrap();
    let ca_key_before = fs::read(env.dir.join("ca.key")).unwrap();
    let metadata = lite_metadata(&lease, engine.schema_generation(), &fingerprint);
    lease.publish(metadata).unwrap();

    // A concurrent Desktop/Lite start sees the validated Lite owner, including
    // the same public CA fingerprint, and does not modify profile files.
    let busy = ProfileLease::acquire(&env.dir).unwrap_err();
    match &busy {
        ProfileError::Busy {
            occupant: Some(meta),
            ..
        } => {
            assert_eq!(meta.client, ProfileClient::Lite);
            assert_eq!(
                meta.ca_fingerprint_sha256.as_deref(),
                Some(fingerprint.as_str())
            );
        }
        other => panic!("expected validated busy occupant, got {other:?}"),
    }
    let busy_text = busy.to_string();
    assert!(busy_text.contains("ProxyBot Lite"), "{busy_text}");
    assert!(busy_text.contains("http://127.0.0.1:8899"), "{busy_text}");
    assert!(!busy_text.contains("PRIVATE KEY"), "{busy_text}");

    finish_engine(engine);
    lease.clear_discovery().unwrap();
    drop(lease);

    // Desktop takes over sequentially and discovers/uses the exact same CA,
    // history and rules; it never copies ca.key and never regenerates the CA.
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let ca_desktop = load_or_create(&env.dir).unwrap();
    let desktop_fingerprint = ca_desktop.fingerprint_sha256().unwrap();
    assert_eq!(desktop_fingerprint, fingerprint);
    assert_eq!(fs::read(env.dir.join("ca.pem")).unwrap(), ca_pem_before);
    assert_eq!(fs::read(env.dir.join("ca.key")).unwrap(), ca_key_before);
    let engine_desktop = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-desktop"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(
        request_paths(&engine_desktop),
        vec!["/shared/history".to_string()]
    );
    assert_eq!(
        Rules::load_or_default(&profile_rules_path(&env.dir)).classify("api.shared.test"),
        Some(("Shared".into(), "rule"))
    );
    assert_eq!(fs::read_to_string(&rules_path).unwrap(), custom_rules);
    let desktop_meta = desktop_metadata(
        &lease,
        engine_desktop.schema_generation(),
        &desktop_fingerprint,
    );
    lease.publish(desktop_meta).unwrap();

    // A concurrent Lite start identifies Desktop, reports no Lite UI URL, and
    // leaves discovery/DB/CA untouched.
    let busy = ProfileLease::acquire(&env.dir).unwrap_err();
    match &busy {
        ProfileError::Busy {
            occupant: Some(meta),
            ..
        } => {
            assert_eq!(meta.client, ProfileClient::Desktop);
            assert_eq!(
                meta.ca_fingerprint_sha256.as_deref(),
                Some(desktop_fingerprint.as_str())
            );
        }
        other => panic!("expected validated Desktop busy occupant, got {other:?}"),
    }
    let busy_text = busy.to_string();
    assert!(busy_text.contains("ProxyBot Desktop"), "{busy_text}");
    assert!(!busy_text.contains("Existing Lite UI"), "{busy_text}");
    assert!(busy_text.contains("share one profile"), "{busy_text}");
    assert_eq!(fs::read(env.dir.join("ca.key")).unwrap(), ca_key_before);

    finish_engine(engine_desktop);
    lease.clear_discovery().unwrap();
    drop(lease);

    // Switching back to Lite keeps the same CA/history/rules as well.
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-lite-again"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(request_paths(&engine), vec!["/shared/history".to_string()]);
    assert_eq!(
        load_or_create(&env.dir)
            .unwrap()
            .fingerprint_sha256()
            .unwrap(),
        fingerprint
    );
    assert_eq!(fs::read(env.dir.join("ca.key")).unwrap(), ca_key_before);
    assert_eq!(fs::read_to_string(&rules_path).unwrap(), custom_rules);
    finish_engine(engine);
    lease.clear_discovery().unwrap();
    drop(lease);
}

#[test]
fn legacy_unmarked_database_migrates_once_and_is_shared_across_owners() {
    let env = TempEnv::new("upgrade");
    {
        let conn = Connection::open(env.db_path()).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                client_ip TEXT,
                scheme TEXT NOT NULL,
                method TEXT NOT NULL,
                host TEXT NOT NULL,
                path TEXT NOT NULL,
                status INTEGER,
                duration_ms INTEGER,
                app TEXT,
                app_source TEXT,
                req_headers TEXT NOT NULL,
                req_body BLOB,
                req_truncated INTEGER NOT NULL DEFAULT 0,
                resp_headers TEXT NOT NULL,
                resp_body BLOB,
                resp_truncated INTEGER NOT NULL DEFAULT 0,
                content_type TEXT,
                error TEXT
            );
            CREATE INDEX idx_requests_ts ON requests(ts DESC);
            CREATE INDEX idx_requests_host ON requests(host);
            CREATE INDEX idx_requests_app ON requests(app);
            CREATE INDEX idx_requests_client_ip ON requests(client_ip);
            INSERT INTO requests (ts, client_ip, scheme, method, host, path, req_headers, resp_headers)
            VALUES (100, '192.168.3.10', 'http', 'GET', 'shared.test', '/legacy', '[]', '[]');
            "#,
        )
        .unwrap();
    }
    // First owner migrates the legacy DB forward transactionally.
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-upgrade"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(engine.schema_generation(), proxybot_engine::CURRENT_SCHEMA);
    assert_eq!(request_paths(&engine), vec!["/legacy".to_string()]);
    finish_engine(engine);
    drop(lease);

    // Second owner sees the migrated schema and preserved row.
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-upgrade-desktop"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(engine.schema_generation(), proxybot_engine::CURRENT_SCHEMA);
    assert_eq!(request_paths(&engine), vec!["/legacy".to_string()]);
    finish_engine(engine);
    drop(lease);
}

#[test]
fn incompatible_newer_schema_is_rejected_before_any_shared_profile_write() {
    let env = TempEnv::new("schema-newer");
    {
        let conn = Connection::open(env.db_path()).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE {SCHEMA_METADATA_TABLE} (
                id INTEGER PRIMARY KEY,
                generation INTEGER NOT NULL,
                min_reader INTEGER NOT NULL,
                max_writer INTEGER NOT NULL
            );
            INSERT INTO {SCHEMA_METADATA_TABLE} VALUES (1, 2, 1, 2);"
        ))
        .unwrap();
    }
    let bytes_before = fs::read(env.db_path()).unwrap();
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let error = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min92-newer"),
        lease.clone(),
    )
    .err()
    .expect("newer schema must be rejected");
    assert!(matches!(
        error,
        ProfileError::Schema(SchemaError::NewerSchema { .. })
    ));
    assert_eq!(fs::read(env.db_path()).unwrap(), bytes_before);
    assert!(!env.dir.join("ca.pem").exists());
    assert!(!env.dir.join("ca.key").exists());
    assert!(!profile_rules_path(&env.dir).exists());
    drop(lease);
}

#[test]
fn legacy_desktop_rules_filename_is_migrated_for_shared_profile() {
    let env = TempEnv::new("rules-migration");
    fs::create_dir_all(env.dir.join("rules")).unwrap();
    let custom = "apps:\n  - app: OldDesktop\n    domains:\n      - old-desktop.test\n";
    fs::write(env.dir.join("rules/rules.yaml"), custom).unwrap();
    let (canonical, migration) = ensure_profile_rules(&env.dir).unwrap();
    assert!(migration.migrated_from_legacy);
    assert!(!migration.ignored_legacy);
    assert_eq!(canonical, profile_rules_path(&env.dir));
    assert_eq!(fs::read_to_string(&canonical).unwrap(), custom);
    assert!(!env.dir.join("rules/rules.yaml").exists());
    assert_eq!(
        Rules::load_or_default(&canonical).classify("old-desktop.test"),
        Some(("OldDesktop".into(), "rule"))
    );
}
