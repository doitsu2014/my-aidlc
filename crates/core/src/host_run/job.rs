//! What the hub, the supervisor and the start of the sandbox tell each other: one line of JSON for
//! the job, and the program that is started again for each of these parts.

use crate::host_control::Folder;
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::raw;
use crate::host_sandbox::Checked;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::Command;
use std::process::{Child, Stdio};

/// More than any job needs: a command has at most 8,000 characters.
const LONGEST: u64 = 1024 * 1024;

/// All that one start of the sandbox needs to know.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// The work folder first.
    pub folders: Vec<Checked>,
    pub marker: u64,
    pub targets: Targets,
    pub task: Task,
}

/// What the check from the inside tries to reach.
#[derive(Clone, Debug, PartialEq)]
pub struct Targets {
    pub hub_home: PathBuf,
    /// The `.dtech-aidlc` folder of the hub.
    pub hub_state: PathBuf,
    /// A file in the hub home that holds nothing of value.
    pub test_file: PathBuf,
    pub port: u16,
    pub hub: u32,
    /// Set by the supervisor itself.
    pub supervisor: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    /// Runs the confirmed command in the folder `start`.
    Run {
        command: String,
        start: PathBuf,
        user: String,
        language: String,
    },
    /// Empties the folder for temporary files.
    Tidy,
    /// Only the checks.
    Check,
    /// Only the four calls that could slow every process of the user, under a guard.
    Priority,
}

impl Job {
    pub fn to_json(&self) -> Value {
        let folders: Value = self
            .folders
            .iter()
            .map(|c| {
                let mut v = c.folder.to_json();
                v["device"] = json!(c.device);
                v["inode"] = json!(c.inode);
                v
            })
            .collect();
        let t = &self.targets;
        let task = match &self.task {
            Task::Run {
                command,
                start,
                user,
                language,
            } => json!({"run": command, "start": start, "user": user, "language": language}),
            Task::Tidy => json!("tidy"),
            Task::Check => json!("check"),
            Task::Priority => json!("priority"),
        };
        json!({"folders": folders, "marker": self.marker, "task": task,
            "targets": {"hub_home": t.hub_home, "hub_state": t.hub_state,
                "test_file": t.test_file, "port": t.port, "hub": t.hub,
                "supervisor": t.supervisor}})
    }

    pub fn from_json(v: &Value) -> Option<Job> {
        let folders = v["folders"].as_array()?.iter().map(|f| {
            Some(Checked {
                folder: Folder::from_json(f)?,
                device: f["device"].as_u64()?,
                inode: f["inode"].as_u64()?,
            })
        });
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let path = |v: &Value| v.as_str().map(PathBuf::from);
        let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
        let (t, task) = (&v["targets"], &v["task"]);
        Some(Job {
            folders: folders.collect::<Option<_>>()?,
            marker: v["marker"].as_u64()?,
            targets: Targets {
                hub_home: path(&t["hub_home"])?,
                hub_state: path(&t["hub_state"])?,
                test_file: path(&t["test_file"])?,
                port: u16::try_from(t["port"].as_u64()?).ok()?,
                hub: number(&t["hub"])?,
                supervisor: number(&t["supervisor"])?,
            },
            task: match task.as_str() {
                Some("tidy") => Task::Tidy,
                Some("check") => Task::Check,
                Some("priority") => Task::Priority,
                Some(_) => return None,
                None => Task::Run {
                    command: text(&task["run"])?,
                    start: path(&task["start"])?,
                    user: text(&task["user"])?,
                    language: text(&task["language"])?,
                },
            },
        })
    }
}

/// Writes one message as a line.
pub fn send(mut to: impl Write, message: &Value) -> io::Result<()> {
    to.write_all(format!("{message}\n").as_bytes())
}

/// Reads one message; `None` at the end.
pub fn receive(from: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut line = String::new();
    from.take(LONGEST).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}

/// The program that is started as `host-inner`: this one. Only a test of this crate, whose
/// program has no subcommands, starts it in another way.
#[derive(Clone, Debug)]
pub struct Program {
    pub path: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl Program {
    /// The running program with a hidden subcommand. The link leads to it also after an update
    /// has replaced the file.
    pub fn this(subcommand: &str) -> Program {
        Program {
            #[cfg(target_os = "linux")]
            path: "/proc/self/exe".into(),
            // Without a path nothing starts.
            #[cfg(target_os = "macos")]
            path: std::env::current_exe().unwrap_or_default(),
            args: vec![subcommand.into()],
            env: Vec::new(),
        }
    }

    /// Starts it with an empty environment. Its input is one end of the returned channel, on which
    /// it gets `job` and reports; what it prints is not a report.
    pub fn start_inner(
        &self,
        job: &Job,
        output: Stdio,
        error: Stdio,
    ) -> io::Result<(Child, BufReader<UnixStream>)> {
        // This is the one place that starts `host-inner`, from the supervisor and from
        // `host-inner` itself for its guarded child. The hub never calls it. An error refuses the
        // command.
        #[cfg(target_os = "linux")]
        raw::keep_descriptors_to_this_process().map_err(|e| {
            io::Error::other(format!("inherited descriptors cannot be kept back: {e}"))
        })?;
        let (ours, theirs) = UnixStream::pair()?;
        #[cfg(target_os = "linux")]
        let mut command = Command::new(&self.path);
        #[cfg(target_os = "macos")]
        let mut command = crate::host_sandbox::macos::confined(&self.path, job)?;
        let child = command
            .args(&self.args)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir("/")
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(output)
            .stderr(error)
            .spawn()?;
        // An error here means that it ended; the caller then reads the end of the channel.
        let _ = send(&ours, &job.to_json());
        Ok((child, BufReader::new(ours)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::host_control::Access;

    pub(crate) fn job(task: Task) -> Job {
        Job {
            folders: vec![Checked {
                folder: Folder {
                    path: "/home/me/x".into(),
                    access: Access::Write,
                },
                device: 1,
                inode: u64::MAX,
            }],
            marker: 77,
            targets: Targets {
                hub_home: "/h".into(),
                hub_state: "/hub/.dtech-aidlc".into(),
                test_file: "/h/x".into(),
                port: 7,
                hub: 1,
                supervisor: 2,
            },
            task,
        }
    }

    #[test]
    fn job_survives_the_way_to_the_sandbox() {
        let run = Task::Run {
            command: "echo \"ä\n\"".into(),
            start: "/home/me/x".into(),
            user: "me".into(),
            language: "C.UTF-8".into(),
        };
        for task in [run, Task::Tidy, Task::Check, Task::Priority] {
            let job = job(task);
            let mut line = Vec::new();
            send(&mut line, &job.to_json()).unwrap();
            assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
            let read = receive(&mut line.as_slice()).unwrap().unwrap();
            assert_eq!(Job::from_json(&read), Some(job));
        }
    }

    #[test]
    fn job_with_a_missing_part_is_refused() {
        let whole = job(Task::Check).to_json();
        for key in ["folders", "marker", "targets", "task"] {
            let mut v = whole.clone();
            v.as_object_mut().unwrap().remove(key);
            assert_eq!(Job::from_json(&v), None, "{key}");
        }
        assert_eq!(receive(&mut "".as_bytes()).unwrap(), None);
        assert!(receive(&mut "no\n".as_bytes()).is_err());
    }
}
