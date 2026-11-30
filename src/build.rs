//! Build systems, as in Sublime Text: a command run in the project folder whose output is
//! shown in a panel, with `file:line:column` errors that can be jumped to.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildSystem {
    pub name: String,
    /// The command: a program and its arguments, or (when `shell`) one string for `sh -c`.
    pub command: Vec<String>,
    pub shell: bool,
    /// Folder to run in; variables allowed. The project folder when absent.
    pub working_dir: Option<String>,
    /// A regular expression with groups: 1 file, 2 line, 3 column (optional).
    pub file_regex: Option<String>,
}

/// Build systems from a `.nanosub-project` value: `build_systems` is an array of objects with
/// `name`, `cmd` (array) or `shell_cmd` (string), `working_dir` and `file_regex`.
pub fn from_project_json(value: &serde_json::Value) -> Vec<BuildSystem> {
    let Some(items) = value["build_systems"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item["name"].as_str()?.to_owned();
            let (command, shell) = if let Some(shell_cmd) = item["shell_cmd"].as_str() {
                (vec![shell_cmd.to_owned()], true)
            } else {
                let parts: Vec<String> = item["cmd"]
                    .as_array()?
                    .iter()
                    .filter_map(|part| part.as_str().map(str::to_owned))
                    .collect();
                (parts, false)
            };
            if command.is_empty() || command[0].is_empty() {
                return None;
            }
            Some(BuildSystem {
                name,
                command,
                shell,
                working_dir: item["working_dir"].as_str().map(str::to_owned),
                file_regex: item["file_regex"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

fn system(name: &str, command: &[&str], file_regex: Option<&str>) -> BuildSystem {
    BuildSystem {
        name: name.to_owned(),
        command: command.iter().map(|part| (*part).to_owned()).collect(),
        shell: false,
        working_dir: None,
        file_regex: file_regex.map(str::to_owned),
    }
}

/// What can be built in `root` without a project file, judged by the files there.
pub fn defaults(root: &Path) -> Vec<BuildSystem> {
    let mut systems = Vec::new();
    let has = |name: &str| root.join(name).is_file();
    // rustc prints `  --> src/main.rs:4:5` under each message.
    let cargo = r"^\s*--> (.+?):(\d+):(\d+)";
    // gcc, clang, make and many others print `file:line:column: message`.
    let colon = r"^(?:\.\./)?([^\s:][^:]*):(\d+):(?:(\d+):)? ";
    if has("Cargo.toml") {
        systems.push(system("Cargo build", &["cargo", "build"], Some(cargo)));
        systems.push(system("Cargo test", &["cargo", "test"], Some(cargo)));
        systems.push(system("Cargo build (release)", &["cargo", "build", "--release"], Some(cargo)));
    }
    if has("Makefile") || has("makefile") || has("GNUmakefile") {
        systems.push(system("Make", &["make"], Some(colon)));
    }
    if has("go.mod") {
        systems.push(system("Go build", &["go", "build", "./..."], Some(colon)));
        systems.push(system("Go test", &["go", "test", "./..."], Some(colon)));
    }
    if has("package.json") {
        systems.push(system("npm run build", &["npm", "run", "build"], Some(colon)));
    }
    systems
}

pub struct Context<'a> {
    /// The active file, if it has a path.
    pub file: Option<&'a Path>,
    /// The project folder.
    pub project: &'a Path,
}

/// Replaces `$file`, `$file_path`, `$file_name`, `$file_base_name`, `$file_extension`,
/// `$folder`, `$project` and `$project_path`; `\$` stays a literal dollar sign. Unknown
/// variables are left as written.
pub fn expand(text: &str, context: &Context) -> String {
    let file_text = |part: &dyn Fn(&Path) -> Option<String>| {
        context.file.and_then(part).unwrap_or_default()
    };
    let project = context.project.to_string_lossy().into_owned();
    let values: [(&str, String); 8] = [
        // Longer names first so `$file_path` is not read as `$file` followed by `_path`.
        ("$file_base_name", file_text(&|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))),
        ("$file_extension", file_text(&|p| p.extension().map(|s| s.to_string_lossy().into_owned()))),
        ("$file_name", file_text(&|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))),
        ("$file_path", file_text(&|p| p.parent().map(|s| s.to_string_lossy().into_owned()))),
        ("$file", file_text(&|p| Some(p.to_string_lossy().into_owned()))),
        ("$project_path", project.clone()),
        ("$project", project.clone()),
        ("$folder", project),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'scan: while let Some(position) = rest.find(['$', '\\']) {
        out.push_str(&rest[..position]);
        rest = &rest[position..];
        if let Some(escaped) = rest.strip_prefix("\\$") {
            out.push('$');
            rest = escaped;
            continue;
        }
        for (name, value) in &values {
            if let Some(after) = rest.strip_prefix(name) {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        let width = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..width]);
        rest = &rest[width..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorLocation {
    pub file: PathBuf,
    pub line: u32,
    pub column: Option<u32>,
}

/// Reads a location from an output line. A relative file is taken relative to `base`.
pub fn parse_error(regex: &regex::Regex, line: &str, base: &Path) -> Option<ErrorLocation> {
    let captures = regex.captures(line)?;
    let file = PathBuf::from(captures.get(1)?.as_str());
    let line = captures.get(2)?.as_str().parse::<u32>().ok().filter(|line| *line > 0)?;
    let column = captures.get(3).and_then(|group| group.as_str().parse::<u32>().ok());
    Some(ErrorLocation {
        file: if file.is_absolute() { file } else { base.join(file) },
        line,
        column,
    })
}

/// What a running build reports.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// A line of output (standard output and standard error are interleaved as they arrive).
    Line(String),
    /// The command ended; the text says how, for example `[Finished in 1.2 s, exit code 0]`.
    Done(String),
}

pub struct Running {
    pub events: Receiver<Event>,
    child: Arc<Mutex<Option<Child>>>,
    cancelled: Arc<AtomicBool>,
}

impl Running {
    /// Stops the command and every program it started: the command runs in its own process
    /// group, and the whole group is killed. Killing only the shell would leave a program it
    /// started holding the output pipes, and the build would not end until that program did.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().ok().as_mut().and_then(|guard| guard.as_mut()) {
            crate::platform::kill_group(child);
        }
    }
}

fn pump(stream: impl Read + Send + 'static, events: Sender<Event>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buffer = Vec::new();
        while reader.read_until(b'\n', &mut buffer).is_ok_and(|read| read > 0) {
            let text = String::from_utf8_lossy(&buffer);
            let _ = events.send(Event::Line(text.trim_end_matches(['\r', '\n']).to_owned()));
            buffer.clear();
        }
    })
}

/// Runs `command` in `dir` on background threads. With `shell` the single string is run by
/// `/bin/sh -c` (`cmd /C` on Windows); otherwise it is a program and its arguments.
pub fn spawn(command: &[String], shell: bool, dir: &Path) -> Running {
    let (sender, events) = channel();
    let child = Arc::new(Mutex::new(None));
    let cancelled = Arc::new(AtomicBool::new(false));
    let running = Running { events, child: child.clone(), cancelled: cancelled.clone() };
    let mut process = if shell {
        crate::platform::shell_command(command.first().map_or("", String::as_str))
    } else {
        let mut process = Command::new(command.first().map_or("", String::as_str));
        process.args(command.iter().skip(1));
        process
    };
    process.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own process group, so that cancel reaches the programs it starts.
    crate::platform::new_process_group(&mut process);
    let started = Instant::now();
    match process.spawn() {
        Err(error) => {
            let _ = sender.send(Event::Line(format!("Could not run {}: {error}", command.first().map_or("", String::as_str))));
            let _ = sender.send(Event::Done("[Could not start]".to_owned()));
        }
        Ok(mut spawned) => {
            let readers: Vec<_> = [
                spawned.stdout.take().map(|out| pump(out, sender.clone())),
                spawned.stderr.take().map(|err| pump(err, sender.clone())),
            ]
            .into_iter()
            .flatten()
            .collect();
            if let Ok(mut guard) = child.lock() {
                *guard = Some(spawned);
            }
            std::thread::spawn(move || {
                let status = loop {
                    let waited = child.lock().ok().and_then(|mut guard| guard.as_mut().map(Child::try_wait));
                    match waited {
                        Some(Ok(Some(status))) => break Some(status),
                        Some(Ok(None)) => std::thread::sleep(Duration::from_millis(10)),
                        _ => break None,
                    }
                };
                for reader in readers {
                    let _ = reader.join();
                }
                let seconds = started.elapsed().as_secs_f32();
                let text = if cancelled.load(Ordering::SeqCst) {
                    format!("[Cancelled after {seconds:.1} s]")
                } else {
                    match status.and_then(|status| status.code()) {
                        Some(code) => format!("[Finished in {seconds:.1} s, exit code {code}]"),
                        None => format!("[Ended in {seconds:.1} s without an exit code]"),
                    }
                };
                let _ = sender.send(Event::Done(text));
            });
        }
    }
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context<'a>(file: Option<&'a Path>, project: &'a Path) -> Context<'a> {
        Context { file, project }
    }

    #[core::prelude::v1::test]
    fn project_build_systems_are_read() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"build_systems": [
                {"name": "make all", "cmd": ["make", "all"], "file_regex": "^(.+):(\\d+)"},
                {"name": "script", "shell_cmd": "echo hi && ls", "working_dir": "$project/sub"},
                {"name": "no command"},
                {"cmd": ["x"]},
                {"name": "empty", "cmd": []}
            ]}"#,
        )
        .unwrap();
        let systems = from_project_json(&value);
        assert_eq!(systems.len(), 2);
        assert_eq!(systems[0].command, vec!["make", "all"]);
        assert!(!systems[0].shell && systems[0].file_regex.is_some());
        assert!(systems[1].shell);
        assert_eq!(systems[1].working_dir.as_deref(), Some("$project/sub"));
        assert!(from_project_json(&serde_json::json!({})).is_empty());
    }

    #[core::prelude::v1::test]
    fn variables_are_expanded() {
        let file = Path::new("/work/proj/src/main.rs");
        let project = Path::new("/work/proj");
        let expanded = expand("cc $file -o $file_path/$file_base_name.$file_extension in $project_path ($file_name) \\$HOME $unknown", &context(Some(file), project));
        assert_eq!(
            expanded,
            "cc /work/proj/src/main.rs -o /work/proj/src/main.rs in /work/proj (main.rs) $HOME $unknown"
        );
        assert_eq!(expand("$folder", &context(None, project)), "/work/proj");
        assert_eq!(expand("[$file]", &context(None, project)), "[]");
        assert_eq!(expand("100% 中文 $", &context(None, project)), "100% 中文 $");
    }

    #[core::prelude::v1::test]
    fn defaults_follow_the_files_in_the_folder() {
        let root = std::env::temp_dir().join(format!("nanosub-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert!(defaults(&root).is_empty());
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join("Makefile"), "").unwrap();
        let names: Vec<String> = defaults(&root).into_iter().map(|system| system.name).collect();
        assert_eq!(names, vec!["Cargo build", "Cargo test", "Cargo build (release)", "Make"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn compiler_messages_give_locations() {
        let base = Path::new("/work/proj");
        let cargo = regex::Regex::new(&defaults_regex("Cargo build")).unwrap();
        let found = parse_error(&cargo, "   --> src/main.rs:12:5", base).unwrap();
        assert_eq!(found, ErrorLocation { file: base.join("src/main.rs"), line: 12, column: Some(5) });
        assert!(parse_error(&cargo, "error[E0425]: cannot find value", base).is_none());

        let colon = regex::Regex::new(&defaults_regex("Make")).unwrap();
        let found = parse_error(&colon, "src/a.c:7:3: error: expected ';'", base).unwrap();
        assert_eq!((found.file, found.line, found.column), (base.join("src/a.c"), 7, Some(3)));
        let found = parse_error(&colon, "/abs/b.c:9: warning: unused", base).unwrap();
        assert_eq!((found.file, found.line, found.column), (PathBuf::from("/abs/b.c"), 9, None));
        assert!(parse_error(&colon, "make: *** [all] Error 1", base).is_none());
        assert!(parse_error(&colon, "a.c:0: not a line", base).is_none());
    }

    fn collect(running: &Running) -> (Vec<String>, String) {
        let mut lines = Vec::new();
        loop {
            match running.events.recv_timeout(Duration::from_secs(10)).expect("the build ended") {
                Event::Line(line) => lines.push(line),
                Event::Done(text) => return (lines, text),
            }
        }
    }

    #[cfg(unix)]
    #[core::prelude::v1::test]
    fn output_and_exit_code_are_reported() {
        let running = spawn(&["echo out; echo err 1>&2; echo 'two words'; exit 3".to_owned()], true, Path::new("/tmp"));
        let (mut lines, done) = collect(&running);
        lines.sort();
        assert_eq!(lines, vec!["err", "out", "two words"]);
        assert!(done.contains("exit code 3"), "{done}");
    }

    #[cfg(windows)]
    #[core::prelude::v1::test]
    fn output_and_exit_code_are_reported() {
        let running = spawn(&["echo out& 1>&2 echo err& echo two words& exit 3".to_owned()], true, &std::env::temp_dir());
        let (mut lines, done) = collect(&running);
        lines.sort();
        assert_eq!(lines, vec!["err", "out", "two words"]);
        assert!(done.contains("exit code 3"), "{done}");
    }

    #[cfg(unix)]
    #[core::prelude::v1::test]
    fn the_working_directory_and_arguments_are_used() {
        let dir = std::env::temp_dir().join(format!("nanosub-build-cwd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let running = spawn(&["pwd".to_owned()], false, &dir);
        let (lines, done) = collect(&running);
        assert!(lines[0].ends_with(dir.file_name().unwrap().to_str().unwrap()), "{lines:?}");
        assert!(done.contains("exit code 0"));
        let running = spawn(&["printf".to_owned(), "%s-%s\\n".to_owned(), "a".to_owned(), "b".to_owned()], false, &dir);
        assert_eq!(collect(&running).0, vec!["a-b"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn a_missing_program_and_a_cancelled_build_end_cleanly() {
        let running = spawn(&["definitely-not-a-program-xyz".to_owned()], false, &std::env::temp_dir());
        let (lines, done) = collect(&running);
        assert!(lines[0].starts_with("Could not run"), "{lines:?}");
        assert_eq!(done, "[Could not start]");

        // The trailing echo keeps the shell from replacing itself with sleep, so sleep is a
        // program the shell started, which cancel must stop too. On Windows, ping stands in for
        // sleep (cmd has no sleep, and timeout refuses to run without a console).
        let line = if cfg!(windows) { "echo started& ping -n 30 127.0.0.1 >nul& echo after" } else { "echo started; sleep 30; echo after" };
        let running = spawn(&[line.to_owned()], true, &std::env::temp_dir());
        assert_eq!(running.events.recv_timeout(Duration::from_secs(10)).unwrap(), Event::Line("started".to_owned()));
        // Gives the shell time to start sleep: cancelling before that would not show the bug.
        std::thread::sleep(Duration::from_millis(300));
        let asked = Instant::now();
        running.cancel();
        let (_, done) = collect(&running);
        assert!(done.starts_with("[Cancelled"), "{done}");
        assert!(asked.elapsed() < Duration::from_secs(5), "cancel took {:?}", asked.elapsed());
    }

    #[cfg(unix)]
    #[core::prelude::v1::test]
    fn invalid_utf8_and_crlf_lines_do_not_break_the_stream() {
        let running = spawn(&["printf 'a\\r\\nb\\377c\\nlast'".to_owned()], true, Path::new("/tmp"));
        let (lines, _) = collect(&running);
        assert_eq!(lines[0], "a");
        assert!(lines[1].starts_with('b') && lines[1].ends_with('c'));
        assert_eq!(lines[2], "last");
    }

    fn defaults_regex(name: &str) -> String {
        let root = std::env::temp_dir().join(format!("nanosub-build-rx-{}-{}", std::process::id(), name.len()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join("Makefile"), "").unwrap();
        let regex = defaults(&root)
            .into_iter()
            .find(|system| system.name == name)
            .and_then(|system| system.file_regex)
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        regex
    }
}
