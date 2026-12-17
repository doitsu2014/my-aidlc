//! `dtech-aidlc-web`: the dashboard and hub board for all registered repos on 127.0.0.1.

use std::process::ExitCode;

const USAGE: &str = "\
dtech-aidlc-web [--port <n>] [--hub <name>]
    dashboard for all registered repos on 127.0.0.1 (default port 7420);
    --hub picks the registered hub whose board opens and runs its queued intents";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("help" | "--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    // `--port <n>` and `--hub <name>`, in any order, each at most once.
    let (mut port, mut hub) = (None, None);
    for pair in args.chunks(2) {
        let [flag, v] = pair else { return usage_error() };
        let slot = match flag.as_str() {
            "--port" => &mut port,
            "--hub" => &mut hub,
            _ => return usage_error(),
        };
        if slot.replace(v.as_str()).is_some() {
            return usage_error();
        }
    }
    match dtech_aidlc_web::monitor::run(port, hub) {
        Ok(c) => ExitCode::from(c),
        Err(e) => {
            eprintln!("dtech-aidlc-web: {e}");
            ExitCode::from(1)
        }
    }
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
