//! `dtech-aidlc-app`: `mcp` (stdio MCP server), `serve` (dashboard for all registered repos)
//! `token show|rotate` (the fixed access token in the home dir) and `github status|login|logout`.

use dtech_aidlc_app::{mcp, monitor, spawn};
use dtech_aidlc_core::{github, home, hub};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::process::ExitCode;

const USAGE: &str = "\
dtech-aidlc-app mcp [--project <dir>]   stdio MCP server for one Claude Code session
dtech-aidlc-app serve [--port <n>] [--hub <name>]
                                       dashboard for all registered repos on 127.0.0.1 (default port 7420);
                                       --hub picks the registered hub whose board opens
dtech-aidlc-app token show|rotate      print or replace the fixed access token
dtech-aidlc-app github status [--json] [--hub <name>]
                                       the machine gh accounts (DTECH_AIDLC_GH picks the gh binary)
dtech-aidlc-app github login [--hub <name>]
                                       sign in with gh auth login --web in this terminal
dtech-aidlc-app github logout [--user <login>] [--hub <name>]
                                       sign out one account (default: the active one)";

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
        Some("github") => match github_cmd(&args[1..]) {
            Ok(c) => ExitCode::from(c),
            Err(e) => {
                eprintln!("dtech-aidlc-app: {e}");
                ExitCode::from(1)
            }
        },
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

fn active(v: &Value) -> Value {
    v["accounts"].as_array().into_iter().flatten().find(|a| a["active"] == true).map_or(Value::Null, |a| a["login"].clone())
}

/// `github status|login|logout`. With a resolved hub, each account change is audited there.
fn github_cmd(args: &[OsString]) -> Result<u8, String> {
    let args: Vec<&str> = args.iter().map(|a| a.to_str().ok_or("arguments must be UTF-8")).collect::<Result<_, _>>()?;
    let (Some(&sub), rest) = (args.first(), args.get(1..).unwrap_or(&[])) else { return Ok(usage_code()) };
    let (mut json_out, mut hub_pick, mut user) = (false, None, None);
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--json" if sub == "status" && !json_out => json_out = true,
            "--hub" if hub_pick.is_none() => hub_pick = Some(*it.next().ok_or("--hub needs a name")?),
            "--user" if sub == "logout" && user.is_none() => user = Some(*it.next().ok_or("--user needs a login")?),
            _ => return Ok(usage_code()),
        }
    }
    let home = home::dir()?;
    let hub_root = home::active_hub(&home::roots(&home)?, hub_pick)?.map(|r| r.path);
    let env: Vec<(String, String)> = std::env::vars().collect();
    let tools = spawn::Tools::from_env(hub_root.as_deref().unwrap_or(std::path::Path::new(".")), &env);
    let child = spawn::child_env(&env, &home::token(&home).unwrap_or_default(), &[]);
    let before = github::status(&tools.gh, &child);
    let (old, new) = match sub {
        "status" => {
            if json_out {
                println!("{before}");
            } else if before["gh"] == "missing" {
                println!("gh: missing");
            } else if before["logged_in"] != true {
                println!("not signed in");
            } else {
                for a in before["accounts"].as_array().into_iter().flatten() {
                    let tag = if a["active"] == true { " (active)" } else { "" };
                    println!("{}{tag}", a["login"].as_str().unwrap_or(""));
                }
            }
            return Ok(0);
        }
        "login" => {
            github::login_interactive(&tools.gh, &child)?;
            (active(&before), active(&github::status(&tools.gh, &child)))
        }
        "logout" => {
            let login = match user {
                Some(u) => u.to_owned(),
                None => active(&before).as_str().ok_or("no active gh account")?.to_owned(),
            };
            github::logout(&tools.gh, &child, &login)?;
            (json!(login), Value::Null)
        }
        _ => return Ok(usage_code()),
    };
    if let Some(h) = hub_root {
        hub::audit(&h, "github", "account", old, new)?;
    }
    Ok(0)
}

fn usage_code() -> u8 {
    eprintln!("{USAGE}");
    2
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
