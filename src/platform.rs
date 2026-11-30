//! What differs between macOS, Linux and Windows: the folder nanosub keeps its files in,
//! showing a file in the file manager, the Trash, child process groups, positioned reads, and
//! the connection between nanosub processes (single instance and `nsub`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// The folder for settings, key bindings, snippets, the session, the socket and plugins.
/// macOS: `~/Library/Application Support/nanosub`. Linux: `$XDG_CONFIG_HOME/nanosub` when that
/// is an absolute path, else `~/.config/nanosub`. Windows: `%APPDATA%\nanosub` (`base` is
/// `APPDATA` there and `HOME` elsewhere).
pub fn app_dir_for(base: &Path, xdg_config_home: Option<OsString>) -> PathBuf {
    if cfg!(target_os = "macos") {
        return base.join("Library/Application Support/nanosub");
    }
    if cfg!(windows) {
        return base.join("nanosub");
    }
    match xdg_config_home.map(PathBuf::from).filter(|dir| dir.is_absolute()) {
        Some(dir) => dir.join("nanosub"),
        None => base.join(".config/nanosub"),
    }
}

/// `app_dir_for` with this user's `HOME` (or `APPDATA` on Windows) and `XDG_CONFIG_HOME`;
/// None when that variable is not set.
pub fn app_dir() -> Option<PathBuf> {
    let base = std::env::var_os(if cfg!(windows) { "APPDATA" } else { "HOME" })?;
    Some(app_dir_for(Path::new(&base), std::env::var_os("XDG_CONFIG_HOME")))
}

/// Shows `path` selected in the file manager, without waiting for it: Finder on macOS,
/// Explorer on Windows, and on Linux the file manager's `org.freedesktop.FileManager1.ShowItems`
/// over D-Bus, else its folder through `xdg-open`.
pub fn reveal(path: &Path) {
    let path = path.to_path_buf();
    std::thread::spawn(move || reveal_now(&path));
}

#[cfg(target_os = "macos")]
fn reveal_now(path: &Path) {
    Command::new("/usr/bin/open").arg("-R").arg(path).status().ok();
}

#[cfg(windows)]
fn reveal_now(path: &Path) {
    use std::os::windows::process::CommandExt as _;
    // `/select,"C:\a b\c"` must reach Explorer as one argument with the quotes where they are,
    // which std's own quoting would not do. Explorer's exit status means nothing.
    let mut raw = OsString::from("/select,\"");
    raw.push(path.as_os_str());
    raw.push("\"");
    Command::new("explorer").raw_arg(raw).status().ok();
}

#[cfg(all(unix, not(target_os = "macos")))]
fn reveal_now(path: &Path) {
    let shown = Command::new("dbus-send")
        .args(["--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "--type=method_call"])
        .args(["/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
        .arg(format!("array:string:{}", file_url(path)))
        .arg("string:")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !shown {
        let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        Command::new("xdg-open").arg(folder).status().ok();
    }
}

/// A `file://` URL for an absolute path, with every byte outside the unreserved set and `/`
/// percent-encoded. Linux's Reveal uses it.
#[cfg(unix)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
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

/// The command that moves `path` to the Trash, and its name for error messages: macOS's
/// `trash` (macOS 15 and later), so Finder's Put Back can restore it; `gio trash` on Linux;
/// on Windows, PowerShell sending it to the Recycle Bin. `path` must be absolute, so that it
/// cannot be read as an option.
pub fn trash_command(path: &Path) -> (Command, &'static str) {
    if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/trash");
        command.arg(path);
        (command, "/usr/bin/trash (needs macOS 15 or later)")
    } else if cfg!(windows) {
        // The path goes in through the environment, so nothing in it is read as PowerShell.
        let script = "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName Microsoft.VisualBasic; \
            $p = $env:NANOSUB_TRASH_PATH; \
            if (Test-Path -LiteralPath $p -PathType Container) { \
              [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($p, 'OnlyErrorDialogs', 'SendToRecycleBin') \
            } else { \
              [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($p, 'OnlyErrorDialogs', 'SendToRecycleBin') \
            }";
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]).env("NANOSUB_TRASH_PATH", path);
        hide_window(&mut command);
        (command, "PowerShell (Recycle Bin)")
    } else {
        let mut command = Command::new("gio");
        command.arg("trash").arg(path);
        (command, "gio trash (from GLib)")
    }
}

/// Runs a shell command line: `/bin/sh -c` on macOS and Linux, `cmd /C` on Windows.
pub fn shell_command(line: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let mut command = Command::new("cmd");
        // cmd parses the rest of its command line itself; std's quoting would get in the way.
        command.arg("/C").raw_arg(line);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(line);
        command
    }
}

/// On Windows, keeps a console program started from the GUI from opening a console window.
pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Starts the command as the leader of a new process group, so that `kill_group` reaches the
/// programs it starts as well. On Windows it also opens no console window.
pub fn new_process_group(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

/// Kills a process started with `new_process_group` and every program it started: the whole
/// process group on Unix, the process tree (`taskkill /T`) on Windows. Falls back to killing
/// the process alone.
pub fn kill_group(child: &mut Child) {
    if !kill_tree(child.id()) {
        let _ = child.kill();
    }
}

/// Kills the process group led by process `id` (Unix) or the process tree under it (Windows).
/// Whether that worked.
pub fn kill_tree(id: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: killpg only sends a signal; the group id is the leader's pid (new_process_group).
        unsafe { libc::killpg(id as libc::pid_t, libc::SIGKILL) == 0 }
    }
    #[cfg(windows)]
    {
        let mut taskkill = Command::new("taskkill");
        taskkill.args(["/T", "/F", "/PID", &id.to_string()]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        hide_window(&mut taskkill);
        taskkill.status().is_ok_and(|status| status.success())
    }
}

/// Whether process `id` still exists (used by tests and self-tests).
#[allow(dead_code)]
pub fn process_alive(id: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only checks whether the process exists.
        unsafe { libc::kill(id as libc::pid_t, 0) == 0 }
    }
    #[cfg(windows)]
    {
        let mut tasklist = Command::new("tasklist");
        tasklist.args(["/NH", "/FI", &format!("PID eq {id}")]);
        hide_window(&mut tasklist);
        tasklist.output().is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(&format!(" {id} ")))
    }
}

/// Starts the command detached from this terminal or console, so that it outlives it.
pub fn detach(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
}

/// Windows: nanosub is a GUI program, so it gets no console of its own (no black window
/// behind it when opened from Explorer). Started from a console, it borrows that one, so
/// `--help`, `--version` and `nsub` messages still print there. Output redirected to a
/// file or pipe already has its handles and is left alone. Elsewhere this does nothing.
pub fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // Fails when there is no parent console (opened from Explorer); nothing to do then.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// A relative path with `/` between its parts on every platform: project patterns are
/// written with `/`, and palette labels read the same everywhere (typing `src/a` finds
/// `src\a.rs` on Windows too). On Unix a backslash is part of a name and is kept.
pub fn slashed(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() }
}

/// Fills `buffer` from `file` at byte `offset`, without moving a shared cursor on Unix.
pub fn read_exact_at(file: &std::fs::File, buffer: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
    }
    #[cfg(windows)]
    {
        // seek_read may return less than asked for; it moves the file cursor, which nothing
        // here relies on.
        let mut done = 0;
        while done < buffer.len() {
            match std::os::windows::fs::FileExt::seek_read(file, &mut buffer[done..], offset + done as u64) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(read) => done += read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// The connection between nanosub processes: a Unix socket in the app folder, or on Windows a
/// TCP connection to 127.0.0.1 whose port and a secret token are in a file in the app folder
/// (which only this user can read), so that another user on the machine cannot send requests.
pub mod ipc {
    use std::io::BufRead;
    #[cfg(windows)]
    use std::io::Write;
    use std::path::Path;

    #[cfg(unix)]
    pub type Stream = std::os::unix::net::UnixStream;
    #[cfg(windows)]
    pub type Stream = std::net::TcpStream;

    #[cfg(unix)]
    pub struct Listener(std::os::unix::net::UnixListener);
    #[cfg(windows)]
    pub struct Listener {
        listener: std::net::TcpListener,
        token: String,
    }

    #[cfg(unix)]
    pub fn connect(path: &Path) -> Option<Stream> {
        Stream::connect(path).ok()
    }

    #[cfg(windows)]
    pub fn connect(path: &Path) -> Option<Stream> {
        let text = std::fs::read_to_string(path).ok()?;
        let (port, token) = text.trim().split_once(' ')?;
        let mut stream = Stream::connect(("127.0.0.1", port.parse::<u16>().ok()?)).ok()?;
        writeln!(stream, "{token}").ok()?;
        Some(stream)
    }

    /// Listens at `path`, replacing what a crashed run left there.
    #[cfg(unix)]
    pub fn bind(path: &Path) -> Option<Listener> {
        let _ = std::fs::remove_file(path);
        std::os::unix::net::UnixListener::bind(path).ok().map(Listener)
    }

    #[cfg(windows)]
    pub fn bind(path: &Path) -> Option<Listener> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let token = new_token();
        let port = listener.local_addr().ok()?.port();
        std::fs::write(path, format!("{port} {token}\n")).ok()?;
        Some(Listener { listener, token })
    }

    impl Listener {
        /// The next connection that may talk to this nanosub, with a reader positioned after
        /// the token on Windows. Blocks; None when the listener fails.
        pub fn accept(&self) -> Option<Stream> {
            loop {
                #[cfg(unix)]
                {
                    return self.0.accept().ok().map(|(stream, _)| stream);
                }
                #[cfg(windows)]
                {
                    let (stream, _) = self.listener.accept().ok()?;
                    if self.admits(&stream) {
                        return Some(stream);
                    }
                }
            }
        }

        #[cfg(windows)]
        fn admits(&self, stream: &Stream) -> bool {
            use std::io::Read as _;
            // Read the token byte by byte, so nothing after it is taken from the stream.
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            let mut reader = stream;
            while line.len() <= 64 {
                match reader.read(&mut byte) {
                    Ok(1) if byte[0] == b'\n' => break,
                    Ok(1) => line.push(byte[0]),
                    _ => return false,
                }
            }
            let _ = stream.set_read_timeout(None);
            line.strip_suffix(b"\r").unwrap_or(&line) == self.token.as_bytes()
        }
    }

    /// 32 hex digits from the system's random hasher seeds (std has no random API).
    #[cfg(windows)]
    fn new_token() -> String {
        use std::hash::{BuildHasher, Hasher};
        (0..2)
            .map(|_| {
                let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
                hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_nanos()));
                format!("{:016x}", hasher.finish())
            })
            .collect()
    }

    /// Reads the first line of a request (after the token on Windows).
    pub fn read_line(stream: &Stream) -> Option<String> {
        let mut line = String::new();
        std::io::BufReader::new(stream.try_clone().ok()?).read_line(&mut line).ok()?;
        Some(line)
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
        } else if cfg!(windows) {
            assert_eq!(app_dir_for(Path::new(r"C:\Users\u\AppData\Roaming"), None), PathBuf::from(r"C:\Users\u\AppData\Roaming\nanosub"));
        } else {
            assert_eq!(app_dir_for(home, None), PathBuf::from("/home/u/.config/nanosub"));
            assert_eq!(app_dir_for(home, Some("/x/conf".into())), PathBuf::from("/x/conf/nanosub"));
            assert_eq!(app_dir_for(home, Some("rel".into())), PathBuf::from("/home/u/.config/nanosub"), "a relative XDG path is ignored");
        }
    }

    #[cfg(unix)]
    #[test]
    fn file_urls_are_percent_encoded() {
        assert_eq!(file_url(Path::new("/a b/c#d/名.txt")), "file:///a%20b/c%23d/%E5%90%8D.txt");
    }

    #[test]
    fn a_connection_reaches_the_listener_with_its_request() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("nanosub-ipc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.sock");
        let listener = ipc::bind(&path).unwrap();
        let client = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut stream = ipc::connect(&path).unwrap();
                writeln!(stream, "hello").unwrap();
            }
        });
        let stream = listener.accept().unwrap();
        assert_eq!(ipc::read_line(&stream).as_deref(), Some("hello\n"));
        client.join().unwrap();
        std::fs::remove_dir_all(dir).ok();
    }
}
