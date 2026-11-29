//! Plugins: programs in any language that talk to nanosub over their standard input and
//! output, one JSON-RPC 2.0 message per line (a much smaller cousin of LSP). The protocol is
//! written down in the README's "Plugins" section.
//!
//! Everything here works without gpui: the manifest, the line framing, message parsing, the
//! table of requests waiting for an answer, the checks on every editor call, and `Host`, the
//! per-plugin state machine (lazy start, restarts, timeouts, the command in flight). `Host`
//! talks to its process through the `Link` trait, so the tests can drive it with a fake one;
//! `Process` is the real link (a child process, a reader and a writer thread).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The longest message either side may send, newline excluded.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
/// `get_text` refuses to return more than this.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// `run_command` must be answered within this unless the manifest says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_TIMEOUT_MS: u64 = 100;
const MAX_TIMEOUT_MS: u64 = 120_000;
/// A plugin that exits (or is stopped after a timeout) this many times is not started again
/// until nanosub restarts: it is started at most this many times.
pub const MAX_EXITS: u32 = 3;
/// At most this many plugins are loaded.
pub const MAX_PLUGINS: usize = 64;
/// `show_message` text is cut to this many characters.
pub const MAX_NOTICE_CHARS: usize = 2000;
/// Messages handled per plugin per poll, so a plugin that floods cannot stall the window.
pub const MESSAGES_PER_POLL: usize = 64;

// JSON-RPC error codes. The first two are the standard ones; the rest are nanosub's.
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
/// The call needs a command in flight (the plugin's own `run_command`), and there is none.
pub const NO_COMMAND: i64 = -32001;
/// The tab the command started in was closed, or its text changed since then.
pub const STALE: i64 = -32002;
/// The tab is the read-only large-file viewer.
pub const READ_ONLY: i64 = -32003;
/// The answer would be larger than `MAX_TEXT_BYTES`.
pub const TOO_LARGE: i64 = -32004;

/// Events a plugin can subscribe to in its manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Save,
    Load,
}

impl Event {
    pub fn method(self) -> &'static str {
        match self {
            Event::Save => "on_save",
            Event::Load => "on_load",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "on_save" => Some(Event::Save),
            "on_load" => Some(Event::Load),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    /// The plugin's folder: the working directory of its process.
    pub dir: PathBuf,
    /// The program and its arguments; a program containing `/` is resolved against `dir`.
    pub argv: Vec<String>,
    pub commands: Vec<CommandSpec>,
    pub events: Vec<Event>,
    pub timeout: Duration,
}

impl Manifest {
    /// The title in the command palette and in keymap.json: "Plugin Name: Command Title".
    pub fn full_title(&self, command: &CommandSpec) -> String {
        format!("{}: {}", self.name, command.title)
    }
}

fn clean_label(value: &Value, what: &str, max: usize) -> Result<String, String> {
    let text = value.as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Err(format!("\"{what}\" must be a non-empty string"));
    }
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(format!("\"{what}\" must be at most {max} characters with no control characters"));
    }
    Ok(text.to_owned())
}

/// Reads `plugin.json` of the plugin in `dir`. Problems that only disable part of the plugin
/// (an unknown event, a bad command entry) come back as warnings.
pub fn parse_manifest(text: &str, dir: &Path) -> Result<(Manifest, Vec<String>), String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("plugin.json is not valid JSON: {error}"))?;
    if !value.is_object() {
        return Err("plugin.json must be a JSON object".to_owned());
    }
    let name = clean_label(&value["name"], "name", 80)?;
    let argv: Vec<String> = match value["command"].as_array() {
        Some(parts) if !parts.is_empty() && parts.iter().all(Value::is_string) => {
            parts.iter().filter_map(|part| part.as_str().map(str::to_owned)).collect()
        }
        _ => return Err("\"command\" must be a non-empty list of strings, such as [\"./run.sh\"]".to_owned()),
    };
    if argv[0].trim().is_empty() {
        return Err("\"command\" must start with a program".to_owned());
    }
    let mut argv = argv;
    if argv[0].contains('/') && Path::new(&argv[0]).is_relative() {
        argv[0] = dir.join(&argv[0]).to_string_lossy().into_owned();
    }
    let mut warnings = Vec::new();
    let mut commands: Vec<CommandSpec> = Vec::new();
    match &value["commands"] {
        Value::Null => {}
        Value::Array(items) => {
            for (number, item) in items.iter().enumerate() {
                let at = number + 1;
                let parsed = clean_label(&item["id"], "id", 120).and_then(|id| Ok((id, clean_label(&item["title"], "title", 120)?)));
                match parsed {
                    Ok((id, _)) if commands.iter().any(|known| known.id == id) => warnings.push(format!("command {at}: the id \"{id}\" is used twice")),
                    Ok((id, title)) => commands.push(CommandSpec { id, title }),
                    Err(error) => warnings.push(format!("command {at}: {error}")),
                }
            }
        }
        _ => return Err("\"commands\" must be a list of {\"id\", \"title\"}".to_owned()),
    }
    let mut events = Vec::new();
    match &value["events"] {
        Value::Null => {}
        Value::Array(items) => {
            for item in items {
                match item.as_str().and_then(Event::from_name) {
                    Some(event) if !events.contains(&event) => events.push(event),
                    Some(_) => {}
                    None => warnings.push(format!("unknown event {item} (known: on_save, on_load)")),
                }
            }
        }
        _ => return Err("\"events\" must be a list of event names".to_owned()),
    }
    let timeout = match &value["timeout_ms"] {
        Value::Null => DEFAULT_TIMEOUT,
        other => match other.as_u64() {
            Some(ms) => Duration::from_millis(ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)),
            None => {
                warnings.push("\"timeout_ms\" must be a whole number of milliseconds; using 10000".to_owned());
                DEFAULT_TIMEOUT
            }
        },
    };
    if commands.is_empty() && events.is_empty() {
        warnings.push("it has no commands and no events, so it is never started".to_owned());
    }
    Ok((Manifest { name, dir: dir.to_path_buf(), argv, commands, events, timeout }, warnings))
}

/// The plugins folder: `NANOSUB_PLUGINS_DIR`, else `plugins` in the app folder (see
/// `platform::app_dir_for`).
/// Never anything inside an opened project.
pub fn plugins_dir(override_dir: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(dir) = override_dir {
        return Some(PathBuf::from(dir));
    }
    Some(crate::platform::app_dir_for(Path::new(&home?), std::env::var_os("XDG_CONFIG_HOME")).join("plugins"))
}

/// Every `<root>/<folder>/plugin.json`, in folder-name order. A missing root means no plugins.
/// A command whose full title is already taken (by a built-in in `taken`, or an earlier
/// plugin) is dropped with a message, so a keymap title always names one command.
pub fn discover(root: &Path, taken: &[&str]) -> (Vec<Manifest>, Vec<String>) {
    let mut problems = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return (Vec::new(), problems);
    };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.join("plugin.json").is_file()).collect();
    folders.sort();
    if folders.len() > MAX_PLUGINS {
        problems.push(format!("only the first {MAX_PLUGINS} of {} plugins are loaded", folders.len()));
        folders.truncate(MAX_PLUGINS);
    }
    let mut titles: Vec<String> = taken.iter().map(|title| title.to_ascii_lowercase()).collect();
    let mut names: Vec<String> = Vec::new();
    let mut manifests = Vec::new();
    for folder in folders {
        let label = folder.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let text = match std::fs::read_to_string(folder.join("plugin.json")) {
            Ok(text) => text,
            Err(error) => {
                problems.push(format!("{label}: cannot read plugin.json: {error}"));
                continue;
            }
        };
        match parse_manifest(&text, &folder) {
            Err(error) => problems.push(format!("{label}: {error}")),
            Ok((mut manifest, warnings)) => {
                problems.extend(warnings.into_iter().map(|warning| format!("{label}: {warning}")));
                if names.iter().any(|name| name.eq_ignore_ascii_case(&manifest.name)) {
                    problems.push(format!("{label}: another plugin is already called \"{}\"; skipped", manifest.name));
                    continue;
                }
                let mut kept = Vec::new();
                for command in std::mem::take(&mut manifest.commands) {
                    let title = manifest.full_title(&command).to_ascii_lowercase();
                    if titles.contains(&title) {
                        problems.push(format!("{label}: the title \"{}\" is already taken; command skipped", manifest.full_title(&command)));
                    } else {
                        titles.push(title);
                        kept.push(command);
                    }
                }
                manifest.commands = kept;
                names.push(manifest.name.clone());
                manifests.push(manifest);
            }
        }
    }
    (manifests, problems)
}

/// One piece of a byte stream cut at newlines.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// A line without its `\n` (and without a `\r` before it).
    Line(Vec<u8>),
    /// A line longer than the limit was dropped; this many bytes of it were seen.
    Oversized(usize),
}

/// Cuts a byte stream into lines, never holding more than `limit` bytes of one line: a longer
/// line is skipped up to its newline and reported as `Oversized`. Blank lines are dropped.
pub struct LineFramer {
    limit: usize,
    pending: Vec<u8>,
    /// Bytes of an oversized line dropped so far; Some while skipping to its end.
    skipping: Option<usize>,
}

impl LineFramer {
    pub fn new(limit: usize) -> Self {
        Self { limit, pending: Vec::new(), skipping: None }
    }

    pub fn feed(&mut self, mut bytes: &[u8]) -> Vec<Frame> {
        let mut frames = Vec::new();
        while !bytes.is_empty() {
            let newline = memchr::memchr(b'\n', bytes);
            let piece = &bytes[..newline.unwrap_or(bytes.len())];
            if let Some(skipped) = self.skipping.as_mut() {
                *skipped += piece.len();
            } else if self.pending.len() + piece.len() > self.limit {
                self.skipping = Some(self.pending.len() + piece.len());
                self.pending = Vec::new();
            } else {
                self.pending.extend_from_slice(piece);
            }
            let Some(at) = newline else {
                break;
            };
            bytes = &bytes[at + 1..];
            if let Some(skipped) = self.skipping.take() {
                frames.push(Frame::Oversized(skipped));
            } else {
                let mut line = std::mem::take(&mut self.pending);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if !line.iter().all(u8::is_ascii_whitespace) {
                    frames.push(Frame::Line(line));
                }
            }
        }
        frames
    }

    /// At the end of the stream: an unfinished last line, if any.
    pub fn finish(&mut self) -> Option<Frame> {
        if let Some(skipped) = self.skipping.take() {
            return Some(Frame::Oversized(skipped));
        }
        let line = std::mem::take(&mut self.pending);
        (!line.iter().all(u8::is_ascii_whitespace)).then_some(Frame::Line(line))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    fn to_json(&self) -> Value {
        json!({"code": self.code, "message": self.message})
    }
}

/// A message from a plugin, already checked for shape.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A call the plugin wants answered. `id` is a number or a string.
    Request { id: Value, method: String, params: Value },
    Notification { method: String, params: Value },
    /// The answer to one of nanosub's requests.
    Response { id: Value, outcome: Result<Value, RpcError> },
}

fn valid_id(id: &Value) -> bool {
    matches!(id, Value::String(_)) || id.as_i64().is_some() || id.as_u64().is_some()
}

/// Parses one line. Anything that is not a JSON-RPC request, notification or response is an
/// error with a short reason.
pub fn parse_message(line: &[u8]) -> Result<Message, String> {
    let value: Value = serde_json::from_slice(line).map_err(|error| format!("not valid JSON ({error})"))?;
    let Value::Object(mut object) = value else {
        return Err("not a JSON object".to_owned());
    };
    if let Some(version) = object.get("jsonrpc")
        && version != "2.0"
    {
        return Err("\"jsonrpc\" must be \"2.0\"".to_owned());
    }
    let params = object.remove("params").unwrap_or(Value::Null);
    if !matches!(params, Value::Null | Value::Object(_) | Value::Array(_)) {
        return Err("\"params\" must be an object or a list".to_owned());
    }
    if let Some(method) = object.remove("method") {
        let Value::String(method) = method else {
            return Err("\"method\" must be a string".to_owned());
        };
        return match object.remove("id") {
            None => Ok(Message::Notification { method, params }),
            Some(id) if valid_id(&id) => Ok(Message::Request { id, method, params }),
            Some(_) => Err("\"id\" must be a number or a string".to_owned()),
        };
    }
    let Some(id) = object.remove("id") else {
        return Err("neither a request (\"method\") nor a response (\"id\")".to_owned());
    };
    if let Some(error) = object.remove("error") {
        let code = error["code"].as_i64().unwrap_or(-32000);
        let message = error["message"].as_str().unwrap_or("(no message)").to_owned();
        return Ok(Message::Response { id, outcome: Err(RpcError { code, message }) });
    }
    match object.remove("result") {
        Some(result) => Ok(Message::Response { id, outcome: Ok(result) }),
        None => Err("a response needs \"result\" or \"error\"".to_owned()),
    }
}

/// A request line, newline included.
pub fn request_line(id: u64, method: &str, params: Value) -> String {
    format!("{}\n", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

pub fn notification_line(method: &str, params: Value) -> String {
    format!("{}\n", json!({"jsonrpc": "2.0", "method": method, "params": params}))
}

pub fn response_line(id: &Value, outcome: &Result<Value, RpcError>) -> String {
    let message = match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error.to_json()}),
    };
    format!("{message}\n")
}

/// nanosub's requests that wait for an answer, each with a deadline.
pub struct Pending<C> {
    next_id: u64,
    waiting: Vec<(u64, Instant, C)>,
}

impl<C> Default for Pending<C> {
    fn default() -> Self {
        Self { next_id: 1, waiting: Vec::new() }
    }
}

impl<C> Pending<C> {
    /// A new id that must be answered within `timeout` of `now`.
    pub fn start(&mut self, now: Instant, timeout: Duration, context: C) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.waiting.push((id, now + timeout, context));
        id
    }

    /// The context of the request this answers; None for an id that is not waiting (never
    /// sent, already answered, or timed out).
    pub fn resolve(&mut self, id: &Value) -> Option<C> {
        let id = id.as_u64()?;
        let at = self.waiting.iter().position(|(waiting, _, _)| *waiting == id)?;
        Some(self.waiting.remove(at).2)
    }

    /// Removes and returns the requests whose deadline is not after `now`.
    pub fn expire(&mut self, now: Instant) -> Vec<(u64, C)> {
        let mut expired = Vec::new();
        let mut index = 0;
        while index < self.waiting.len() {
            if self.waiting[index].1 <= now {
                let (id, _, context) = self.waiting.remove(index);
                expired.push((id, context));
            } else {
                index += 1;
            }
        }
        expired
    }

    pub fn drain(&mut self) -> Vec<(u64, C)> {
        self.waiting.drain(..).map(|(id, _, context)| (id, context)).collect()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.waiting.len()
    }
}

/// A call from a plugin into the editor, with its parameters checked for type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    GetText(Option<Range<usize>>),
    GetSelection,
    ReplaceRange(Range<usize>, String),
    SetSelection(Range<usize>),
    InsertAtCursor(String),
    ShowMessage { text: String, dialog: bool },
    GetFilePath,
}

fn offset(params: &Value, key: &str) -> Result<usize, RpcError> {
    params[key]
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| RpcError::new(INVALID_PARAMS, format!("\"{key}\" must be a byte offset (a whole number, 0 or more)")))
}

fn range(params: &Value) -> Result<Range<usize>, RpcError> {
    let start = offset(params, "start")?;
    let end = offset(params, "end")?;
    if start > end {
        return Err(RpcError::new(INVALID_PARAMS, "\"start\" is after \"end\""));
    }
    Ok(start..end)
}

fn text_param(params: &Value) -> Result<String, RpcError> {
    params["text"].as_str().map(str::to_owned).ok_or_else(|| RpcError::new(INVALID_PARAMS, "\"text\" must be a string"))
}

pub fn parse_call(method: &str, params: &Value) -> Result<Call, RpcError> {
    match method {
        "get_text" => {
            if params.get("start").is_none() && params.get("end").is_none() {
                Ok(Call::GetText(None))
            } else {
                Ok(Call::GetText(Some(range(params)?)))
            }
        }
        "get_selection" => Ok(Call::GetSelection),
        "replace_range" => Ok(Call::ReplaceRange(range(params)?, text_param(params)?)),
        "set_selection" => Ok(Call::SetSelection(range(params)?)),
        "insert_at_cursor" => Ok(Call::InsertAtCursor(text_param(params)?)),
        "show_message" => {
            let text = text_param(params)?;
            let dialog = params["dialog"].as_bool().unwrap_or(false);
            Ok(Call::ShowMessage { text, dialog })
        }
        "get_file_path" => Ok(Call::GetFilePath),
        _ => Err(RpcError::new(METHOD_NOT_FOUND, format!("unknown method \"{method}\""))),
    }
}

/// A short, single-line version of plugin text for the status bar.
pub fn notice_text(text: &str) -> String {
    let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.trim();
    if flat.chars().count() > MAX_NOTICE_CHARS {
        let cut: String = flat.chars().take(MAX_NOTICE_CHARS).collect();
        format!("{cut}\u{2026}")
    } else {
        flat.to_owned()
    }
}

/// Checks that `range` can be used on `text`: inside it, on character boundaries, and not
/// between the `\r` and `\n` of a line ending (the editor would move such an offset).
pub fn check_range(text: &str, range: &Range<usize>) -> Result<(), RpcError> {
    if range.end > text.len() {
        return Err(RpcError::new(INVALID_PARAMS, format!("the range ends at {} but the text is {} bytes long", range.end, text.len())));
    }
    for at in [range.start, range.end] {
        if !text.is_char_boundary(at) {
            return Err(RpcError::new(INVALID_PARAMS, format!("offset {at} is inside a UTF-8 character (offsets are in bytes)")));
        }
        if at > 0 && text.as_bytes()[at - 1] == b'\r' && text.as_bytes().get(at) == Some(&b'\n') {
            return Err(RpcError::new(INVALID_PARAMS, format!("offset {at} is between the \\r and \\n of a line ending")));
        }
    }
    Ok(())
}

/// The tab a call works on, as it is now.
pub struct Snapshot<'a> {
    pub text: &'a str,
    pub selection: Range<usize>,
    pub file: Option<&'a str>,
}

/// What to do for a call: the answer, plus an edit, a new selection or a message to show.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub reply: Value,
    /// Replace this range with this text, as one undo step.
    pub edit: Option<(Range<usize>, String)>,
    pub select: Option<Range<usize>>,
    pub message: Option<(String, bool)>,
}

impl Plan {
    fn reply(reply: Value) -> Self {
        Self { reply, edit: None, select: None, message: None }
    }
}

/// Decides how to carry out `call` on `snapshot`, refusing anything out of bounds.
pub fn plan_call(call: &Call, snapshot: &Snapshot) -> Result<Plan, RpcError> {
    let text = snapshot.text;
    match call {
        Call::GetText(range) => {
            let range = range.clone().unwrap_or(0..text.len());
            check_range(text, &range)?;
            if range.len() > MAX_TEXT_BYTES {
                return Err(RpcError::new(TOO_LARGE, format!("{} bytes asked for; get_text returns at most {MAX_TEXT_BYTES} bytes at once (ask for a range)", range.len())));
            }
            Ok(Plan::reply(json!({"text": &text[range.clone()], "start": range.start, "end": range.end, "length": text.len()})))
        }
        Call::GetSelection => {
            let selection = &snapshot.selection;
            Ok(Plan::reply(json!({"start": selection.start, "end": selection.end})))
        }
        Call::ReplaceRange(range, new_text) => {
            check_range(text, range)?;
            let end = range.start + new_text.len();
            Ok(Plan {
                reply: json!({"start": range.start, "end": end}),
                edit: Some((range.clone(), new_text.clone())),
                select: Some(end..end),
                message: None,
            })
        }
        Call::SetSelection(range) => {
            check_range(text, range)?;
            Ok(Plan { reply: json!({}), edit: None, select: Some(range.clone()), message: None })
        }
        Call::InsertAtCursor(new_text) => {
            let range = snapshot.selection.clone();
            check_range(text, &range)?;
            let end = range.start + new_text.len();
            Ok(Plan {
                reply: json!({"start": range.start, "end": end}),
                edit: Some((range, new_text.clone())),
                select: Some(end..end),
                message: None,
            })
        }
        Call::ShowMessage { text, dialog } => Ok(Plan { reply: json!({}), edit: None, select: None, message: Some((text.clone(), *dialog)) }),
        Call::GetFilePath => Ok(Plan::reply(json!({"file": snapshot.file}))),
    }
}

/// A quick identity of a text, to notice that it changed between two calls.
pub fn fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Where a command's calls go: the tab it started in and its text as the plugin last knew it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandContext {
    pub request: u64,
    pub buffer: u64,
    /// `fingerprint` of the text; None for a read-only large-file viewer tab.
    pub fingerprint: Option<u64>,
    pub file: Option<String>,
    pub title: String,
}

/// The tab of a command as it is now, for `check_target`.
pub enum TargetNow<'a> {
    Closed,
    ReadOnly,
    Text(&'a str),
}

/// Refuses a call whose tab was closed, is read-only, or whose text changed since the
/// command started (or since the plugin's own last edit).
pub fn check_target(context: &CommandContext, now: TargetNow) -> Result<(), RpcError> {
    match now {
        TargetNow::Closed => Err(RpcError::new(STALE, "the tab this command started in was closed")),
        TargetNow::ReadOnly => Err(RpcError::new(READ_ONLY, "the tab is a read-only large file; plugins cannot read or change it")),
        TargetNow::Text(text) => match context.fingerprint {
            None => Err(RpcError::new(READ_ONLY, "the tab is a read-only large file; plugins cannot read or change it")),
            Some(expected) if expected != fingerprint(text) => {
                Err(RpcError::new(STALE, "the text changed since the command started; nothing was changed"))
            }
            Some(_) => Ok(()),
        },
    }
}

/// What arrives from a plugin process.
#[derive(Debug, PartialEq)]
pub enum FromPlugin {
    Message(Message),
    Malformed(String),
    Oversized(usize),
    /// The process ended (its output closed); how, in words.
    Exited(String),
}

/// The connection to one running plugin process.
pub trait Link {
    /// Queues a line for the plugin; never blocks.
    fn send(&mut self, line: String);
    /// The next thing the plugin sent, if any; never blocks.
    fn poll(&mut self) -> Option<FromPlugin>;
    /// Ends the process (and everything it started).
    fn stop(&mut self);
}

pub type Spawner<'a> = dyn FnMut(&Manifest) -> Result<Box<dyn Link>, String> + 'a;

/// What a plugin's state machine reports to the editor.
#[derive(Debug, PartialEq)]
pub enum Output {
    /// The plugin calls the editor; answer with `Host::reply`.
    Call { id: Value, method: String, params: Value },
    /// The command in flight was answered.
    CommandDone { title: String, outcome: Result<Value, RpcError> },
    /// The command in flight failed without an answer (timeout, exit); the process is gone.
    CommandFailed { title: String, reason: String },
    /// Something worth a status-bar notice.
    Problem(String),
    /// The plugin will not be started again; worth a dialog, once.
    Disabled(String),
}

/// Why a plugin could not be used.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Already disabled: the reason was shown when it happened.
    Disabled(String),
    /// It could not start just now (and is disabled from now on): show this, once.
    CannotStart(String),
    /// Another command of this plugin is still in flight.
    Busy(String),
}

/// One plugin: its manifest, its process when running, and the protocol state.
pub struct Host {
    pub manifest: Manifest,
    link: Option<Box<dyn Link>>,
    /// Times the process exited or was stopped after a timeout.
    pub exits: u32,
    pub starts: u32,
    pub disabled: Option<String>,
    pending: Pending<String>,
    pub command: Option<CommandContext>,
    queued: VecDeque<Output>,
    /// A message held back to the next poll: an answer or an exit read after calls in the
    /// same poll, which must not end the command before those calls are carried out.
    held: Option<FromPlugin>,
}

impl Host {
    pub fn new(manifest: Manifest) -> Self {
        Self { manifest, link: None, exits: 0, starts: 0, disabled: None, pending: Pending::default(), command: None, queued: VecDeque::new(), held: None }
    }

    pub fn is_running(&self) -> bool {
        self.link.is_some()
    }

    fn ensure_running(&mut self, spawn: &mut Spawner) -> Result<(), Refusal> {
        if let Some(reason) = &self.disabled {
            return Err(Refusal::Disabled(reason.clone()));
        }
        if self.link.is_some() {
            return Ok(());
        }
        match spawn(&self.manifest) {
            Ok(link) => {
                self.starts += 1;
                self.link = Some(link);
                Ok(())
            }
            Err(error) => {
                let reason = format!("{} could not be started ({}): {error}", self.manifest.name, self.manifest.argv.join(" "));
                self.disabled = Some(reason.clone());
                Err(Refusal::CannotStart(reason))
            }
        }
    }

    /// Sends `run_command` for the command at `index`, starting the process if needed.
    #[allow(clippy::too_many_arguments)]
    pub fn run_command(
        &mut self,
        index: usize,
        now: Instant,
        params: Value,
        buffer: u64,
        fingerprint: Option<u64>,
        file: Option<String>,
        spawn: &mut Spawner,
    ) -> Result<(), Refusal> {
        let Some(spec) = self.manifest.commands.get(index).cloned() else {
            return Err(Refusal::Busy("no such command".to_owned()));
        };
        let title = self.manifest.full_title(&spec);
        if let Some(running) = &self.command {
            return Err(Refusal::Busy(format!("{} is still running {}", self.manifest.name, running.title)));
        }
        self.ensure_running(spawn)?;
        let request = self.pending.start(now, self.manifest.timeout, title.clone());
        self.command = Some(CommandContext { request, buffer, fingerprint, file, title });
        let mut params = params;
        params["id"] = Value::String(spec.id);
        if let Some(link) = self.link.as_mut() {
            link.send(request_line(request, "run_command", params));
        }
        Ok(())
    }

    /// Sends an event notification if the plugin subscribed to it (starting it if needed).
    pub fn notify(&mut self, event: Event, params: Value, spawn: &mut Spawner) -> Result<bool, Refusal> {
        if !self.manifest.events.contains(&event) {
            return Ok(false);
        }
        self.ensure_running(spawn)?;
        if let Some(link) = self.link.as_mut() {
            link.send(notification_line(event.method(), params));
        }
        Ok(true)
    }

    /// Answers a `Call`. An answer that would be longer than `MAX_MESSAGE_BYTES` once
    /// written as JSON (escaping can make text up to six times longer) is replaced by a
    /// `TOO_LARGE` error, so nanosub keeps the same line limit it asks of plugins.
    pub fn reply(&mut self, id: &Value, outcome: &Result<Value, RpcError>) {
        let mut line = response_line(id, outcome);
        if line.len() > MAX_MESSAGE_BYTES + 1 {
            let error = RpcError::new(TOO_LARGE, format!("the answer would be {} bytes of JSON, over the {MAX_MESSAGE_BYTES}-byte message limit (ask for a smaller range)", line.len() - 1));
            line = response_line(id, &Err(error));
        }
        if let Some(link) = self.link.as_mut() {
            link.send(line);
        }
    }

    /// Stops the process, failing the command in flight. `reason` is None at quit.
    pub fn stop(&mut self, reason: Option<&str>) {
        if let Some(mut link) = self.link.take() {
            link.stop();
        }
        self.held = None;
        for (_, title) in self.pending.drain() {
            if let Some(reason) = reason {
                self.queued.push_back(Output::CommandFailed { title, reason: reason.to_owned() });
            }
        }
        self.command = None;
    }

    /// The process is gone (it exited, or was stopped after a timeout): count it, and
    /// disable the plugin after `MAX_EXITS`.
    fn gone(&mut self, reason: &str) {
        self.stop(Some(reason));
        self.exits += 1;
        if self.exits >= MAX_EXITS && self.disabled.is_none() {
            let message = format!("{} stopped {} times and will not be started again until nanosub restarts (last: {reason})", self.manifest.name, self.exits);
            self.disabled = Some(message.clone());
            self.queued.push_back(Output::Disabled(message));
        }
    }

    /// Reads what the plugin sent and checks the deadline of the command in flight.
    pub fn poll(&mut self, now: Instant) -> Vec<Output> {
        let mut outputs: Vec<Output> = self.queued.drain(..).collect();
        for _ in 0..MESSAGES_PER_POLL {
            let Some(received) = self.held.take().or_else(|| self.link.as_mut().and_then(|link| link.poll())) else {
                break;
            };
            let ends_command = matches!(received, FromPlugin::Exited(_) | FromPlugin::Message(Message::Response { .. }));
            if ends_command && outputs.iter().any(|output| matches!(output, Output::Call { .. })) {
                self.held = Some(received);
                break;
            }
            match received {
                FromPlugin::Message(Message::Request { id, method, params }) => outputs.push(Output::Call { id, method, params }),
                FromPlugin::Message(Message::Notification { .. }) => {} // nothing to notify nanosub of yet
                FromPlugin::Message(Message::Response { id, outcome }) => match self.pending.resolve(&id) {
                    Some(title) => {
                        if self.command.as_ref().is_some_and(|command| Some(command.request) == id.as_u64()) {
                            self.command = None;
                        }
                        outputs.push(Output::CommandDone { title, outcome });
                    }
                    None => outputs.push(Output::Problem(format!("{} answered a request that is not waiting (id {id}; it may have timed out)", self.manifest.name))),
                },
                FromPlugin::Malformed(reason) => outputs.push(Output::Problem(format!("{} sent a message nanosub cannot read: {reason}", self.manifest.name))),
                FromPlugin::Oversized(bytes) => {
                    outputs.push(Output::Problem(format!("{} sent a message of {bytes} bytes or more; the limit is {MAX_MESSAGE_BYTES}, so it was dropped", self.manifest.name)))
                }
                FromPlugin::Exited(how) => {
                    let reason = format!("{} exited ({how})", self.manifest.name);
                    if self.command.is_none() {
                        outputs.push(Output::Problem(reason.clone()));
                    }
                    self.gone(&reason);
                    break;
                }
            }
        }
        let expired = self.pending.expire(now);
        if !expired.is_empty() {
            let seconds = self.manifest.timeout.as_secs_f64();
            let reason = format!("no answer within {seconds:.1} s, so the plugin was stopped");
            for (_, title) in expired {
                outputs.push(Output::CommandFailed { title, reason: reason.clone() });
            }
            self.gone(&reason);
        }
        outputs.extend(self.queued.drain(..));
        outputs
    }
}

fn describe_exit(status: std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("killed by signal {signal}"),
        _ => "no exit code".to_owned(),
    }
}

/// A real plugin process: standard input and output piped, standard error inherited (so
/// it can never fill a pipe nobody reads), in its own process group so stopping it also
/// stops what it started.
pub struct Process {
    child: Arc<Mutex<Option<Child>>>,
    group: i32,
    to_plugin: Option<Sender<String>>,
    from_plugin: Receiver<FromPlugin>,
}

impl Process {
    pub fn spawn(manifest: &Manifest) -> Result<Self, String> {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(&manifest.argv[0]);
        command
            .args(&manifest.argv[1..])
            .current_dir(&manifest.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .env("NANOSUB_PLUGIN_NAME", &manifest.name)
            .process_group(0);
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        let group = child.id() as i32;
        let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err("its standard input or output could not be connected".to_owned());
        };
        let child = Arc::new(Mutex::new(Some(child)));
        let (to_plugin, outgoing) = channel::<String>();
        std::thread::spawn(move || {
            while let Ok(line) = outgoing.recv() {
                if stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let (incoming, from_plugin): (SyncSender<FromPlugin>, Receiver<FromPlugin>) = sync_channel(16);
        let waited = child.clone();
        std::thread::spawn(move || {
            let mut framer = LineFramer::new(MAX_MESSAGE_BYTES);
            let mut chunk = vec![0u8; 64 * 1024];
            let deliver = |frame: Frame| -> bool {
                let message = match frame {
                    Frame::Line(line) => match parse_message(&line) {
                        Ok(message) => FromPlugin::Message(message),
                        Err(reason) => FromPlugin::Malformed(reason),
                    },
                    Frame::Oversized(bytes) => FromPlugin::Oversized(bytes),
                };
                incoming.send(message).is_ok()
            };
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => {
                        for frame in framer.feed(&chunk[..read]) {
                            if !deliver(frame) {
                                return;
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            if let Some(frame) = framer.finish()
                && !deliver(frame)
            {
                return;
            }
            // Its output is closed: wait a little for it to exit, then make sure it has.
            let mut how = "closed its output".to_owned();
            for _ in 0..200 {
                let Ok(mut guard) = waited.lock() else {
                    break;
                };
                let Some(child) = guard.as_mut() else {
                    return; // stopped by nanosub
                };
                if let Ok(Some(status)) = child.try_wait() {
                    how = describe_exit(status);
                    guard.take();
                    break;
                }
                drop(guard);
                std::thread::sleep(Duration::from_millis(10));
            }
            if let Ok(mut guard) = waited.lock()
                && let Some(mut child) = guard.take()
            {
                // SAFETY: killpg only sends a signal to the process group this plugin leads.
                unsafe {
                    libc::killpg(group, libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = incoming.send(FromPlugin::Exited(how));
        });
        Ok(Self { child, group, to_plugin: Some(to_plugin), from_plugin })
    }
}

impl Link for Process {
    fn send(&mut self, line: String) {
        if let Some(sender) = &self.to_plugin {
            let _ = sender.send(line);
        }
    }

    fn poll(&mut self) -> Option<FromPlugin> {
        match self.from_plugin.try_recv() {
            Ok(message) => Some(message),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
        }
    }

    fn stop(&mut self) {
        self.to_plugin = None; // closes its standard input once the writer is done
        let child = self.child.lock().ok().and_then(|mut guard| guard.take());
        // SAFETY: killpg only sends a signal to the process group this plugin leads (it was
        // started with process_group(0), so the group id is its process id).
        unsafe {
            libc::killpg(self.group, libc::SIGKILL);
        }
        if let Some(mut child) = child {
            let _ = child.kill();
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn manifest(json: &str) -> Result<(Manifest, Vec<String>), String> {
        parse_manifest(json, Path::new("/plugins/demo"))
    }

    fn demo() -> Manifest {
        manifest(r#"{"name":"Demo","command":["./run.sh"],"commands":[{"id":"go","title":"Go"},{"id":"two","title":"Two"}],"events":["on_save"],"timeout_ms":1000}"#).unwrap().0
    }

    #[core::prelude::v1::test]
    fn a_manifest_is_read_and_its_program_resolved_in_the_plugin_folder() {
        let (manifest, warnings) = manifest(r#"{"name":" Word Count ","command":["./run.sh","--fast"],"commands":[{"id":"count","title":"Count Words"}],"events":["on_save","on_load","on_save"]}"#).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(manifest.name, "Word Count");
        assert_eq!(manifest.argv, vec!["/plugins/demo/./run.sh".to_owned(), "--fast".to_owned()]);
        assert_eq!(manifest.events, vec![Event::Save, Event::Load]);
        assert_eq!(manifest.timeout, DEFAULT_TIMEOUT);
        assert_eq!(manifest.full_title(&manifest.commands[0]), "Word Count: Count Words");
    }

    #[core::prelude::v1::test]
    fn a_bare_program_name_is_left_for_the_path_and_an_absolute_one_kept() {
        assert_eq!(manifest(r#"{"name":"P","command":["python3","main.py"],"events":["on_load"]}"#).unwrap().0.argv[0], "python3");
        assert_eq!(manifest(r#"{"name":"P","command":["/bin/sh","x"],"events":["on_load"]}"#).unwrap().0.argv[0], "/bin/sh");
    }

    #[core::prelude::v1::test]
    fn broken_manifests_are_refused_with_a_reason() {
        assert!(manifest("{").unwrap_err().contains("not valid JSON"));
        assert!(manifest("[]").unwrap_err().contains("object"));
        assert!(manifest(r#"{"command":["./x"]}"#).unwrap_err().contains("name"));
        assert!(manifest(r#"{"name":"","command":["./x"]}"#).unwrap_err().contains("name"));
        assert!(manifest(r#"{"name":"P"}"#).unwrap_err().contains("command"));
        assert!(manifest(r#"{"name":"P","command":[]}"#).unwrap_err().contains("command"));
        assert!(manifest(r#"{"name":"P","command":"./run.sh"}"#).unwrap_err().contains("command"));
        assert!(manifest(r#"{"name":"P","command":["./x", 3]}"#).unwrap_err().contains("command"));
        assert!(manifest(r#"{"name":"P","command":["./x"],"commands":{}}"#).unwrap_err().contains("commands"));
        assert!(manifest(r#"{"name":"a\nb","command":["./x"]}"#).unwrap_err().contains("control"));
    }

    #[core::prelude::v1::test]
    fn bad_commands_and_unknown_events_are_warnings_and_the_rest_kept() {
        let (manifest, warnings) = manifest(
            r#"{"name":"P","command":["./x"],"commands":[{"id":"a","title":"A"},{"id":"a","title":"Again"},{"title":"No id"},{"id":"b"},{"id":"c","title":"C"}],"events":["on_modified","on_load"],"timeout_ms":"soon"}"#,
        )
        .unwrap();
        assert_eq!(manifest.commands.iter().map(|command| command.id.as_str()).collect::<Vec<_>>(), vec!["a", "c"]);
        assert_eq!(manifest.events, vec![Event::Load]);
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert!(warnings[3].contains("on_modified"));
        assert!(warnings[4].contains("timeout_ms"));
    }

    #[core::prelude::v1::test]
    fn the_timeout_is_clamped() {
        let timeout = |value: &str| manifest(&format!(r#"{{"name":"P","command":["./x"],"events":["on_load"],"timeout_ms":{value}}}"#)).unwrap().0.timeout;
        assert_eq!(timeout("1"), Duration::from_millis(MIN_TIMEOUT_MS));
        assert_eq!(timeout("2500"), Duration::from_millis(2500));
        assert_eq!(timeout("99999999"), Duration::from_millis(MAX_TIMEOUT_MS));
    }

    #[core::prelude::v1::test]
    fn the_plugins_folder_is_the_override_or_application_support() {
        assert_eq!(plugins_dir(Some("/x/p".into()), Some("/Users/u".into())), Some(PathBuf::from("/x/p")));
        if cfg!(target_os = "macos") {
            assert_eq!(plugins_dir(None, Some("/Users/u".into())), Some(PathBuf::from("/Users/u/Library/Application Support/nanosub/plugins")));
        }
        assert_eq!(plugins_dir(None, None), None);
    }

    #[core::prelude::v1::test]
    fn discovery_reads_folders_in_order_and_reports_problems() {
        let root = std::env::temp_dir().join(format!("nanosub-plugin-discover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |folder: &str, text: &str| {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("plugin.json"), text).unwrap();
        };
        write("b", r#"{"name":"Beta","command":["./run"],"commands":[{"id":"x","title":"Save"},{"id":"y","title":"Other"}]}"#);
        write("a", r#"{"name":"Alpha","command":["./run"],"commands":[{"id":"x","title":"Go"}]}"#);
        write("c", "not json");
        write("d", r#"{"name":"alpha","command":["./run"],"commands":[{"id":"x","title":"Go"}]}"#);
        write("e", r#"{"name":"File","command":["./run"],"commands":[{"id":"s","title":"Save"}]}"#);
        std::fs::create_dir_all(root.join("no-manifest")).unwrap();
        let (manifests, problems) = discover(&root, &["File: Save"]);
        let names: Vec<&str> = manifests.iter().map(|manifest| manifest.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Beta", "File"]);
        assert_eq!(manifests[1].commands.len(), 2);
        assert!(manifests[2].commands.is_empty(), "File: Save is a built-in title");
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.iter().any(|problem| problem.starts_with("c: ")));
        assert!(problems.iter().any(|problem| problem.starts_with("d: ") && problem.contains("already called")));
        assert!(problems.iter().any(|problem| problem.contains("already taken")));
        assert!(discover(&root.join("missing"), &[]).0.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[core::prelude::v1::test]
    fn the_framer_handles_partial_lines_and_several_messages_per_read() {
        let mut framer = LineFramer::new(100);
        assert_eq!(framer.feed(b"{\"a\":"), vec![]);
        assert_eq!(framer.feed(b"1}\n{\"b\":2}\r\n{\"c\""), vec![Frame::Line(b"{\"a\":1}".to_vec()), Frame::Line(b"{\"b\":2}".to_vec())]);
        assert_eq!(framer.feed(b":3}\n\n  \n"), vec![Frame::Line(b"{\"c\":3}".to_vec())]);
        assert_eq!(framer.feed(b"tail"), vec![]);
        assert_eq!(framer.finish(), Some(Frame::Line(b"tail".to_vec())));
        assert_eq!(framer.finish(), None);
    }

    #[core::prelude::v1::test]
    fn an_oversized_line_is_dropped_without_being_kept_and_the_next_one_survives() {
        let mut framer = LineFramer::new(10);
        assert_eq!(framer.feed(b"0123456"), vec![]);
        assert_eq!(framer.feed(b"789abcdef"), vec![]);
        assert!(framer.pending.is_empty(), "the oversized line is not held in memory");
        assert_eq!(framer.feed(b"gh\nok\n"), vec![Frame::Oversized(18), Frame::Line(b"ok".to_vec())]);
        // Exactly the limit is fine.
        assert_eq!(framer.feed(b"0123456789\n"), vec![Frame::Line(b"0123456789".to_vec())]);
        assert_eq!(framer.feed(b"0123456789a"), vec![]);
        assert_eq!(framer.finish(), Some(Frame::Oversized(11)));
    }

    #[core::prelude::v1::test]
    fn the_framer_survives_a_byte_at_a_time() {
        let mut framer = LineFramer::new(1000);
        let stream = b"{\"id\":1,\"result\":null}\n{\"method\":\"x\"}\n";
        let frames: Vec<Frame> = stream.iter().flat_map(|byte| framer.feed(&[*byte])).collect();
        assert_eq!(frames.len(), 2);
    }

    #[core::prelude::v1::test]
    fn messages_are_classified() {
        assert_eq!(
            parse_message(br#"{"jsonrpc":"2.0","id":7,"method":"get_text","params":{"start":0}}"#),
            Ok(Message::Request { id: json!(7), method: "get_text".into(), params: json!({"start": 0}) })
        );
        assert_eq!(parse_message(br#"{"id":"a","method":"get_selection"}"#), Ok(Message::Request { id: json!("a"), method: "get_selection".into(), params: Value::Null }));
        assert_eq!(parse_message(br#"{"method":"log","params":[1]}"#), Ok(Message::Notification { method: "log".into(), params: json!([1]) }));
        assert_eq!(parse_message(br#"{"id":3,"result":{"ok":true}}"#), Ok(Message::Response { id: json!(3), outcome: Ok(json!({"ok": true})) }));
        assert_eq!(parse_message(br#"{"id":3,"result":null}"#), Ok(Message::Response { id: json!(3), outcome: Ok(Value::Null) }));
        assert_eq!(
            parse_message(br#"{"id":4,"error":{"code":-1,"message":"nope"}}"#),
            Ok(Message::Response { id: json!(4), outcome: Err(RpcError::new(-1, "nope")) })
        );
    }

    #[core::prelude::v1::test]
    fn malformed_messages_are_errors_not_panics() {
        for line in [
            &b"hello"[..],
            b"{\"id\":1",
            b"[1,2]",
            b"42",
            b"{}",
            b"{\"id\":1}",
            b"{\"method\":3}",
            b"{\"method\":\"x\",\"id\":{\"a\":1}}",
            b"{\"method\":\"x\",\"id\":null}",
            b"{\"method\":\"x\",\"params\":5}",
            b"{\"jsonrpc\":\"1.0\",\"method\":\"x\"}",
            b"\xff\xfe\x00",
            b"{\"method\":\"\xff\"}",
        ] {
            assert!(parse_message(line).is_err(), "{:?}", String::from_utf8_lossy(line));
        }
    }

    #[core::prelude::v1::test]
    fn outgoing_lines_are_single_line_json() {
        let line = request_line(5, "run_command", json!({"text": "a\nb"}));
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        assert_eq!(parse_message(line.trim_end().as_bytes()).unwrap(), Message::Request { id: json!(5), method: "run_command".into(), params: json!({"text": "a\nb"}) });
        let error = response_line(&json!("x"), &Err(RpcError::new(METHOD_NOT_FOUND, "no")));
        assert_eq!(serde_json::from_str::<Value>(&error).unwrap(), json!({"jsonrpc": "2.0", "id": "x", "error": {"code": -32601, "message": "no"}}));
        let value: Value = serde_json::from_str(&notification_line("on_save", json!({"file": "/a"}))).unwrap();
        assert!(value.get("id").is_none());
    }

    #[core::prelude::v1::test]
    fn pending_requests_match_by_id_and_expire() {
        let start = Instant::now();
        let mut pending: Pending<&str> = Pending::default();
        let first = pending.start(start, Duration::from_secs(1), "first");
        let second = pending.start(start, Duration::from_secs(5), "second");
        assert_ne!(first, second);
        assert_eq!(pending.resolve(&json!("1")), None, "a string is not our numeric id");
        assert_eq!(pending.resolve(&json!(99)), None);
        assert_eq!(pending.resolve(&json!(second)), Some("second"));
        assert_eq!(pending.resolve(&json!(second)), None, "answered twice");
        assert!(pending.expire(start + Duration::from_millis(999)).is_empty());
        assert_eq!(pending.expire(start + Duration::from_secs(1)), vec![(first, "first")]);
        assert_eq!(pending.resolve(&json!(first)), None, "a late answer after the timeout");
        assert_eq!(pending.len(), 0);
    }

    #[core::prelude::v1::test]
    fn calls_are_parsed_with_their_parameters_checked() {
        assert_eq!(parse_call("get_text", &json!({})), Ok(Call::GetText(None)));
        assert_eq!(parse_call("get_text", &Value::Null), Ok(Call::GetText(None)));
        assert_eq!(parse_call("get_text", &json!({"start": 2, "end": 5})), Ok(Call::GetText(Some(2..5))));
        assert_eq!(parse_call("get_text", &json!({"start": 2})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("replace_range", &json!({"start": 1, "end": 2, "text": "x"})), Ok(Call::ReplaceRange(1..2, "x".into())));
        assert_eq!(parse_call("replace_range", &json!({"start": 3, "end": 2, "text": "x"})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("replace_range", &json!({"start": -1, "end": 2, "text": "x"})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("replace_range", &json!({"start": 1.5, "end": 2, "text": "x"})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("replace_range", &json!({"start": 1, "end": 2})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("insert_at_cursor", &json!({"text": 5})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(parse_call("show_message", &json!({"text": "hi", "dialog": true})), Ok(Call::ShowMessage { text: "hi".into(), dialog: true }));
        assert_eq!(parse_call("get_file_path", &json!({})), Ok(Call::GetFilePath));
    }

    #[core::prelude::v1::test]
    fn unknown_methods_and_file_writes_are_not_part_of_the_api() {
        for method in ["write_file", "save", "run_shell", "", "GET_TEXT"] {
            assert_eq!(parse_call(method, &json!({})).unwrap_err().code, METHOD_NOT_FOUND, "{method}");
        }
    }

    #[core::prelude::v1::test]
    fn ranges_must_be_inside_the_text_on_character_boundaries_and_not_inside_crlf() {
        let text = "a\u{e9}b\r\nc"; // a, é (2 bytes), b, CR, LF, c
        assert!(check_range(text, &(0..text.len())).is_ok());
        assert!(check_range(text, &(1..3)).is_ok());
        assert!(check_range(text, &(2..3)).unwrap_err().message.contains("UTF-8"));
        assert!(check_range(text, &(0..99)).unwrap_err().message.contains("bytes long"));
        assert!(check_range(text, &(5..5)).unwrap_err().message.contains("line ending"));
        assert!(check_range(text, &(4..6)).is_ok());
        assert!(check_range("", &(0..0)).is_ok());
    }

    fn snapshot(text: &str) -> Snapshot<'_> {
        Snapshot { text, selection: 2..4, file: Some("/w/a.txt") }
    }

    #[core::prelude::v1::test]
    fn plans_for_reading_calls() {
        let text = "hello world";
        let plan = plan_call(&Call::GetText(None), &snapshot(text)).unwrap();
        assert_eq!(plan.reply, json!({"text": "hello world", "start": 0, "end": 11, "length": 11}));
        assert_eq!(plan.edit, None);
        assert_eq!(plan_call(&Call::GetText(Some(6..11)), &snapshot(text)).unwrap().reply["text"], "world");
        assert_eq!(plan_call(&Call::GetSelection, &snapshot(text)).unwrap().reply, json!({"start": 2, "end": 4}));
        assert_eq!(plan_call(&Call::GetFilePath, &snapshot(text)).unwrap().reply, json!({"file": "/w/a.txt"}));
        let untitled = Snapshot { text, selection: 0..0, file: None };
        assert_eq!(plan_call(&Call::GetFilePath, &untitled).unwrap().reply, json!({"file": null}));
    }

    #[core::prelude::v1::test]
    fn get_text_refuses_more_than_the_limit() {
        let big = "x".repeat(MAX_TEXT_BYTES + 1);
        assert_eq!(plan_call(&Call::GetText(None), &snapshot(&big)).unwrap_err().code, TOO_LARGE);
        assert!(plan_call(&Call::GetText(Some(0..MAX_TEXT_BYTES)), &snapshot(&big)).is_ok());
    }

    #[core::prelude::v1::test]
    fn plans_for_editing_calls() {
        let text = "hello world";
        let plan = plan_call(&Call::ReplaceRange(0..5, "HELLO!".into()), &snapshot(text)).unwrap();
        assert_eq!(plan.edit, Some((0..5, "HELLO!".to_owned())));
        assert_eq!(plan.reply, json!({"start": 0, "end": 6}));
        assert_eq!(plan.select, Some(6..6));
        let plan = plan_call(&Call::InsertAtCursor("<>".into()), &snapshot(text)).unwrap();
        assert_eq!(plan.edit, Some((2..4, "<>".to_owned())), "the selection is replaced, as typing does");
        assert_eq!(plan_call(&Call::SetSelection(1..3), &snapshot(text)).unwrap().select, Some(1..3));
        assert_eq!(plan_call(&Call::SetSelection(1..30), &snapshot(text)).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(plan_call(&Call::ReplaceRange(1..30, String::new()), &snapshot(text)).unwrap_err().code, INVALID_PARAMS);
        let plan = plan_call(&Call::ShowMessage { text: "hi".into(), dialog: false }, &snapshot(text)).unwrap();
        assert_eq!(plan.message, Some(("hi".to_owned(), false)));
    }

    #[core::prelude::v1::test]
    fn the_target_check_refuses_closed_read_only_and_changed_tabs() {
        let context = CommandContext { request: 1, buffer: 3, fingerprint: Some(fingerprint("abc")), file: None, title: "P: Go".into() };
        assert!(check_target(&context, TargetNow::Text("abc")).is_ok());
        assert_eq!(check_target(&context, TargetNow::Text("abcd")).unwrap_err().code, STALE);
        assert_eq!(check_target(&context, TargetNow::Closed).unwrap_err().code, STALE);
        assert_eq!(check_target(&context, TargetNow::ReadOnly).unwrap_err().code, READ_ONLY);
        let viewer = CommandContext { fingerprint: None, ..context };
        assert_eq!(check_target(&viewer, TargetNow::Text("")).unwrap_err().code, READ_ONLY);
        assert_ne!(fingerprint("ab"), fingerprint("ba"));
    }

    #[core::prelude::v1::test]
    fn notices_are_one_line_and_capped() {
        assert_eq!(notice_text("  two\nlines\t "), "two lines");
        let long = notice_text(&"y".repeat(MAX_NOTICE_CHARS + 50));
        assert_eq!(long.chars().count(), MAX_NOTICE_CHARS + 1);
    }

    /// A stand-in process: what nanosub sent, and what the "plugin" will send next.
    #[derive(Default)]
    struct Fake {
        sent: Vec<String>,
        inbox: VecDeque<FromPlugin>,
        stopped: bool,
    }

    struct FakeLink(Rc<RefCell<Fake>>);

    impl Link for FakeLink {
        fn send(&mut self, line: String) {
            self.0.borrow_mut().sent.push(line);
        }
        fn poll(&mut self) -> Option<FromPlugin> {
            self.0.borrow_mut().inbox.pop_front()
        }
        fn stop(&mut self) {
            self.0.borrow_mut().stopped = true;
        }
    }

    /// A spawner that hands out fresh fakes and records each one.
    fn spawner(made: Rc<RefCell<Vec<Rc<RefCell<Fake>>>>>) -> impl FnMut(&Manifest) -> Result<Box<dyn Link>, String> {
        move |_| {
            let fake = Rc::new(RefCell::new(Fake::default()));
            made.borrow_mut().push(fake.clone());
            Ok(Box::new(FakeLink(fake)) as Box<dyn Link>)
        }
    }

    fn sent(fake: &Rc<RefCell<Fake>>) -> Vec<Value> {
        fake.borrow().sent.iter().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn give(fake: &Rc<RefCell<Fake>>, line: &str) {
        let message = match parse_message(line.as_bytes()) {
            Ok(message) => FromPlugin::Message(message),
            Err(reason) => FromPlugin::Malformed(reason),
        };
        fake.borrow_mut().inbox.push_back(message);
    }

    #[core::prelude::v1::test]
    fn the_process_starts_on_first_use_and_a_command_round_trips() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        assert!(!host.is_running());
        let now = Instant::now();
        host.run_command(0, now, json!({"file": null}), 7, Some(1), None, &mut spawn).unwrap();
        assert!(host.is_running() && made.borrow().len() == 1);
        let fake = made.borrow()[0].clone();
        let request = &sent(&fake)[0];
        assert_eq!(request["method"], "run_command");
        assert_eq!(request["params"]["id"], "go");
        assert_eq!(host.command.as_ref().unwrap().buffer, 7);
        // A second command while the first is in flight is refused.
        assert!(matches!(host.run_command(1, now, json!({}), 7, Some(1), None, &mut spawn), Err(Refusal::Busy(_))));
        // The plugin calls the editor, then answers.
        give(&fake, r#"{"id":"c1","method":"get_text","params":{}}"#);
        give(&fake, &format!(r#"{{"id":{},"result":{{"ok":1}}}}"#, request["id"]));
        assert_eq!(host.poll(now), vec![Output::Call { id: json!("c1"), method: "get_text".into(), params: json!({}) }]);
        assert_eq!(host.poll(now), vec![Output::CommandDone { title: "Demo: Go".into(), outcome: Ok(json!({"ok": 1})) }]);
        assert!(host.command.is_none());
        host.reply(&json!("c1"), &Ok(json!({"text": ""})));
        assert_eq!(sent(&fake)[1]["id"], "c1");
        // Next command reuses the same process.
        host.run_command(1, now, json!({}), 7, Some(1), None, &mut spawn).unwrap();
        assert_eq!(made.borrow().len(), 1);
    }

    #[core::prelude::v1::test]
    fn calls_sent_just_before_the_answer_are_carried_out_inside_the_command() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        let now = Instant::now();
        host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn).unwrap();
        let fake = made.borrow()[0].clone();
        let id = sent(&fake)[0]["id"].clone();
        // A plugin that does not wait for the reply before answering run_command.
        give(&fake, r#"{"id":1,"method":"insert_at_cursor","params":{"text":"x"}}"#);
        give(&fake, &format!(r#"{{"id":{id},"result":null}}"#));
        let first = host.poll(now);
        assert!(matches!(&first[..], [Output::Call { .. }]), "{first:?}");
        assert!(host.command.is_some(), "the call runs while the command is still in flight");
        let second = host.poll(now);
        assert!(matches!(&second[..], [Output::CommandDone { .. }]), "{second:?}");
        assert!(host.command.is_none());
    }

    #[core::prelude::v1::test]
    fn an_answer_over_the_line_limit_once_escaped_becomes_an_error() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        host.notify(Event::Save, json!({}), &mut spawn).unwrap();
        // 16 MB of quotes is within get_text's limit but 32 MB once each one is escaped.
        let quotes = "\"".repeat(MAX_TEXT_BYTES);
        host.reply(&json!(9), &Ok(json!({"text": quotes})));
        host.reply(&json!(10), &Ok(json!({"text": "fine"})));
        let fake = made.borrow()[0].clone();
        let lines = &fake.borrow().sent;
        assert!(lines[1].len() < 1000, "the oversized answer was not sent");
        let answer: Value = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!((answer["id"].clone(), answer["error"]["code"].clone()), (json!(9), json!(TOO_LARGE)));
        assert!(lines[2].contains("fine"));
    }

    #[core::prelude::v1::test]
    fn a_command_that_is_not_answered_in_time_fails_and_the_plugin_is_stopped() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        let now = Instant::now();
        host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn).unwrap();
        assert!(host.poll(now + Duration::from_millis(999)).is_empty());
        let outputs = host.poll(now + Duration::from_millis(1000));
        assert!(matches!(&outputs[..], [Output::CommandFailed { reason, .. }] if reason.contains("1.0 s")), "{outputs:?}");
        assert!(made.borrow()[0].borrow().stopped && !host.is_running() && host.command.is_none());
        assert_eq!(host.exits, 1);
        // A late answer goes to a process that is gone; the next use starts a new one.
        host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn).unwrap();
        assert_eq!(made.borrow().len(), 2);
    }

    #[core::prelude::v1::test]
    fn a_late_or_unknown_answer_is_reported_not_trusted() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        let now = Instant::now();
        host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn).unwrap();
        let fake = made.borrow()[0].clone();
        give(&fake, r#"{"id":12345,"result":null}"#);
        give(&fake, "garbage");
        let outputs = host.poll(now);
        assert!(matches!(&outputs[0], Output::Problem(text) if text.contains("not waiting")));
        assert!(matches!(&outputs[1], Output::Problem(text) if text.contains("cannot read")));
        assert!(host.command.is_some(), "the real command is still in flight");
    }

    #[core::prelude::v1::test]
    fn a_plugin_that_keeps_exiting_is_disabled_after_the_limit() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        let now = Instant::now();
        for round in 1..=MAX_EXITS {
            host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn).unwrap();
            let fake = made.borrow().last().unwrap().clone();
            fake.borrow_mut().inbox.push_back(FromPlugin::Exited("exit code 1".into()));
            let outputs = host.poll(now);
            assert!(matches!(&outputs[0], Output::CommandFailed { reason, .. } if reason.contains("exit code 1")), "{outputs:?}");
            assert_eq!(outputs.iter().any(|output| matches!(output, Output::Disabled(_))), round == MAX_EXITS);
        }
        assert!(matches!(host.run_command(0, now, json!({}), 1, Some(1), None, &mut spawn), Err(Refusal::Disabled(_))));
        assert!(matches!(host.notify(Event::Save, json!({}), &mut spawn), Err(Refusal::Disabled(_))));
        assert_eq!(made.borrow().len() as u32, MAX_EXITS);
    }

    #[core::prelude::v1::test]
    fn a_plugin_that_cannot_start_says_why_once() {
        let mut spawn = |_: &Manifest| -> Result<Box<dyn Link>, String> { Err("No such file or directory".into()) };
        let mut host = Host::new(demo());
        match host.run_command(0, Instant::now(), json!({}), 1, Some(1), None, &mut spawn) {
            Err(Refusal::CannotStart(reason)) => assert!(reason.contains("No such file") && reason.contains("run.sh")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(host.run_command(0, Instant::now(), json!({}), 1, Some(1), None, &mut spawn), Err(Refusal::Disabled(_))));
        assert!(host.command.is_none());
    }

    #[core::prelude::v1::test]
    fn events_go_only_to_subscribers_and_start_them_lazily() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        assert_eq!(host.notify(Event::Load, json!({"file": "/a"}), &mut spawn), Ok(false));
        assert!(made.borrow().is_empty(), "not subscribed: not started");
        assert_eq!(host.notify(Event::Save, json!({"file": "/a"}), &mut spawn), Ok(true));
        let message = &sent(&made.borrow()[0])[0];
        assert_eq!(message["method"], "on_save");
        assert_eq!(message["params"]["file"], "/a");
        assert!(message.get("id").is_none());
    }

    #[core::prelude::v1::test]
    fn an_idle_exit_is_a_notice_and_the_next_use_restarts() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        host.notify(Event::Save, json!({}), &mut spawn).unwrap();
        made.borrow()[0].borrow_mut().inbox.push_back(FromPlugin::Exited("exit code 0".into()));
        let outputs = host.poll(Instant::now());
        assert!(matches!(&outputs[..], [Output::Problem(text)] if text.contains("exited")));
        host.notify(Event::Save, json!({}), &mut spawn).unwrap();
        assert_eq!(made.borrow().len(), 2);
    }

    #[core::prelude::v1::test]
    fn a_flood_is_handled_a_slice_at_a_time() {
        let made = Rc::new(RefCell::new(Vec::new()));
        let mut spawn = spawner(made.clone());
        let mut host = Host::new(demo());
        host.notify(Event::Save, json!({}), &mut spawn).unwrap();
        let fake = made.borrow()[0].clone();
        for _ in 0..(MESSAGES_PER_POLL * 2 + 1) {
            give(&fake, "nonsense");
        }
        assert_eq!(host.poll(Instant::now()).len(), MESSAGES_PER_POLL);
        assert_eq!(host.poll(Instant::now()).len(), MESSAGES_PER_POLL);
        assert_eq!(host.poll(Instant::now()).len(), 1);
    }

    fn script_plugin(name: &str, script: &str) -> Manifest {
        let dir = std::env::temp_dir().join(format!("nanosub-plugin-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run.sh"), script).unwrap();
        Manifest {
            name: name.into(),
            dir,
            argv: vec!["/bin/sh".into(), "run.sh".into()],
            commands: vec![CommandSpec { id: "go".into(), title: "Go".into() }],
            events: vec![],
            timeout: Duration::from_secs(5),
        }
    }

    fn wait_for(process: &mut Process, count: usize) -> Vec<FromPlugin> {
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < count && Instant::now() < deadline {
            match process.poll() {
                Some(message) => got.push(message),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        got
    }

    #[core::prelude::v1::test]
    fn a_real_process_echoes_and_its_exit_is_reported() {
        let manifest = script_plugin("echo", "read -r line\nprintf '%s\\n' \"$line\"\nprintf 'not json\\n'\nexit 3\n");
        let mut process = Process::spawn(&manifest).unwrap();
        process.send(request_line(1, "run_command", json!({"x": 1})));
        let got = wait_for(&mut process, 3);
        assert!(matches!(&got[0], FromPlugin::Message(Message::Request { method, .. }) if method == "run_command"), "{got:?}");
        assert!(matches!(&got[1], FromPlugin::Malformed(_)));
        assert_eq!(got[2], FromPlugin::Exited("exit code 3".into()));
        let _ = std::fs::remove_dir_all(&manifest.dir);
    }

    #[core::prelude::v1::test]
    fn stopping_a_process_also_stops_what_it_started() {
        let manifest = script_plugin("group", "sleep 30 &\necho $! > child.pid\nprintf '{\"method\":\"ready\"}\\n'\nwait\n");
        let mut process = Process::spawn(&manifest).unwrap();
        assert_eq!(wait_for(&mut process, 1).len(), 1);
        let pid: i32 = std::fs::read_to_string(manifest.dir.join("child.pid")).unwrap().trim().parse().unwrap();
        process.stop();
        let deadline = Instant::now() + Duration::from_secs(3);
        // SAFETY: signal 0 only checks whether the process exists.
        while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "the grandchild sleep is gone");
        let _ = std::fs::remove_dir_all(&manifest.dir);
    }

    #[core::prelude::v1::test]
    fn a_missing_program_cannot_spawn() {
        let mut manifest = script_plugin("missing", "");
        manifest.argv = vec![manifest.dir.join("nope.sh").to_string_lossy().into_owned()];
        assert!(Process::spawn(&manifest).is_err());
        let _ = std::fs::remove_dir_all(&manifest.dir);
    }
}
