//! `dtech-aidlc-web`: the dashboard and hub board for all registered repos on 127.0.0.1.

#[cfg(all(feature = "ssr", unix))]
use dtech_aidlc_core::terminal_link;
#[cfg(feature = "ssr")]
use std::process::ExitCode;

#[cfg(feature = "ssr")]
const USAGE: &str = "\
dtech-aidlc-web [--port <n>] [--hub <name>] [--no-run]
    dashboard for all registered repos on 127.0.0.1 (default port 7420);
    --hub picks the registered hub whose board opens and runs its queued intents;
    --no-run serves the board without running queued intents
dtech-aidlc-web claude [--resume <chat>]
    start Claude Code for the Assistant; only in Terminal view of the hub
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
    #[cfg(unix)]
    match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["claude"] => return claude(None),
        ["claude", "--resume", chat] => return claude(Some(chat)),
        ["assistant-hook"] => {
            return assistant_link(|socket| {
                terminal_link::run_hook(socket, std::io::stdin().lock(), std::io::stdout().lock())
            })
        }
        ["assistant-tools", rest @ ..] => return assistant_tools(rest),
        ["assistant-link"] => return assistant_link(terminal_link::run_mod_helper),
        _ => {}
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

/// The tools of the Assistant's `claude` on stdio, for the Claude Code that the hub counts as
/// `--run`: not in the usage.
#[cfg(all(feature = "ssr", unix))]
fn assistant_tools(args: &[&str]) -> ExitCode {
    use dtech_aidlc_core::{ask, assistant_tools, home, hub, keychain::Keychain, spawn};
    let run = match args {
        ["--hub", path, "--run", run] => run.parse::<u64>().ok().map(|run| (*path, run)),
        _ => None,
    };
    let Some((path, run)) = run else {
        eprintln!("dtech-aidlc-web assistant-tools --hub <path> --run <number>");
        return ExitCode::from(2);
    };
    let found = home::dir().and_then(|home| {
        let hub = hub::find(&home, std::path::Path::new(path));
        hub.map(|hub| (home, hub))
            .ok_or_else(|| format!("{path} is not a hub"))
    });
    let (home, hub) = match found {
        Ok(found) => found,
        Err(e) => {
            eprintln!("dtech-aidlc-web: {e}");
            return ExitCode::from(1);
        }
    };
    let socket = std::env::var_os(terminal_link::SOCKET_ENV).unwrap_or_default();
    let current_chat = move || {
        let chat = terminal_link::current_chat(std::path::Path::new(&socket), run);
        chat.ok().flatten().ok_or_else(|| ask::Refused {
            status: 409,
            code: "no_session",
            message: "the hub has no open chat for this session, so nothing was stored".into(),
        })
    };
    let ctx = assistant_tools::Ctx {
        hub,
        home,
        chat: Box::new(current_chat),
        keychain: Keychain::from_env(&spawn::utf8_env(std::env::vars_os())),
    };
    let code = assistant_tools::serve(&ctx, std::io::stdin().lock(), std::io::stdout().lock());
    ExitCode::from(u8::from(code != 0))
}

/// Runs Claude Code in the terminal of the hub.
#[cfg(all(feature = "ssr", unix))]
fn claude(resume: Option<&str>) -> ExitCode {
    use dtech_aidlc_core::{spawn, terminal_launcher};
    use tokio::signal::unix::{signal, SignalKind};
    // A terminal that closes hangs up this process too. It must live on to end Claude Code. Claude
    // Code itself starts with the normal reaction, because a handler does not survive its start.
    let hangups = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .and_then(|rt| {
            let _in_rt = rt.enter();
            let hangup = signal(SignalKind::hangup())?;
            Ok((hangup, rt))
        });
    if let Err(e) = &hangups {
        eprintln!("dtech-aidlc-web: {e}");
        return ExitCode::from(1);
    }
    let env = spawn::utf8_env(std::env::vars_os());
    ExitCode::from(terminal_launcher::run(resume, &env))
}

/// What Claude Code starts to reach the hub: not in the usage. It says nothing about a failure,
/// because Claude Code would show it to the person; the hub sees that nothing arrives.
#[cfg(all(feature = "ssr", unix))]
fn assistant_link(run: impl FnOnce(&std::path::Path) -> std::io::Result<()>) -> ExitCode {
    if let Some(socket) = std::env::var_os(terminal_link::SOCKET_ENV) {
        let _ = run(std::path::Path::new(&socket));
    }
    ExitCode::SUCCESS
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
