//! launchd integration for the Gateway Beta.
//!
//! The Supervisor remains the sole owner of sing-box and network recovery.
//! launchd only manages whether the foreground service process exists; it does
//! not autostart and does not auto-restart.

use anyhow::{bail, Context, Result};
use std::fs;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const LABEL: &str = "com.proxybot.gateway";
const PLIST_PATH: &str = "/Library/LaunchDaemons/com.proxybot.gateway.plist";
const LOG_DIR: &str = "/Library/Logs/ProxyBot";
const LOG_FILE: &str = "/Library/Logs/ProxyBot/gateway-service.log";

#[derive(Debug, Clone)]
pub struct ServiceOptions {
    pub block_quic: bool,
    pub singbox: PathBuf,
    pub tun: String,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
}

/// Traffic policy configured into the installed launchd service plist.
///
/// The installed service runs with the arguments baked into its plist, so a
/// gateway start that is delegated to launchd must compare the requested rule
/// preset (`block_quic`, `--devices`) with what the service was installed
/// with. Otherwise a user-facing preset would be silently ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledServicePolicy {
    pub block_quic: bool,
    pub devices: Option<PathBuf>,
}

impl InstalledServicePolicy {
    /// True only when the installed service already runs with exactly the
    /// requested policy fields.
    pub fn matches(&self, block_quic: bool, devices: Option<&Path>) -> bool {
        self.block_quic == block_quic && self.devices.as_deref() == devices
    }
}

/// Parse the policy-relevant arguments from a rendered service plist.
///
/// Returns `None` when the plist has no parseable `ProgramArguments` array or
/// is not the gateway service command. This is deliberately read-only and
/// never rewrites the installed plist.
pub fn policy_from_plist(text: &str) -> Option<InstalledServicePolicy> {
    let args = program_arguments_from_plist(text)?;
    // The ProgramArguments array starts with the host program path, followed
    // by `gateway service ...`. Only the gateway service command advertises a
    // gateway policy; any other program/command returns None.
    let service_index = args
        .windows(2)
        .position(|pair| pair[0] == "gateway" && pair[1] == "service")?;
    let mut block_quic = false;
    let mut devices = None;
    let mut iter = args.iter().skip(service_index + 2);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--block-quic" => block_quic = true,
            "--devices" => devices = iter.next().map(PathBuf::from),
            _ => {}
        }
    }
    Some(InstalledServicePolicy {
        block_quic,
        devices,
    })
}

/// Extract the `<string>` entries of the plist's `ProgramArguments` array.
fn program_arguments_from_plist(text: &str) -> Option<Vec<String>> {
    let key = text.find("<key>ProgramArguments</key>")?;
    let after_key = &text[key..];
    let array_start = after_key.find("<array>")?;
    let after_array = &after_key[array_start + "<array>".len()..];
    let array_end = after_array.find("</array>")?;
    let array = &after_array[..array_end];
    let mut values = Vec::new();
    let mut rest = array;
    while let Some(start) = rest.find("<string>") {
        let after_start = &rest[start + "<string>".len()..];
        let end = after_start.find("</string>")?;
        values.push(xml_unescape(&after_start[..end]));
        rest = &after_start[end + "</string>".len()..];
    }
    if values.is_empty() {
        None
    } else {
        Some(values)
    }
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Read the policy configured into the installed launchd service. Returns
/// `None` when no service is installed, the plist cannot be read, or its
/// arguments cannot be parsed.
pub fn installed_service_policy() -> Option<InstalledServicePolicy> {
    let text = fs::read_to_string(PLIST_PATH).ok()?;
    policy_from_plist(&text)
}

#[derive(Debug, Clone, Default)]
pub struct InstallServiceOptions {
    pub block_quic: bool,
    pub singbox: Option<PathBuf>,
    pub tun: String,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchdInstallOutcome {
    pub label: &'static str,
    pub plist_path: &'static str,
    pub log_file: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchdUninstallOutcome {
    pub label: &'static str,
    pub plist_path: &'static str,
    pub service_not_loaded: bool,
    pub plist_already_absent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchdStartOutcome {
    pub label: &'static str,
    pub instance_id: Option<String>,
}

fn root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim() == "0")
        .unwrap_or(false)
}

fn proxy_open() -> bool {
    TcpStream::connect_timeout(
        &"127.0.0.1:8088".parse().expect("addr"),
        Duration::from_millis(500),
    )
    .is_ok()
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn service_arguments(args: &ServiceOptions) -> Vec<String> {
    let mut values = vec![
        "gateway".into(),
        "service".into(),
        "--singbox".into(),
        args.singbox.display().to_string(),
        "--tun".into(),
        args.tun.clone(),
    ];
    if args.block_quic {
        values.push("--block-quic".into());
    }
    if let Some(client_ip) = &args.client_ip {
        values.push("--client-ip".into());
        values.push(client_ip.clone());
    }
    if let Some(devices) = &args.devices {
        values.push("--devices".into());
        values.push(devices.display().to_string());
    }
    values
}

pub fn render_plist(program: &Path, args: &ServiceOptions) -> String {
    let mut arg_xml = String::new();
    for value in service_arguments(args) {
        arg_xml.push_str(&format!(
            "        <string>{}</string>\n",
            xml_escape(&value)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{program}</string>
{args}
    </array>
    <key>RunAtLoad</key><false/>
    <key>KeepAlive</key><false/>
    <key>ProcessType</key><string>Interactive</string>
    <key>StandardOutPath</key><string>{log}</string>
    <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
        label = LABEL,
        program = xml_escape(&program.display().to_string()),
        args = arg_xml,
        log = LOG_FILE
    )
}

pub fn service_installed() -> bool {
    Path::new(PLIST_PATH).is_file()
}

pub fn install(program: &Path, args: InstallServiceOptions) -> Result<LaunchdInstallOutcome> {
    if program.as_os_str().is_empty() {
        bail!("gateway host program path is required (inject CLI sidecar executable)");
    }
    if !root() {
        bail!("gateway install-service requires root: sudo proxybot gateway install-service");
    }
    let singbox = match args.singbox {
        Some(path) => path,
        None => std::env::var("PROXYBOT_SINGBOX_BIN")
            .map(PathBuf::from)
            .or_else(|_| {
                [
                    "/tmp/singbox-src/sing-box",
                    "/opt/homebrew/bin/sing-box",
                    "/usr/local/bin/sing-box",
                ]
                .iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
                .ok_or_else(|| anyhow::anyhow!("sing-box not found"))
            })?,
    };
    if !singbox.is_file() {
        bail!("sing-box binary not found: {}", singbox.display());
    }
    let service = ServiceOptions {
        block_quic: args.block_quic,
        singbox,
        tun: args.tun,
        client_ip: args.client_ip,
        devices: args.devices,
    };
    crate::gateway::run::stop().context("stop existing gateway before installing service")?;
    fs::create_dir_all(LOG_DIR)?;
    let path = Path::new(PLIST_PATH);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, render_plist(program, &service))?;
    let _ = Command::new("launchctl")
        .args(["bootout", &format!("system/{LABEL}")])
        .status();
    let status = Command::new("launchctl")
        .args(["bootstrap", "system", PLIST_PATH])
        .status()
        .context("launchctl bootstrap")?;
    if !status.success() {
        bail!("launchctl bootstrap failed");
    }
    let _ = Command::new("launchctl")
        .args(["enable", &format!("system/{LABEL}")])
        .status();
    Ok(LaunchdInstallOutcome {
        label: LABEL,
        plist_path: PLIST_PATH,
        log_file: LOG_FILE,
    })
}

trait UninstallSystem {
    fn stop_gateway(&mut self) -> Result<()>;
    fn service_loaded(&mut self) -> Result<bool>;
    fn bootout(&mut self) -> Result<()>;
    fn plist_exists(&mut self) -> bool;
    fn remove_plist(&mut self) -> Result<()>;
}

struct RealUninstallSystem;

impl UninstallSystem for RealUninstallSystem {
    fn stop_gateway(&mut self) -> Result<()> {
        crate::gateway::run::stop().map(|_| ())
    }

    fn service_loaded(&mut self) -> Result<bool> {
        let output = Command::new("launchctl")
            .args(["print", &format!("system/{LABEL}")])
            .output()
            .context("run launchctl print")?;
        if output.status.success() {
            return Ok(true);
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        // launchd reports "Could not find service ..." for an absent job. Any
        // other failure (permission, launchctl unavailable, etc.) must not be
        // mistaken for "not loaded" and skip bootout/plist handling.
        if stderr.contains("Could not find service") || stderr.contains("service not found") {
            Ok(false)
        } else {
            bail!(
                "launchctl print {LABEL} failed with {}: {}",
                output.status,
                stderr.trim()
            )
        }
    }

    fn bootout(&mut self) -> Result<()> {
        let output = Command::new("launchctl")
            .args(["bootout", &format!("system/{LABEL}")])
            .output()
            .context("run launchctl bootout")?;
        if !output.status.success() {
            bail!(
                "launchctl bootout {LABEL} failed with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    fn plist_exists(&mut self) -> bool {
        Path::new(PLIST_PATH).is_file()
    }

    fn remove_plist(&mut self) -> Result<()> {
        match fs::remove_file(PLIST_PATH) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("remove {PLIST_PATH}")),
        }
    }
}

pub fn uninstall() -> Result<LaunchdUninstallOutcome> {
    if !root() {
        bail!("gateway uninstall-service requires root: sudo proxybot gateway uninstall-service");
    }
    let mut system = RealUninstallSystem;
    uninstall_with(&mut system)
}

fn uninstall_with(system: &mut dyn UninstallSystem) -> Result<LaunchdUninstallOutcome> {
    let mut errors = Vec::new();
    // Independently attempt network recovery, launchd unload, and plist
    // removal. A failure in one step must not hide the others.
    if let Err(error) = system.stop_gateway() {
        errors.push(format!("gateway stop / network recovery: {error:#}"));
    }

    let mut service_not_loaded = false;
    match system.service_loaded() {
        Ok(true) => match system.bootout() {
            Ok(()) => match system.service_loaded() {
                Ok(true) => {
                    errors.push(format!(
                        "launchctl bootout {LABEL}: service is still loaded"
                    ));
                }
                Ok(false) => {}
                Err(error) => {
                    errors.push(format!("verify launchctl bootout {LABEL}: {error:#}"));
                }
            },
            Err(error) => errors.push(format!("launchctl bootout {LABEL}: {error:#}")),
        },
        Ok(false) => service_not_loaded = true,
        Err(error) => errors.push(format!("inspect LaunchDaemon {LABEL}: {error:#}")),
    }

    let plist_already_absent = !system.plist_exists();
    if plist_already_absent {
        // No plist to remove.
    } else {
        match system.remove_plist() {
            Ok(()) => {
                if system.plist_exists() {
                    errors.push(format!("remove {PLIST_PATH}: plist still exists"));
                }
            }
            Err(error) => errors.push(format!("remove {PLIST_PATH}: {error:#}")),
        }
    }

    if errors.is_empty() {
        Ok(LaunchdUninstallOutcome {
            label: LABEL,
            plist_path: PLIST_PATH,
            service_not_loaded,
            plist_already_absent,
        })
    } else {
        bail!(
            "gateway uninstall-service incomplete: {}",
            errors.join("; ")
        )
    }
}

pub fn start_service() -> Result<LaunchdStartOutcome> {
    if !root() {
        bail!("gateway start requires root: sudo proxybot gateway start");
    }
    if !service_installed() {
        bail!("gateway service is not installed; run sudo proxybot gateway install-service");
    }
    if !proxy_open() {
        bail!("ProxyBot is not listening on 127.0.0.1:8088; start `proxybot start` first");
    }
    // Refuse to kick a second instance over a live supervisor.
    if let Some(state) = read_state() {
        if let Some(pid) = state.get("supervisor_pid").and_then(|v| v.as_u64()) {
            let mut ps = Command::new("ps");
            ps.args(["-p", &pid.to_string(), "-o", "pid="]);
            crate::platform::configure_ps_command(&mut ps);
            if ps
                .output()
                .map(|o| o.status.success() && !o.stdout.is_empty())
                .unwrap_or(false)
                && state.get("state").and_then(|v| v.as_str()) == Some("running")
            {
                bail!("gateway already running");
            }
        }
        // A stale state must be cleaned before launchd starts a new instance.
        crate::gateway::run::stop().context("clean stale gateway state before launchd start")?;
    }
    let status = Command::new("launchctl")
        .args(["kickstart", &format!("system/{LABEL}")])
        .status()
        .context("launchctl kickstart")?;
    if !status.success() {
        bail!("launchctl kickstart failed");
    }
    // launchd accepted the request; wait for the supervisor's state file.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        if let Some(state) = read_state() {
            match state.get("state").and_then(|v| v.as_str()) {
                Some("running") => {
                    return Ok(LaunchdStartOutcome {
                        label: LABEL,
                        instance_id: state
                            .get("instance_id")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                    });
                }
                Some("exited") | Some("recovery_failed") => break,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let log = crate::gateway::handoff::redact_handoff_tokens(
        &fs::read_to_string(LOG_FILE).unwrap_or_default(),
    );
    bail!("gateway service did not reach running;\n--- {LOG_FILE} ---\n{log}");
}

fn read_state() -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string("/tmp/proxybot-gateway/state.json").ok()?).ok()
}

pub fn run_service(args: ServiceOptions) -> Result<()> {
    if !root() {
        bail!("gateway service requires root");
    }
    if !proxy_open() {
        bail!("ProxyBot is not listening on 127.0.0.1:8088");
    }
    let instance = format!(
        "{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
        std::process::id()
    );
    crate::gateway::run::supervise(crate::gateway::run::SuperviseOptions {
        instance,
        block_quic: args.block_quic,
        singbox: args.singbox,
        tun: args.tun,
        client_ip: args.client_ip,
        devices: args.devices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use std::collections::VecDeque;

    #[test]
    fn render_plist_uses_injected_host_program_and_preserves_service_args() {
        let program = Path::new("/opt/proxybot/bin/runed-cli-sidecar");
        let args = ServiceOptions {
            block_quic: true,
            singbox: PathBuf::from("/opt/sing-box"),
            tun: "utun9".into(),
            client_ip: Some("192.0.2.10".into()),
            devices: Some(PathBuf::from("/tmp/devices.json")),
        };
        assert_eq!(
            service_arguments(&args),
            vec![
                "gateway",
                "service",
                "--singbox",
                "/opt/sing-box",
                "--tun",
                "utun9",
                "--block-quic",
                "--client-ip",
                "192.0.2.10",
                "--devices",
                "/tmp/devices.json",
            ]
        );
        let plist = render_plist(program, &args);
        assert!(plist.contains("<string>/opt/proxybot/bin/runed-cli-sidecar</string>"));
        assert!(plist.contains("<string>--block-quic</string>"));
        assert!(plist.contains("<string>--singbox</string>"));
        assert!(!plist.contains("proxybot-min"));
        let minimal_args = ServiceOptions {
            block_quic: false,
            singbox: PathBuf::from("/opt/sing-box"),
            tun: "utun6".into(),
            client_ip: None,
            devices: None,
        };
        assert_eq!(
            service_arguments(&minimal_args),
            vec![
                "gateway",
                "service",
                "--singbox",
                "/opt/sing-box",
                "--tun",
                "utun6",
            ]
        );
    }

    #[test]
    fn installed_service_policy_is_parsed_from_rendered_plist_arguments() {
        let args = ServiceOptions {
            block_quic: true,
            singbox: PathBuf::from("/opt/sing-box"),
            tun: "utun9".into(),
            client_ip: Some("192.0.2.10".into()),
            devices: Some(PathBuf::from(
                "/Users/test/profile/rules/gateway-devices.json",
            )),
        };
        let plist = render_plist(Path::new("/opt/proxybot/bin/runed-cli-sidecar"), &args);
        let parsed = policy_from_plist(&plist).expect("rendered plist parses");
        assert!(parsed.block_quic);
        assert_eq!(
            parsed.devices.as_deref(),
            Some(Path::new("/Users/test/profile/rules/gateway-devices.json"))
        );
        assert!(parsed.matches(
            true,
            Some(Path::new("/Users/test/profile/rules/gateway-devices.json"))
        ));
        assert!(!parsed.matches(
            false,
            Some(Path::new("/Users/test/profile/rules/gateway-devices.json"))
        ));
        assert!(!parsed.matches(true, None));
        assert!(!parsed.matches(true, Some(Path::new("/tmp/other.json"))));

        let default_args = ServiceOptions {
            block_quic: false,
            singbox: PathBuf::from("/opt/sing-box"),
            tun: "utun6".into(),
            client_ip: None,
            devices: None,
        };
        let default_plist = render_plist(
            Path::new("/opt/proxybot/bin/runed-cli-sidecar"),
            &default_args,
        );
        let parsed = policy_from_plist(&default_plist).expect("default plist parses");
        assert!(!parsed.block_quic);
        assert_eq!(parsed.devices, None);
        assert!(parsed.matches(false, None));
        assert!(!parsed.matches(true, None));

        // A plist for another command (or an unparseable array) never claims a
        // policy.
        assert!(policy_from_plist("<plist><dict><key>ProgramArguments</key><array><string>other</string></array></dict></plist>").is_none());
        assert!(policy_from_plist("not a plist").is_none());
    }

    #[test]
    fn install_rejects_missing_host_program_injection() {
        let err = install(
            Path::new(""),
            InstallServiceOptions {
                tun: "utun6".into(),
                ..InstallServiceOptions::default()
            },
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("gateway host program path is required"),
            "unexpected error: {err:#}"
        );
    }

    struct FakeUninstallSystem {
        stop_results: VecDeque<Result<(), String>>,
        loaded: bool,
        service_loaded_error: Option<String>,
        bootout_results: VecDeque<Result<(), String>>,
        bootout_clears_loaded: bool,
        plist: bool,
        remove_results: VecDeque<Result<(), String>>,
        calls: Vec<&'static str>,
    }

    impl FakeUninstallSystem {
        fn new() -> Self {
            Self {
                stop_results: VecDeque::new(),
                loaded: false,
                service_loaded_error: None,
                bootout_results: VecDeque::new(),
                bootout_clears_loaded: true,
                plist: false,
                remove_results: VecDeque::new(),
                calls: Vec::new(),
            }
        }
    }

    fn next_result(queue: &mut VecDeque<Result<(), String>>) -> Result<(), String> {
        queue.pop_front().unwrap_or(Ok(()))
    }

    impl UninstallSystem for FakeUninstallSystem {
        fn stop_gateway(&mut self) -> Result<()> {
            self.calls.push("stop");
            next_result(&mut self.stop_results).map_err(|error| anyhow!("{error}"))
        }

        fn service_loaded(&mut self) -> Result<bool> {
            self.calls.push("print");
            if let Some(error) = self.service_loaded_error.take() {
                return Err(anyhow!("{error}"));
            }
            Ok(self.loaded)
        }

        fn bootout(&mut self) -> Result<()> {
            self.calls.push("bootout");
            match next_result(&mut self.bootout_results) {
                Ok(()) => {
                    if self.bootout_clears_loaded {
                        self.loaded = false;
                    }
                    Ok(())
                }
                Err(error) => Err(anyhow!("{error}")),
            }
        }

        fn plist_exists(&mut self) -> bool {
            self.plist
        }

        fn remove_plist(&mut self) -> Result<()> {
            self.calls.push("remove-plist");
            match next_result(&mut self.remove_results) {
                Ok(()) => {
                    self.plist = false;
                    Ok(())
                }
                Err(error) => Err(anyhow!("{error}")),
            }
        }
    }

    #[test]
    fn uninstall_reports_bootout_failure_and_continues_plist_removal() {
        let mut fake = FakeUninstallSystem::new();
        fake.loaded = true;
        fake.plist = true;
        fake.bootout_results.push_back(Err("bootout denied".into()));

        let error = uninstall_with(&mut fake).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("bootout denied"));
        assert!(fake.calls.contains(&"remove-plist"));
        assert!(!fake.plist);
        assert!(fake.loaded, "failed bootout remains visible");

        uninstall_with(&mut fake).unwrap();
        assert!(!fake.loaded);
        assert!(!fake.plist);
    }

    #[test]
    fn uninstall_reports_plist_failure_and_retry_succeeds() {
        let mut fake = FakeUninstallSystem::new();
        fake.plist = true;
        fake.remove_results
            .push_back(Err("permission denied".into()));

        let error = uninstall_with(&mut fake).unwrap_err();
        assert!(format!("{error:#}").contains("permission denied"));
        assert!(fake.plist);
        assert!(fake.calls.contains(&"remove-plist"));

        uninstall_with(&mut fake).unwrap();
        assert!(!fake.plist);
    }

    #[test]
    fn uninstall_after_crash_keeps_cleanup_and_retries() {
        let mut fake = FakeUninstallSystem::new();
        fake.loaded = true;
        fake.plist = true;
        fake.stop_results.push_back(Err(
            "gateway stop failed: recovery_failed; retry stop".into()
        ));

        let error = uninstall_with(&mut fake).unwrap_err();
        assert!(format!("{error:#}").contains("recovery_failed"));
        assert!(fake.calls.contains(&"stop"));
        assert!(fake.calls.contains(&"bootout"));
        assert!(fake.calls.contains(&"remove-plist"));
        assert!(!fake.loaded);
        assert!(!fake.plist);

        uninstall_with(&mut fake).unwrap();
        assert_eq!(fake.calls.iter().filter(|call| **call == "stop").count(), 2);
    }

    #[test]
    fn uninstall_reports_service_still_loaded_after_bootout() {
        let mut fake = FakeUninstallSystem::new();
        fake.loaded = true;
        fake.bootout_clears_loaded = false;
        fake.plist = true;

        let error = uninstall_with(&mut fake).unwrap_err();
        assert!(format!("{error:#}").contains("service is still loaded"));
        assert!(fake.calls.contains(&"remove-plist"));
        assert!(!fake.plist);
    }

    #[test]
    fn uninstall_is_idempotent_when_service_is_not_installed() {
        let mut fake = FakeUninstallSystem::new();
        uninstall_with(&mut fake).unwrap();
        assert_eq!(fake.calls, vec!["stop", "print"]);
        uninstall_with(&mut fake).unwrap();
        assert_eq!(
            fake.calls.iter().filter(|call| **call == "bootout").count(),
            0
        );
        assert_eq!(
            fake.calls
                .iter()
                .filter(|call| **call == "remove-plist")
                .count(),
            0
        );
    }

    #[test]
    fn uninstall_reports_service_inspection_failure_and_still_removes_plist() {
        let mut fake = FakeUninstallSystem::new();
        fake.service_loaded_error = Some("launchctl print failed: operation not permitted".into());
        fake.plist = true;

        let error = uninstall_with(&mut fake).unwrap_err();
        assert!(format!("{error:#}").contains("operation not permitted"));
        assert!(fake.calls.contains(&"remove-plist"));
        assert!(!fake.plist);
    }
}
