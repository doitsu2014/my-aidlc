//! `dtech-aidlc-app`: `mcp` (stdio MCP server) and `serve` (read-only dashboard).

use dtech_aidlc_app::{mcp, monitor};
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
dtech-aidlc-app mcp [--project <dir>]   stdio MCP server for one Claude Code session
dtech-aidlc-app serve [--port <n>]      read-only dashboard on 127.0.0.1";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cmd = args.first().and_then(|a| a.to_str());
    match cmd {
        Some("mcp") => ExitCode::from(mcp::run(args[1..].to_vec())),
        Some("serve") => {
            let port = match &args[1..] {
                [] => None,
                [flag, v] if flag == "--port" => match v.to_str() {
                    Some(v) => Some(v),
                    None => return usage_error(),
                },
                _ => return usage_error(),
            };
            match monitor::run(Path::new("."), port) {
                Ok(c) => ExitCode::from(c),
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
