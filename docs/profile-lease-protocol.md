# Profile single-writer lease, discovery and schema negotiation (MIN-39 / PB2-D2, MIN-92 share)

This document is the protocol and limits reference for the profile ownership
layer implemented in `proxybot-engine::profile` and `proxybot-engine::store`.
It covers both official product front-ends, Lite (`proxybot start`) and Desktop
(the Rune shell), which share one profile and CA sequentially; see
[profile-sharing.md](profile-sharing.md) for product-level sharing, migration
and uninstall/retention rules. It does **not** define an external control port
or IPC service (PB2-D7 is intentionally out of scope).

## 1. Profile definition

A **profile** is a data directory shared by default by Lite and Desktop
(`~/Library/Application Support/ProxyBot` on macOS,
`%LOCALAPPDATA%\ProxyBot` on Windows). Explicit isolation uses Lite
`--data-dir` / `PROXYBOT_DATA_DIR` or Desktop `PB2_DATA_DIR` /
`PROXYBOT_DATA_DIR`. The directory contains the SQLite history database, local
CA, canonical shared rules (`rules/apps.yaml`), other profile state and the
two profile control files:

| File | Purpose | Sensitivity |
| --- | --- | --- |
| `profile.lock` | Stable OS advisory lock file. Never unlinked while in use. | Not secret; `0600` on Unix. |
| `profile.json` | Atomically published discovery metadata for the current owner. | Non-sensitive; `0600` on Unix. |

The **profile hash** is the lowercase SHA-256 hex digest of the canonical
profile-directory path. A symlink as the final profile directory component is
rejected. Different path spellings that resolve to the same canonical directory
share one lock and hash.

## 2. Single-writer OS lease (W1)

- Ownership is an **OS advisory exclusive file lock** on `profile.lock`, acquired
  with Rust std `File::try_lock()` (`flock(LOCK_EX | LOCK_NB)` on Unix,
  `LockFileEx` with exclusive + fail-immediately on Windows).
- The lock is acquired by `ProfileLease::acquire(profile_dir)` and held by the
  RAII `ProfileLease` until the last owner clone is dropped. The kernel releases
  the lock automatically on normal exit, panic unwind or `SIGKILL`/process
  termination.
- The lock file is not deleted on release (deleting a locked file introduces an
  inode-replacement race). Its presence alone is not ownership; only the live OS
  lock is.
- A volatile PID field in `profile.json` is a diagnostic discovery hint, **never**
  ownership authority and never used to decide liveness or to kill a process.
- Acquisition order in Lite `run_start`:
  1. resolve profile directory and acquire the OS lease (creates only the
     directory/lock file if absent);
  2. check candidate listener ports;
  3. negotiate/open SQLite schema (`proxybot_schema_meta`, transactional
     migrations);
  4. create/load rules, passthrough, handoff key and CA;
  5. start the engine capture runtime (explicit proxy + transparent listeners);
  6. spawn Web/CA servers, install legacy in-process gateway rules when
     requested, atomically publish `profile.json`;
  7. on stop: uninstall legacy gateway rules, stop and join Web tasks, stop the
     capture runtime and join the engine worker, remove this owner's discovery
     document, then release/drop the lease.
- `EngineConfig::with_profile_lease` retains a clone in the engine and worker
  through shutdown/join. `RuntimeConfig::with_profile_lease` verifies the lease
  is active and covers `ca_dir` **before** binding listeners or loading/
  generating CA material, and retains a clone until the runtime is fully torn
  down. The runtime supervisor thread additionally owns an independent lease
  clone and `RuntimeStart` carries the lease from `start_runtime` through
  shutdown/teardown, so cancelling the `CaptureRuntime::start` future cannot
  release the final lease while CA/listeners/tasks are still being constructed
  or running.
- The lease covers SQLite writes/worker, CA generation/loading, explicit proxy
  and transparent listeners, capture runtime shutdown, Desktop discovery
  publication/removal, and the legacy in-process
  Gateway integration within the owning Lite runtime. The macOS root Gateway
  Beta helper process (`proxybot gateway start`) is a separate cooperating
  process that uses handoff to the running Lite owner; it is intentionally not a
  second profile owner and must not acquire the Lite profile lock. The D7
  external control port is not implemented.
- When Lite or Desktop cannot acquire the lock, it fails with
  `ProfileError::Busy` before opening SQLite/CA/listeners; it never attaches
  read-only, takes over ownership automatically or kills the owner. Switching
  clients is stop-then-start; Desktop's Reconnect retries the same profile.
- **Platform limits:** advisory locks require all cooperating processes to use
  the same local profile path/filesystem and respect the lock. Network
  filesystems (NFS/SMB and similar) with unreliable advisory locking are not
  supported. Deleting or replacing `profile.lock` while an owner is running is
  unsupported and can break mutual exclusion. This is a same-host, same-user
  safety boundary, not a defense against a malicious process running as the
  same user that ignores locks.

## 3. Discovery metadata (W3)

### 3.1 Publication

Both Lite and Desktop (after CA/listeners/engine are ready) call
`ProfileLease::publish(ProfileMetadata)`, which validates the document, writes JSON to a
same-directory `.profile.json.tmp.<pid>.<counter>` file created with
`O_NOFOLLOW`/`create_new` and mode `0600` (Unix), flushes it, and atomically
renames it over `profile.json`, then best-effort syncs the directory on Unix.
Readers therefore see either no file or a complete validated document. Temp
files are removed on error.

A clean lease drop (or explicit `clear_discovery` after runtime shutdown) removes
only the document this lease published. A process crash or `SIGKILL` can leave a
stale document; after acquiring the OS lock, the next owner validates path
safety and discards the stale file before publishing its own metadata. Unsafe
stale paths (symlink/non-regular/foreign owner/insecure permissions) fail
closed before any database, CA, listener or discovery write.

### 3.2 JSON schema (`discovery_version = 2`)

Unknown fields are rejected (`deny_unknown_fields`); missing fields are rejected.
The complete non-sensitive schema is:

```json
{
  "discovery_version": 2,
  "app_version": "2.1.1",
  "pid": 12345,
  "process_started_at_ms": 1798300000000,
  "instance_id": "32 lowercase hex chars",
  "profile_hash": "64 lowercase hex chars",
  "schema": {
    "generation": 1,
    "min_reader": 1,
    "max_writer": 1
  },
  "capabilities": [
    "proxy",
    "transparent",
    "tls_mitm",
    "web_ui",
    "device_ca_page"
  ],
  "ui_url": "http://127.0.0.1:8899",
  "ports": {
    "proxy": 8088,
    "transparent": 8089,
    "web": 8899,
    "ca": 8090
  },
  "client": "lite",
  "ca_fingerprint_sha256": "64 lowercase hex chars"
}
```

- `app_version`: printable ASCII package version (`1..=64` bytes).
- `pid`: non-zero process id.
- `process_started_at_ms`: positive process-start identity hint captured once per
  process; used only as diagnostic context, not liveness or ownership.
- `instance_id`: fresh random 16-byte (32 lowercase hex) id per lease.
- `profile_hash`: must equal the expected canonical profile hash.
- `schema`: the negotiated database schema identity (`generation`,
  `min_reader`, `max_writer`), validated as described in §4.
- `capabilities`: non-empty, duplicate-free enum values: `proxy`,
  `transparent`, `tls_mitm`, `web_ui`, `device_ca_page`, `gateway_legacy`,
  `gateway_beta`.
- `client`: owning client, `lite` or `desktop`. Version 1 metadata omitted
  this field and was Lite-only; readers default it to `lite` for old v1
  documents.
- `ca_fingerprint_sha256`: optional lowercase SHA-256 of the DER-encoded
  public `ca.pem` certificate. It is public material only (never `ca.key`) and
  lets the other client verify the same CA fingerprint. Lite and Desktop
  publish it when the CA is available.
- `ui_url`: `http://127.0.0.1:<port>`, `http://localhost:<port>` or
  `http://[::1]:<port>` (optional trailing `/`), no userinfo/query/fragment, and
  the port must equal `ports.web`.
- `ports`: `proxy` and `transparent` are non-zero. Version 2 allows `web = 0`
  only with an empty `ui_url` (Desktop has no local Web UI listener) and
  allows `ca = 0` when no public CA page listener is bound. Version 1 still
  requires all four ports non-zero and a valid non-empty `ui_url`.
- Version compatibility: the current binary accepts `discovery_version` 1
  (Lite-only, no client/fingerprint fields) and 2 for busy-owner diagnostics.
  Already-published v1-only binaries reject v2 metadata as invalid discovery
  (generic busy, never echoing or trusting it) while the OS lock remains
  authoritative.
- No token, API key, CA private key, peer configuration or arbitrary extra field
  is representable. The published file is checked to contain no PEM private-key
  block or secret-like fields.

### 3.3 Untrusted-input validation

Reading (`read_profile_discovery`, busy-owner inspection) never follows
symlinks: on Unix it uses `O_NOFOLLOW | O_CLOEXEC` and `symlink_metadata`; on
Windows it opens with `FILE_FLAG_OPEN_REPARSE_POINT` and rejects symlink/
reparse/non-regular files. On Unix the file must be a regular file owned by the
current effective UID with exact mode `0600`. Size is capped at 16 KiB; UTF-8
and strict JSON/schema validation are required.

When a second process cannot acquire the lock:

- valid metadata is returned as `ProfileError::Busy { occupant: Some(..), .. }`
  and the refused client shows the owning client (`ProxyBot Lite` or
  `ProxyBot Desktop`), version/PID/instance, and for a Lite owner its existing
  Lite UI URL, plus guidance to stop the owner or use an isolated profile
  directory (`--data-dir`/`PROXYBOT_DATA_DIR` for Lite;
  `PB2_DATA_DIR`/`PROXYBOT_DATA_DIR` for Desktop);
- missing, corrupt, forged, unknown-field, wrong-hash, bad-URL or insecure/
  symlink discovery is never trusted or echoed; `occupant` is `None` with a
  generic owner problem and the same non-destructive guidance;
- no process is killed, no port is stolen, and no database/CA/rules/discovery
  write occurs before the busy failure.

Same-user processes can modify files they own; structural validation prevents
mistaking arbitrary/secret-bearing data or unsafe paths for owner metadata, but
discovery is not cryptographically authenticated. The OS lock remains the sole
ownership authority.

### 3.4 Exit codes and messages

- `ProfileError::Busy` is a typed engine failure. The Lite CLI exits non-zero and
  prints `profile <dir> is already in use ...`, the validated occupant (when
  available), `Existing Lite UI: <url>` for a Lite owner, and a hint to stop
  the owner or use an isolated profile directory. Desktop surfaces the same
  typed failure as `profile_busy` in UI/status and its Reconnect action retries
  the identical configured profile after the owner stops.
- Ports occupied by another program fail after the profile lease is acquired
  (and released on exit) but before rules/DB/CA/discovery initialization; the
  error identifies the label and bound address.
- Schema incompatibility/migration failure is reported before CA/listener/
  discovery creation and exits non-zero.

## 4. Schema generation and negotiation (W4)

### 4.1 SQLite layout and MIN-46 parity

Lite historically uses `PRAGMA user_version = 0` with additive migrations
(`proxybot_core::LITE_SQLITE_USER_VERSION = 0`). This remains unchanged for
compatibility with MIN-46's exact baseline contract:
`proxybot_core::LITE_SCHEMA_TABLES` still defines the four baseline tables
(`devices`, `requests`, `tls_attempts`, `ws_frames`) and their exact columns,
and `CORE_SCHEMA_VERSION` stays `1`.

MIN-39 adds one engine-owned additive table outside that core baseline:

```sql
CREATE TABLE proxybot_schema_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    generation INTEGER NOT NULL,
    min_reader INTEGER NOT NULL,
    max_writer INTEGER NOT NULL
);
```

The single row (`id = 1`) records the negotiated schema identity. The Lite
MIN-46 parity test explicitly asserts the metadata table exists and then filters
only this table when comparing the baseline table set/columns to
`LITE_SCHEMA_TABLES`; `PRAGMA user_version` is still asserted as `0`.

### 4.2 Current constants and metadata

- Binary schema generation: `SCHEMA_GENERATION = 1`
- Minimum reader generation: `SCHEMA_MIN_READER = 1`
- Maximum writer generation: `SCHEMA_MAX_WRITER = 1`
- New/migrated database metadata (`CURRENT_SCHEMA`):
  `generation = 1, min_reader = 1, max_writer = 1`

Interpretation:

- `generation`: schema generation installed in the database.
- `min_reader`: minimum engine reader generation required to safely read/open
  that generation (`min_reader <= generation`).
- `max_writer`: writer ceiling for that generation (`max_writer >= generation`);
  a writer must honor it and bump metadata through an explicit migration when a
  new generation is introduced.

### 4.3 Negotiation order (read-only before any write)

`Store::open_with_schema_policy` (used by `Store::open_with_profile`,
`Engine::open_with_profile`, and the legacy compatibility open paths) performs
read-only inspection first:

1. Read `PRAGMA user_version`; non-zero is rejected as
   `SchemaError::UnsupportedUserVersion`.
2. If `proxybot_schema_meta` exists, validate its exact column set
   (`id`, `generation`, `min_reader`, `max_writer`), exactly one row with
   `id = 1`, non-negative `u32` conversion, positive generation/min_reader and
   structural invariants. Malformed/forged metadata is
   `SchemaError::InvalidMetadata`.
3. Reject a writer ceiling below the current writer generation as
   `SchemaError::WriterNotPermitted` (for example `generation=1, max_writer=0`).
4. Reject `min_reader > SCHEMA_GENERATION` as `SchemaError::ReaderTooOld`.
5. Reject `generation > SCHEMA_MAX_WRITER` as `SchemaError::NewerSchema`
   (reported with found/supported/min_reader values).
6. Only after compatibility succeeds is any DDL/transaction/PRAGMA performed.
   A current-generation database has its four core tables/columns validated
   (order-insensitive for migrated legacy column appends) before use.

Every rejection in steps 1–5 occurs **before** `BEGIN`, `ALTER/CREATE`,
`PRAGMA journal_mode = WAL`, metadata insertion, CA generation, listener
binding or discovery publication. Tests compare raw database bytes before/after
and verify rows/columns are untouched.

### 4.4 Forward migration and rollback

A database with no `proxybot_schema_meta` table and `user_version = 0` is
treated as a legacy/unmarked Lite database (generation 0) or a brand-new file.
It is migrated inside a single `BEGIN IMMEDIATE` transaction containing:

- baseline `CREATE TABLE/INDEX IF NOT EXISTS` statements;
- additive `ALTER TABLE requests ADD COLUMN` statements for missing provenance
  and body-state fields;
- provenance indexes;
- device registry table/index migration;
- creation and upsert of the single `proxybot_schema_meta` row
  (`generation=1, min_reader=1, max_writer=1`).

On any failure the transaction is rolled back (including all earlier DDL and the
metadata table) and `SchemaError::MigrationFailed` is returned with the reason
and `existing data preserved`; old rows and columns remain intact. Reopening
after fixing the conflicting object migrates forward successfully. `PRAGMA
journal_mode = WAL`/`synchronous = NORMAL` is applied only after the
compatibility check/migration transaction succeeds.

### 4.5 Honest compatibility limits

- **Already-published binaries cannot retroactively enforce these checks.**
  Existing 2.1.1 and earlier binaries do not read `proxybot_schema_meta`, keep
  `user_version = 0`, and may open/write a newer database if it remains
  structurally compatible. New `proxybot-engine` and new Lite Web/CLI binaries
  enforce negotiation before any write, but users must not downgrade a profile
  to an older binary after a future incompatible schema generation is written.
- `PRAGMA user_version = 0` is retained for MIN-46/Lite baseline parity, so the
  generation contract lives in the additive metadata table rather than SQLite's
  user version.
- Generation 1 is the only installed generation in this delivery; future
  generations must bump `SCHEMA_GENERATION`/metadata and add a forward migration
  from supported older generations. Unknown/malformed metadata and newer
  generations are rejected rather than best-effort opened.

## 5. Out of scope

- PB2-D7 external control port/API, remote discovery, service registration or
  cross-machine profile sharing.
- Killing or signalling an existing owner automatically.
- Simultaneous read-only attach to a running owner, automatic ownership
  takeover/failover, or any IPC control port (a later candidate).
- Multi-writer profiles, network-filesystem locking guarantees, or cryptographic
  authentication of discovery metadata against a same-user attacker.
