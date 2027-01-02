//! What the hub and the programs in its terminal tell each other over a private Unix socket, one
//! JSON value per line. Both ends use this file. The first line of a connection says who calls.
//! No secret goes over it.

use crate::terminal::Mode;
use crate::util;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The path of the socket, for the programs in the terminal.
pub const SOCKET_ENV: &str = "DTECH_AIDLC_ASSISTANT_SOCKET";
/// The program that the chat mod starts as its helper.
pub const LINK_ENV: &str = "DTECH_AIDLC_ASSISTANT_LINK";

/// macOS allows 104 bytes for the path of a socket, with the closing zero.
const MAX_SOCKET_PATH: usize = 103;
/// The longest line. A hook names the whole result of a tool.
const MAX_LINE: u64 = 64 * 1024 * 1024;

/// The start of the name of a [`Folder`]; a random number follows.
const FOLDER: &str = "dtech-aidlc-";

/// The private folder of one terminal: the socket, and what the launcher writes for Claude Code.
/// It is deleted when this is dropped.
pub struct Folder(PathBuf);

impl Folder {
    /// The folder, which only this user can enter, and its listening socket.
    pub fn create() -> io::Result<(Folder, UnixListener)> {
        Folder::create_in(&std::env::temp_dir())
    }

    fn create_in(temp: &Path) -> io::Result<(Folder, UnixListener)> {
        let random = util::uuid_v4().map_err(|e| io::Error::other(e.to_string()))?;
        let name = format!("{FOLDER}{}", random.replace('-', ""));
        let fits = |f: &Path| socket_in(f).as_os_str().len() <= MAX_SOCKET_PATH;
        let mut path = temp.join(&name);
        if !fits(&path) {
            path = Path::new("/tmp").join(name);
        }
        // Fails when it exists, so nobody can have prepared it.
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let folder = Folder(path);
        let listener = UnixListener::bind(folder.socket())?;
        std::fs::set_permissions(folder.socket(), std::fs::Permissions::from_mode(0o600))?;
        Ok((folder, listener))
    }

    pub fn socket(&self) -> PathBuf {
        socket_in(&self.0)
    }

    /// Deletes the folders of hubs that were killed. Can wait for a hub that is very busy.
    pub fn delete_left_over() {
        for temp in [std::env::temp_dir(), "/tmp".into()] {
            Folder::delete_left_over_in(&temp);
        }
    }

    fn delete_left_over_in(temp: &Path) {
        for entry in std::fs::read_dir(temp).into_iter().flatten().flatten() {
            if is_left_over(&entry.path()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Whether `path` is surely the folder of a hub of this user that does not run any more: it looks in
/// every way like one that [`Folder::create`] made, and nobody listens on its socket.
fn is_left_over(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str());
    let number = name
        .and_then(|n| n.strip_prefix(FOLDER))
        .unwrap_or_default();
    if number.len() != 32 || !number.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let own = rustix::process::geteuid().as_raw();
    // Never through a link.
    let known = |path: &Path| {
        std::fs::symlink_metadata(path)
            .ok()
            .filter(|m| m.uid() == own)
    };
    let is_private = known(path).is_some_and(|m| m.is_dir() && m.mode() & 0o777 == 0o700);
    let socket = socket_in(path);
    is_private
        && known(&socket).is_some_and(|m| m.file_type().is_socket())
        && UnixStream::connect(&socket).is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused)
}

fn socket_in(folder: &Path) -> PathBuf {
    folder.join("hub.sock")
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One end of a connection.
pub struct Connection {
    reader: BufReader<UnixStream>,
}

impl Connection {
    pub fn new(stream: UnixStream) -> Connection {
        Connection {
            reader: BufReader::new(stream),
        }
    }

    /// Connects to the hub and says who calls.
    pub fn to_hub(socket: &Path, caller: &Caller) -> io::Result<Connection> {
        let mut hub = Connection::new(UnixStream::connect(socket)?);
        hub.send(&caller.to_json())?;
        Ok(hub)
    }

    pub fn send(&mut self, value: &Value) -> io::Result<()> {
        send_line(self.reader.get_mut(), value)
    }

    /// The next line; none when the other end is gone.
    pub fn receive(&mut self) -> io::Result<Option<Value>> {
        let mut line = Vec::new();
        let mut limited = (&mut self.reader).take(MAX_LINE);
        if limited.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        serde_json::from_slice(&line)
            .map(Some)
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    /// Whether the other end, which sends nothing more, is gone before `limit` is over.
    pub fn ends_within(&mut self, limit: Duration) -> bool {
        let is_late = |e: io::Error| {
            use io::ErrorKind::{TimedOut, WouldBlock};
            matches!(e.kind(), TimedOut | WouldBlock)
        };
        let limited = self.reader.get_ref().set_read_timeout(Some(limit));
        limited.is_ok() && !self.receive().is_err_and(is_late)
    }

    /// A second handle that only sends.
    pub fn sender(&self) -> io::Result<UnixStream> {
        self.reader.get_ref().try_clone()
    }
}

/// Writes `value` as one line.
pub fn send_line(to: &mut impl Write, value: &Value) -> io::Result<()> {
    to.write_all(format!("{value}\n").as_bytes())?;
    to.flush()
}

/// Who opened a connection.
#[derive(Clone, Debug, PartialEq)]
pub enum Caller {
    /// Stays connected as long as Claude Code runs, and gets a [`Start`] or a [`refusal`].
    Launcher { pid: u32, resume: Option<String> },
    /// A hook of Claude Code with its input. It waits for a [`hook_answer`].
    Hook(Value),
    /// The helper of the chat mod. The hub sends it messages, and it sends [`ModSays`].
    Mod,
    /// The hub's tool server of the Claude Code that is `run`. It asks for the [`current_chat`].
    Tools { run: u64 },
}

impl Caller {
    fn to_json(&self) -> Value {
        match self {
            Caller::Launcher { pid, resume } => {
                json!({"caller": "launcher", "pid": pid, "resume": resume})
            }
            Caller::Hook(input) => json!({"caller": "hook", "input": input}),
            Caller::Mod => json!({"caller": "mod"}),
            Caller::Tools { run } => json!({"caller": "tools", "run": run}),
        }
    }

    pub fn from_json(v: &Value) -> Option<Caller> {
        match v["caller"].as_str()? {
            "launcher" => Some(Caller::Launcher {
                pid: u32::try_from(v["pid"].as_u64()?).ok()?,
                resume: v["resume"].as_str().map(str::to_owned),
            }),
            "hook" => Some(Caller::Hook(v["input"].clone())),
            "mod" => Some(Caller::Mod),
            "tools" => Some(Caller::Tools {
                run: v["run"].as_u64()?,
            }),
            _ => None,
        }
    }
}

/// What the launcher needs to start Claude Code as the hub would: the hub's own environment is not
/// in the shell.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    /// The path of the hub's `claude`.
    pub claude: PathBuf,
    pub telemetry: bool,
    pub hub: PathBuf,
    pub home: PathBuf,
    /// The id of the session and of its chat.
    pub session: String,
    /// Names this start of Claude Code, also after `/clear` has changed the session.
    pub run: u64,
    pub mode: Mode,
    /// Claude Code's configuration folder.
    pub config: PathBuf,
    /// Whether the hub has `CLAUDE_CONFIG_DIR`. Setting it moves more than that folder, so Claude
    /// Code gets it only then.
    pub config_is_set: bool,
}

impl Start {
    pub fn to_json(&self) -> Value {
        json!({"claude": self.claude, "telemetry": self.telemetry, "hub": self.hub,
            "home": self.home, "session": self.session, "run": self.run, "mode": self.mode.as_str(),
            "config": self.config, "config_is_set": self.config_is_set})
    }

    /// The start data, or why the hub refuses.
    pub fn from_json(v: &Value) -> Result<Start, String> {
        if let Some(why) = v["refused"].as_str() {
            return Err(why.to_owned());
        }
        let read = || {
            let path = |name: &str| v[name].as_str().map(PathBuf::from);
            Some(Start {
                claude: path("claude")?,
                telemetry: v["telemetry"].as_bool()?,
                hub: path("hub")?,
                home: path("home")?,
                session: v["session"].as_str()?.to_owned(),
                run: v["run"].as_u64()?,
                mode: Mode::parse(v["mode"].as_str()?)?,
                config: path("config")?,
                config_is_set: v["config_is_set"].as_bool()?,
            })
        };
        read().ok_or_else(|| "the hub sent an answer that this program does not know".into())
    }
}

/// The hub's answer to a launcher that may not start Claude Code.
pub fn refusal(why: &str) -> Value {
    json!({ "refused": why })
}

/// What the launcher reports after it got the start data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    /// The installed Claude Code is too old and was not started.
    TooOld,
    Started,
}

impl Report {
    pub fn to_json(self) -> Value {
        match self {
            Report::TooOld => json!({"report": "too_old"}),
            Report::Started => json!({"report": "started"}),
        }
    }

    pub fn from_json(v: &Value) -> Option<Report> {
        match v["report"].as_str()? {
            "too_old" => Some(Report::TooOld),
            "started" => Some(Report::Started),
            _ => None,
        }
    }
}

// Hooks

/// The events of Claude Code that the hub hears.
pub const HOOKS: [&str; 10] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "MessageDisplay",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Stop",
    "StopFailure",
];

/// What the `UserPromptSubmit` hook prints to tell Claude `note` beside the prompt.
pub fn beside_the_prompt(note: &str) -> Value {
    json!({"hookSpecificOutput":
        {"hookEventName": "UserPromptSubmit", "additionalContext": note}})
}

/// What the `PermissionRequest` hook prints to allow a tool, with `input` if that differs from what
/// Claude asked for.
pub fn allow(input: Option<Value>) -> Value {
    let mut decision = json!({"behavior": "allow"});
    if let Some(input) = input {
        decision["updatedInput"] = input;
    }
    decided(&decision)
}

/// What the `PermissionRequest` hook prints to refuse a tool; Claude reads `why`.
pub fn deny(why: &str) -> Value {
    decided(&json!({"behavior": "deny", "message": why}))
}

fn decided(decision: &Value) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
}

/// What the hook prints for Claude Code; nothing for `None`.
pub fn hook_answer(output: Option<Value>) -> Value {
    json!({ "output": output })
}

/// `dtech-aidlc-web assistant-hook`: gives the hook's input to the hub and its answer to Claude
/// Code. Without an answer it prints nothing, which allows nothing.
pub fn run_hook(socket: &Path, input: impl Read, mut output: impl Write) -> io::Result<()> {
    let input: Value = serde_json::from_reader(input)?;
    let mut hub = Connection::to_hub(socket, &Caller::Hook(input))?;
    match hub.receive()? {
        Some(answer) if !answer["output"].is_null() => send_line(&mut output, &answer["output"]),
        _ => Ok(()),
    }
}

// The tool server

/// The hub's answer to [`Caller::Tools`]; none when that Claude Code runs no more.
pub fn chat_answer(chat: Option<&str>) -> Value {
    json!({ "chat": chat })
}

/// The chat of `run` now: `/clear` and `/resume` change it while the tool server runs.
pub fn current_chat(socket: &Path, run: u64) -> io::Result<Option<String>> {
    let mut hub = Connection::to_hub(socket, &Caller::Tools { run })?;
    let answer = hub.receive()?.unwrap_or_default();
    Ok(answer["chat"].as_str().map(str::to_owned))
}

// The chat mod

/// `dtech-aidlc-web assistant-link`: carries the lines between the chat mod and the hub, until one
/// of them is gone.
pub fn run_mod_helper(socket: &Path) -> io::Result<()> {
    let hub = Connection::to_hub(socket, &Caller::Mod)?;
    let mut to_hub = hub.sender()?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut to_hub);
        // Claude Code has ended.
        std::process::exit(0);
    });
    let (mut lines, mut out) = (hub.reader, io::stdout().lock());
    let mut line = Vec::new();
    while lines.read_until(b'\n', &mut line)? > 0 {
        out.write_all(&line)?;
        out.flush()?;
        line.clear();
    }
    Ok(())
}

/// A chat message for the mod.
pub fn message(id: i64, text: &str) -> Value {
    json!({"id": id, "text": text})
}

/// Stop for the mod.
pub fn stop(id: u64) -> Value {
    json!({"id": id, "stop": true})
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModSays {
    /// A turn of the main conversation started or ended.
    Turn(bool),
    /// It keeps the message until the turn ends.
    Waits(i64),
    /// Claude Code took this text.
    Entered(i64, String),
    /// Claude Code refused the message, for this reason.
    Dropped(i64, String),
    /// The message that waited comes back because of Stop.
    Back(i64),
    /// Its answer to Stop: whether a reply ran and was ended, and the messages that Claude Code has
    /// already.
    Stopped {
        id: u64,
        stopped: bool,
        held: Vec<i64>,
    },
    /// Its second answer to Stop: whether every command of the reply was ended.
    CommandsEnded(bool),
    /// It does not listen on this connection any more, and opens another one.
    Lost,
}

impl ModSays {
    pub fn from_json(v: &Value) -> Option<ModSays> {
        if let Some(runs) = v["turn"].as_bool() {
            return Some(ModSays::Turn(runs));
        }
        if let Some(stopped) = v["stopped"].as_bool() {
            let held = v["held"].as_array()?.iter();
            return Some(ModSays::Stopped {
                id: v["id"].as_u64()?,
                stopped,
                held: held.filter_map(Value::as_i64).collect(),
            });
        }
        if let Some(commands) = v["ended"].as_array() {
            return Some(ModSays::CommandsEnded(
                commands.iter().all(|c| c["ok"] == true),
            ));
        }
        if v["lost"] == true {
            return Some(ModSays::Lost);
        }
        let (id, text) = (v["id"].as_i64()?, |name: &str| v[name].as_str());
        if let Some(entered) = text("entered") {
            Some(ModSays::Entered(id, entered.to_owned()))
        } else if let Some(why) = text("drop") {
            Some(ModSays::Dropped(id, why.to_owned()))
        } else if v["waits"] == true {
            Some(ModSays::Waits(id))
        } else if v["back"] == true {
            Some(ModSays::Back(id))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn socket_path_is_private_and_short() {
        let long = std::env::temp_dir().join(format!("{}-{}", "x".repeat(90), util::uniq()));
        std::fs::create_dir_all(&long).unwrap();
        for temp in [std::env::temp_dir(), long.clone()] {
            let (folder, _listener) = Folder::create_in(&temp).unwrap();

            assert!(folder.socket().as_os_str().len() < 104);
            assert_eq!((mode(&folder.0), mode(&folder.socket())), (0o700, 0o600));

            let path = folder.0.clone();
            drop(folder);
            assert!(!path.exists());
        }
        std::fs::remove_dir_all(long).unwrap();
    }

    #[test]
    fn only_folders_of_hubs_that_do_not_run_are_deleted() {
        let temp = std::env::temp_dir().join(util::uniq());
        std::fs::create_dir_all(&temp).unwrap();
        let (running, _listener) = Folder::create_in(&temp).unwrap();
        // As after `kill -9`: nobody listens, and nobody deleted it.
        let (killed, listener) = Folder::create_in(&temp).unwrap();
        drop(listener);
        let killed = std::mem::ManuallyDrop::new(killed);
        // Without a socket, with other rights, with another name: not surely ours.
        let random = |c: &str| temp.join(format!("{FOLDER}{}", c.repeat(32)));
        let without = random("a");
        std::fs::create_dir(&without).unwrap();
        std::fs::set_permissions(&without, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (open, other_name) = (random("b"), temp.join("dtech-aidlc-build"));
        for (folder, mode) in [(&open, 0o755), (&other_name, 0o700)] {
            std::fs::create_dir(folder).unwrap();
            drop(UnixListener::bind(socket_in(folder)).unwrap());
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let link = random("c");
        std::os::unix::fs::symlink(&other_name, &link).unwrap();

        Folder::delete_left_over_in(&temp);

        assert!(!killed.0.exists());
        for kept in [&running.0, &without, &open, &other_name, &link] {
            assert!(kept.exists(), "{}", kept.display());
        }
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn launcher_and_hub_read_what_the_other_wrote() {
        let (folder, listener) = Folder::create_in(&std::env::temp_dir()).unwrap();
        let caller = Caller::Launcher {
            pid: 7,
            resume: Some("a-1".into()),
        };
        let start = Start {
            claude: "/opt/claude".into(),
            telemetry: false,
            hub: "/hub".into(),
            home: "/home".into(),
            session: "a-1".into(),
            run: 7,
            mode: Mode::Skip,
            config: "/config".into(),
            config_is_set: true,
        };

        let mut launcher = Connection::to_hub(&folder.socket(), &caller).unwrap();
        let mut hub = Connection::new(listener.accept().unwrap().0);
        let heard = hub.receive().unwrap().unwrap();
        hub.send(&start.to_json()).unwrap();
        let answer = launcher.receive().unwrap().unwrap();
        drop(launcher);

        assert_eq!(Caller::from_json(&heard), Some(caller));
        assert_eq!(Start::from_json(&answer), Ok(start));
        assert_eq!(
            Start::from_json(&refusal("It runs already.")),
            Err("It runs already.".into())
        );
        assert!(hub.receive().unwrap().is_none());
    }

    #[test]
    fn hook_prints_only_what_the_hub_answers() {
        for (answer, printed) in [(Some(json!({"a": 1})), "{\"a\":1}\n"), (None, "")] {
            let (folder, listener) = Folder::create_in(&std::env::temp_dir()).unwrap();
            let hub = std::thread::spawn(move || {
                let mut hook = Connection::new(listener.accept().unwrap().0);
                let heard = hook.receive().unwrap().unwrap();
                hook.send(&hook_answer(answer)).unwrap();
                Caller::from_json(&heard)
            });

            let mut output = Vec::new();
            run_hook(&folder.socket(), &br#"{"x":2}"#[..], &mut output).unwrap();

            assert_eq!(hub.join().unwrap(), Some(Caller::Hook(json!({"x": 2}))));
            assert_eq!(String::from_utf8(output).unwrap(), printed);
        }
    }

    #[test]
    fn tool_server_asks_for_the_chat_of_its_run() {
        for chat in [Some("b-2"), None] {
            let (folder, listener) = Folder::create_in(&std::env::temp_dir()).unwrap();
            let hub = std::thread::spawn(move || {
                let mut tools = Connection::new(listener.accept().unwrap().0);
                let heard = tools.receive().unwrap().unwrap();
                tools.send(&chat_answer(chat)).unwrap();
                Caller::from_json(&heard)
            });

            let answer = current_chat(&folder.socket(), 7).unwrap();

            assert_eq!(answer.as_deref(), chat);
            assert_eq!(hub.join().unwrap(), Some(Caller::Tools { run: 7 }));
        }
    }

    #[test]
    fn mod_lines_are_read_as_the_mod_writes_them() {
        let read = |v: Value| ModSays::from_json(&v);

        assert_eq!(read(json!({"turn": false})), Some(ModSays::Turn(false)));
        assert_eq!(
            read(json!({"id": 3, "waits": true})),
            Some(ModSays::Waits(3))
        );
        assert_eq!(
            read(json!({"id": 3, "entered": "hi"})),
            Some(ModSays::Entered(3, "hi".into()))
        );
        assert_eq!(
            read(json!({"id": 3, "drop": "busy"})),
            Some(ModSays::Dropped(3, "busy".into()))
        );
        assert_eq!(read(json!({"id": 3, "back": true})), Some(ModSays::Back(3)));
        assert_eq!(
            read(json!({"id": 4, "stopped": true, "held": [3]})),
            Some(ModSays::Stopped {
                id: 4,
                stopped: true,
                held: vec![3]
            })
        );
        for (commands, all) in [
            (json!([]), true),
            (json!([{"task": "b1", "ok": true}]), true),
            (
                json!([{"task": "b1", "ok": true}, {"task": "b2", "ok": false}]),
                false,
            ),
        ] {
            assert_eq!(
                read(json!({"id": 4, "ended": commands})),
                Some(ModSays::CommandsEnded(all))
            );
        }
        assert_eq!(read(json!({"lost": true})), Some(ModSays::Lost));
        assert_eq!(read(json!({"id": 3})), None);
    }
}
