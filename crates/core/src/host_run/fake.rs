//! A system for tests: what its commands tell comes from the test.

use super::{Around, Frame, Order, Processes, Running};
use crate::ask::{refuse, Refused};
use crate::host_control::{Folder, Places};
use crate::host_sandbox::{Checked, HostSandbox};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Shared with the test, which changes it while the hub holds the adapter.
#[derive(Default)]
pub(crate) struct Script {
    /// Every call that starts or ends processes, in order.
    pub calls: Vec<String>,
    pub not_available: Option<&'static str>,
    pub tidy_fails: bool,
    pub check_fails: bool,
    /// Processes that no sweep can end.
    pub survivors: bool,
    pub searched: Vec<PathBuf>,
    /// What the next command tells by itself. It then waits for more, or for a stop.
    pub frames: Vec<Frame>,
    /// Tells the running command's frames. Dropped: the supervisor is gone.
    pub to_command: Option<Sender<Frame>>,
}

#[derive(Clone, Default)]
pub(crate) struct Fake(pub Arc<Mutex<Script>>);

impl Fake {
    pub fn set(&self, edit: impl FnOnce(&mut Script)) {
        edit(&mut self.0.lock().unwrap());
    }

    pub fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.clone()
    }

    pub fn starts(&self) -> usize {
        let calls = self.calls();
        calls.iter().filter(|c| c.starts_with("start ")).count()
    }

    /// Something the running command tells.
    pub fn tell(&self, frame: Frame) {
        let sender = self.0.lock().unwrap().to_command.clone();
        sender.unwrap().send(frame).unwrap();
    }

    fn call(&self, what: impl Into<String>) {
        self.set(|s| s.calls.push(what.into()));
    }
}

impl HostSandbox for Fake {
    fn available(&self, _: &Places) -> Result<(), Refused> {
        match self.0.lock().unwrap().not_available {
            Some(code) => Err(refuse(409, code, format!("not available: {code}"))),
            None => Ok(()),
        }
    }
}

impl Processes for Fake {
    fn open(&self, folder: Folder) -> Result<Checked, String> {
        let meta = std::fs::symlink_metadata(&folder.path).map_err(|e| e.to_string())?;
        if !meta.is_dir() {
            return Err(format!("{} is not a folder", folder.path.display()));
        }
        Ok(Checked {
            folder,
            device: 1,
            inode: 1,
        })
    }

    fn searched(&self) -> Vec<PathBuf> {
        self.0.lock().unwrap().searched.clone()
    }

    fn marker(&self) -> Result<u64, String> {
        Ok(4_711)
    }

    fn start(&self, _: &Around, order: &Order) -> Result<Box<dyn Running>, String> {
        self.call(format!("start {}", order.command));
        let (sender, frames) = mpsc::channel();
        self.set(|s| {
            for frame in s.frames.drain(..) {
                sender.send(frame).unwrap();
            }
            s.to_command = Some(sender);
        });
        Ok(Box::new(Command {
            fake: self.clone(),
            frames,
        }))
    }

    fn sweep(&self, marker: u64) -> bool {
        self.call(format!("sweep {marker}"));
        !self.0.lock().unwrap().survivors
    }

    fn tidy(&self, _: &Around) -> Result<(), String> {
        self.call("tidy");
        match self.0.lock().unwrap().tidy_fails {
            true => Err("a test".into()),
            false => Ok(()),
        }
    }

    fn check(&self, _: &Around) -> Result<(), String> {
        self.call("check");
        match self.0.lock().unwrap().check_fails {
            true => Err("sockets: one could be opened".into()),
            false => Ok(()),
        }
    }
}

struct Command {
    fake: Fake,
    frames: Receiver<Frame>,
}

impl Running for Command {
    fn next(&mut self, wait: Duration) -> Option<Frame> {
        match self.frames.recv_timeout(wait) {
            Ok(frame) => Some(frame),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Frame::Lost),
        }
    }

    fn stop(&mut self) {
        self.fake.call("stop");
        self.fake.tell(Frame::Ended {
            exit: 137,
            left: false,
        });
    }
}
