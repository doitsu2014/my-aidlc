//! `dtech-aidlc-web claude`: starts the real Claude Code in the hub's terminal, as the hub would,
//! and waits for its end. It types nothing. Its connection to the hub stays open as long as Claude
//! Code runs, so the hub also sees the end after `kill -9`.

use crate::keychain::{self, Keychain};
use crate::spawn::{self, ChatSession, SessionEnv, SessionFiles};
use crate::terminal_link::{Caller, Connection, Report, Start, HOOKS, LINK_ENV, SOCKET_ENV};
use crate::{assistant, assistant_run, home, session_usage, terminal};
use rustix::process::{kill_process_group, waitpid, Pid, Signal, WaitOptions, WaitStatus};
use rustix::termios::{isatty, tcsetpgrp};
use serde_json::{json, Map, Value};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The oldest Claude Code that the chat was tried with.
const OLDEST: [u32; 3] = [2, 1, 352];
/// Claude Code stopped itself after Ctrl+Z: time to say so before it goes on.
const STOPPED: Duration = Duration::from_millis(300);
/// What a crashed Claude Code can leave behind: bracketed paste, mouse and focus reports, key
/// modes, a hidden cursor and colours.
const TERMINAL_RESET: &str = "\x1b[?2004l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[<u\x1b[>4m\x1b[?25h\x1b[0m";

/// The chat mod, as Claude Code finds its files.
const CHAT_MOD: [(&str, &str); 3] = [
    (
        ".claude-plugin/plugin.json",
        include_str!("terminal_mod/plugin.json"),
    ),
    ("hooks/hooks.json", include_str!("terminal_mod/hooks.json")),
    (
        "hooks/register.js",
        include_str!("terminal_mod/register.js"),
    ),
];
/// How long Claude Code waits for a hook, in seconds. The hub answers much sooner.
const HOOK_TIMEOUT: u32 = 60;
/// For a permission prompt, which waits for a person. The hub gives up a little earlier.
const PROMPT_TIMEOUT: u32 = 600;

type Env = Vec<(String, String)>;

/// Claude Code watches the folder of `--plugin-dir`, and its own first files in there can make it
/// load the chat mod a second time. That one would know neither the turn nor the messages.
const NO_RELOAD: (&str, &str) = ("CLAUDE_CODE_PLUGIN_DIR_WATCH", "0");

const TELEMETRY_OFF: [&str; 2] = ["DTECH_AIDLC_TELEMETRY", "off"];

/// Runs Claude Code with a new chat, or with the chat `resume`; the exit code. `env` is that of
/// this process.
pub fn run(resume: Option<&str>, env: &[(String, String)]) -> u8 {
    match launch(resume, env) {
        Ok(code) => code,
        Err(why) => {
            eprintln!("dtech-aidlc-web: {why}");
            1
        }
    }
}

fn launch(resume: Option<&str>, env: &[(String, String)]) -> Result<u8, String> {
    let socket = env.iter().find(|(name, _)| name == SOCKET_ENV);
    let (Some((_, socket)), true) = (socket, isatty(io::stdin())) else {
        return Err("this command works only in Terminal view of the hub".into());
    };
    let socket = PathBuf::from(socket);
    let program = std::env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    let caller = Caller::Launcher {
        pid: std::process::id(),
        resume: resume.map(str::to_owned),
    };
    let lost = |e: io::Error| format!("cannot talk to the hub: {e}");
    let mut hub = Connection::to_hub(&socket, &caller).map_err(lost)?;
    let answer = hub.receive().map_err(lost)?;
    let start = Start::from_json(&answer.ok_or("the hub did not answer")?)?;
    // The memory and the tools are read from the database that the variables name.
    if home::dir()? != start.home {
        return Err("DTECH_AIDLC_HOME was changed in this shell; open the terminal again".into());
    }

    let session = session_env(&start, env, &socket, &program)?;
    let version = version(&start.claude, &session.vars)?;
    if version < OLDEST {
        hub.send(&Report::TooOld.to_json()).map_err(lost)?;
        let text = |v: [u32; 3]| v.map(|n| n.to_string()).join(".");
        return Err(format!(
            "Claude Code {} is too old for the Assistant: it needs {} or newer",
            text(version),
            text(OLDEST)
        ));
    }
    let command = command(&start, env, &session, &socket, &program)?;
    run_in_terminal(command, hub)
        .map_err(|e| format!("cannot start {}: {e}", start.claude.display()))
}

/// The environment of Claude Code. The AI key goes only there, not to the shell. For an OpenAI
/// profile the local `ai_proxy` runs in this process, which lives as long as Claude Code.
fn session_env(
    start: &Start,
    env: &[(String, String)],
    socket: &Path,
    program: &Path,
) -> Result<SessionEnv, String> {
    let keychain = Keychain::from_env(env);
    let mut session = spawn::ai_env(&start.hub, &start.home, env, &keychain, None)?;
    let text = |path: &Path| path.display().to_string();
    let mut add: Env = spawn::CHAT_ENV
        .into_iter()
        .chain([NO_RELOAD])
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    add.push((SOCKET_ENV.into(), text(socket)));
    add.push((LINK_ENV.into(), text(program)));
    if start.config_is_set {
        add.push(("CLAUDE_CONFIG_DIR".into(), text(&start.config)));
    }
    if !start.telemetry {
        let [name, value] = TELEMETRY_OFF;
        add.push((name.into(), value.into()));
    }
    session.vars.retain(|(name, _)| {
        !assistant_run::LEFT_OUT.contains(&name.as_str()) && !add.iter().any(|(n, _)| n == name)
    });
    session.vars.extend(add);
    Ok(session)
}

/// What `claude --version` says.
fn version(claude: &Path, env: &[(String, String)]) -> Result<[u32; 3], String> {
    let output = Command::new(claude)
        .arg("--version")
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot start {}: {e}", claude.display()))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    parse_version(&text).ok_or_else(|| {
        format!(
            "{} does not say which version it is: {}",
            claude.display(),
            text.trim()
        )
    })
}

/// `2.1.352 (Claude Code)`.
fn parse_version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split_whitespace().next()?.split('.');
    let mut number = || parts.next()?.parse().ok();
    Some([number()?, number()?, number()?])
}

/// Claude Code with the files it reads, which go into the private folder of `socket`.
fn command(
    start: &Start,
    env: &[(String, String)],
    session: &SessionEnv,
    socket: &Path,
    program: &Path,
) -> Result<Command, String> {
    let folder = socket.parent().unwrap_or(Path::new("/"));
    let memory = assistant::saved_memory(&start.hub).map_err(|e| e.message)?;
    let options = spawn::chat_profile_env(&start.hub, &session.profile);
    let settings = spawn::assistant_settings(&start.home, &start.hub, hooks(program), &options);
    let tools = tool_server(start, env, socket, program);
    let file = |name: &str, text: &str| {
        let path = folder.join(name);
        write_private(&path, text)
            .map(|()| path)
            .map_err(|e| format!("cannot write {name}: {e}"))
    };
    let plugin = folder.join("mod");
    write_chat_mod(&plugin).map_err(|e| format!("cannot write the chat mod: {e}"))?;
    let files = SessionFiles {
        plugin: &plugin,
        settings: &file("settings.json", &settings.to_string())?,
        mcp: &file("mcp.json", &tools.to_string())?,
        system: &file("system.md", &assistant_run::session_prompt(&memory))?,
    };
    // `--resume` fails for a session in which nothing was said yet.
    let was_used = session_usage::runner_transcript(&start.config, &start.session).is_some();
    let id = if was_used {
        ChatSession::Resume(&start.session)
    } else {
        ChatSession::New(&start.session)
    };
    let work = assistant_run::work_folder(&start.home, &start.hub);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&work)
        .map_err(|e| format!("cannot make {}: {e}", work.display()))?;
    let mut command = Command::new(&start.claude);
    command
        .args(spawn::session_argv(
            &session.profile,
            id,
            start.mode,
            &files,
        ))
        .env_clear()
        .envs(session.vars.iter().map(|(name, value)| (name, value)))
        .current_dir(work);
    Ok(command)
}

/// The hub's tool server. It reads the secrets itself to mask them, so it is told where they are;
/// the values are in no file and no argument. It asks the hub at `socket` for the chat of its run.
fn tool_server(start: &Start, env: &[(String, String)], socket: &Path, program: &Path) -> Value {
    let mut places: Map<String, Value> = env
        .iter()
        .filter(|(name, _)| name == "DTECH_AIDLC_HOME" || keychain::is_place(name))
        .map(|(name, value)| (name.clone(), json!(value)))
        .collect();
    places.insert(SOCKET_ENV.into(), json!(socket));
    if !start.telemetry {
        let [name, value] = TELEMETRY_OFF;
        places.insert(name.into(), json!(value));
    }
    let arguments = json!([
        "assistant-tools",
        "--hub",
        start.hub,
        "--run",
        start.run.to_string()
    ]);
    let server = json!({"command": program, "args": arguments, "env": places});
    json!({"mcpServers": {assistant_run::SERVER: server}})
}

/// The hooks that report to the hub.
fn hooks(program: &Path) -> Value {
    let command = format!("{} assistant-hook", quoted(&program.display().to_string()));
    let hook = |name: &str| {
        let timeout = match name {
            "PermissionRequest" => PROMPT_TIMEOUT,
            _ => HOOK_TIMEOUT,
        };
        json!([{"hooks": [{"type": "command", "command": command, "timeout": timeout}]}])
    };
    HOOKS
        .iter()
        .map(|name| ((*name).to_owned(), hook(name)))
        .collect()
}

/// The word that a shell reads as exactly `text`.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn write_chat_mod(folder: &Path) -> io::Result<()> {
    for (name, text) in CHAT_MOD {
        let path = folder.join(name);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path.parent().unwrap_or(folder))?;
        write_private(&path, text)?;
    }
    Ok(())
}

fn write_private(path: &Path, text: &str) -> io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Gives the terminal to `command`, wakes it after Ctrl+Z and restores the terminal at its end. It
/// ends when the hub is gone. The exit code.
fn run_in_terminal(mut command: Command, mut hub: Connection) -> io::Result<u8> {
    let modes = saved_modes()?;
    let child = command.process_group(0).spawn()?;
    let claude = Pid::from_child(&child);
    // It can have ended already. Until this call a read stops it, and the loop below wakes it.
    let _ = tcsetpgrp(io::stdin(), claude);
    let has_ended = Arc::new(AtomicBool::new(false));
    // When the hub is gone, `watch_hub` sees it too.
    let _ = hub.send(&Report::Started.to_json());
    let ended = Arc::clone(&has_ended);
    std::thread::spawn(move || watch_hub(hub, claude, &ended));

    let status = wait_awake(claude);
    has_ended.store(true, Ordering::SeqCst);
    restore(&modes);
    let status = status?;
    let code = status
        .exit_status()
        .or(status.terminating_signal().map(|s| 128 + s));
    Ok(code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

/// Until the program ended. Nobody could type `fg` for it, because the shell waits for this one.
fn wait_awake(claude: Pid) -> io::Result<WaitStatus> {
    loop {
        match waitpid(Some(claude), WaitOptions::UNTRACED) {
            Ok(Some((_, status))) if status.stopped() => {
                std::thread::sleep(STOPPED);
                let _ = kill_process_group(claude, Signal::CONT);
            }
            Ok(Some((_, status))) => return Ok(status),
            Ok(None) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Reads until the hub is gone, and then ends the process group of Claude Code.
fn watch_hub(mut hub: Connection, claude: Pid, has_ended: &AtomicBool) {
    while let Ok(Some(_)) = hub.receive() {}
    for (signals, wait) in [
        (&[Signal::HUP, Signal::CONT][..], terminal::HANGUP_MS),
        (&[Signal::KILL], 0),
    ] {
        if has_ended.load(Ordering::SeqCst) {
            return;
        }
        for signal in signals {
            let _ = kill_process_group(claude, *signal);
        }
        std::thread::sleep(Duration::from_millis(wait.unsigned_abs()));
    }
}

/// The modes of the terminal, in the form that `stty` takes back.
fn saved_modes() -> io::Result<String> {
    let output = Command::new("stty")
        .arg("-g")
        .stdin(Stdio::inherit())
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The terminal still belongs to the group of Claude Code, and setting its modes from another one
/// stops a program that does not ignore `SIGTTOU`: only `sh` can do that without `unsafe`. The
/// shell takes the terminal back itself.
fn restore(modes: &str) {
    let _ = Command::new("sh")
        .args(["-c", "trap '' TTOU; stty \"$1\"", "sh", modes])
        .status();
    let mut out = io::stdout().lock();
    let _ = out.write_all(TERMINAL_RESET.as_bytes());
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Mode;
    use crate::util;

    #[test]
    fn permission_hook_has_600_seconds() {
        let hooks = hooks(Path::new("/web"));
        for name in HOOKS {
            let expected = if name == "PermissionRequest" { 600 } else { 60 };
            assert_eq!(hooks[name][0]["hooks"][0]["timeout"], expected, "{name}");
        }
    }

    #[test]
    fn parse_version_reads_the_first_word() {
        assert_eq!(parse_version("2.1.352 (Claude Code)\n"), Some([2, 1, 352]));
        assert!(parse_version("2.1.99 (Claude Code)").unwrap() < OLDEST);
        assert!(parse_version("2.2.0").unwrap() > OLDEST);
        for text in ["", "claude", "2.1", "2.x.1"] {
            assert_eq!(parse_version(text), None, "{text:?}");
        }
    }

    /// A hub and the start data of a hub with or without its own configuration folder.
    fn start(config_is_set: bool, telemetry: bool) -> Start {
        let root = std::env::temp_dir().join(format!("dtech-launcher-{}", util::uniq()));
        std::fs::create_dir_all(root.join("hub/.dtech-aidlc")).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        Start {
            claude: "claude".into(),
            telemetry,
            hub: root.join("hub"),
            home: root.join("home"),
            session: "a-1".into(),
            run: 7,
            mode: Mode::Manual,
            config: root.join("config"),
            config_is_set,
        }
    }

    fn value<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
        let mut found = env.iter().filter(|(n, _)| n == name);
        let value = found.next().map(|(_, v)| v.as_str());
        assert!(found.next().is_none(), "{name} twice");
        value
    }

    #[test]
    fn session_env_has_link_socket_config_and_kept_switches() {
        let start = start(true, false);
        // What a person could have exported in the shell.
        let shell: Env = [
            ("HOME", "/person"),
            ("PATH", "/bin"),
            ("CLAUDE_CONFIG_DIR", "/elsewhere"),
            ("DTECH_AIDLC_TELEMETRY", "on"),
            ("DTECH_AIDLC_FAKE_KEYCHAIN", "missing"),
            ("ANTHROPIC_BASE_URL", "http://elsewhere.example"),
            ("SSH_AUTH_SOCK", "/agent"),
        ]
        .map(|(n, v)| (n.to_owned(), v.to_owned()))
        .into();

        let env = session_env(&start, &shell, Path::new("/p/hub.sock"), Path::new("/web"))
            .unwrap()
            .vars;

        assert_eq!(value(&env, SOCKET_ENV), Some("/p/hub.sock"));
        assert_eq!(value(&env, LINK_ENV), Some("/web"));
        assert_eq!(
            value(&env, "CLAUDE_CONFIG_DIR"),
            Some(start.config.to_str().unwrap())
        );
        assert_eq!(value(&env, "DTECH_AIDLC_TELEMETRY"), Some("off"));
        for (name, switch) in spawn::CHAT_ENV.into_iter().chain([NO_RELOAD]) {
            assert_eq!(value(&env, name), Some(switch));
        }
        for name in ["ANTHROPIC_BASE_URL", "SSH_AUTH_SOCK", "DTECH_AIDLC_ROOT"] {
            assert_eq!(value(&env, name), None, "{name}");
        }
    }

    #[test]
    fn session_env_without_a_config_folder_of_the_hub_has_none() {
        let start = start(false, true);
        let shell: Env = vec![("CLAUDE_CONFIG_DIR".into(), "/elsewhere".into())];

        let env = session_env(&start, &shell, Path::new("/s"), Path::new("/web"))
            .unwrap()
            .vars;

        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), None);
        assert_eq!(value(&env, "DTECH_AIDLC_TELEMETRY"), None);
    }

    #[test]
    fn tool_server_gets_the_places_and_no_secret() {
        let env: Env = [
            ("DTECH_AIDLC_HOME", "/home"),
            ("DTECH_AIDLC_SECRET_DIR", "/secrets"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/bus"),
            ("XDG_RUNTIME_DIR", "/run/1"),
            ("ANTHROPIC_API_KEY", "sk-test-not-for-a-file"),
        ]
        .map(|(n, v)| (n.to_owned(), v.to_owned()))
        .into();

        let config = tool_server(
            &start(false, false),
            &env,
            Path::new("/p/hub.sock"),
            Path::new("/web"),
        );

        let server = &config["mcpServers"]["hub"];
        assert_eq!(
            server["env"],
            json!({"DTECH_AIDLC_HOME": "/home", "DTECH_AIDLC_SECRET_DIR": "/secrets",
                "DBUS_SESSION_BUS_ADDRESS": "unix:path=/bus", "XDG_RUNTIME_DIR": "/run/1",
                "DTECH_AIDLC_ASSISTANT_SOCKET": "/p/hub.sock", "DTECH_AIDLC_TELEMETRY": "off"})
        );
        let arguments = server["args"].as_array().unwrap();
        assert_eq!(arguments[3..], [json!("--run"), json!("7")]);
    }
}
