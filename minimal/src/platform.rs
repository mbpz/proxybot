use std::ffi::OsStr;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};

/// `ps` formats start timestamps using the caller's locale and timezone. Use
/// one canonical environment for both process identity capture and checks.
pub(crate) fn configure_ps_command(command: &mut std::process::Command) {
    command
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("LC_TIME", "C")
        .env("TZ", "UTC");
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PROXYBOT_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let user_profile = std::env::var_os("USERPROFILE");
    let home = std::env::var_os("HOME");
    data_dir_for(
        std::env::consts::OS,
        local_app_data.as_deref(),
        user_profile.as_deref(),
        home.as_deref(),
    )
}

fn data_dir_for(
    platform: &str,
    local_app_data: Option<&OsStr>,
    user_profile: Option<&OsStr>,
    home: Option<&OsStr>,
) -> PathBuf {
    match platform {
        "windows" => local_app_data
            .map(PathBuf::from)
            .or_else(|| user_profile.map(|profile| PathBuf::from(profile).join("AppData/Local")))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ProxyBot"),
        "macos" => home
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/ProxyBot"),
        _ => PathBuf::from("."),
    }
}

pub fn passthrough_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rules").join("passthrough.txt")
}

pub fn lan_ip() -> String {
    // UDP connect chooses the active route without sending a packet.
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("192.0.2.1:9")?;
            socket.local_addr()
        })
        .map(|addr| addr.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}

pub fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .status();
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn lan_ip_is_ipv4() {
        let ip = super::lan_ip();
        assert!(ip.parse::<std::net::Ipv4Addr>().is_ok());
    }

    #[test]
    fn runtime_data_dirs_and_passthrough_paths_are_platform_specific() {
        let home = std::ffi::OsStr::new("/Users/tester");
        let mac = super::data_dir_for("macos", None, None, Some(home));
        assert_eq!(
            mac,
            std::path::PathBuf::from("/Users/tester/Library/Application Support/ProxyBot")
        );
        assert_eq!(
            super::passthrough_path(&mac),
            std::path::PathBuf::from(
                "/Users/tester/Library/Application Support/ProxyBot/rules/passthrough.txt"
            )
        );

        let local = std::ffi::OsStr::new(r"C:\Users\tester\AppData\Local");
        let windows = super::data_dir_for("windows", Some(local), None, Some(home));
        let windows_text = windows.to_string_lossy();
        assert!(windows_text.contains("AppData"));
        assert!(windows_text.ends_with("ProxyBot"));
        let windows_passthrough = super::passthrough_path(&windows);
        let windows_passthrough_text = windows_passthrough.to_string_lossy();
        assert!(windows_passthrough_text.contains("rules"));
        assert!(windows_passthrough_text.ends_with("passthrough.txt"));
        assert!(!windows_passthrough_text.contains("Library/Application Support"));

        let custom = Path::new("/custom/data");
        assert_eq!(
            super::passthrough_path(custom),
            std::path::PathBuf::from("/custom/data/rules/passthrough.txt")
        );
    }
}
