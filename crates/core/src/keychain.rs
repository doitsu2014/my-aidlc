//! The OS keychain seam (P2c D2): AI keys and the GitHub PAT live only here. macOS uses
//! `/usr/bin/security`, Linux `secret-tool`; the secret goes on stdin, never in argv. Tests and
//! dev builds may point `DTECH_AIDLC_FAKE_KEYCHAIN` at a folder of 0600 files (ignored in
//! release builds). A host with no keychain (a container) may opt in to the same 0600 file store
//! with `DTECH_AIDLC_SECRET_DIR` (unix only): the files are as safe as that folder. Ceiling: same-user processes can read the macOS item through `security`, and
//! any process in an unlocked Linux session can read the Secret Service item.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MISSING: &str =
    "no OS keychain: install secret-tool (libsecret-tools) with a running Secret Service, or use the machine AI profile and GitHub method A";

/// Non-unix builds have no keychain backend (P3b decision 5).
pub const MISSING_PLATFORM: &str =
    "no OS keychain on this platform: use the machine AI profile and GitHub method A";

/// The env names a keychain tool keeps from the passed env.
const KEEP_ENV: [&str; 5] = [
    "PATH",
    "HOME",
    "USER",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
];

/// Whether the variable `name` says where the secrets are. None of them holds a secret.
/// The Assistant's replies and the shell of Terminal view ask, and both need Unix.
#[cfg(unix)]
pub(crate) fn is_place(name: &str) -> bool {
    KEEP_ENV.contains(&name)
        || matches!(name, "DTECH_AIDLC_SECRET_DIR" | "DTECH_AIDLC_FAKE_KEYCHAIN")
}

type Env = Vec<(String, String)>;

/// The backends. `Mac` and `Linux` carry the env their tool runs with (only `KEEP_ENV` names).
#[derive(Clone, Debug, PartialEq)]
pub enum Keychain {
    Mac(Env),
    Linux(Env),
    Fake(PathBuf),
    /// `DTECH_AIDLC_SECRET_DIR`: 0600 files in a 0700 folder, for hosts with no keychain.
    File(PathBuf),
    Missing(String),
}

fn get_env<'a>(env: &'a [(String, String)], k: &str) -> Option<&'a str> {
    env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

#[cfg(unix)]
fn on_path(env: &[(String, String)], bin: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    get_env(env, "PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .any(|d| {
            std::fs::metadata(Path::new(d).join(bin))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Only called for `secret-tool` on Linux.
#[cfg(not(unix))]
fn on_path(_env: &[(String, String)], _bin: &str) -> bool {
    false
}

/// 8..=512 characters, ASCII graphic, no `"` or `\` (so the `security -i` line cannot break).
pub fn valid_secret(s: &str) -> bool {
    (8..=512).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

/// `****` + the last 4 characters.
pub fn last4(s: &str) -> String {
    let tail: String = s
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("****{tail}")
}

/// `(exit code, stdout, stderr)` of `bin args` with `stdin` written, 10 s limit.
fn run(
    bin: &str,
    args: &[&str],
    env: &[(String, String)],
    stdin: Option<&str>,
) -> Result<(i32, String, String), String> {
    let mut child = Command::new(bin)
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {bin}: {e}"))?;
    if let (Some(text), Some(mut w)) = (stdin, child.stdin.take()) {
        w.write_all(text.as_bytes())
            .map_err(|e| format!("{bin}: {e}"))?;
    }
    let start = Instant::now();
    while child
        .try_wait()
        .map_err(|e| format!("{bin}: {e}"))?
        .is_none()
    {
        if start.elapsed() >= Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{bin} timed out after 10 s"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let o = child
        .wait_with_output()
        .map_err(|e| format!("{bin}: {e}"))?;
    let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    Ok((o.status.code().unwrap_or(-1), s(&o.stdout), s(&o.stderr)))
}

fn first_line(s: &str) -> String {
    s.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_owned()
}

impl Keychain {
    /// `DTECH_AIDLC_FAKE_KEYCHAIN` (debug builds only): `missing` → `Missing`, else a fake folder.
    /// Else macOS → `Mac`; Linux with `secret-tool` on the passed `PATH` → `Linux`; else `Missing`.
    pub fn from_env(env: &[(String, String)]) -> Keychain {
        if cfg!(debug_assertions) {
            match get_env(env, "DTECH_AIDLC_FAKE_KEYCHAIN") {
                Some("missing") => return Keychain::Missing(MISSING.into()),
                Some(dir) if !dir.is_empty() => return Keychain::Fake(PathBuf::from(dir)),
                _ => {}
            }
        }
        if cfg!(not(unix)) {
            return Keychain::Missing(MISSING_PLATFORM.into());
        }
        if let Some(dir) = get_env(env, "DTECH_AIDLC_SECRET_DIR").filter(|d| !d.is_empty()) {
            return Keychain::File(PathBuf::from(dir));
        }
        let kept: Env = env
            .iter()
            .filter(|(k, _)| KEEP_ENV.contains(&k.as_str()))
            .cloned()
            .collect();
        if cfg!(target_os = "macos") {
            Keychain::Mac(kept)
        } else if cfg!(target_os = "linux") && on_path(env, "secret-tool") {
            Keychain::Linux(kept)
        } else {
            Keychain::Missing(MISSING.into())
        }
    }

    /// For the status views.
    pub fn label(&self) -> &str {
        match self {
            Keychain::Mac(_) => "macos",
            Keychain::Linux(_) => "secret-tool",
            Keychain::Fake(_) => "fake (test)",
            Keychain::File(_) => "file",
            Keychain::Missing(_) => "missing",
        }
    }

    /// The name a file-store error starts with.
    fn file_store(&self) -> &'static str {
        match self {
            Keychain::File(_) => "secret file",
            _ => "fake keychain",
        }
    }

    fn fake_file(dir: &Path, service: &str, account: &str) -> PathBuf {
        dir.join(crate::util::hex(format!("{service}\n{account}").as_bytes()))
    }

    pub fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        match self {
            Keychain::Mac(env) => match run(
                "/usr/bin/security",
                &["find-generic-password", "-a", account, "-s", service, "-w"],
                env,
                None,
            )? {
                (0, out, _) => Ok(Some(out.trim_end_matches('\n').to_owned())),
                (44, _, _) => Ok(None),
                (_, _, err) => Err(format!("security: {}", first_line(&err))),
            },
            Keychain::Linux(env) => match run(
                "secret-tool",
                &["lookup", "service", service, "account", account],
                env,
                None,
            )? {
                (0, out, _) => Ok(Some(out)),
                (1, out, _) if out.is_empty() => Ok(None),
                (_, _, err) => Err(format!("secret-tool: {}", first_line(&err))),
            },
            Keychain::Fake(dir) | Keychain::File(dir) => {
                match std::fs::read_to_string(Self::fake_file(dir, service, account)) {
                    Ok(s) => Ok(Some(s)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(e) => Err(format!("{}: {e}", self.file_store())),
                }
            }
            Keychain::Missing(m) => Err(m.clone()),
        }
    }

    pub fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        match self {
            Keychain::Mac(env) => {
                let line = format!(
                    "add-generic-password -U -a \"{account}\" -s \"{service}\" -w \"{secret}\"\n"
                );
                match run("/usr/bin/security", &["-i"], env, Some(&line))? {
                    (0, _, err) if err.trim().is_empty() => Ok(()),
                    (_, _, err) => Err(format!("security: {}", first_line(&err))),
                }
            }
            Keychain::Linux(env) => {
                let label = format!("dtech-aidlc {service}");
                match run(
                    "secret-tool",
                    &[
                        "store", "--label", &label, "service", service, "account", account,
                    ],
                    env,
                    Some(secret),
                )? {
                    (0, _, _) => Ok(()),
                    (_, _, err) => Err(format!("secret-tool: {}", first_line(&err))),
                }
            }
            Keychain::Fake(dir) | Keychain::File(dir) => {
                let label = self.file_store();
                let mut b = std::fs::DirBuilder::new();
                let mut o = std::fs::OpenOptions::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
                    b.mode(0o700);
                    o.mode(0o600);
                }
                b.recursive(true)
                    .create(dir)
                    .map_err(|e| format!("{label}: {e}"))?;
                let mut f = o
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(Self::fake_file(dir, service, account))
                    .map_err(|e| format!("{label}: {e}"))?;
                f.write_all(secret.as_bytes())
                    .map_err(|e| format!("{label}: {e}"))
            }
            Keychain::Missing(m) => Err(m.clone()),
        }
    }

    /// Not found is ok.
    pub fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        match self {
            Keychain::Mac(env) => match run(
                "/usr/bin/security",
                &["delete-generic-password", "-a", account, "-s", service],
                env,
                None,
            )? {
                (0 | 44, _, _) => Ok(()),
                (_, _, err) => Err(format!("security: {}", first_line(&err))),
            },
            Keychain::Linux(env) => match run(
                "secret-tool",
                &["clear", "service", service, "account", account],
                env,
                None,
            )? {
                (0 | 1, _, _) => Ok(()),
                (_, _, err) => Err(format!("secret-tool: {}", first_line(&err))),
            },
            Keychain::Fake(dir) | Keychain::File(dir) => {
                match std::fs::remove_file(Self::fake_file(dir, service, account)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        Err(format!("{}: {e}", self.file_store()))
                    }
                    _ => Ok(()),
                }
            }
            Keychain::Missing(m) => Err(m.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "dtech-aidlc-keychain-{name}-{}",
            crate::util::uniq()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn env(k: &str, v: &str) -> Vec<(String, String)> {
        vec![(k.into(), v.into())]
    }

    #[test]
    fn from_env_fake_and_missing() {
        let d = tmp("from-env").join("kc");
        assert_eq!(
            Keychain::from_env(&env("DTECH_AIDLC_FAKE_KEYCHAIN", d.to_str().unwrap())),
            Keychain::Fake(d)
        );
        let m = Keychain::from_env(&env("DTECH_AIDLC_FAKE_KEYCHAIN", "missing"));
        assert_eq!(m, Keychain::Missing(MISSING.into()));
        assert_eq!(m.label(), "missing");
        assert!(m
            .get("s", "a")
            .unwrap_err()
            .starts_with("no OS keychain: install secret-tool"));
    }

    #[test]
    fn fake_round_trip() {
        let dir = tmp("round").join("kc");
        let kc = Keychain::Fake(dir.clone());
        assert_eq!(kc.label(), "fake (test)");
        assert_eq!(kc.get("svc", "acct"), Ok(None));
        kc.set("svc", "acct", "sk-test-SECRET-1234").unwrap();
        assert_eq!(
            kc.get("svc", "acct"),
            Ok(Some("sk-test-SECRET-1234".into()))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = Keychain::fake_file(&dir, "svc", "acct");
            assert_eq!(
                std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        kc.set("svc", "acct", "sk-test-OTHER-5678").unwrap();
        assert_eq!(kc.get("svc", "acct"), Ok(Some("sk-test-OTHER-5678".into())));
        kc.delete("svc", "acct").unwrap();
        kc.delete("svc", "acct").unwrap();
        assert_eq!(kc.get("svc", "acct"), Ok(None));
    }

    /// A container opts in to the file store; it wins over the platform keychain.
    #[cfg(unix)]
    #[test]
    fn secret_dir_is_file_store() {
        let dir = tmp("secret-dir").join("secrets");
        let mut e = env("DTECH_AIDLC_SECRET_DIR", dir.to_str().unwrap());
        e.push(("PATH".into(), "/usr/bin:/bin".into()));
        let kc = Keychain::from_env(&e);
        assert_eq!(kc, Keychain::File(dir.clone()));
        assert_eq!(kc.label(), "file");
        kc.set("svc", "acct", "sk-test-SECRET-1234").unwrap();
        assert_eq!(
            kc.get("svc", "acct"),
            Ok(Some("sk-test-SECRET-1234".into()))
        );
        kc.delete("svc", "acct").unwrap();
        assert_eq!(kc.get("svc", "acct"), Ok(None));
    }

    #[test]
    fn valid_secret_table() {
        assert!(valid_secret("sk-test-SECRET-1234"));
        for bad in [
            "1234567",
            "sk test secret",
            "sk-\"quote\"-x",
            "sk-back\\slash",
            "sk-tést-secret",
            &"x".repeat(513),
        ] {
            assert!(!valid_secret(bad), "{bad}");
        }
    }

    #[test]
    fn last4_shape() {
        assert_eq!(last4("sk-test-SECRET-1234"), "****1234");
        assert_eq!(last4("ab"), "****ab");
    }

    #[cfg(unix)]
    #[test]
    fn fake_unreadable_is_err() {
        use std::os::unix::fs::PermissionsExt;
        // ponytail: root reads a 000 folder anyway, so the case cannot fail there; skipped.
        let uid = Command::new("id").arg("-u").output().unwrap();
        if String::from_utf8_lossy(&uid.stdout).trim() == "0" {
            return;
        }
        let dir = tmp("unreadable").join("kc");
        let kc = Keychain::Fake(dir.clone());
        kc.set("svc", "acct", "sk-test-SECRET-1234").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = kc.get("svc", "acct");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_err(), "{r:?}");
    }

    /// P3b AC5: no keychain backend on non-unix; only the debug fake works there.
    #[cfg(not(unix))]
    #[test]
    fn from_env_without_fake_is_missing() {
        let k = Keychain::from_env(&env("PATH", "C:\\Windows"));
        assert_eq!(k, Keychain::Missing(MISSING_PLATFORM.into()));
        assert!(k
            .get("s", "a")
            .unwrap_err()
            .starts_with("no OS keychain on this platform"));
    }
}
