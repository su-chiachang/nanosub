//! What differs between macOS and Linux: the folder nanosub keeps its files in, showing a
//! file in the file manager, and moving a file to the Trash.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The folder for settings, key bindings, snippets, the session, the socket and plugins,
/// for this home folder and `XDG_CONFIG_HOME`. macOS: `~/Library/Application Support/nanosub`.
/// Linux: `$XDG_CONFIG_HOME/nanosub` when that is an absolute path, else `~/.config/nanosub`.
pub fn app_dir_for(home: &Path, xdg_config_home: Option<OsString>) -> PathBuf {
    if cfg!(target_os = "macos") {
        let _ = xdg_config_home;
        return home.join("Library/Application Support/nanosub");
    }
    match xdg_config_home.map(PathBuf::from).filter(|dir| dir.is_absolute()) {
        Some(dir) => dir.join("nanosub"),
        None => home.join(".config/nanosub"),
    }
}

/// `app_dir_for` with this user's `HOME` and `XDG_CONFIG_HOME`; None without a home folder.
pub fn app_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(app_dir_for(Path::new(&home), std::env::var_os("XDG_CONFIG_HOME")))
}

/// Shows `path` selected in the file manager: Finder on macOS; on Linux the file manager's
/// `org.freedesktop.FileManager1.ShowItems` over D-Bus, else its folder through `xdg-open`.
/// Does not wait for it.
pub fn reveal(path: &Path) {
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        if cfg!(target_os = "macos") {
            std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).status().ok();
            return;
        }
        let shown = std::process::Command::new("dbus-send")
            .args(["--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "--type=method_call"])
            .args(["/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
            .arg(format!("array:string:{}", file_url(&path)))
            .arg("string:")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !shown {
            let folder = if path.is_dir() { path.as_path() } else { path.parent().unwrap_or(&path) };
            std::process::Command::new("xdg-open").arg(folder).status().ok();
        }
    });
}

/// A `file://` URL for an absolute path, with every byte outside the unreserved set and `/`
/// percent-encoded.
pub fn file_url(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut url = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => url.push(*byte as char),
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

/// The command that moves `path` to the Trash: macOS's `trash` (macOS 15 and later), so
/// Finder's Put Back can restore it, or `gio trash` on Linux. `path` must be absolute, so
/// that it cannot be read as an option.
pub fn trash_command(path: &Path) -> (std::process::Command, &'static str) {
    if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("/usr/bin/trash");
        command.arg(path);
        (command, "/usr/bin/trash (needs macOS 15 or later)")
    } else {
        let mut command = std::process::Command::new("gio");
        command.arg("trash").arg(path);
        (command, "gio trash (from GLib)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_folder_follows_the_platform() {
        let home = Path::new("/home/u");
        if cfg!(target_os = "macos") {
            assert_eq!(app_dir_for(home, None), PathBuf::from("/home/u/Library/Application Support/nanosub"));
            assert_eq!(app_dir_for(home, Some("/x".into())), PathBuf::from("/home/u/Library/Application Support/nanosub"));
        } else {
            assert_eq!(app_dir_for(home, None), PathBuf::from("/home/u/.config/nanosub"));
            assert_eq!(app_dir_for(home, Some("/x/conf".into())), PathBuf::from("/x/conf/nanosub"));
            assert_eq!(app_dir_for(home, Some("rel".into())), PathBuf::from("/home/u/.config/nanosub"), "a relative XDG path is ignored");
        }
    }

    #[test]
    fn file_urls_are_percent_encoded() {
        assert_eq!(file_url(Path::new("/a b/c#d/名.txt")), "file:///a%20b/c%23d/%E5%90%8D.txt");
    }
}
