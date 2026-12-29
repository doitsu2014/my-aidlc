//! `dtech-aidlc-web`: the dashboard and hub board for all registered repos on 127.0.0.1.

#[cfg(feature = "ssr")]
use std::process::ExitCode;

#[cfg(feature = "ssr")]
const USAGE: &str = "\
dtech-aidlc-web [--port <n>] [--hub <name>] [--no-run]
    dashboard for all registered repos on 127.0.0.1 (default port 7420);
    --hub picks the registered hub whose board opens and runs its queued intents;
    --no-run serves the board without running queued intents
dtech-aidlc-web --version
    print the version";

/// The parsed flags.
#[cfg(feature = "ssr")]
#[derive(Debug, Default, PartialEq)]
struct Opts {
    port: Option<String>,
    hub: Option<String>,
    no_run: bool,
}

/// `--port <n>`, `--hub <name>` and `--no-run`, in any order, each at most once. `Err` is a
/// usage error.
#[cfg(feature = "ssr")]
fn parse(args: &[String]) -> Result<Opts, ()> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let slot = match flag.as_str() {
            "--no-run" if !o.no_run => {
                o.no_run = true;
                continue;
            }
            "--port" => &mut o.port,
            "--hub" => &mut o.hub,
            _ => return Err(()),
        };
        let v = it.next().ok_or(())?;
        if slot.replace(v.clone()).is_some() {
            return Err(());
        }
    }
    Ok(o)
}

#[cfg(feature = "ssr")]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(
        args.first().map(String::as_str),
        Some("help" | "--help" | "-h")
    ) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] {
        println!("dtech-aidlc-web {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args == ["self-check"] {
        return self_check();
    }
    if let ["assistant-tools", rest @ ..] = &args.iter().map(String::as_str).collect::<Vec<_>>()[..]
    {
        return assistant_tools(rest);
    }
    // The parts of a host command, started by the hub itself: not in the usage.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let [part @ ("host-inner" | "host-supervise")] =
        args.iter().map(String::as_str).collect::<Vec<_>>()[..]
    {
        return host_command(part);
    }
    let Ok(o) = parse(&args) else {
        return usage_error();
    };
    match dtech_aidlc_web::monitor::run(o.port.as_deref(), o.hub.as_deref(), o.no_run) {
        Ok(c) => ExitCode::from(c),
        Err(e) => {
            eprintln!("dtech-aidlc-web: {e}");
            ExitCode::from(1)
        }
    }
}

/// Whether this program works here, asked by an update before it installs it: not in the usage.
#[cfg(feature = "ssr")]
fn self_check() -> ExitCode {
    match dtech_aidlc_web::monitor::self_check() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dtech-aidlc-web: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The tools of the Assistant's `claude` on stdio, started by the hub itself: not in the usage.
#[cfg(feature = "ssr")]
fn assistant_tools(args: &[&str]) -> ExitCode {
    use dtech_aidlc_core::{assistant_tools, home, host_control, hub, keychain::Keychain, spawn};
    let (path, chat, work) = match *args {
        ["--hub", path, "--chat", chat] => (path, chat, None),
        ["--hub", path, "--chat", chat, "--host", work] => (path, chat, Some(work)),
        _ => {
            eprintln!(
                "dtech-aidlc-web assistant-tools --hub <path> --chat <id> [--host <work folder>]"
            );
            return ExitCode::from(2);
        }
    };
    let found = home::dir().and_then(|home| {
        let hub = hub::find(&home, std::path::Path::new(path));
        let hub = hub.ok_or_else(|| format!("{path} is not a hub"))?;
        let host = work.map(|work| {
            let setting = host_control::load(&hub).map_err(|e| e.message)?;
            Ok::<_, String>(setting.with_work(work.into()))
        });
        Ok((home, hub, host.transpose()?))
    });
    let (home, hub, host) = match found {
        Ok(found) => found,
        Err(e) => {
            eprintln!("dtech-aidlc-web: {e}");
            return ExitCode::from(1);
        }
    };
    let ctx = assistant_tools::Ctx {
        hub,
        home,
        chat: chat.to_owned(),
        keychain: Keychain::from_env(&spawn::utf8_env(std::env::vars_os())),
        host,
    };
    let code = assistant_tools::serve(&ctx, std::io::stdin().lock(), std::io::stdout().lock());
    ExitCode::from(u8::from(code != 0))
}

#[cfg(all(feature = "ssr", any(target_os = "linux", target_os = "macos")))]
fn host_command(part: &str) -> ExitCode {
    use dtech_aidlc_core::host_run::{inner, job::Program, supervise};
    let inner = Program::this("host-inner");
    let code = match part {
        "host-supervise" => supervise::main(&inner),
        _ => inner::main(&inner),
    };
    ExitCode::from(u8::from(code != 0))
}

#[cfg(feature = "ssr")]
fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// The wasm build of the bin target (cargo-leptos builds the lib with `hydrate`) has no server.
#[cfg(not(feature = "ssr"))]
fn main() {}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parse_no_run_without_value() {
        let o = parse(&args(&["--no-run", "--port", "7421"])).unwrap();
        assert_eq!(
            o,
            Opts {
                port: Some("7421".into()),
                hub: None,
                no_run: true
            }
        );
        assert_eq!(
            parse(&args(&["--hub", "h", "--no-run"]))
                .unwrap()
                .hub
                .as_deref(),
            Some("h")
        );
    }

    #[test]
    fn parse_duplicate_flag_is_usage() {
        for a in [
            &["--no-run", "--no-run"][..],
            &["--port", "1", "--port", "2"],
            &["--hub", "a", "--hub", "b"],
        ] {
            assert_eq!(parse(&args(a)), Err(()), "{a:?}");
        }
    }

    #[test]
    fn parse_flag_missing_value_is_usage() {
        for a in [
            &["--port"][..],
            &["--no-run", "--hub"],
            &["--bogus"],
            &["7420"],
        ] {
            assert_eq!(parse(&args(a)), Err(()), "{a:?}");
        }
    }
}
