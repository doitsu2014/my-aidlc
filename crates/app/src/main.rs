//! `dtech-aidlc-app`: `mcp` (stdio MCP server), `serve` (dashboard for all registered repos)
//! and `token show|rotate` (the fixed access token in the home dir).

use dtech_aidlc_app::{mcp, monitor};
use dtech_aidlc_core::home;
use std::ffi::OsString;
use std::process::ExitCode;

const USAGE: &str = "\
dtech-aidlc-app mcp [--project <dir>]   stdio MCP server for one Claude Code session
dtech-aidlc-app serve [--port <n>] [--hub <name>]
                                       dashboard for all registered repos on 127.0.0.1 (default port 7420);
                                       --hub picks the registered hub whose board opens
dtech-aidlc-app token show|rotate      print or replace the fixed access token";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cmd = args.first().and_then(|a| a.to_str());
    match cmd {
        Some("mcp") => ExitCode::from(mcp::run(args[1..].to_vec())),
        Some("serve") => {
            // `--port <n>` and `--hub <name>`, in any order, each at most once.
            let (mut port, mut hub) = (None, None);
            for pair in args[1..].chunks(2) {
                let [flag, v] = pair else { return usage_error() };
                let slot = match flag.to_str() {
                    Some("--port") => &mut port,
                    Some("--hub") => &mut hub,
                    _ => return usage_error(),
                };
                match v.to_str() {
                    Some(v) if slot.is_none() => *slot = Some(v),
                    _ => return usage_error(),
                }
            }
            match monitor::run(port, hub) {
                Ok(c) => ExitCode::from(c),
                Err(e) => {
                    eprintln!("dtech-aidlc-app: {e}");
                    ExitCode::from(1)
                }
            }
        }
        Some("token") => {
            let f: fn(&std::path::Path) -> Result<String, String> = match args.get(1).and_then(|a| a.to_str()) {
                Some("show") if args.len() == 2 => home::token_or_create,
                Some("rotate") if args.len() == 2 => home::rotate_token,
                _ => return usage_error(),
            };
            match home::dir().and_then(|h| f(&h)) {
                Ok(t) => {
                    println!("{t}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("dtech-aidlc-app: {e}");
                    ExitCode::from(1)
                }
            }
        }
        None if args.is_empty() => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage_error(),
    }
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
