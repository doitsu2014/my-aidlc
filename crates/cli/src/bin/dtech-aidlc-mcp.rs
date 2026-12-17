#[path = "../mcp/mod.rs"]
mod mcp;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    ExitCode::from(mcp::run(args))
}
