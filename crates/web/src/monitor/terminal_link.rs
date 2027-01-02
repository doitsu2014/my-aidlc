//! The hub's end of the private socket of its terminal: who may connect, and one thread for each
//! connection. What is said is handled by `terminal_service`.

use super::terminal_service::{HookAnswer, Service, Started};
use dtech_aidlc_core::terminal_link::{self, Caller, Connection, Folder, ModSays, Report};
use dtech_aidlc_core::terminal_pty::Shell;
use serde_json::Value;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use tokio::sync::oneshot;

/// The open socket. Dropping it ends listening and deletes the folder.
pub(super) struct Link {
    _folder: Folder,
    _stop: oneshot::Sender<()>,
}

/// A socket on which nobody listens yet; who connects has to wait.
pub(super) struct Bound {
    folder: Folder,
    listener: UnixListener,
    /// The user of the hub, who made the socket.
    own: u32,
}

impl Bound {
    pub(super) fn create() -> io::Result<Bound> {
        let (folder, listener) = Folder::create()?;
        listener.set_nonblocking(true)?;
        let own = std::fs::metadata(folder.socket())?.uid();
        Ok(Bound {
            folder,
            listener,
            own,
        })
    }

    pub(super) fn socket(&self) -> PathBuf {
        self.folder.socket()
    }

    /// Serves the programs of `shell` from now on.
    pub(super) fn listen(self, service: Weak<Service>, shell: Weak<Shell>) -> Link {
        let (stop, stopped) = oneshot::channel();
        let (listener, own) = (self.listener, self.own);
        std::thread::spawn(move || {
            let accept_all = accept_all(listener, own, stopped, |stream| {
                let (service, shell) = (service.clone(), shell.clone());
                std::thread::spawn(move || serve(&service, &shell, stream));
            });
            let served = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
                .and_then(|rt| rt.block_on(accept_all));
            if let Err(e) = served {
                eprintln!("monitor: the socket of the terminal failed: {e}");
            }
        });
        Link {
            _folder: self.folder,
            _stop: stop,
        }
    }
}

async fn accept_all(
    listener: UnixListener,
    own: u32,
    mut stopped: oneshot::Receiver<()>,
    connected: impl Fn(UnixStream),
) -> io::Result<()> {
    let listener = tokio::net::UnixListener::from_std(listener)?;
    loop {
        let stream = tokio::select! {
            _ = &mut stopped => return Ok(()),
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                // The caller is gone already, or the hub has too many open files for a moment.
                Err(_) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
            },
        };
        // The folder keeps others out; this also holds when someone opened its rights.
        if !stream.peer_cred().is_ok_and(|peer| peer.uid() == own) {
            continue;
        }
        let stream = stream.into_std()?;
        stream.set_nonblocking(false)?;
        connected(stream);
    }
}

/// Until the other end is gone, or the terminal.
fn serve(service: &Weak<Service>, shell: &Weak<Shell>, stream: UnixStream) {
    let mut connection = Connection::new(stream);
    let caller = match connection.receive() {
        Ok(Some(line)) => Caller::from_json(&line),
        _ => None,
    };
    let (Some(caller), Some(service), Some(shell)) = (caller, service.upgrade(), shell.upgrade())
    else {
        return;
    };
    match caller {
        Caller::Launcher { pid, resume } => {
            serve_launcher(&service, &shell, connection, pid, resume.as_deref());
        }
        Caller::Hook(input) if input["hook_event_name"] == "PermissionRequest" => {
            serve_prompt(&service, &shell, connection, &input);
        }
        Caller::Hook(input) => {
            let HookAnswer { output, note } = service.hook_called(&shell, &input);
            let sent = connection.send(&terminal_link::hook_answer(output));
            if let (Ok(()), Some(note)) = (sent, note) {
                service.note_told(note);
            }
        }
        Caller::Mod => serve_mod(&service, &shell, connection),
        Caller::Tools { run } => {
            let chat = service.chat_of(&shell, run);
            // The tool server is gone: nobody waits for the answer.
            let _ = connection.send(&terminal_link::chat_answer(chat.as_deref()));
        }
    }
}

/// The hook of a prompt that is open in Claude Code. It is gone when the prompt was answered there.
pub(super) fn serve_prompt(service: &Service, shell: &Shell, mut hook: Connection, input: &Value) {
    let Ok(to_hook) = hook.sender() else {
        return;
    };
    let Some(id) = service.prompt_opened(shell, input, to_hook) else {
        return;
    };
    if hook.ends_within(service.answer_limit) {
        service.prompt_gone(&id);
    } else {
        service.prompt_time_over(&id);
    }
}

fn serve_launcher(
    service: &Arc<Service>,
    shell: &Shell,
    mut launcher: Connection,
    pid: u32,
    resume: Option<&str>,
) {
    let Ok(to_launcher) = launcher.sender() else {
        return;
    };
    let Started { start, run } = match service.launcher_called(shell, pid, resume, to_launcher) {
        Ok(started) => started,
        Err(why) => {
            let _ = launcher.send(&terminal_link::refusal(why));
            return;
        }
    };
    if launcher.send(&start.to_json()).is_ok() {
        while let Ok(Some(line)) = launcher.receive() {
            if let Some(report) = Report::from_json(&line) {
                service.launcher_reported(run, report);
            }
        }
    }
    service.launcher_gone(run);
}

fn serve_mod(service: &Service, shell: &Shell, mut helper: Connection) {
    let Some(run) = helper
        .sender()
        .ok()
        .and_then(|sender| service.mod_connected(shell, sender))
    else {
        return;
    };
    while let Ok(Some(line)) = helper.receive() {
        match ModSays::from_json(&line) {
            // The helper ends with its connection, and the chat mod opens the next one.
            Some(ModSays::Lost) => break,
            Some(said) => service.mod_said(run, said),
            None => {}
        }
    }
    service.mod_gone(run);
}
