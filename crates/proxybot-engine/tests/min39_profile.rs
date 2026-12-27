//! MIN-39 profile lease, discovery and schema-negotiation integration tests.
//!
//! Real multi-process double-start/SIGKILL/port-occupancy/CLI-disclosure tests
//! live in `minimal/tests/min39_profile.rs`; this suite covers the engine
//! primitives, transactional migration/rollback and lease coverage across the
//! Engine + CaptureRuntime lifecycle.

use proxybot_core::{ListFilter, Query, QueryResponse};
use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, ProfileCapability,
    ProfileError, ProfileLease, ProfileMetadata, ProfilePorts, Rules, RuntimeConfig, SchemaError,
    SchemaGeneration, CURRENT_SCHEMA, SCHEMA_GENERATION, SCHEMA_MAX_WRITER, SCHEMA_METADATA_TABLE,
    SCHEMA_MIN_READER,
};
use rusqlite::Connection;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    dir: PathBuf,
}

impl TempEnv {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-min39-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("history.sqlite")
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn reserve_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn metadata(lease: &ProfileLease) -> ProfileMetadata {
    ProfileMetadata::for_lease(
        lease,
        "2.1.1",
        CURRENT_SCHEMA,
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
}

fn create_legacy_requests(conn: &Connection) {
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
        INSERT INTO requests (ts, client_ip, scheme, method, host, path, req_headers, resp_headers)
        VALUES (100, '192.168.3.10', 'http', 'GET', 'legacy.test', '/old', '[]', '[]');
        "#,
    )
    .unwrap();
}

fn create_metadata_table(conn: &Connection, generation: i64, min_reader: i64, max_writer: i64) {
    conn.execute_batch(&format!(
        "CREATE TABLE {SCHEMA_METADATA_TABLE} (
            id INTEGER PRIMARY KEY,
            generation INTEGER NOT NULL,
            min_reader INTEGER NOT NULL,
            max_writer INTEGER NOT NULL
        );
        INSERT INTO {SCHEMA_METADATA_TABLE} VALUES (1, {generation}, {min_reader}, {max_writer});"
    ))
    .unwrap();
}

fn add_legacy_summary_columns(conn: &Connection) {
    conn.execute_batch(
        r#"
        CREATE INDEX idx_requests_ts ON requests(ts DESC);
        CREATE INDEX idx_requests_host ON requests(host);
        CREATE INDEX idx_requests_app ON requests(app);
        CREATE INDEX idx_requests_client_ip ON requests(client_ip);
        "#,
    )
    .unwrap();
}

#[test]
fn new_database_publishes_schema_metadata_without_changing_min46_baseline() {
    assert_eq!(
        CURRENT_SCHEMA,
        SchemaGeneration {
            generation: SCHEMA_GENERATION,
            min_reader: SCHEMA_MIN_READER,
            max_writer: SCHEMA_MAX_WRITER,
        }
    );
    let env = TempEnv::new("new-schema");
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min39-test"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(engine.schema_generation(), CURRENT_SCHEMA);
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);

    let conn = Connection::open(env.db_path()).unwrap();
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, proxybot_core::LITE_SQLITE_USER_VERSION);
    for (table, expected_columns) in proxybot_core::LITE_SCHEMA_TABLES {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(&columns, expected_columns, "MIN-46 drift in {table}");
    }
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({SCHEMA_METADATA_TABLE})"))
        .unwrap();
    let meta_columns: Vec<String> = stmt
        .query_map([], |row| row.get(1))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        meta_columns,
        vec!["id", "generation", "min_reader", "max_writer"]
    );
    let row: (i64, i64, i64, i64) = conn
        .query_row(
            &format!("SELECT id, generation, min_reader, max_writer FROM {SCHEMA_METADATA_TABLE}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(row, (1, 1, 1, 1));
    // Reopen a current-generation database cleanly.
    drop(stmt);
    drop(conn);
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min39-test"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(engine.schema_generation(), CURRENT_SCHEMA);
    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn legacy_database_forward_migrates_transactionally_and_keeps_rows() {
    let env = TempEnv::new("forward-migration");
    {
        let conn = Connection::open(env.db_path()).unwrap();
        create_legacy_requests(&conn);
        add_legacy_summary_columns(&conn);
    }
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min39-test"),
        lease.clone(),
    )
    .unwrap();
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
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].host, "legacy.test");
    assert_eq!(page.items[0].path, "/old");
    assert_eq!(engine.schema_generation(), CURRENT_SCHEMA);
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);

    let conn = Connection::open(env.db_path()).unwrap();
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(requests)")
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for expected in [
        "source_type",
        "peer_ip",
        "device_id",
        "connection_id",
        "identity_source",
        "confidence",
        "req_body_state",
    ] {
        assert!(
            columns.iter().any(|column| column == expected),
            "missing {expected}"
        );
    }
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    let metadata_row: (i64, i64, i64) = conn
        .query_row(
            &format!("SELECT generation, min_reader, max_writer FROM {SCHEMA_METADATA_TABLE}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(metadata_row, (1, 1, 1));
}

#[test]
fn newer_or_malformed_schema_is_rejected_before_any_write() {
    enum Case {
        NewerSchema,
        ReaderTooOld,
        InvalidMaxWriter,
        UnsupportedUserVersion,
        ExtraMetadataColumns,
        ExtraMetadataRow,
    }

    let cases = [
        (Case::NewerSchema, 2i64, 1i64, 2i64, 0i64),
        (Case::ReaderTooOld, 2, 2, 2, 0),
        (Case::InvalidMaxWriter, 1, 1, 0, 0),
        (Case::UnsupportedUserVersion, 1, 1, 1, 9),
        (Case::ExtraMetadataColumns, 1, 1, 1, 0),
        (Case::ExtraMetadataRow, 1, 1, 1, 0),
    ];
    for (index, (case, generation, min_reader, max_writer, user_version)) in
        cases.into_iter().enumerate()
    {
        let env = TempEnv::new(&format!("reject-{index}"));
        {
            let conn = Connection::open(env.db_path()).unwrap();
            create_legacy_requests(&conn);
            add_legacy_summary_columns(&conn);
            if user_version != 0 {
                conn.pragma_update(None, "user_version", user_version)
                    .unwrap();
            }
            match case {
                Case::ExtraMetadataColumns => {
                    conn.execute_batch(&format!(
                        "CREATE TABLE {SCHEMA_METADATA_TABLE} (
                            id INTEGER PRIMARY KEY,
                            generation INTEGER NOT NULL,
                            min_reader INTEGER NOT NULL,
                            max_writer INTEGER NOT NULL,
                            unexpected TEXT
                        );
                        INSERT INTO {SCHEMA_METADATA_TABLE} VALUES (1, 1, 1, 1, 'x');"
                    ))
                    .unwrap();
                }
                Case::ExtraMetadataRow => {
                    conn.execute_batch(&format!(
                        "CREATE TABLE {SCHEMA_METADATA_TABLE} (
                            id INTEGER PRIMARY KEY,
                            generation INTEGER NOT NULL,
                            min_reader INTEGER NOT NULL,
                            max_writer INTEGER NOT NULL
                        );
                        INSERT INTO {SCHEMA_METADATA_TABLE} VALUES (1, 1, 1, 1);
                        INSERT INTO {SCHEMA_METADATA_TABLE} VALUES (2, 1, 1, 1);"
                    ))
                    .unwrap();
                }
                _ => create_metadata_table(&conn, generation, min_reader, max_writer),
            }
        }
        let conn = Connection::open(env.db_path()).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap_or(());
        drop(conn);
        let bytes_before = std::fs::read(env.db_path()).unwrap();
        let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
        let error = Engine::open_with_profile(
            &env.db_path(),
            EngineConfig::new("min39-test"),
            lease.clone(),
        )
        .map(|_| ())
        .expect_err("incompatible schema must fail");
        let bytes_after = std::fs::read(env.db_path()).unwrap();
        match case {
            Case::NewerSchema => assert!(
                matches!(
                    error,
                    ProfileError::Schema(SchemaError::NewerSchema {
                        found: 2,
                        supported: 1,
                        ..
                    })
                ),
                "{error:?}"
            ),
            Case::ReaderTooOld => assert!(
                matches!(
                    error,
                    ProfileError::Schema(SchemaError::ReaderTooOld {
                        required: 2,
                        supported: 1
                    })
                ),
                "{error:?}"
            ),
            Case::InvalidMaxWriter => assert!(
                matches!(
                    error,
                    ProfileError::Schema(SchemaError::WriterNotPermitted {
                        db_generation: 1,
                        max_writer: 0,
                        writer: 1
                    })
                ),
                "{error:?}"
            ),
            Case::UnsupportedUserVersion => assert!(
                matches!(
                    error,
                    ProfileError::Schema(SchemaError::UnsupportedUserVersion { found: 9 })
                ),
                "{error:?}"
            ),
            Case::ExtraMetadataColumns | Case::ExtraMetadataRow => assert!(
                matches!(
                    error,
                    ProfileError::Schema(SchemaError::InvalidMetadata { .. })
                ),
                "{error:?}"
            ),
        }
        assert_eq!(bytes_before, bytes_after, "rejected open must not write DB");
        let conn = Connection::open(env.db_path()).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1, "existing data must remain intact");
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(requests)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            !columns.iter().any(|column| column == "req_body_state"),
            "rejection must happen before migration DDL"
        );
        drop(conn);
        drop(lease);
    }
}

#[test]
fn legacy_engine_open_also_rejects_incompatible_schema() {
    let env = TempEnv::new("legacy-open-reject");
    {
        let conn = Connection::open(env.db_path()).unwrap();
        create_legacy_requests(&conn);
        add_legacy_summary_columns(&conn);
        create_metadata_table(&conn, 2, 2, 2);
    }
    let bytes_before = std::fs::read(env.db_path()).unwrap();
    let error = Engine::open_with_config(&env.db_path(), EngineConfig::new("min39-test"))
        .map(|_| ())
        .expect_err("newer schema must be rejected");
    assert_eq!(error.kind(), proxybot_core::CoreErrorKind::Unsupported);
    assert!(error.to_string().contains("schema"), "{error}");
    assert_eq!(std::fs::read(env.db_path()).unwrap(), bytes_before);
}

#[test]
fn failed_migration_rolls_back_schema_and_preserves_data() {
    let env = TempEnv::new("migration-failure");
    {
        let conn = Connection::open(env.db_path()).unwrap();
        create_legacy_requests(&conn);
        add_legacy_summary_columns(&conn);
        // A conflicting devices table makes device_registry::migrate fail
        // after earlier additive ALTER/CREATE statements in the transaction.
        conn.execute_batch(
            "CREATE TABLE devices (wrong TEXT NOT NULL); INSERT INTO devices VALUES ('keep');",
        )
        .unwrap();
    }
    let bytes_before = std::fs::read(env.db_path()).unwrap();
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let error = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min39-test"),
        lease.clone(),
    )
    .map(|_| ())
    .expect_err("conflicting migration must fail");
    match &error {
        ProfileError::Schema(SchemaError::MigrationFailed { reason }) => {
            assert!(
                reason.contains("device") || reason.contains("transport"),
                "{reason}"
            );
        }
        other => panic!("expected MigrationFailed, got {other:?}"),
    }
    assert!(error.to_string().contains("rolled back"), "{error}");
    assert_eq!(
        std::fs::read(env.db_path()).unwrap(),
        bytes_before,
        "failed migration must leave database file rolled back"
    );

    let conn = Connection::open(env.db_path()).unwrap();
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(requests)")
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        !columns.iter().any(|column| column == "req_body_state"),
        "rollback must remove additive columns: {columns:?}"
    );
    let row = conn
        .query_row("SELECT host, path FROM requests WHERE id = 1", [], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap();
    assert_eq!(row, ("legacy.test".into(), "/old".into()));
    let metadata_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [SCHEMA_METADATA_TABLE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(metadata_tables, 0, "metadata table must roll back too");
    let legacy_devices: String = conn
        .query_row("SELECT wrong FROM devices", [], |row| row.get(0))
        .unwrap();
    assert_eq!(legacy_devices, "keep");
    drop(conn);

    // Removing the conflicting object lets the same data migrate forward.
    let conn = Connection::open(env.db_path()).unwrap();
    conn.execute_batch("DROP TABLE devices;").unwrap();
    drop(conn);
    let engine = Engine::open_with_profile(
        &env.db_path(),
        EngineConfig::new("min39-test"),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(engine.schema_generation(), CURRENT_SCHEMA);
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);
    let conn = Connection::open(env.db_path()).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    let metadata_row: i64 = conn
        .query_row(
            &format!("SELECT generation FROM {SCHEMA_METADATA_TABLE}"),
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(metadata_row, 1);
}

async fn start_runtime_with_lease(
    env: &TempEnv,
    engine: Arc<Engine>,
    lease: Arc<ProfileLease>,
    ca_dir: &Path,
) -> anyhow::Result<CaptureRuntime<NoHandoff>> {
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let sink: Arc<dyn CaptureSink> = engine.clone();
    let control: Arc<dyn EngineControl> = engine;
    let config = RuntimeConfig::new(
        ([127, 0, 0, 1], proxy_port).into(),
        ([127, 0, 0, 1], transparent_port).into(),
        ([127, 0, 0, 1], proxy_port).into(),
        ca_dir,
        sink,
        control,
        Arc::new(RwLock::new(Rules::default())),
        Arc::new(RwLock::new(Vec::new())),
        NoHandoff,
    )
    .with_join_timeout(Duration::from_secs(2))
    .with_profile_lease(lease);
    let _ = env;
    CaptureRuntime::start(config).await
}

#[tokio::test]
async fn runtime_start_requires_lease_coverage_and_holds_lock_through_shutdown() {
    let env = TempEnv::new("runtime-lease");
    let other = TempEnv::new("runtime-other-ca");
    let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
    let engine = Arc::new(
        Engine::open_with_profile(
            &env.db_path(),
            EngineConfig::new("min39-test"),
            lease.clone(),
        )
        .unwrap(),
    );
    // Mismatched CA directory (outside leased profile) must fail before
    // creating a CA or binding listeners.
    let proxy_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let transparent_probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy_probe.local_addr().unwrap().port();
    let transparent_port = transparent_probe.local_addr().unwrap().port();
    drop(proxy_probe);
    drop(transparent_probe);
    let sink: Arc<dyn CaptureSink> = engine.clone();
    let control: Arc<dyn EngineControl> = engine.clone();
    let bad_config = RuntimeConfig::new(
        ([127, 0, 0, 1], proxy_port).into(),
        ([127, 0, 0, 1], transparent_port).into(),
        ([127, 0, 0, 1], proxy_port).into(),
        &other.dir,
        sink,
        control,
        Arc::new(RwLock::new(Rules::default())),
        Arc::new(RwLock::new(Vec::new())),
        NoHandoff,
    )
    .with_join_timeout(Duration::from_secs(2))
    .with_profile_lease(lease.clone());
    let error = match CaptureRuntime::start(bad_config).await {
        Ok(_) => panic!("runtime must reject an uncovered CA directory"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("outside the leased profile"),
        "{error}"
    );
    assert!(!other.dir.join("ca.pem").exists());
    assert!(!other.dir.join("ca.key").exists());
    std::net::TcpListener::bind(("127.0.0.1", proxy_port)).unwrap();
    std::net::TcpListener::bind(("127.0.0.1", transparent_port)).unwrap();

    let mut runtime = start_runtime_with_lease(&env, engine.clone(), lease.clone(), &env.dir)
        .await
        .unwrap();
    lease.publish(metadata(&lease)).unwrap();

    // Lock stays held by runtime/engine handles after all local lease clones
    // except the caller's are inside runtime/engine.
    let busy = ProfileLease::acquire(&env.dir).unwrap_err();
    assert!(matches!(busy, ProfileError::Busy { .. }), "{busy:?}");
    let proxy_addr: SocketAddr = runtime.proxy_addr();
    let transparent_addr: SocketAddr = runtime.transparent_addr();

    runtime.shutdown().await.unwrap();
    drop(runtime);
    drop(engine);
    drop(lease);

    // Runtime + engine were stopped/dropped before the lock released.
    std::net::TcpListener::bind(proxy_addr).unwrap();
    std::net::TcpListener::bind(transparent_addr).unwrap();
    let reacquired = ProfileLease::acquire(&env.dir).unwrap();
    assert!(reacquired.is_active());
}

/// Cancellation safety for `CaptureRuntime::start`: the supervisor/RuntimeStart
/// must hold its own profile lease clone until the network runtime is torn down.
/// The CA FIFO deterministically blocks startup after listeners are bound so we
/// can cancel `start` while the caller owns no remaining lease clone.
#[cfg(unix)]
mod cancel_safety {
    use super::*;
    use proxybot_core::{CoreError, DeviceResolution, RequestSummary};
    use proxybot_engine::{Captured, PeerObservation, WsFrameInput};
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::time::Instant;

    struct DummyStore;

    impl CaptureSink for DummyStore {
        fn record_request(&self, _: &Captured) -> Result<RequestSummary, CoreError> {
            Err(CoreError::Unsupported {
                feature: "dummy".into(),
            })
        }

        fn record_ws_frame(&self, _: &WsFrameInput) -> Result<(), CoreError> {
            Err(CoreError::Unsupported {
                feature: "dummy".into(),
            })
        }

        fn record_tls_attempt(
            &self,
            _: i64,
            _: &str,
            _: Option<&str>,
            _: bool,
        ) -> Result<(), CoreError> {
            Err(CoreError::Unsupported {
                feature: "dummy".into(),
            })
        }

        fn update_response_body(
            &self,
            _: i64,
            _: &[u8],
            _: bool,
            _: &[(String, String)],
        ) -> Result<(), CoreError> {
            Err(CoreError::Unsupported {
                feature: "dummy".into(),
            })
        }

        fn observe_observation(
            &self,
            _: &PeerObservation,
            _: i64,
        ) -> Result<DeviceResolution, CoreError> {
            Err(CoreError::Unsupported {
                feature: "dummy".into(),
            })
        }
    }

    impl EngineControl for DummyStore {
        fn shutdown_engine(&self) -> Result<(), CoreError> {
            Ok(())
        }

        fn join_engine(&self) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn cancelled_runtime_start_keeps_lease_until_supervisor_teardown() {
        let env = TempEnv::new("cancel-lease");
        let lease = Arc::new(ProfileLease::acquire(&env.dir).unwrap());
        let proxy_port = reserve_port();
        let transparent_port = reserve_port();
        let fifo = env.dir.join("ca.pem");
        let fifo_c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `fifo_c` is a valid NUL-terminated path and mkfifo does not
        // retain the pointer after returning.
        let rc = unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo failed: {}", std::io::Error::last_os_error());
        std::fs::write(env.dir.join("ca.key"), b"not-a-key").unwrap();

        let sink: Arc<dyn CaptureSink> = Arc::new(DummyStore);
        let control: Arc<dyn EngineControl> = Arc::new(DummyStore);
        let config = RuntimeConfig::new(
            ([127, 0, 0, 1], proxy_port).into(),
            ([127, 0, 0, 1], transparent_port).into(),
            ([127, 0, 0, 1], proxy_port).into(),
            &env.dir,
            sink,
            control,
            Arc::new(RwLock::new(Rules::default())),
            Arc::new(RwLock::new(Vec::new())),
            NoHandoff,
        )
        .with_join_timeout(Duration::from_secs(2))
        .with_profile_lease(lease.clone());
        // After moving config into `start`, the caller owns no lease clone:
        // only the start future + supervisor/config hold Arcs.
        drop(lease);

        {
            let start_future = CaptureRuntime::start(config);
            tokio::pin!(start_future);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                tokio::select! {
                    result = &mut start_future => match result {
                        Ok(_) => panic!("runtime unexpectedly started while CA FIFO was blocked"),
                        Err(error) => panic!("runtime failed before the cancellation point: {error:#}"),
                    },
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                }
                if std::net::TcpStream::connect(("127.0.0.1", proxy_port)).is_ok() {
                    break;
                }
                assert!(Instant::now() < deadline, "proxy listener was never bound");
            }
        }
        // The start future (and its local lease clone) is now cancelled/dropped.
        // The supervisor is still blocked reading the CA FIFO and must retain
        // the OS lease via its own clone/RuntimeStart ownership.
        let busy = ProfileLease::acquire(&env.dir).unwrap_err();
        assert!(
            matches!(busy, ProfileError::Busy { .. }),
            "cancelled start future must not release profile lease while supervisor starts: {busy:?}"
        );

        // Unblock the supervisor's CA read (EOF/empty cert -> CA validation
        // failure); its error/teardown path must release the lease only after
        // the dedicated network runtime has shut down and listeners are gone.
        let writer = std::fs::OpenOptions::new().write(true).open(&fifo).unwrap();
        drop(writer);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match ProfileLease::acquire(&env.dir) {
                Ok(reacquired) => {
                    assert!(reacquired.is_active());
                    break;
                }
                Err(ProfileError::Busy { .. }) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(other) => panic!("unexpected error waiting for supervisor teardown: {other:?}"),
            }
        }
        std::net::TcpListener::bind(("127.0.0.1", proxy_port)).unwrap();
        std::net::TcpListener::bind(("127.0.0.1", transparent_port)).unwrap();
    }
}
