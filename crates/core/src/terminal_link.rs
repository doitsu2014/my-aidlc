//! What the hub and the programs in its terminal tell each other over a private Unix socket, one
//! JSON value per line. Both ends use this file. The first line of a connection says who calls.
//! No secret goes over it.

use crate::terminal::Mode;
use crate::util;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

/// The path of the socket, for the programs in the terminal.
pub const SOCKET_ENV: &str = "DTECH_AIDLC_ASSISTANT_SOCKET";
/// The program that the chat mod starts as its helper.
pub const LINK_ENV: &str = "DTECH_AIDLC_ASSISTANT_LINK";

/// macOS allows 104 bytes for the path of a socket, with the closing zero.
const MAX_SOCKET_PATH: usize = 103;
/// The longest line. A hook names the whole result of a tool.
const MAX_LINE: u64 = 64 * 1024 * 1024;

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
        let name = format!("dtech-aidlc-{}", random.replace('-', ""));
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
}

impl Caller {
    fn to_json(&self) -> Value {
        match self {
            Caller::Launcher { pid, resume } => {
                json!({"caller": "launcher", "pid": pid, "resume": resume})
            }
        }
    }

    pub fn from_json(v: &Value) -> Option<Caller> {
        match v["caller"].as_str()? {
            "launcher" => Some(Caller::Launcher {
                pid: u32::try_from(v["pid"].as_u64()?).ok()?,
                resume: v["resume"].as_str().map(str::to_owned),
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
            "home": self.home, "session": self.session, "mode": self.mode.as_str(),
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
}
