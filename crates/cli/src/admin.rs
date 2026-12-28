//! Machine and hub settings from the terminal: `token show|rotate`, `github ...`, `ai ...`.
//! Each change to a hub is audited there, as the board's Settings does.

use dtech_aidlc_core::audit::{self, Scope, Via};
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{ai, github, home, spawn};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
dtech-aidlc token show                   print the fixed access token
dtech-aidlc token rotate                 replace the fixed access token
dtech-aidlc github status [--json] [--hub <name>]
                                         the machine gh accounts and the hub's method and PAT (DTECH_AIDLC_GH picks the gh binary)
dtech-aidlc github login [--hub <name>]  sign in with gh auth login --web in this terminal
dtech-aidlc github login --device [--json] [--hub <name>]
                                         sign in with a one-time code; Enter cancels
dtech-aidlc github switch <login> [--hub <name>]
                                         make another signed-in account active
dtech-aidlc github test [--stdin] [--json] [--hub <name>]
                                         check the hub's PAT (or one from stdin, not stored)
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
dtech-aidlc ai profile set <name> [--hub <name>]
                                         add or replace a profile from one JSON object on stdin; optional keys:
                                         reasoning (low, medium, high, xhigh, max), thinking (off),
                                         max_output_tokens (1000 to 128000), temperature, top_p,
                                         image_marks ({model: yes, no or null}; marks not named stay)
dtech-aidlc ai profile delete <name> [--hub <name>]
                                         delete a profile and its key
dtech-aidlc ai use <profile> [--hub <name>]
                                         make a profile active for the next spawns
dtech-aidlc ai set-key <profile> [--hub <name>]
                                         store the profile's key from one stdin line (pipe it; a TTY echoes)
dtech-aidlc ai remove-key <profile> [--hub <name>]
                                         delete the profile's key from the keychain
dtech-aidlc ai test <profile> [--try <key>=<value>] [--json] [--hub <name>]
                                         per model one tiny request and one test picture; --try also tries
                                         a value, such as reasoning=max; exit 1 when a model does not answer
dtech-aidlc ai models <profile> [--json] [--hub <name>]
                                         list the model ids the profile's endpoint offers, with its stored key";

/// `token|github|ai ...`: the exit code (2 on a usage error).
pub fn run(args: &[&str]) -> Result<u8, String> {
    match args {
        ["token", sub @ ("show" | "rotate")] => {
            let home = home::dir()?;
            let t = if *sub == "show" {
                home::token_or_create(&home)?
            } else {
                home::rotate_token(&home, Via::Cli)?
            };
            println!("{t}");
            Ok(0)
        }
        ["github", rest @ ..] => github_cmd(rest),
        ["ai", rest @ ..] => ai_cmd(rest),
        _ => Ok(usage_code()),
    }
}

/// `github status|login|logout|switch|test|method|set-token|remove-token`. With a resolved hub,
/// each change is audited there.
fn github_cmd(args: &[&str]) -> Result<u8, String> {
    let (Some(&sub), rest) = (args.first(), args.get(1..).unwrap_or(&[])) else {
        return Ok(usage_code());
    };
    let (mut json_out, mut hub_pick, mut user, mut method, mut login, mut stdin, mut device) =
        (false, None, None, None, None, false, false);
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--json" if matches!(sub, "status" | "login" | "test") && !json_out => json_out = true,
            "--hub" if hub_pick.is_none() => {
                hub_pick = Some(*it.next().ok_or("--hub needs a name")?)
            }
            "--user" if sub == "logout" && user.is_none() => {
                user = Some(*it.next().ok_or("--user needs a login")?)
            }
            "--stdin" if sub == "test" && !stdin => stdin = true,
            "--device" if sub == "login" && !device => device = true,
            m @ ("A" | "B") if sub == "method" && method.is_none() => method = Some(m),
            l if sub == "switch" && login.is_none() && !l.starts_with('-') => login = Some(l),
            _ => return Ok(usage_code()),
        }
    }
    let (home, hub_root, env, tools) = hub_ctx(hub_pick)?;
    let kc = Keychain::from_env(&env);
    if matches!(sub, "method" | "set-token" | "remove-token" | "test") {
        let hub = hub_root.ok_or("no hub: github method, token and test commands need a hub")?;
        let err = |(code, m): github::Error| match code {
            // 422: a value the hub refuses, already in words (`_`).
            400 => format!("invalid {m}"),
            503 => dtech_aidlc_core::keychain::MISSING.to_owned(),
            _ => m,
        };
        match sub {
            "method" => {
                github::set_method(&hub, method.ok_or("github method needs A or B")?, Via::Cli)
                    .map_err(err)?;
            }
            "set-token" => {
                github::set_token(&hub, &kc, &stdin_line("token")?, Via::Cli).map_err(err)?;
            }
            "test" => return github_test(&hub, &home, &env, &kc, &tools, stdin, json_out),
            _ => {
                github::remove_token(&hub, &kc, Via::Cli).map_err(err)?;
            }
        }
        return Ok(0);
    }
    let child = github::machine_env(&home, &env);
    match sub {
        "status" => {
            let v = match &hub_root {
                Some(h) => github::view(
                    h,
                    &home,
                    &env,
                    &kc,
                    &tools.gh,
                    dtech_aidlc_core::util::now_ms(),
                ),
                None => serde_json::json!({"a": github::status(&tools.gh, &child)}),
            };
            if json_out {
                println!("{v}");
            } else {
                print_github_status(&v);
            }
            Ok(0)
        }
        "login" if device => device_login(hub_root.as_deref(), &tools.gh, &child, json_out),
        "login" if !json_out => {
            let before = github::status(&tools.gh, &child);
            github::login_interactive(&tools.gh, &child)?;
            if let Some(h) = hub_root {
                let changes = [(
                    "account".to_owned(),
                    github::active(&before),
                    github::active(&github::status(&tools.gh, &child)),
                )];
                audit::record(Scope::Hub(&h), "github", &changes, Via::Cli);
            }
            Ok(0)
        }
        "logout" | "switch" => {
            let login = match (sub, user, login) {
                ("switch", _, Some(l)) => l.to_owned(),
                ("switch", _, None) => return Ok(usage_code()),
                (_, Some(u), _) => u.to_owned(),
                _ => github::active(&github::status(&tools.gh, &child))
                    .as_str()
                    .ok_or("no active gh account")?
                    .to_owned(),
            };
            let f = if sub == "switch" {
                github::switch_account
            } else {
                github::logout_account
            };
            f(hub_root.as_deref(), &tools.gh, &child, &login, Via::Cli).map_err(|(_, m)| {
                if m.is_empty() {
                    format!("invalid login {login}")
                } else {
                    m
                }
            })?;
            Ok(0)
        }
        _ => Ok(usage_code()),
    }
}

/// One line from stdin, without its line end (pipe it; a TTY echoes).
fn stdin_line(what: &str) -> Result<String, String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("cannot read the {what} from stdin: {e}"))?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// `github status` as text: the machine accounts, then the warnings.
fn print_github_status(v: &serde_json::Value) {
    let a = &v["a"];
    if a["gh"] == "missing" {
        println!("gh: missing");
    } else if a["logged_in"] != true {
        println!("not signed in");
    } else {
        for acc in a["accounts"].as_array().into_iter().flatten() {
            let tag = if acc["active"] == true {
                " (active)"
            } else {
                ""
            };
            println!("{}{tag}", acc["login"].as_str().unwrap_or(""));
        }
    }
    if v["b"]["warn"] == true {
        println!(
            "warning: the hub's GitHub token expires in {} days",
            v["b"]["expires_in_days"]
        );
    }
}

/// `github test [--stdin]`: the saved PAT, or one from stdin (not stored).
fn github_test(
    hub: &Path,
    home: &Path,
    env: &[(String, String)],
    kc: &Keychain,
    tools: &spawn::Tools,
    stdin: bool,
    json_out: bool,
) -> Result<u8, String> {
    let pasted = if stdin {
        Some(stdin_line("token")?)
    } else {
        None
    };
    if pasted
        .as_deref()
        .is_some_and(|t| !dtech_aidlc_core::keychain::valid_secret(t))
    {
        return Err("invalid token".into());
    }
    match github::test(hub, home, env, kc, &tools.gh, pasted.as_deref()) {
        Ok(info) if json_out => println!(
            "{}",
            serde_json::json!({"login": info.login, "expires_at": info.expires_at})
        ),
        Ok(info) => println!(
            "token ok: {}  expires: {}",
            info.login,
            info.expires_at.as_deref().unwrap_or("-")
        ),
        Err((409, m)) => {
            return Err(if m.is_empty() {
                "no token saved: run dtech-aidlc github set-token".into()
            } else {
                m
            })
        }
        Err((_, m)) => {
            return Err(if m.is_empty() {
                "settings unavailable".into()
            } else {
                m
            })
        }
    }
    Ok(0)
}

/// `github login --device` (P3b §3 answer 2): the code and URL, then a poll every second until
/// done, expired, cancelled (a line on stdin) or a gh error. gh runs in this terminal's group.
fn device_login(
    hub: Option<&Path>,
    gh: &Path,
    env: &[(String, String)],
    json_out: bool,
) -> Result<u8, String> {
    use dtech_aidlc_core::device_login::{self, StartError, State};
    let v = device_login::start(gh, env, false).map_err(|e| match e {
        StartError::Running { .. } => "a sign-in is already running".to_owned(),
        StartError::Cancelled => "cancelled".to_owned(),
        StartError::Gh(m) => m,
    })?;
    if !json_out {
        println!(
            "Open {} and enter code {}",
            v.url.as_deref().unwrap_or(""),
            v.code.as_deref().unwrap_or("")
        );
        println!("Waiting for GitHub (press Enter to cancel)");
    }
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = cancelled.clone();
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            device_login::cancel();
        }
    });
    let end = loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
            break device_login::View {
                message: Some("cancelled".into()),
                ..device_login::cancel()
            };
        }
        let v = device_login::poll(hub, gh, env, Via::Cli);
        if matches!(v.state, State::Done | State::Error) {
            break v;
        }
    };
    if json_out {
        println!("{}", end.to_json());
    }
    match (end.state, end.message.as_deref()) {
        (State::Done, _) => {
            if !json_out {
                let who = github::active(&github::status(gh, env));
                println!("signed in as {}", who.as_str().unwrap_or("?"));
            }
            Ok(0)
        }
        (_, Some("timed out")) => {
            if !json_out {
                println!("expired");
            }
            Ok(1)
        }
        (_, m) => {
            if !json_out {
                println!("{}", m.unwrap_or("failed"));
            }
            Ok(1)
        }
    }
}

/// The home, the resolved hub (as `serve` resolves it), the UTF-8 process env and the tools.
type HubCtx = (
    PathBuf,
    Option<PathBuf>,
    Vec<(String, String)>,
    spawn::Tools,
);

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

/// `ai profile set <name>` (one JSON object on stdin) and `ai profile delete <name>`.
fn ai_profile_cmd(args: &[&str]) -> Result<u8, String> {
    let (op, name, hub_pick) = match args {
        [op @ ("set" | "delete"), name] if !name.starts_with('-') => (*op, *name, None),
        [op @ ("set" | "delete"), name, "--hub", h] if !name.starts_with('-') => {
            (*op, *name, Some(*h))
        }
        _ => return Ok(usage_code()),
    };
    let (_, hub_root, env, _) = hub_ctx(hub_pick)?;
    let hub = hub_root.ok_or("no hub: ai commands need a hub")?;
    let kc = Keychain::from_env(&env);
    if op == "delete" {
        ai::delete_profile(&hub, &kc, name, Via::Cli).map_err(|e| ai_err(name, e))?;
        return Ok(0);
    }
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut std::io::Read::take(std::io::stdin(), 64 * 1024),
        &mut text,
    )
    .map_err(|e| format!("cannot read the profile from stdin: {e}"))?;
    let obj: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("the profile on stdin is not JSON: {e}"))?;
    if !obj.is_object() || obj.get("name").is_some() {
        return Err(
            "the profile on stdin must be one JSON object of its fields, without name".into(),
        );
    }
    ai::upsert_profile(&hub, name, &obj, Via::Cli).map_err(|e| ai_err(name, e))?;
    Ok(0)
}

/// `ai status` as text: the profiles with masked keys, then the warnings.
fn print_ai_status(v: &serde_json::Value) {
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
    if v["warn_machine_unverified"] == true {
        println!("warning: the machine profile is active and has no passing AI Test; run dtech-aidlc ai test machine");
    }
    if let Some(e) = v["env_error"].as_str() {
        println!("warning: {e}");
    }
}

/// `ai status|use|set-key|remove-key|test|models|profile`; each change is audited in the hub.
fn ai_cmd(args: &[&str]) -> Result<u8, String> {
    let (Some(&sub), rest) = (args.first(), args.get(1..).unwrap_or(&[])) else {
        return Ok(usage_code());
    };
    if sub == "profile" {
        return ai_profile_cmd(rest);
    }
    let (mut json_out, mut hub_pick, mut profile) = (false, None, None);
    let mut try_value = None;
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--try" if sub == "test" && try_value.is_none() => {
                let given = it.next().and_then(|t| t.split_once('='));
                let (key, value) = given.ok_or("--try needs key=value")?;
                // A number is a number; anything else is a word.
                let value = serde_json::from_str(value)
                    .ok()
                    .filter(serde_json::Value::is_number)
                    .unwrap_or_else(|| value.into());
                try_value = Some((key.to_owned(), value));
            }
            "--json" if matches!(sub, "status" | "test" | "models") && !json_out => json_out = true,
            "--hub" if hub_pick.is_none() => {
                hub_pick = Some(*it.next().ok_or("--hub needs a name")?)
            }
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
    match sub {
        "status" => {
            let v = ai::view(&hub, &home, &env, &kc)?;
            if json_out {
                println!("{v}");
            } else {
                print_ai_status(&v);
            }
            return Ok(0);
        }
        "use" => ai::set_active(&hub, p, Via::Cli).map_err(|e| ai_err(p, e))?,
        "set-key" => {
            ai::set_key(&hub, &kc, p, &stdin_line("key")?, Via::Cli).map_err(|e| ai_err(p, e))?
        }
        "remove-key" => ai::remove_key(&hub, &kc, p, Via::Cli).map_err(|e| ai_err(p, e))?,
        "test" => return ai_test_cmd(&hub, &home, &env, &kc, &tools, (p, try_value), json_out),
        "models" => {
            use dtech_aidlc_core::ai_models;
            let ids = ai_models::target(&hub, &kc, &serde_json::json!({"profile": p}))
                .and_then(|t| ai_models::fetch(&t))
                .map_err(|(_, e)| e)?;
            if json_out {
                println!("{}", serde_json::json!({"models": ids}));
            } else {
                ids.iter().for_each(|m| println!("{m}"));
            }
            return Ok(0);
        }
        _ => return Ok(usage_code()),
    };
    Ok(0)
}

#[cfg(unix)]
fn ai_test_cmd(
    hub: &Path,
    home: &Path,
    env: &[(String, String)],
    kc: &Keychain,
    tools: &spawn::Tools,
    (p, try_value): (&str, Option<(String, serde_json::Value)>),
    json_out: bool,
) -> Result<u8, String> {
    let res =
        dtech_aidlc_core::runner_loop::ai_test(hub, home, env, kc, tools, p, try_value, Via::Cli)?;
    if json_out {
        println!(
            "{}",
            serde_json::json!({"results": res.iter().map(|r| r.to_json()).collect::<Vec<_>>()})
        );
    } else {
        for r in &res {
            println!("{}  {}  {} ms  {}", r.model, r.status, r.ms, r.detail);
            for (what, learned) in [("sees images", &r.picture), ("tried value", &r.tried)] {
                if let Some(l) = learned {
                    println!("  {what}: {}  {}", l.value.unwrap_or("not known"), l.detail);
                }
            }
        }
    }
    Ok(if res.iter().all(|r| r.status == "ok") {
        0
    } else {
        1
    })
}

#[cfg(not(unix))]
fn ai_test_cmd(
    _: &Path,
    _: &Path,
    _: &[(String, String)],
    _: &Keychain,
    _: &spawn::Tools,
    _: (&str, Option<(String, serde_json::Value)>),
    _: bool,
) -> Result<u8, String> {
    Err("ai test is not supported on this platform".into())
}

fn usage_code() -> u8 {
    eprintln!("{USAGE}");
    2
}
