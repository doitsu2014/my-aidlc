//! Sign in with Claude for an `oauth` AI profile: one `claude setup-token` flow per process, run
//! in a pseudo-terminal (`script`, which Claude Code's prompt needs). The board shows the sign-in
//! URL, sends the code the user pastes, and stores the printed token as the profile's key. The
//! token is never returned, logged or kept after it is stored.

use crate::ai;
use crate::audit::Via;
use crate::keychain::Keychain;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a flow may wait for the user before it is killed.
const TIMEOUT: Duration = Duration::from_secs(600);
/// How long `start` waits for the sign-in URL.
const URL_WAIT: Duration = Duration::from_secs(30);
/// The terminal width: wide enough that no URL or token is wrapped.
const COLUMNS: &str = "2000";

/// `(status, message)`.
pub type Error = (u16, String);

/// What a client sees: `{state, url, message}`; state is idle, waiting, verifying, done or error.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub state: &'static str,
    pub url: Option<String>,
    pub message: Option<String>,
}

impl View {
    pub fn to_json(&self) -> Value {
        json!({"state": self.state, "url": self.url, "message": self.message})
    }

    fn idle() -> View {
        View {
            state: "idle",
            url: None,
            message: None,
        }
    }
}

struct Flow {
    root: PathBuf,
    profile: String,
    child: Child,
    stdin: Option<ChildStdin>,
    out: Arc<Mutex<String>>,
    started: Instant,
    code_sent: bool,
    end: Option<View>,
}

static LOGIN: Mutex<Option<Flow>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Flow>> {
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

/// `s` without terminal escapes (CSI, OSC, charset selects) and control characters but `\n`;
/// OSC 8 hyperlink targets are kept as text so a link's URL survives.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                Some('[') => {
                    // CSI: parameters and intermediates, then one final byte in @..~. A cursor
                    // move stands for a space between words.
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            if matches!(c, 'C' | 'G') {
                                out.push(' ');
                            }
                            break;
                        }
                    }
                }
                Some(']') => {
                    let mut body = String::new();
                    while let Some(c) = it.next() {
                        if c == '\x07' || (c == '\x1b' && it.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                        body.push(c);
                    }
                    if let Some(target) = body.strip_prefix("8;").and_then(|b| b.split_once(';')) {
                        if !target.1.is_empty() {
                            out.push(' ');
                            out.push_str(target.1);
                            out.push(' ');
                        }
                    }
                }
                _ => {
                    it.next();
                }
            },
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The first sign-in URL in the plain output.
pub fn find_url(plain: &str) -> Option<String> {
    plain
        .split_whitespace()
        .find(|w| w.starts_with("https://") && w.contains("/oauth/"))
        .map(str::to_owned)
}

/// The long-lived token `claude setup-token` prints.
pub fn find_token(plain: &str) -> Option<String> {
    let i = plain.find("sk-ant-oat")?;
    let t: String = plain[i..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    (t.len() >= 40 && crate::keychain::valid_secret(&t)).then_some(t)
}

/// The error `claude setup-token` shows for a refused code (it then waits for Enter to retry).
pub fn find_error(plain: &str) -> Option<String> {
    plain
        .lines()
        .map(str::trim)
        .rfind(|l| l.starts_with('✘') || l.contains("OAuth error"))
        .map(|l| l.trim_start_matches('✘').trim().chars().take(300).collect())
}

/// The last lines worth showing when the flow ends without a token, tokens masked.
fn last_words(plain: &str) -> String {
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() > 3)
        .filter(|l| !l.starts_with("ctrl+") && !l.starts_with("Session terminated"))
        .collect();
    let tail = lines[lines.len().saturating_sub(2)..].join(" ");
    let masked = match find_token(&tail) {
        Some(t) => crate::util::mask_secrets(&tail, &[t]),
        None => tail,
    };
    if masked.is_empty() {
        "claude setup-token ended".into()
    } else {
        masked.chars().take(300).collect()
    }
}

/// The `script` command that gives `claude setup-token` a terminal.
fn command(claude: &Path) -> Command {
    let quoted = format!("'{}'", claude.display().to_string().replace('\'', r"'\''"));
    let inner = format!("stty cols {COLUMNS} rows 50 2>/dev/null; exec {quoted} setup-token");
    let mut c = Command::new("script");
    if cfg!(target_os = "macos") {
        c.args(["-q", "/dev/null", "sh", "-c", &inner]);
    } else {
        c.args(["-qfec", &inner, "/dev/null"]);
    }
    c
}

/// Starts the flow for `profile` (an `oauth` profile) and waits for the sign-in URL. A flow that is
/// still running is stopped first: it waits for a code that only its own page shows, and a board
/// that was closed mid-way never polls it again, so it would otherwise block every new sign-in.
pub fn start(
    root: &Path,
    kc: &Keychain,
    claude: &Path,
    env: &[(String, String)],
    profile: &str,
) -> Result<View, Error> {
    let kind = ai::load(root)
        .map_err(|e| (500, e))?
        .profiles
        .into_iter()
        .find(|p| p.name == profile)
        .ok_or((404, format!("AI profile {profile} does not exist")))?
        .kind;
    if kind != "oauth" {
        return Err((
            400,
            format!("AI profile {profile} is not a Claude account profile"),
        ));
    }
    if let Keychain::Missing(m) = kc {
        return Err((503, m.clone()));
    }
    let mut guard = lock();
    if let Some(mut old) = guard.take() {
        let _ = old.child.kill();
        let _ = old.child.wait();
    }
    let mut child = command(claude)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("COLUMNS", COLUMNS)
        .env("TERM", "xterm-256color")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| (503, format!("cannot start claude setup-token: {e}")))?;
    let out = Arc::new(Mutex::new(String::new()));
    let mut stdout = child.stdout.take().expect("piped");
    let sink = Arc::clone(&out);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&buf[..n]);
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_str(&text);
        }
    });
    *guard = Some(Flow {
        root: root.to_owned(),
        profile: profile.to_owned(),
        stdin: child.stdin.take(),
        child,
        out,
        started: Instant::now(),
        code_sent: false,
        end: None,
    });
    drop(guard);
    let until = Instant::now() + URL_WAIT;
    loop {
        let v = poll(root, kc);
        if v.url.is_some() || v.state != "waiting" || Instant::now() >= until {
            if v.url.is_none() && v.state == "waiting" {
                cancel();
                return Err((502, "claude setup-token showed no sign-in URL".into()));
            }
            return Ok(v);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Types `code` into the waiting prompt.
pub fn submit(code: &str) -> Result<View, Error> {
    let code = code.trim();
    if code.is_empty() || code.len() > 512 || code.chars().any(char::is_control) {
        return Err((
            400,
            "code must be the text the Claude sign-in page shows".into(),
        ));
    }
    let mut guard = lock();
    let Some(f) = guard.as_mut().filter(|f| f.end.is_none()) else {
        return Err((409, "no Claude sign-in is waiting for a code".into()));
    };
    let w = f
        .stdin
        .as_mut()
        .ok_or((409, "the sign-in prompt is closed".to_owned()))?;
    let typed = w
        .write_all(code.as_bytes())
        .and_then(|_| w.flush())
        .and_then(|_| {
            // A separate Enter, so the prompt does not read it as part of a paste.
            std::thread::sleep(Duration::from_millis(300));
            w.write_all(b"\r")
        })
        .and_then(|_| w.flush());
    typed.map_err(|e| (502, format!("cannot send the code: {e}")))?;
    f.code_sent = true;
    Ok(view_of(f))
}

fn view_of(f: &Flow) -> View {
    if let Some(v) = &f.end {
        return v.clone();
    }
    let text = plain(&f.out.lock().unwrap_or_else(|e| e.into_inner()));
    View {
        state: if f.code_sent { "verifying" } else { "waiting" },
        url: find_url(&text),
        message: None,
    }
}

fn finish(f: &mut Flow, v: View) -> View {
    let _ = f.child.kill();
    let _ = f.child.wait();
    f.stdin = None;
    f.end = Some(v.clone());
    v
}

/// The flow's state. A printed token is stored once as the profile's key (audited); an exit
/// without one, or the timeout, ends the flow with the reason.
pub fn poll(root: &Path, kc: &Keychain) -> View {
    let mut guard = lock();
    let Some(f) = guard.as_mut() else {
        return View::idle();
    };
    if f.end.is_some() || f.root != root {
        return view_of(f);
    }
    let text = plain(&f.out.lock().unwrap_or_else(|e| e.into_inner()));
    if let Some(token) = find_token(&text) {
        let stored = ai::set_key(&f.root, kc, &f.profile, &token, Via::Board);
        let v = match stored {
            Ok(_) => View {
                state: "done",
                url: None,
                message: Some(format!("signed in; token stored for {}", f.profile)),
            },
            Err((_, e)) => View {
                state: "error",
                url: None,
                message: Some(format!("cannot store the token: {e}")),
            },
        };
        return finish(f, v);
    }
    if let Some(why) = find_error(&text).filter(|_| f.code_sent) {
        let message = Some(format!("{why} Press Sign in with Claude to try again."));
        return finish(
            f,
            View {
                state: "error",
                url: None,
                message,
            },
        );
    }
    let exited = f.child.try_wait().ok().flatten().is_some();
    if exited || f.started.elapsed() >= TIMEOUT {
        // Let the reader catch the last output before it is read for the reason.
        std::thread::sleep(Duration::from_millis(100));
        let text = plain(&f.out.lock().unwrap_or_else(|e| e.into_inner()));
        let why = if exited {
            last_words(&text)
        } else {
            "timed out after 10 minutes".into()
        };
        return finish(
            f,
            View {
                state: "error",
                url: None,
                message: Some(why),
            },
        );
    }
    view_of(f)
}

/// Stops a running flow.
pub fn cancel() -> View {
    if let Some(mut f) = lock().take() {
        let _ = f.child.kill();
        let _ = f.child.wait();
    }
    View::idle()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes as `claude setup-token` 2.1 writes them to a terminal.
    const PROMPT: &str = "Browser didn't open?\x1b[23GUse the URL\x1b[35Gbelow\r\r\n\r\r\n\x1b]8;id=xbpg7h;https://claude.ai/oauth/authorize?IGaie_1KQ\x07\x1b[38;5;248mhttps://claude.ai/oauth/authorize?IGaie_1KQ\x1b[39m\x1b]8;;\x07\r\r\n\x1b[2GPaste\x1b[8Gcode\x1b[13Ghere\x1b[18Gif\x1b[21Gprompted\r\r\n\x1b[2G\x1b[38;5;248m>\x1b[4G\x1b[39m\x1b[7m \x1b[27m\x1b(B\x0f\x1b[?2004h";

    #[test]
    fn plain_keeps_words_and_link() {
        let p = plain(PROMPT);
        assert!(p.contains("Use the URL below"), "{p:?}");
        assert!(p.contains("Paste code here if prompted"), "{p:?}");
        assert!(!p.contains('\x1b'), "{p:?}");
        assert_eq!(
            find_url(&p).as_deref(),
            Some("https://claude.ai/oauth/authorize?IGaie_1KQ")
        );
    }

    #[test]
    fn token_found_and_checked() {
        let t = format!("sk-ant-oat01-{}", "Ab9_-".repeat(18));
        let out = format!("\x1b[2GYour\x1b[7GOAuth token:\r\n\x1b[2G{t}\x1b[K\r\n\x1b[2GStore it");
        assert_eq!(find_token(&plain(&out)), Some(t));
        assert_eq!(find_token("sk-ant-oat01-short"), None);
        assert_eq!(find_token("no token"), None);
    }

    #[test]
    fn refused_code_is_an_error() {
        let out = "\x1b[2G\x1b[38;5;9m✘\x1b[4GOAuth\x1b[10Gerror:\x1b[17GThat code wasn't accepted.\r\n\x1b[2GPress Enter to retry";
        assert_eq!(
            find_error(&plain(out)).as_deref(),
            Some("OAuth error: That code wasn't accepted.")
        );
        assert_eq!(find_error(&plain(PROMPT)), None);
    }

    #[test]
    fn last_words_masks_and_skips_noise() {
        let t = format!("sk-ant-oat01-{}", "x".repeat(60));
        let p = format!("Welcome\nOAuth error: invalid code {t}\nctrl+d again to exit\n");
        let w = last_words(&p);
        assert!(w.contains("OAuth error: invalid code"), "{w}");
        assert!(!w.contains(&t), "{w}");
        assert_eq!(last_words("\n\n"), "claude setup-token ended");
    }

    /// The flow is one per process: tests that start or cancel it take turns.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn idle_without_flow() {
        let _turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(cancel(), View::idle());
        assert_eq!(submit("abc").unwrap_err().0, 409);
        assert_eq!(submit(" ").unwrap_err().0, 400);
    }

    /// A sign-in left waiting (its board closed, never polled again) does not block the next one:
    /// a new start stops it and shows a fresh link.
    #[cfg(unix)]
    #[test]
    fn start_replaces_a_waiting_flow() {
        use std::os::unix::fs::PermissionsExt;
        let _turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if Command::new("script").arg("-V").output().is_err() {
            return; // no `script` on this machine
        }
        let root = std::env::temp_dir().join(format!("dtech-aidlc-login-{}", crate::util::uniq()));
        std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
        std::fs::write(
            crate::config::path(&root),
            json!({"ai": {"active": "me", "profiles": {"me": {"kind": "oauth"}}}}).to_string(),
        )
        .unwrap();
        let claude = root.join("claude");
        let script = "#!/bin/sh\necho \"Use the URL below: https://claude.ai/oauth/authorize?n=$$\"\nexec cat >/dev/null\n";
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let kc = Keychain::Fake(root.join("kc"));
        let env = [("PATH".to_owned(), std::env::var("PATH").unwrap_or_default())];
        let first = start(&root, &kc, &claude, &env, "me").unwrap();
        let second = start(&root, &kc, &claude, &env, "me").unwrap();
        assert_eq!(second.state, "waiting");
        let (a, b) = (first.url.unwrap(), second.url.unwrap());
        assert!(
            a.contains("/oauth/") && b.contains("/oauth/") && a != b,
            "{a} {b}"
        );
        cancel();
        let _ = std::fs::remove_dir_all(&root);
    }
}
