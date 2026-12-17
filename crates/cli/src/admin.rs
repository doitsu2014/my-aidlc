//! Machine and hub settings from the terminal: `token show|rotate`, `github ...`, `ai ...`.
//! Each change to a hub is audited there, as the board's Settings does.

use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{ai, github, home, hub, spawn};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
dtech-aidlc token show|rotate             print or replace the fixed access token
dtech-aidlc github status [--json] [--hub <name>]
                                         the machine gh accounts (DTECH_AIDLC_GH picks the gh binary)
dtech-aidlc github login [--hub <name>]  sign in with gh auth login --web in this terminal
dtech-aidlc github logout [--user <login>] [--hub <name>]
                                         sign out one account (default: the active one)
dtech-aidlc github method <A|B> [--hub <name>]
                                         A: the machine gh login; B: the hub's fine-grained PAT
dtech-aidlc github set-token [--hub <name>]
                                         store the hub's PAT from one stdin line (pipe it; a TTY echoes)
dtech-aidlc github remove-token [--hub <name>]
                                         delete the hub's PAT from the keychain
dtech-aidlc ai status [--json] [--hub <name>]
                                         the hub's AI profiles, masked keys and last Test
dtech-aidlc ai use <profile> [--hub <name>]
                                         make a profile active for the next spawns
dtech-aidlc ai set-key <profile> [--hub <name>]
                                         store the profile's key from one stdin line (pipe it; a TTY echoes)
dtech-aidlc ai remove-key <profile> [--hub <name>]
                                         delete the profile's key from the keychain
dtech-aidlc ai test <profile> [--json] [--hub <name>]
                                         one tiny request per model; exit 1 when any probe fails";

/// `token|github|ai ...`: the exit code (2 on a usage error).
pub fn run(args: &[&str]) -> Result<u8, String> {
    match args {
        ["token", sub @ ("show" | "rotate")] => {
            let f = if *sub == "show" { home::token_or_create } else { home::rotate_token };
            println!("{}", f(&home::dir()?)?);
            Ok(0)
        }
        ["github", rest @ ..] => github_cmd(rest),
        ["ai", rest @ ..] => ai_cmd(rest),
        _ => Ok(usage_code()),
    }
}

/// `github status|login|logout`. With a resolved hub, each account change is audited there.
fn github_cmd(args: &[&str]) -> Result<u8, String> {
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
fn ai_cmd(args: &[&str]) -> Result<u8, String> {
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

