//! `dtech-aidlc-app`: `mcp` (stdio MCP server), `serve` (dashboard for all registered repos)
//! `token show|rotate` (the fixed access token in the home dir) and `github status|login|logout`.

use dtech_aidlc_app::{mcp, monitor};
use dtech_aidlc_core::spawn;
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{ai, github, home, hub};
use std::path::{Path, PathBuf};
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
                                       sign out one account (default: the active one)
dtech-aidlc-app github method <A|B> [--hub <name>]
                                       A: the machine gh login; B: the hub's fine-grained PAT
dtech-aidlc-app github set-token [--hub <name>]
                                       store the hub's PAT from one stdin line (pipe it; a TTY echoes)
dtech-aidlc-app github remove-token [--hub <name>]
                                       delete the hub's PAT from the keychain
dtech-aidlc-app ai status [--json] [--hub <name>]
                                       the hub's AI profiles, masked keys and last Test
dtech-aidlc-app ai use <profile> [--hub <name>]
                                       make a profile active for the next spawns
dtech-aidlc-app ai set-key <profile> [--hub <name>]
                                       store the profile's key from one stdin line (pipe it; a TTY echoes)
dtech-aidlc-app ai remove-key <profile> [--hub <name>]
                                       delete the profile's key from the keychain
dtech-aidlc-app ai test <profile> [--json] [--hub <name>]
                                       one tiny request per model; exit 1 when any probe fails";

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
        Some("ai") => match ai_cmd(&args[1..]) {
            Ok(c) => ExitCode::from(c),
            Err(e) => {
                eprintln!("dtech-aidlc-app: {e}");
                ExitCode::from(1)
            }
        },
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

/// `github status|login|logout`. With a resolved hub, each account change is audited there.
fn github_cmd(args: &[OsString]) -> Result<u8, String> {
    let args: Vec<&str> = args.iter().map(|a| a.to_str().ok_or("arguments must be UTF-8")).collect::<Result<_, _>>()?;
    let (Some(&sub), rest) = (args.first(), args.get(1..).unwrap_or(&[])) else { return Ok(usage_code()) };
    let (mut json_out, mut hub_pick, mut user, mut method) = (false, None, None, None);
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--json" if sub == "status" && !json_out => json_out = true,
            "--hub" if hub_pick.is_none() => hub_pick = Some(*it.next().ok_or("--hub needs a name")?),
            "--user" if sub == "logout" && user.is_none() => user = Some(*it.next().ok_or("--user needs a login")?),
            m @ ("A" | "B") if sub == "method" && method.is_none() => method = Some(m),
            _ => return Ok(usage_code()),
        }
    }
    let (home, hub_root, env, tools) = hub_ctx(hub_pick)?;
    if matches!(sub, "method" | "set-token" | "remove-token") {
        let hub = hub_root.ok_or("no hub: github method and token commands need a hub")?;
        let kc = Keychain::from_env(&env);
        let err = |(code, m): github::Error| match code {
            400 => format!("invalid {m}"),
            503 => dtech_aidlc_core::keychain::MISSING.to_owned(),
            _ => m,
        };
        let changes = match sub {
            "method" => github::set_method(&hub, method.ok_or("github method needs A or B")?).map_err(err)?,
            "set-token" => {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).map_err(|e| format!("cannot read the token from stdin: {e}"))?;
                github::set_token(&hub, &kc, line.trim_end_matches(['\r', '\n'])).map_err(err)?
            }
            _ => github::remove_token(&hub, &kc).map_err(err)?,
        };
        for (key, old, new) in changes {
            hub::audit(&hub, "github", &key, old, new)?;
        }
        return Ok(0);
    }
    let child = spawn::child_env(&env, &home::token(&home).unwrap_or_default(), &[]);
    let before = github::status(&tools.gh, &child);
    let changes = match sub {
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
            vec![("account".to_owned(), github::active(&before), github::active(&github::status(&tools.gh, &child)))]
        }
        "logout" => {
            let login = match user {
                Some(u) => u.to_owned(),
                None => github::active(&before).as_str().ok_or("no active gh account")?.to_owned(),
            };
            github::logout(&tools.gh, &child, &login)?;
            github::logout_changes(&before, &github::status(&tools.gh, &child), &login)
        }
        _ => return Ok(usage_code()),
    };
    if let Some(h) = hub_root {
        for (key, old, new) in changes {
            hub::audit(&h, "github", &key, old, new)?;
        }
    }
    Ok(0)
}

/// The home, the resolved hub (as `serve` resolves it), the UTF-8 process env and the tools.
type HubCtx = (PathBuf, Option<PathBuf>, Vec<(String, String)>, spawn::Tools);

fn hub_ctx(hub_pick: Option<&str>) -> Result<HubCtx, String> {
    let home = home::dir()?;
    let hub_root = home::active_hub(&home::roots(&home)?, hub_pick)?.map(|r| r.path);
    let env = spawn::utf8_env(std::env::vars_os());
    let tools = spawn::Tools::from_env(hub_root.as_deref().unwrap_or(Path::new(".")), &env);
    Ok((home, hub_root, env, tools))
}

/// An `ai::Error` as a CLI message.
fn ai_err(p: &str, (code, m): ai::Error) -> String {
    match code {
        400 => format!("invalid {m}"),
        404 => format!("AI profile {p} does not exist"),
        409 => format!("AI profile {p} is active; make another profile active first"),
        503 => dtech_aidlc_core::keychain::MISSING.into(),
        _ => m,
    }
}

/// `ai status|use|set-key|remove-key|test`; each change is audited in the hub.
fn ai_cmd(args: &[OsString]) -> Result<u8, String> {
    let args: Vec<&str> = args.iter().map(|a| a.to_str().ok_or("arguments must be UTF-8")).collect::<Result<_, _>>()?;
    let (Some(&sub), rest) = (args.first(), args.get(1..).unwrap_or(&[])) else { return Ok(usage_code()) };
    let (mut json_out, mut hub_pick, mut profile) = (false, None, None);
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--json" if matches!(sub, "status" | "test") && !json_out => json_out = true,
            "--hub" if hub_pick.is_none() => hub_pick = Some(*it.next().ok_or("--hub needs a name")?),
            p if !p.starts_with('-') && sub != "status" && profile.is_none() => profile = Some(p),
            _ => return Ok(usage_code()),
        }
    }
    if sub != "status" && profile.is_none() {
        return Ok(usage_code());
    }
    let (home, hub_root, env, tools) = hub_ctx(hub_pick)?;
    let hub = hub_root.ok_or("no hub: ai commands need a hub")?;
    let kc = Keychain::from_env(&env);
    let p = profile.unwrap_or_default();
    let changes = match sub {
        "status" => {
            let v = ai::status(&hub, &kc)?;
            if json_out {
                println!("{v}");
            } else {
                println!("keychain: {}", v["keychain"].as_str().unwrap_or(""));
                for r in v["profiles"].as_array().into_iter().flatten() {
                    let name = r["name"].as_str().unwrap_or("");
                    let tag = if v["active"] == name { " (active)" } else { "" };
                    let key = match (r["kind"].as_str(), r["key"].as_str()) {
                        (Some("machine"), _) => "",
                        (_, Some(k)) => k,
                        _ => "key not set",
                    };
                    println!("{name}{tag}  {}  {key}", r["kind"].as_str().unwrap_or(""));
                }
            }
            return Ok(0);
        }
        "use" => ai::set_active(&hub, p).map_err(|e| ai_err(p, e))?,
        "set-key" => {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).map_err(|e| format!("cannot read the key from stdin: {e}"))?;
            ai::set_key(&hub, &kc, p, line.trim_end_matches(['\r', '\n'])).map_err(|e| ai_err(p, e))?
        }
        "remove-key" => ai::remove_key(&hub, &kc, p).map_err(|e| ai_err(p, e))?,
        "test" => return ai_test_cmd(&hub, &home, &env, &kc, &tools, p, json_out),
        _ => return Ok(usage_code()),
    };
    for (key, old, new) in changes {
        hub::audit(&hub, "ai", &key, old, new)?;
    }
    Ok(0)
}

#[cfg(unix)]
fn ai_test_cmd(hub: &Path, home: &Path, env: &[(String, String)], kc: &Keychain, tools: &spawn::Tools, p: &str, json_out: bool) -> Result<u8, String> {
    let res = dtech_aidlc_core::runner_loop::ai_test(hub, home, env, kc, tools, p)?;
    if json_out {
        println!("{}", serde_json::json!({"results": res.iter().map(|r| r.to_json()).collect::<Vec<_>>()}));
    } else {
        for r in &res {
            println!("{}  {}  {} ms  {}", r.model, r.status, r.ms, r.detail);
        }
    }
    Ok(if res.iter().all(|r| r.status == "ok") { 0 } else { 1 })
}

#[cfg(not(unix))]
fn ai_test_cmd(_: &Path, _: &Path, _: &[(String, String)], _: &Keychain, _: &spawn::Tools, _: &str, _: bool) -> Result<u8, String> {
    Err("ai test is not supported on this platform".into())
}

fn usage_code() -> u8 {
    eprintln!("{USAGE}");
    2
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
