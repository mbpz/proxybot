//! MIN-29 / GW-R12 cross-process engine backend lease contract.
#![cfg(target_os = "macos")]

use proxybot_engine::gateway::lease::{self, LeaseError, LeaseRecord, LeaseStatus};
use proxybot_engine::gateway::transport::TransportId;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "proxybot-gateway-lease-contract-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Helper process invoked by `lease_is_exclusive_across_processes` with
/// `--ignored --exact helper_hold_lease`; it holds the lease until its stdin
/// closes.
#[test]
#[ignore]
fn helper_hold_lease() {
    let Ok(path) = std::env::var("MIN29_LEASE_HELPER_PATH") else {
        return;
    };
    let guard = lease::try_acquire_at(
        std::path::Path::new(&path),
        LeaseRecord::new(TransportId::WireGuard, "helper-process"),
    )
    .expect("helper lease");
    println!("MIN29_LEASE_HELD");
    let _ = std::io::stdout().flush();
    let mut byte = [0u8; 1];
    let _ = std::io::stdin().read(&mut byte);
    drop(guard);
}

#[test]
fn lease_is_exclusive_across_processes() {
    let path = temp_path("cross-process");
    let _ = fs::remove_file(&path);
    let executable = std::env::current_exe().expect("test executable");
    let mut child = Command::new(executable)
        .args(["--ignored", "--exact", "helper_hold_lease", "--nocapture"])
        .env("MIN29_LEASE_HELPER_PATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn helper test process");
    let mut stdout = child.stdout.take().expect("helper stdout");
    let mut output = String::new();
    let mut buffer = [0u8; 1024];
    let deadline = Instant::now() + Duration::from_secs(15);
    while !output.contains("MIN29_LEASE_HELD") {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("helper did not acquire the lease; output so far: {output}");
        }
        let read = stdout.read(&mut buffer).expect("read helper output");
        if read == 0 {
            let status = child.wait().expect("helper exit");
            panic!("helper exited before acquiring the lease ({status}): {output}");
        }
        output.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    assert!(matches!(
        lease::probe_at(&path),
        LeaseStatus::Held { record: Some(_) }
    ));
    match lease::try_acquire_at(&path, LeaseRecord::new(TransportId::SingBox, "parent")) {
        Err(LeaseError::Busy {
            holder: Some(holder),
        }) => {
            assert_eq!(holder.backend, TransportId::WireGuard);
            assert_eq!(holder.owner, "helper-process");
            assert_ne!(holder.pid, std::process::id());
        }
        other => panic!("parent must see the live cross-process holder, got {other:?}"),
    }
    drop(child.stdin.take());
    let status = child.wait().expect("helper wait");
    assert!(status.success(), "helper exit status: {status}");
    assert_eq!(lease::probe_at(&path), LeaseStatus::Free);
    let _ = fs::remove_file(&path);
}
