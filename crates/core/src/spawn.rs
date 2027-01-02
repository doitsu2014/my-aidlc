//! Builders for a runner session (spec D4, D6; P2c D4): tools, env, settings, prompt, agents,
//! argv. Nothing here spawns `claude` or `gh` or reads the process env; `session_env` reads
//! secrets through the core keychain seam.

use crate::keychain::Keychain;
use crate::terminal::Mode;
use crate::{ai, ai_caps, config, github, home, images, install, intent, stages};
use serde_json::{json, Map, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The external binaries and the clone URL prefix a runner uses.
#[derive(Clone, Debug)]
pub struct Tools {
    pub claude: PathBuf,
    pub gh: PathBuf,
    pub github_url: String,
}

impl Tools {
    /// `DTECH_AIDLC_CLAUDE`, else the hub's `claude_bin`, else `claude`; `DTECH_AIDLC_GH`, else `gh`;
    /// `DTECH_AIDLC_GITHUB_URL`, else `https://github.com/`. Reads only the passed env.
    pub fn from_env(hub: &Path, env: &[(String, String)]) -> Tools {
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        Tools {
            claude: PathBuf::from(
                get("DTECH_AIDLC_CLAUDE")
                    .or_else(|| config::claude_bin(hub))
                    .unwrap_or_else(|| "claude".into()),
            ),
            gh: PathBuf::from(get("DTECH_AIDLC_GH").unwrap_or_else(|| "gh".into())),
            github_url: get("DTECH_AIDLC_GITHUB_URL")
                .unwrap_or_else(|| "https://github.com/".into()),
        }
    }
}

/// The only base-env names a session gets (`DTECH_AIDLC_ROOT` is set through `extra`).
/// `CARGO_HOME` and `RUSTUP_HOME`: the image's shared Rust toolchain (deploy/Dockerfile).
pub const ALLOW_ENV: [&str; 16] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "SSH_AUTH_SOCK",
    "GH_CONFIG_DIR",
    "DTECH_AIDLC_HOME",
    "DTECH_AIDLC_TELEMETRY",
    "CARGO_HOME",
    "RUSTUP_HOME",
];

/// The pairs whose name and value are both UTF-8 (P2c fix 3); others are dropped.
pub fn utf8_env(iter: impl Iterator<Item = (OsString, OsString)>) -> Vec<(String, String)> {
    iter.filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// Allowlisted names from `base` whose value does not contain `token` (when non-empty), plus
/// `extra`. A name in `extra` replaces the base copy (one copy, later wins).
pub fn child_env(
    base: &[(String, String)],
    token: &str,
    extra: &[(&str, String)],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = base
        .iter()
        .filter(|(k, v)| {
            ALLOW_ENV.contains(&k.as_str()) && (token.is_empty() || !v.contains(token))
        })
        .filter(|(k, _)| !extra.iter().any(|(e, _)| e == k))
        .cloned()
        .collect();
    out.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
    out
}

/// A session's env and the AI profile it was built for.
#[derive(Clone, Debug)]
pub struct SessionEnv {
    pub vars: Vec<(String, String)>,
    pub profile: ai::Profile,
    /// The GitHub method B part (`github::auth_env`), for `git` and `gh` calls.
    pub git: Vec<(String, String)>,
}

impl SessionEnv {
    /// The secret values (AI profile key, GitHub token) to mask in anything shown or logged.
    pub fn secrets(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (k, v) in self.vars.iter().chain(self.git.iter()) {
            let secret = ai::SECRET_VARS.contains(&k.as_str()) || k == "GH_TOKEN";
            if secret && !out.contains(v) {
                out.push(v.clone());
            }
        }
        out
    }
}

/// `claude -p` stops background subagents 10 minutes after the main turn ends; a stage loop that
/// launched its builder in the background lost its work that way. The session waits for them
/// instead: `stage_timeout` still ends a runaway session.
pub const BG_WAIT: (&str, &str) = ("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS", "0");

/// The only session env builder (runner, AI Test, Check access): [`ai_env`], then the GitHub
/// method B vars (later names win). Any profile, token or keychain problem is an `Err`.
pub fn session_env(
    hub: &Path,
    home: &Path,
    base: &[(String, String)],
    kc: &Keychain,
    profile: Option<&str>,
) -> Result<SessionEnv, String> {
    let mut se = ai_env(hub, home, base, kc, profile)?;
    se.git = github::auth_env(hub, kc)?;
    se.vars.retain(|(k, _)| !se.git.iter().any(|(g, _)| g == k));
    se.vars.extend(se.git.iter().cloned());
    Ok(se)
}

/// The env of an AI call that needs no GitHub login: allowlisted base, then `DTECH_AIDLC_ROOT`,
/// then the profile's vars. `profile` `None` is the active one.
pub fn ai_env(
    hub: &Path,
    home: &Path,
    base: &[(String, String)],
    kc: &Keychain,
    profile: Option<&str>,
) -> Result<SessionEnv, String> {
    let all = ai::load(hub)?;
    let p = match profile {
        None => all.active,
        Some(name) => all
            .profiles
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("AI profile {name} does not exist"))?,
    };
    let mut extra: Vec<(String, String)> = vec![
        ("DTECH_AIDLC_ROOT".into(), hub.display().to_string()),
        (BG_WAIT.0.into(), BG_WAIT.1.into()),
    ];
    extra.extend(ai::spawn_vars(hub, kc, &p.name)?);
    // An unreadable token leaves nothing to filter (serve creates it before the runner starts).
    let token = home::token(home).unwrap_or_default();
    let refs: Vec<(&str, String)> = extra.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    Ok(SessionEnv {
        vars: child_env(base, &token, &refs),
        profile: p,
        git: Vec::new(),
    })
}

/// Where `program` is, as a program with this `PATH` would find it.
pub fn resolved(program: &Path, env: &[(String, String)]) -> PathBuf {
    if program.components().count() > 1 {
        return std::path::absolute(program).unwrap_or_else(|_| program.to_owned());
    }
    let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v);
    path.into_iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join(program))
        .find(|file| file.is_file())
        .unwrap_or_else(|| program.to_owned())
}

/// `runs/settings.json` for a session: allowed tools, denies (gate commands, the token, hub
/// state files, the machine database, and base clones for Plan and Design) and the telemetry
/// Stop hook.
pub fn settings_json(home: &Path, hub: &Path, stage: &str, base_clones: &[PathBuf]) -> Value {
    json!({
        "permissions": {
            "allow": ["Bash", "Read", "Edit", "Write", "Glob", "Grep", "Agent", "TodoWrite"],
            "deny": stage_deny(home, hub, stage, base_clones),
        },
        "hooks": {"Stop": [{"hooks": [{"type": "command", "command": install::HOOK, "timeout": 5}]}]},
    })
}

/// What a stage may not do: Plan and Design also leave the base clones as they are.
fn stage_deny(home: &Path, hub: &Path, stage: &str, base_clones: &[PathBuf]) -> Vec<String> {
    let mut deny = shared_deny(home, hub);
    if matches!(stage, "plan" | "design") {
        deny.extend(
            base_clones
                .iter()
                .map(|c| format!("Edit(/{}/**)", c.display())),
        );
    }
    deny
}

/// The commands that do what a proposal of the Assistant does, and `terminal`, which is the
/// person's switch for its session. The commands in [`shared_deny`] come on top.
const ASSISTANT_DENIED: [&str; 15] = [
    "review",
    "task new",
    "task edit",
    "task done",
    "start",
    "intent run",
    "intent resume",
    "intent retry",
    "intent pause",
    "intent answer",
    "intent commit",
    "intent pr",
    "intent ship",
    "hub run",
    "terminal",
];

/// The commands that change settings, or store the result of a check in them. Settings are for a
/// person. [`changing_arguments`] covers the commands that only print without an argument.
const SETTINGS_DENIED: [&str; 21] = [
    "install",
    "init",
    "config reload",
    "repos add",
    "repos edit",
    "repos delete",
    "repos check",
    "extensions save",
    "registry remove",
    "github login",
    "github switch",
    "github test",
    "github logout",
    "github method",
    "github set-token",
    "github remove-token",
    "ai profile",
    "ai use",
    "ai set-key",
    "ai remove-key",
    "ai test",
];

/// The options with which `settings general` and `settings workflow` change something.
const SETTINGS_OPTIONS: [&str; 6] = [
    "--name",
    "--description",
    "--gates",
    "--max-parallel",
    "--stage-timeout",
    "--auto-compact",
];

/// What the Assistant may not do, so that a change goes through a proposal or a person. It prevents
/// mistakes; it does not stop a program that wants to get around it.
fn assistant_deny(home: &Path, hub: &Path) -> Vec<String> {
    let mut deny = shared_deny(home, hub);
    let own = ASSISTANT_DENIED.iter().chain(&SETTINGS_DENIED);
    deny.extend(own.map(|c| format!("Bash(dtech-aidlc {c}:*)")));
    let with_options: Vec<String> = deny.iter().flat_map(|r| option_before(r)).collect();
    deny.extend(with_options);
    deny.extend(changing_arguments());
    deny
}

/// `rule` for the same command with an option before one of its words, such as `--json`: the
/// program takes options in any place. Nothing for a rule of another kind.
fn option_before(rule: &str) -> Vec<String> {
    let command = rule
        .strip_prefix("Bash(dtech-aidlc ")
        .and_then(|r| r.strip_suffix(":*)"));
    let Some(command) = command else {
        return vec![];
    };
    let mut forms = vec![format!("--* {command}")];
    if let Some((group, verb)) = command.split_once(' ') {
        forms.push(format!("{group} --* {verb}"));
    }
    forms
        .iter()
        .flat_map(|f| ["", " *"].map(|end| format!("Bash(dtech-aidlc {f}{end})")))
        .collect()
}

/// The commands that print settings, in the forms that change them. A single ` *` at the end of a
/// rule would also match the command without an argument.
fn changing_arguments() -> Vec<String> {
    let mut forms: Vec<String> = SETTINGS_OPTIONS
        .iter()
        .flat_map(|o| [format!("settings *{o} *"), format!("*{o} * settings *")])
        .collect();
    forms.extend(["", "--* "].map(|before| format!("{before}config model * *")));
    forms.push("config --* model * *".into());
    for value in ["default", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
        forms.extend(["port ", "port --json ", "--json port "].map(|p| format!("{p}{value}*")));
    }
    forms
        .iter()
        .map(|f| format!("Bash(dtech-aidlc {f})"))
        .collect()
}

/// What no session may do, whatever its mode.
fn shared_deny(home: &Path, hub: &Path) -> Vec<String> {
    let mut deny: Vec<String> = ["approve", "reject", "back", "skip", "close", "decide"]
        .iter()
        .map(|c| format!("Bash(dtech-aidlc {c}:*)"))
        .collect();
    deny.push("Bash(dtech-aidlc token:*)".into());
    // The intent's model is a person's choice; a session must not pick its own next model.
    deny.push("Bash(dtech-aidlc intent model:*)".into());
    // Removing an intent deletes its worktrees, which cannot be undone.
    deny.push("Bash(dtech-aidlc intent remove:*)".into());
    deny.push("Bash(dtech-aidlc task delete:*)".into());
    // A person asks for a compaction; a session must not compact itself.
    deny.push("Bash(dtech-aidlc session:*)".into());
    deny.push("Bash(gh pr merge:*)".into());
    deny.push("Read(~/.dtech-aidlc/token)".into());
    // `//` is Claude's absolute-path form.
    deny.push(format!("Read(/{}/token)", home.display()));
    // The hub extension layer is board-edited only (P2d D9); repo extensions stay writable.
    let state = [
        "config.json",
        "repos.json",
        "intents/*/state.json",
        "intents/*/runs/settings.json",
        // A person's answers and the asked questions are written by `dtech-aidlc ask` and the board.
        "intents/*/answers.md",
        "intents/*/questions.json",
        "agents/**",
        "templates/**",
    ];
    let mut paths: Vec<String> = state
        .iter()
        .map(|f| format!("/{}/.dtech-aidlc/{f}", hub.display()))
        .collect();
    // Runner state, AI tests and the audits live in the machine database (and its -wal, -shm).
    paths.push(format!("/{}/{}*", home.display(), crate::db::FILE));
    // Claude Code matches file-permission denies only on `Edit(path)`, which covers every
    // file-editing tool; a `Write(path)` rule is rejected as "not matched by file permission checks".
    deny.extend(paths.iter().map(|p| format!("Edit({p})")));
    deny
}

/// The settings of the Assistant's live session: its deny rules and `hooks`. It
/// allows only to read the images of the hub's chats; for all else Claude Code asks in its manual
/// mode.
pub fn assistant_settings(home: &Path, hub: &Path, hooks: Value, options: &ProfileEnv) -> Value {
    // Without that folder no image can be stored either. A rule with `//` is an absolute path.
    let images = images::chats_folder(hub).ok();
    let allow: Vec<String> = images
        .iter()
        .map(|folder| format!("Read(/{}/**)", folder.display()))
        .collect();
    let mut settings = json!({
        "permissions": {"deny": assistant_deny(home, hub), "allow": allow},
        "hooks": hooks,
    });
    options.add_to(&mut settings);
    settings
}

/// What the AI profile's own keys add to a session: the `env` block of its `--settings`, because
/// the person's Claude Code settings beat process variables, and one sentence per cause for the
/// values that were not sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileEnv {
    pub env: Map<String, Value>,
    pub left_out: Vec<String>,
}

impl ProfileEnv {
    /// Adds the `env` block to `settings`; nothing when there is nothing to send.
    pub fn add_to(&self, settings: &mut Value) {
        if !self.env.is_empty() {
            settings["env"] = Value::Object(self.env.clone());
        }
    }
}

/// The keys a model can answer with an error, sent together or not at all.
const REQUEST_KEYS: [&str; 3] = ["thinking", "temperature", "top_p"];

fn key_name(key: &str) -> &'static str {
    match key {
        "thinking" => "thinking off",
        "top_p" => "top_p",
        _ => "temperature",
    }
}

/// The [`ProfileEnv`] of `p` for a session that uses `models` (resolved names). An intent can
/// have its own model, so what was checked when the profile was saved is checked again.
pub fn profile_env(p: &ai::Profile, models: &[String], tests: &ai_caps::Tests) -> ProfileEnv {
    let (provider, thinking) = (ai_caps::Provider::of(p), p.thinking());
    let blocking = |key: &str| {
        let value = p.options.get(key)?;
        ai_caps::blocking(key, value, provider, models, thinking, tests)
    };
    let mut sent = p.options.clone();
    let mut left_out = Vec::new();
    if let Some(level) = p.options.get("reasoning").and_then(Value::as_str) {
        // Claude Code lowers or drops a level only for the Claude models it knows.
        let cause = models.iter().find(|m| {
            let one = std::slice::from_ref(*m);
            let known =
                provider == ai_caps::Provider::Claude && ai_caps::row(provider, m).is_some();
            let level = Value::from(level);
            !known
                && ai_caps::blocking("reasoning", &level, provider, one, thinking, tests).is_some()
        });
        if let Some(model) = cause {
            sent.remove("reasoning");
            left_out.push(format!(
                "Reasoning level {level} was not sent, because it is not known to work with {}.",
                ai_caps::shown(model)
            ));
        }
    }
    let cause = REQUEST_KEYS
        .iter()
        .find_map(|k| Some((*k, blocking(k)?.to_owned())));
    if let Some((key, model)) = cause {
        let set: Vec<&str> = REQUEST_KEYS
            .into_iter()
            .filter(|k| sent.remove(*k).is_some())
            .map(key_name)
            .collect();
        left_out.push(left_out_text(&set, key_name(key), ai_caps::shown(&model)));
    }
    ProfileEnv {
        env: option_env(&sent),
        left_out,
    }
}

/// "Thinking off and temperature were not sent, because temperature is not known to work with m."
fn left_out_text(set: &[&str], cause: &str, model: &str) -> String {
    let names = match set {
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
        [] => String::new(),
    };
    let mut chars = names.chars();
    // `top_p` is a name and keeps its small letter.
    let names = match chars.next() {
        Some(c) if !names.starts_with("top_p") => c.to_uppercase().chain(chars).collect(),
        _ => names,
    };
    let (verb, cause) = if set.len() == 1 {
        ("was", "it")
    } else {
        ("were", cause)
    };
    format!("{names} {verb} not sent, because {cause} is not known to work with {model}.")
}

/// The variables that send `options` as they are, without asking whether they work.
pub fn option_env(options: &Map<String, Value>) -> Map<String, Value> {
    let mut env = Map::new();
    if let Some(level) = options.get("reasoning") {
        env.insert("CLAUDE_CODE_EFFORT_LEVEL".into(), level.clone());
        env.insert("CLAUDE_CODE_ALWAYS_ENABLE_EFFORT".into(), json!("1"));
    }
    if let Some(n) = options.get("max_output_tokens") {
        env.insert("CLAUDE_CODE_MAX_OUTPUT_TOKENS".into(), json!(n.to_string()));
    }
    let mut body = Map::new();
    if options.contains_key("thinking") {
        body.insert("thinking".into(), json!({"type": "disabled"}));
        // `auto` sends no level.
        env.insert("CLAUDE_CODE_EFFORT_LEVEL".into(), json!("auto"));
    }
    for key in ["temperature", "top_p"] {
        if let Some(v) = options.get(key) {
            body.insert(key.into(), v.clone());
        }
    }
    if !body.is_empty() {
        let text = Value::Object(body).to_string();
        env.insert("CLAUDE_CODE_EXTRA_BODY".into(), json!(text));
    }
    env
}

/// The [`ProfileEnv`] of an Assistant reply, which uses the profile's default model.
pub fn chat_profile_env(hub: &Path, p: &ai::Profile) -> ProfileEnv {
    if p.options.is_empty() {
        return ProfileEnv::default();
    }
    let model = ai::resolve_model(p, "inherit").1;
    profile_env(p, &[model], &ai::tests_of(hub, p))
}

/// Adds a rule to `settings` that no session writes in `folder`.
pub fn deny_writing(settings: &mut Value, folder: &Path) {
    if let Some(deny) = settings["permissions"]["deny"].as_array_mut() {
        deny.push(json!(format!("Edit(/{}/**)", folder.display())));
    }
}

/// The text after the leading front matter.
fn body(text: &str) -> &str {
    let Some(fm) = stages::frontmatter(text) else {
        return text;
    };
    let start = text.find(fm).expect("frontmatter is a slice of text") + fm.len();
    text[start..]
        .trim_start_matches(['\r', '\n'])
        .strip_prefix("---")
        .map(|rest| rest.trim_start_matches(['\r', '\n']))
        .unwrap_or(&text[start..])
}

/// The embedded command for `stage` (the loop for Plan..Test) with `$ARGUMENTS` = `id`.
pub fn prompt(stage: &str, id: &str) -> String {
    let name = match stage {
        "deploy" => "dtech-aidlc-deploy",
        "maintain" => "dtech-aidlc-maintain",
        _ => "dtech-aidlc-loop",
    };
    let text = stages::COMMANDS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, t)| *t)
        .unwrap_or_default();
    body(text).replace("$ARGUMENTS", id)
}

/// All embedded agents as `--agents` JSON, each with its configured model (`inherit` left out).
/// The intent's model never reaches them: it is only the session's own `--model`.
pub fn agents_json(root: &Path) -> Result<Value, String> {
    let mut out = Map::new();
    for (name, text) in stages::AGENTS {
        let description = stages::frontmatter(text)
            .and_then(|fm| fm.lines().find_map(|l| l.strip_prefix("description:")))
            .map(str::trim)
            .unwrap_or_default();
        let prompt = format!("{}\n\n{WAIT_RULES}", body(text));
        let mut a = json!({"description": description, "prompt": prompt});
        let model = config::model_for(root, name)?.0;
        if model != "inherit" {
            a["model"] = json!(model);
        }
        out.insert(name.to_owned(), a);
    }
    Ok(Value::Object(out))
}

/// How a runner session and every stage agent wait on a long command. Stage agents run as
/// subagents and never see `RUNNER_RULES`, so `agents_json` appends this to each prompt too.
pub const WAIT_RULES: &str = "Waiting on long commands: never sleep a fixed time and hope a command is done. \
Run a long build or test in the foreground with the Bash tool's timeout set high enough for it, up to its maximum. \
If it can outlast that maximum, run it in the background with its output in a log file and its exit code written to a marker file when it ends, \
then wait in one Bash call that checks the marker every few seconds and returns as soon as it exists \
(`until test -f \"$DONE\"; do sleep 5; done`, under a timeout), and repeat that call until it exists. \
Run one build or test command at a time per worktree: two at once wait on each other's locks.";

/// Appended to the session's system prompt (spec D4, notes 4/5).
pub const RUNNER_RULES: &str = "You run under the dtech-aidlc hub runner for intent `<id>`, stage `<stage>`. \
No person is present to chat with. Before you start, read `<intent>/answers.md` if it exists: a person's answers to questions an earlier session asked, newest last; follow them. \
If you need a human answer or decision (a missing tool or service, a choice only a person can make), do not just stop: \
pipe JSON to `dtech-aidlc ask <id>` on stdin, `{\"context\": \"what you found and why you stopped\", \"questions\": [{\"text\": \"…\", \"options\": [\"…\", \"…\"]}]}` \
(each question: `text`, optional `options`, `multi` for several choices, `other: false` to forbid a free answer), then stop without reporting. \
The board shows the questions to a person and queues this intent again with the answers. \
If an earlier stage must change, say so in the context and ask the person to use \"Go back to an earlier stage\" on the intent page: it closes your questions and reruns that stage, so never ask them to confirm that they did it. \
Run every subagent in the foreground and wait for its result; never end your turn while a subagent still works, or it is stopped before it finishes. \
Work only on stage `<stage>`; stop as soon as it is approved, waits for a human, or cannot continue. \
Never run approve, reject, back, skip, close, decide, `dtech-aidlc intent remove` or `dtech-aidlc task delete`. \
Hub: `<hub>`; dtech-aidlc commands reach it through DTECH_AIDLC_ROOT. \
dtech-aidlc commands run through the CLI; no MCP server is loaded. \
Commit your work on `aidlc/<id>` with the trailers `Dtech-Aidlc-Intent: <id>` and `Dtech-Aidlc-Stage: <stage>` in every commit message; `dtech-aidlc report` commits what is left in each worktree and refuses commits without them. \
Do not push before Deploy. At Deploy the hub has already pushed `aidlc/<id>`: push again only after new commits, never forced. Deploy opens one PR per repo in Deploy order, linking the PRs to each other; never merge. \
If Build needs a different repo set, write `<intent>/repos-change.md` (repos to add or drop, and why) and stop without reporting. \
In Plan, Design, Build and Test this session is `dtech-aidlc-loop-manager`: where the command says to delegate to the loop manager, \
do that work yourself and never dispatch a `dtech-aidlc-loop-manager` subagent; dispatch the stage agent and then a separate reviewer agent directly, \
so their steps reach the run log.";

/// `RUNNER_RULES` with the placeholders filled.
pub fn rules(id: &str, stage: &str, hub: &Path, intent_dir: &Path) -> String {
    format!("{RUNNER_RULES} {WAIT_RULES}")
        .replace("<id>", id)
        .replace("<stage>", stage)
        .replace("<hub>", &hub.display().to_string())
        .replace("<intent>", &intent_dir.display().to_string())
}

/// The `claude` arguments for one session. `dirs`: existing base clones for Plan/Design, the
/// intent folder for Build..Maintain; the hub root is never added. `session`: the session id
/// to use (`--session-id`), so the runner can find its transcript.
#[allow(clippy::too_many_arguments)]
pub fn argv(
    _tools: &Tools,
    hub: &Path,
    id: &str,
    stage: &str,
    model: Option<&str>,
    dirs: &[PathBuf],
    settings: &Path,
    agents: &Value,
    session: Option<&str>,
) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![
        "-p".into(),
        // The runner sends the prompt on stdin and keeps it open for control requests.
        "--input-format".into(),
        "stream-json".into(),
        // One JSON event per line as it happens (stream-json needs --verbose with -p);
        // `live_log::pump` turns them into the readable run log.
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--append-system-prompt".into(),
        rules(id, stage, hub, &intent::intent_dir(hub, id)).into(),
        "--settings".into(),
        settings.into(),
        "--agents".into(),
        agents.to_string().into(),
    ];
    if let Some(m) = model {
        a.extend(["--model".into(), m.into()]);
    }
    // Plan..Test: the session itself is the loop manager, so the stage agent and reviewer it
    // dispatches are direct subagents. A nested subagent's steps never reach stream-json, so
    // the run log would stand still for as long as it works.
    if !matches!(stage, "deploy" | "maintain") {
        a.extend(["--agent".into(), "dtech-aidlc-loop-manager".into()]);
    }
    if let Some(tokens) = config::auto_compact(hub) {
        a.extend(["--autocompact".into(), tokens.to_string().into()]);
    }
    a.push("--strict-mcp-config".into());
    for d in dirs {
        a.extend(["--add-dir".into(), d.into()]);
    }
    if let Some(s) = session {
        a.extend(["--session-id".into(), s.into()]);
    }
    a
}

/// The AI Test probe (P2c D5): one tiny request, no tools, no MCP.
pub fn probe_argv(model: Option<&str>, settings: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["-p".into(), "Reply with the single word OK.".into()];
    if let Some(m) = model {
        a.extend(["--model".into(), m.into()]);
    }
    for x in [
        "--output-format",
        "json",
        "--max-turns",
        "1",
        "--strict-mcp-config",
        "--settings",
    ] {
        a.push(x.into());
    }
    a.push(settings.into());
    a
}

/// [`probe_argv`] for a message on stdin, which can hold a picture.
pub fn picture_argv(model: Option<&str>, settings: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--max-turns",
        "1",
        "--strict-mcp-config",
        "--settings",
    ]
    .map(OsString::from)
    .into();
    a.push(settings.into());
    if let Some(m) = model {
        a.extend(["--model".into(), m.into()]);
    }
    a
}

/// One question without tools, MCP servers, hooks or a saved session. The question itself goes
/// on stdin, because every user of the machine can read arguments. A `machine` profile may have
/// its login in the user settings. For every other kind those stay out: their `env` could send
/// the question to another endpoint.
pub fn ask_argv(p: &ai::Profile, system: &str, settings: &Path) -> Vec<OsString> {
    let sources = if p.kind == "machine" { "user" } else { "" };
    let mut a: Vec<OsString> = [
        "-p",
        "--output-format",
        "json",
        "--max-turns",
        "1",
        "--tools",
        "",
        "--strict-mcp-config",
        "--setting-sources",
        sources,
        "--no-session-persistence",
        "--system-prompt",
        system,
        "--settings",
    ]
    .map(OsString::from)
    .into();
    a.push(settings.into());
    if let Some(m) = small_model(p) {
        a.extend(["--model".into(), m.into()]);
    }
    a
}

/// The environment switches of the Assistant's session: no memory of its own, no `CLAUDE.md`, and an
/// `@file` in a message stays text.
pub const CHAT_ENV: [(&str, &str); 3] = [
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
    ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
];

/// The session of a chat.
pub enum ChatSession<'a> {
    New(&'a str),
    Resume(&'a str),
}

impl<'a> ChatSession<'a> {
    fn flag(&self) -> (&'static str, &'a str) {
        match self {
            ChatSession::New(id) => ("--session-id", id),
            ChatSession::Resume(id) => ("--resume", id),
        }
    }
}

/// The files that the launcher writes for a live session.
pub struct SessionFiles<'a> {
    pub settings: &'a Path,
    pub mcp: &'a Path,
    pub system: &'a Path,
    /// The folder of the chat mod.
    pub plugin: &'a Path,
}

/// The Assistant's live session in the terminal. The settings of the work folder keep an "always
/// allow" for the next start. The person's own settings load only for a `machine` profile: their
/// `env` could send the chat to another endpoint.
pub fn session_argv(
    p: &ai::Profile,
    session: ChatSession,
    mode: Mode,
    files: &SessionFiles,
) -> Vec<OsString> {
    let (flag, id) = session.flag();
    let mut a: Vec<OsString> = vec![flag.into(), id.into()];
    match mode {
        Mode::Manual => a.extend(["--permission-mode".into(), "manual".into()]),
        Mode::Skip => a.push("--dangerously-skip-permissions".into()),
    }
    let sources = if p.kind == "machine" {
        "user,local"
    } else {
        "local"
    };
    a.extend(["--setting-sources".into(), sources.into()]);
    a.extend(["--settings".into(), files.settings.into()]);
    a.extend(["--plugin-dir".into(), files.plugin.into()]);
    a.extend(["--mcp-config".into(), files.mcp.into()]);
    a.extend(["--strict-mcp-config", "--allowedTools", "mcp__hub"].map(OsString::from));
    a.extend(["--append-system-prompt-file".into(), files.system.into()]);
    a.extend(["--system-prompt-snapshot", "off"].map(OsString::from));
    if let (Some(model), _, _) = ai::resolve_model(p, "inherit") {
        a.extend(["--model".into(), model.into()]);
    }
    a
}

/// The small model of `p`: what its `haiku` maps to, else `haiku`, which a custom endpoint may not
/// know, so there it is the profile's default model.
pub fn small_model(p: &ai::Profile) -> Option<String> {
    let default = || {
        let d = p.default_model.as_deref()?;
        Some(p.mapped(d).unwrap_or(d))
    };
    match p.mapped("haiku") {
        Some(id) => Some(id),
        None if p.kind != "endpoint" => Some("haiku"),
        None => default(),
    }
    .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::ActionKind;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-spawn-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d.canonicalize().unwrap()
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// AC9: env wins, then `claude_bin`, then `claude`.
    #[test]
    fn tools_resolution_order() {
        let hub = tmp("tools");
        let t = Tools::from_env(&hub, &[]);
        assert_eq!(
            (t.claude, t.gh, t.github_url.as_str()),
            (
                PathBuf::from("claude"),
                PathBuf::from("gh"),
                "https://github.com/"
            )
        );
        std::fs::write(
            hub.join(".dtech-aidlc/config.json"),
            r#"{"claude_bin":"/opt/claude"}"#,
        )
        .unwrap();
        assert_eq!(
            Tools::from_env(&hub, &[]).claude,
            PathBuf::from("/opt/claude")
        );
        let e = env(&[
            ("DTECH_AIDLC_CLAUDE", "/x/claude"),
            ("DTECH_AIDLC_GH", "/x/gh"),
            ("DTECH_AIDLC_GITHUB_URL", "file:///r/"),
        ]);
        let t = Tools::from_env(&hub, &e);
        assert_eq!(
            (t.claude, t.gh, t.github_url.as_str()),
            (
                PathBuf::from("/x/claude"),
                PathBuf::from("/x/gh"),
                "file:///r/"
            )
        );
    }

    /// AC10: only allowlisted names, never a value with the token, never Anthropic/Claude/GitHub tokens.
    #[test]
    fn child_env_allowlist() {
        let tok = "s3cr3t-token";
        let base = env(&[
            ("ANTHROPIC_API_KEY", "k"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("GH_TOKEN", "g"),
            ("GITHUB_TOKEN", "g"),
            ("FOO", "bar"),
            ("LEAK", tok),
            ("HOME", "/x/s3cr3t-token"),
            ("PATH", "/bin"),
            ("HOME", "/home/u"),
            ("DTECH_AIDLC_ROOT", "/elsewhere"),
        ]);
        let out = child_env(&base, tok, &[("DTECH_AIDLC_ROOT", "/hub".into())]);
        for (k, v) in &out {
            assert!(
                ALLOW_ENV.contains(&k.as_str()) || k == "DTECH_AIDLC_ROOT",
                "{k}"
            );
            assert!(!v.contains(tok), "{k}={v}");
        }
        for k in [
            "ANTHROPIC_API_KEY",
            "CLAUDE_CODE_ENTRYPOINT",
            "GH_TOKEN",
            "GITHUB_TOKEN",
        ] {
            assert!(!ALLOW_ENV.contains(&k));
        }
        assert!(!ALLOW_ENV
            .iter()
            .any(|k| k.starts_with("ANTHROPIC_") || k.starts_with("CLAUDE_CODE_")));
        assert_eq!(
            out,
            env(&[
                ("PATH", "/bin"),
                ("HOME", "/home/u"),
                ("DTECH_AIDLC_ROOT", "/hub")
            ])
        );
    }

    /// AC11: gate commands, the token, hub state files and (Plan/Design) base clones are denied.
    #[test]
    fn settings_denies() {
        let home = Path::new("/h/.dtech-aidlc");
        let hub = Path::new("/w/hub");
        let clone = PathBuf::from("/w/clones/a");
        let deny = |stage: &str| -> Vec<String> {
            settings_json(home, hub, stage, std::slice::from_ref(&clone))["permissions"]["deny"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        };
        let plan = deny("plan");
        for c in ["approve", "reject", "back", "skip", "close", "decide"] {
            assert!(plan.contains(&format!("Bash(dtech-aidlc {c}:*)")), "{c}");
        }
        for r in [
            "Bash(dtech-aidlc token:*)",
            "Bash(gh pr merge:*)",
            "Read(~/.dtech-aidlc/token)",
            "Read(//h/.dtech-aidlc/token)",
        ] {
            assert!(plan.contains(&r.to_owned()), "{r}");
        }
        let files = [
            "config.json",
            "repos.json",
            "intents/*/state.json",
            "intents/*/runs/settings.json",
            "intents/*/answers.md",
            "intents/*/questions.json",
            "agents/**",
            "templates/**",
        ];
        for stage in stages::STAGES.iter().map(|s| s.id) {
            let d = deny(stage);
            for r in &d {
                assert!(!r.starts_with("Write("), "{stage} {r}");
                assert!(
                    ["Bash(", "Read(", "Edit("].iter().any(|p| r.starts_with(p)),
                    "{stage} {r}"
                );
            }
            for f in files {
                assert!(
                    d.contains(&format!("Edit(//w/hub/.dtech-aidlc/{f})")),
                    "{stage} {f}"
                );
            }
            // AC15: the machine database replaces the runner.json and audit file denies.
            assert!(
                d.contains(&"Edit(//h/.dtech-aidlc/dtech-aidlc.db*)".to_owned()),
                "{stage}"
            );
            assert!(
                !d.iter()
                    .any(|r| r.contains("runner.json") || r.contains("-audit.jsonl")),
                "{stage} {d:?}"
            );
            let clone_rules: Vec<&String> =
                d.iter().filter(|r| r.contains("/w/clones/a")).collect();
            let want: Vec<&str> = if matches!(stage, "plan" | "design") {
                vec!["Edit(//w/clones/a/**)"]
            } else {
                vec![]
            };
            assert_eq!(clone_rules, want, "{stage}");
            for c in ["approve", "reject", "back", "skip", "close", "decide"] {
                assert!(
                    d.contains(&format!("Bash(dtech-aidlc {c}:*)")),
                    "{stage} {c}"
                );
            }
            for r in [
                "Bash(dtech-aidlc token:*)",
                "Bash(dtech-aidlc intent model:*)",
                "Bash(dtech-aidlc intent remove:*)",
                "Bash(dtech-aidlc task delete:*)",
                "Bash(dtech-aidlc session:*)",
                "Bash(gh pr merge:*)",
                "Read(~/.dtech-aidlc/token)",
                "Read(//h/.dtech-aidlc/token)",
            ] {
                assert!(d.contains(&r.to_owned()), "{stage} {r}");
            }
        }
        let s = settings_json(home, hub, "build", &[]);
        assert_eq!(
            s["hooks"],
            json!({"Stop": [{"hooks": [{"type": "command", "command": install::HOOK, "timeout": 5}]}]})
        );
        assert_eq!(
            s["permissions"]["allow"],
            json!([
                "Bash",
                "Read",
                "Edit",
                "Write",
                "Glob",
                "Grep",
                "Agent",
                "TodoWrite"
            ])
        );
    }

    fn strs(a: &[OsString]) -> Vec<String> {
        a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[cfg(unix)]
    #[test]
    fn utf8_env_skips_bad_pairs() {
        use std::os::unix::ffi::OsStringExt;
        let bad = || OsString::from_vec(vec![0xff]);
        let pairs = vec![
            (OsString::from("K"), bad()),
            (bad(), OsString::from("v")),
            (OsString::from("A"), OsString::from("1")),
        ];
        assert_eq!(utf8_env(pairs.into_iter()), env(&[("A", "1")]));
    }

    #[test]
    fn argv_shape() {
        let hub = tmp("argv");
        let tools = Tools::from_env(&hub, &[]);
        let agents = agents_json(&hub).unwrap();
        let settings = hub.join(".dtech-aidlc/intents/x/runs/settings.json");
        for stage in ["plan", "design", "build", "test"] {
            let a = strs(&argv(
                &tools,
                &hub,
                "x",
                stage,
                Some("opus"),
                &[hub.join("c")],
                &settings,
                &agents,
                None,
            ));
            assert_eq!(
                a[..6],
                [
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose"
                ]
            );
            assert_eq!(a[6], "--append-system-prompt");
            assert!(a[7].contains("intent `x`, stage `") && a[7].contains(stage));
            assert_eq!(
                (a[8].as_str(), a[9].as_str(), a[10].as_str()),
                ("--settings", settings.to_str().unwrap(), "--agents")
            );
            assert_eq!(serde_json::from_str::<Value>(&a[11]).unwrap(), agents);
            assert_eq!(
                &a[12..],
                [
                    "--model",
                    "opus",
                    "--agent",
                    "dtech-aidlc-loop-manager",
                    "--strict-mcp-config",
                    "--add-dir",
                    hub.join("c").to_str().unwrap()
                ]
            );
        }
        for stage in ["deploy", "maintain"] {
            let a = strs(&argv(
                &tools,
                &hub,
                "x",
                stage,
                None,
                &[],
                &settings,
                &agents,
                None,
            ));
            assert!(!a.contains(&"--model".to_owned()));
            assert!(!a.contains(&"--agent".to_owned()));
            assert_eq!(a.last().unwrap(), "--strict-mcp-config");
        }
        assert_ne!(prompt("deploy", "x"), prompt("maintain", "x"));
        let a = strs(&argv(
            &tools,
            &hub,
            "x",
            "build",
            Some("sonnet"),
            &[intent::intent_dir(&hub, "x")],
            &settings,
            &agents,
            Some("0b4e3c1a-8d2f-4f6a-9c1e-2a3b4c5d6e7f"),
        ));
        assert_eq!(
            a[a.len() - 2..],
            ["--session-id", "0b4e3c1a-8d2f-4f6a-9c1e-2a3b4c5d6e7f"]
        );
        let dirs: Vec<&String> = a
            .windows(2)
            .filter(|w| w[0] == "--add-dir")
            .map(|w| &w[1])
            .collect();
        assert_eq!(
            dirs,
            [&intent::intent_dir(&hub, "x").to_string_lossy().into_owned()]
        );
        assert!(!dirs.contains(&&hub.to_string_lossy().into_owned()));
    }

    #[test]
    fn probe_argv_shape() {
        let a = strs(&probe_argv(Some("gw-opus"), Path::new("/h/s.json")));
        assert_eq!(
            a,
            [
                "-p",
                "Reply with the single word OK.",
                "--model",
                "gw-opus",
                "--output-format",
                "json",
                "--max-turns",
                "1",
                "--strict-mcp-config",
                "--settings",
                "/h/s.json"
            ]
        );
        assert!(!strs(&probe_argv(None, Path::new("/s"))).contains(&"--model".to_owned()));
    }

    #[test]
    fn child_env_extra_overrides_base() {
        let base = env(&[("GH_CONFIG_DIR", "/machine"), ("PATH", "/bin")]);
        let out = child_env(&base, "", &[("GH_CONFIG_DIR", "/hub/gh-b".into())]);
        assert_eq!(
            out,
            env(&[("PATH", "/bin"), ("GH_CONFIG_DIR", "/hub/gh-b")])
        );
    }

    /// AC11 builder half: per profile kind, the exact `ANTHROPIC_*` set and nothing inherited.
    #[cfg(unix)]
    #[test]
    fn session_env_per_kind() {
        let hub = tmp("session");
        let home = hub.join("home");
        let kc = Keychain::Fake(hub.join("kc"));
        let models = json!({"opus": "o-1", "sonnet": "s-1", "haiku": "h-1", "fable": "f-1"});
        let cfg = json!({"hub_id": "0123456789abcdef", "ai": {"active": "machine", "profiles": {
            "machine": {"kind": "machine", "models": models},
            "direct": {"kind": "apikey", "models": models},
            "gwb": {"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": models},
            "gwk": {"kind": "endpoint", "base_url": "https://gw.example", "auth": "apikey", "models": models}}}});
        std::fs::write(hub.join(".dtech-aidlc/config.json"), cfg.to_string()).unwrap();
        for p in ["direct", "gwb", "gwk"] {
            kc.set(
                &ai::service("0123456789abcdef", p),
                ai::ACCOUNT,
                "sk-test-SECRET-1234",
            )
            .unwrap();
        }
        let base = env(&[
            ("ANTHROPIC_API_KEY", "parent"),
            ("CLAUDE_CODE_X", "1"),
            ("GH_TOKEN", "parent"),
            ("GITHUB_TOKEN", "parent"),
            ("PATH", "/bin"),
        ]);
        let model_vars = [
            ("ANTHROPIC_DEFAULT_OPUS_MODEL", "o-1"),
            ("ANTHROPIC_DEFAULT_SONNET_MODEL", "s-1"),
            ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "h-1"),
            ("ANTHROPIC_DEFAULT_FABLE_MODEL", "f-1"),
        ];
        let url = ("ANTHROPIC_BASE_URL", "https://gw.example");
        let cases: [(&str, Vec<(&str, &str)>); 4] = [
            ("machine", vec![]),
            ("direct", vec![("ANTHROPIC_API_KEY", "sk-test-SECRET-1234")]),
            (
                "gwb",
                vec![url, ("ANTHROPIC_AUTH_TOKEN", "sk-test-SECRET-1234")],
            ),
            (
                "gwk",
                vec![url, ("ANTHROPIC_API_KEY", "sk-test-SECRET-1234")],
            ),
        ];
        for (p, want) in cases {
            let se = session_env(&hub, &home, &base, &kc, Some(p)).unwrap();
            assert_eq!(se.profile.name, p);
            let mut got: Vec<(String, String)> = se
                .vars
                .iter()
                .filter(|(k, _)| k.starts_with("ANTHROPIC_"))
                .cloned()
                .collect();
            got.sort();
            let mut want = env(&want.into_iter().chain(model_vars).collect::<Vec<_>>());
            want.sort();
            assert_eq!(got, want, "{p}");
            for (k, v) in &se.vars {
                assert!(
                    v != "parent"
                        && (!k.starts_with("CLAUDE_CODE_") || (k.as_str(), v.as_str()) == BG_WAIT)
                        && k != "GH_TOKEN"
                        && k != "GITHUB_TOKEN",
                    "{p}: {k}={v}"
                );
            }
            assert!(se
                .vars
                .contains(&("DTECH_AIDLC_ROOT".into(), hub.display().to_string())));
            assert!(
                se.vars.contains(&(BG_WAIT.0.into(), BG_WAIT.1.into())),
                "{p}"
            );
        }
        assert_eq!(
            session_env(&hub, &home, &base, &kc, None)
                .unwrap()
                .profile
                .name,
            "machine"
        );
    }

    #[test]
    fn agents_json_shape() {
        let hub = tmp("agents");
        std::fs::write(
            hub.join(".dtech-aidlc/config.json"),
            r#"{"agents":{"dtech-aidlc-tester":"inherit"}}"#,
        )
        .unwrap();
        let a = agents_json(&hub).unwrap();
        assert_eq!(a.as_object().unwrap().len(), 7);
        let b = &a["dtech-aidlc-builder"];
        assert!(b["description"]
            .as_str()
            .unwrap()
            .starts_with("Build stage of dtech-aidlc."));
        assert!(
            !b["prompt"].as_str().unwrap().starts_with("---")
                && !b["prompt"].as_str().unwrap().contains("\nmodel: ")
        );
        assert_eq!(b["model"], "sonnet");
        for (name, _) in stages::AGENTS {
            assert!(
                a[name]["prompt"].as_str().unwrap().ends_with(WAIT_RULES),
                "{name}"
            );
        }
        assert!(a["dtech-aidlc-tester"].get("model").is_none());
    }

    #[test]
    fn rules_text() {
        let r = rules(
            "x",
            "build",
            Path::new("/w/hub"),
            Path::new("/w/hub/.dtech-aidlc/intents/x"),
        );
        assert!(
            r.contains("intent `x`, stage `build`") && r.contains("Work only on stage `build`")
        );
        assert!(
            r.contains("Hub: `/w/hub`")
                && r.contains("already pushed `aidlc/x`")
                && r.contains("`/w/hub/.dtech-aidlc/intents/x/repos-change.md`")
        );
        assert!(
            r.contains("close, decide, `dtech-aidlc intent remove` or `dtech-aidlc task delete`")
        );
        assert!(r.contains("never merge") && r.contains("no MCP server is loaded"));
        assert!(
            r.contains("read `/w/hub/.dtech-aidlc/intents/x/answers.md`")
                && r.contains("pipe JSON to `dtech-aidlc ask x` on stdin")
                && r.contains("then stop without reporting"),
            "{r}"
        );
        assert!(
            r.contains("this session is `dtech-aidlc-loop-manager`")
                && r.contains("never dispatch a `dtech-aidlc-loop-manager` subagent")
        );
        assert!(r.ends_with(WAIT_RULES) && r.contains("never sleep a fixed time"));
        assert!(!r.contains('<') && !r.contains('>'));
    }

    fn profile(v: Value) -> ai::Profile {
        ai::Profile::from_json("p", &v)
    }

    fn deepseek(options: Value) -> ai::Profile {
        let mut v = json!({"kind": "endpoint", "base_url": "https://api.deepseek.com/anthropic", "auth": "bearer"});
        for (k, o) in options.as_object().unwrap() {
            v[k] = o.clone();
        }
        profile(v)
    }

    fn sent(p: &ai::Profile, models: &[&str], tested: Value) -> ProfileEnv {
        let models: Vec<String> = models.iter().map(|m| (*m).to_owned()).collect();
        profile_env(p, &models, &ai_caps::Tests::of(p, &tested))
    }

    #[test]
    fn no_keys_no_env_block() {
        let p = profile(json!({"kind": "machine"}));
        let options = sent(&p, &["inherit"], Value::Null);
        assert_eq!(options, ProfileEnv::default());
        let plain = settings_json(Path::new("/h"), Path::new("/w"), "build", &[]);
        let mut settings = plain.clone();
        options.add_to(&mut settings);
        assert_eq!(settings.to_string(), plain.to_string());
        let settings =
            |o: &ProfileEnv| assistant_settings(Path::new("/h"), Path::new("/hub"), json!({}), o);
        assert_eq!(settings(&options)["env"], Value::Null);
        let level =
            profile(json!({"kind": "machine", "reasoning": "max", "max_output_tokens": 64000}));
        let settings = settings(&sent(&level, &["inherit"], Value::Null));
        assert_eq!(
            settings["env"],
            json!({"CLAUDE_CODE_EFFORT_LEVEL": "max",
                "CLAUDE_CODE_ALWAYS_ENABLE_EFFORT": "1", "CLAUDE_CODE_MAX_OUTPUT_TOKENS": "64000"})
        );
    }

    /// AC20, N1: Claude Code sends a level unchanged to a model name it does not know.
    #[test]
    fn unknown_model_gets_no_level() {
        let claude = profile(json!({"kind": "machine", "reasoning": "max"}));
        let gateway = profile(
            json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "reasoning": "max"}),
        );
        for (p, models, model) in [
            (&claude, ["opus", "my-model"], "my-model"),
            // The name alone says nothing about another provider's model.
            (&gateway, ["claude-opus-5-6"; 2], "claude-opus-5-6"),
        ] {
            let got = sent(p, &models, Value::Null);
            assert!(got.env.is_empty(), "{got:?}");
            assert_eq!(
                got.left_out,
                [format!(
                    "Reasoning level max was not sent, because it is not known to work with {model}."
                )]
            );
        }
    }

    #[test]
    fn recorded_level_is_sent_to_an_unknown_model() {
        let p = profile(
            json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "reasoning": "max"}),
        );
        let tried = |result: &str, url: &str| {
            json!({"tried": [{"model": "m", "base_url": url, "format": null, "key": "reasoning",
                "value": "max", "result": result, "at": "1"}]})
        };
        let level = |tested| {
            sent(&p, &["m"], tested)
                .env
                .get("CLAUDE_CODE_EFFORT_LEVEL")
                .cloned()
        };
        assert_eq!(
            level(tried("accepted", "https://gw.example")),
            Some(json!("max"))
        );
        assert_eq!(level(tried("refused", "https://gw.example")), None);
        assert_eq!(level(tried("accepted", "https://old.example")), None);
    }

    /// Claude Code lowers or drops the level itself for a Claude model that lacks it.
    #[test]
    fn known_claude_model_always_gets_the_level() {
        let p = profile(json!({"kind": "apikey", "reasoning": "xhigh"}));
        let got = sent(
            &p,
            &["claude-haiku-4-5", "claude-opus-4-6", "inherit"],
            Value::Null,
        );
        assert_eq!(got.env["CLAUDE_CODE_EFFORT_LEVEL"], "xhigh");
        assert_eq!(got.env["CLAUDE_CODE_ALWAYS_ENABLE_EFFORT"], "1");
        assert!(got.left_out.is_empty());
    }

    /// N2: only values that were set, and the one that caused it.
    #[test]
    fn left_out_text_names_only_set_values_and_the_cause() {
        let left = |options: Value, model: &str| {
            let got = sent(&deepseek(options), &["deepseek-flash", model], Value::Null);
            assert!(!got.env.contains_key("CLAUDE_CODE_EXTRA_BODY"), "{got:?}");
            assert!(!got.env.contains_key("CLAUDE_CODE_EFFORT_LEVEL"), "{got:?}");
            got.left_out
        };
        for (options, model, want) in [
            (
                json!({"thinking": "off", "temperature": 0.3}),
                "other",
                "Thinking off and temperature were not sent, because thinking off is not known to work with other.",
            ),
            (
                json!({"thinking": "off", "temperature": 0.3, "top_p": 0.5}),
                "deepseek-v4-pro",
                "Thinking off, temperature and top_p were not sent, because top_p is not known to work with deepseek-flash.",
            ),
            (
                json!({"temperature": 0.3}),
                "deepseek-flash",
                "Temperature was not sent, because it is not known to work with deepseek-flash.",
            ),
            (
                json!({"top_p": 0.97}),
                "deepseek-v4-pro",
                "top_p was not sent, because it is not known to work with deepseek-v4-pro.",
            ),
        ] {
            assert_eq!(left(options, model), [want]);
        }
    }

    #[test]
    fn thinking_off_and_temperature_go_together() {
        let p = deepseek(json!({"thinking": "off", "temperature": 0.3}));
        let got = sent(&p, &["deepseek-v4-pro", "deepseek-flash"], Value::Null);
        let body: Value =
            serde_json::from_str(got.env["CLAUDE_CODE_EXTRA_BODY"].as_str().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"thinking": {"type": "disabled"}, "temperature": 0.3})
        );
        assert_eq!(got.env["CLAUDE_CODE_EFFORT_LEVEL"], "auto");
    }

    // The live session

    fn live(kind: &str, session: ChatSession, mode: Mode) -> Vec<String> {
        let files = SessionFiles {
            settings: Path::new("/p/settings.json"),
            mcp: Path::new("/p/mcp.json"),
            system: Path::new("/p/system.md"),
            plugin: Path::new("/p/mod"),
        };
        let profile = ai::Profile::from_json("p", &json!({ "kind": kind }));
        strs(&session_argv(&profile, session, mode, &files))
    }

    /// AC40: the person's own settings count only with the login that they belong to.
    #[test]
    fn session_argv_of_each_profile_kind_has_its_setting_sources() {
        for (kind, sources) in [
            ("machine", "user,local"),
            ("oauth", "local"),
            ("apikey", "local"),
            ("endpoint", "local"),
        ] {
            let args = live(kind, ChatSession::New("a-1"), Mode::Manual);
            let at = args.iter().position(|a| a == "--setting-sources").unwrap();
            assert_eq!(args[at + 1], sources, "{kind}");
        }
    }

    /// AC15.
    #[test]
    fn session_argv_skips_prompts_only_when_chosen() {
        for session in [|| ChatSession::New("a-1"), || ChatSession::Resume("a-1")] {
            let manual = live("machine", session(), Mode::Manual);
            let skip = live("machine", session(), Mode::Skip);

            let at = manual
                .iter()
                .position(|a| a == "--permission-mode")
                .unwrap();
            assert_eq!(manual[at + 1], "manual");
            let flag = "--dangerously-skip-permissions".to_owned();
            assert!(!manual.contains(&flag) && skip.contains(&flag));
            assert!(!skip.contains(&"--permission-mode".to_owned()));
        }
    }

    #[test]
    fn session_argv_new_and_resumed() {
        let new = live("machine", ChatSession::New("a-1"), Mode::Manual);
        let resumed = live("machine", ChatSession::Resume("a-1"), Mode::Manual);

        assert_eq!(new[..2], ["--session-id", "a-1"]);
        assert_eq!(resumed[..2], ["--resume", "a-1"]);
        assert_eq!(new[2..], resumed[2..]);
        assert_eq!(
            new[2..],
            [
                "--permission-mode",
                "manual",
                "--setting-sources",
                "user,local",
                "--settings",
                "/p/settings.json",
                "--plugin-dir",
                "/p/mod",
                "--mcp-config",
                "/p/mcp.json",
                "--strict-mcp-config",
                "--allowedTools",
                "mcp__hub",
                "--append-system-prompt-file",
                "/p/system.md",
                "--system-prompt-snapshot",
                "off",
            ]
        );
    }

    /// Else manual mode would not ask.
    #[test]
    fn session_argv_settings_allow_only_chat_images() {
        let (home, hub) = (Path::new("/home"), Path::new("/hub"));

        let settings = assistant_settings(home, hub, json!({}), &ProfileEnv::default());

        let images = images::chats_folder(hub).unwrap();
        assert_eq!(
            settings["permissions"]["allow"],
            json!([format!("Read(/{}/**)", images.display())])
        );
    }

    fn denied(settings: &Value) -> Vec<&str> {
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        deny.iter().map(|r| r.as_str().unwrap()).collect()
    }

    /// Every command with the effect of `kind`. A new kind needs its commands here.
    fn commands_like(kind: &ActionKind) -> &'static [&'static str] {
        match kind {
            ActionKind::CreateTask { .. } => &["task new"],
            ActionKind::EditTask { .. } => &["task edit", "task done"],
            ActionKind::Start { .. } => &["start"],
            ActionKind::Run { .. } => &["intent run", "intent resume", "hub run"],
            ActionKind::Retry { .. } => &["intent retry", "intent answer"],
            ActionKind::Pause { .. } => {
                &["intent pause", "intent commit", "intent pr", "intent ship"]
            }
            ActionKind::Answer { .. } => &["intent answer"],
            ActionKind::Approve { .. } => &["approve", "decide", "review"],
            ActionKind::Reject { .. } => &["reject", "decide", "review"],
            ActionKind::GoBack { .. } => &["back", "decide"],
        }
    }

    #[test]
    fn assistant_rules_deny_every_command_with_the_effect_of_a_proposal_kind() {
        let (home, hub) = (Path::new("/home"), Path::new("/hub"));
        let settings = assistant_settings(home, hub, json!({}), &ProfileEnv::default());
        let deny = denied(&settings);

        let text = |s: &str| s.to_owned();
        let (task, intent, stage) = (text("t-0001"), text("i"), text("design"));
        let (title, reason) = (text("T"), text("R"));
        for kind in crate::assistant::KINDS {
            let all = json!({"kind": kind, "title": title, "task": task, "intent": intent,
                "stage": stage, "to": "plan", "reason": reason, "note": "N"});
            let taken: &[&str] = match kind {
                "create_task" => &["title"],
                "edit_task" | "start" => &["task", "title"],
                "answer" => &["intent", "note"],
                "approve" => &["intent", "stage"],
                "reject" => &["intent", "stage", "reason"],
                "go_back" => &["intent", "to", "reason"],
                _ => &["intent"],
            };
            let fields = ["kind"].iter().chain(taken);
            let action: Map<String, Value> =
                fields.map(|f| ((*f).to_owned(), all[*f].clone())).collect();
            let action = ActionKind::parse(&Value::Object(action)).unwrap();
            for command in commands_like(&action) {
                let rule = format!("Bash(dtech-aidlc {command}:*)");
                assert!(deny.contains(&rule.as_str()), "{kind}: {rule}");
            }
        }
        assert!(deny.contains(&"Bash(dtech-aidlc terminal:*)"));
        let stage = settings_json(home, hub, "build", &[]);
        for rule in denied(&stage) {
            assert!(deny.contains(&rule), "{rule}");
        }
    }

    /// Whether Claude Code stops `command` by `rule`, as its documentation of Bash rules says. The
    /// contract tests ask the real one.
    fn stops(rule: &str, command: &str) -> bool {
        let Some(pattern) = rule.strip_prefix("Bash(").and_then(|r| r.strip_suffix(')')) else {
            return false;
        };
        if let Some(start) = pattern.strip_suffix(":*") {
            return format!("{command} ").starts_with(&format!("{start} "));
        }
        let parts: Vec<&str> = pattern.split('*').collect();
        // One ` *` at the end also stands for nothing.
        if let [start, ""] = parts[..] {
            if start.strip_suffix(' ') == Some(command) {
                return true;
            }
        }
        let (first, rest) = parts.split_first().unwrap();
        let Some(mut left) = command.strip_prefix(first) else {
            return false;
        };
        let Some((last, middle)) = rest.split_last() else {
            return left.is_empty();
        };
        for part in middle {
            let Some(at) = left.find(part) else {
                return false;
            };
            left = &left[at + part.len()..];
        }
        left.ends_with(last)
    }

    #[test]
    fn assistant_rules_deny_what_changes_settings_and_allow_what_reads() {
        let settings = assistant_settings(
            Path::new("/home"),
            Path::new("/hub"),
            json!({}),
            &ProfileEnv::default(),
        );
        let rules = denied(&settings);
        let is_denied = |command: &str| {
            let command = format!("dtech-aidlc {command}");
            rules.iter().any(|rule| stops(rule, &command))
        };

        for command in [
            "install",
            "--json install",
            "--harness claude install",
            "init --hub /x",
            "--hub /x init",
            "config model builder opus",
            "--json config model builder opus",
            "config --json model builder opus",
            "config reload builder",
            "repos add web --github o/r --description d",
            "--hub h repos delete web",
            "repos --hub h edit web",
            "repos check web",
            "settings general --name New",
            "settings --name New general",
            "--name New settings general",
            "--json --description d settings general --hub h",
            "settings workflow --gates plan=auto",
            "settings workflow --hub h --max-parallel 3",
            "settings workflow --stage-timeout 2h",
            "settings workflow --auto-compact auto",
            "extensions save agent builder --revision none",
            "registry remove old",
            "port 8000",
            "port default",
            "--json port 8000",
            "port --json 8000",
            "github login --device",
            "github test",
            "github set-token --hub h",
            "ai profile set new",
            "ai use new",
            "ai test new --try reasoning=max",
            "--json task new Bad",
            "task --hints a new Bad",
            "--note x approve i design",
            "--hub h hub run",
        ] {
            assert!(is_denied(command), "{command} is allowed");
        }
        for command in [
            "config model",
            "config model --json",
            "--json config model",
            "repos",
            "--json repos",
            "settings general",
            "settings general --hub h --json",
            "--json settings workflow",
            "--hub h settings workflow",
            "extensions list",
            "extensions show agent builder --hub h",
            "registry",
            "--json registry",
            "port",
            "port --json",
            "--json port",
            "github status --json",
            "ai status",
            "ai models new",
            "status",
            "--json status install-the-port",
            "task list",
            "task show t-0001 --json",
            "monitor --limit 5",
            "usage i",
            "help",
        ] {
            assert!(!is_denied(command), "{command} is denied");
        }
    }

    #[test]
    fn stage_rules_still_allow_review() {
        for stage in stages::STAGES.iter().map(|s| s.id) {
            let settings = settings_json(Path::new("/home"), Path::new("/hub"), stage, &[]);
            for command in ASSISTANT_DENIED.iter().chain(&SETTINGS_DENIED) {
                let rule = format!("Bash(dtech-aidlc {command}:*)");
                assert!(
                    !denied(&settings).contains(&rule.as_str()),
                    "{stage}: {rule}"
                );
            }
        }
    }

    #[test]
    fn resolved_program_is_the_first_on_the_path() {
        let folder = tmp("resolved");
        std::fs::write(folder.join("claude"), "").unwrap();
        let env = env(&[("PATH", &format!("/nowhere:{}", folder.display()))]);

        assert_eq!(resolved(Path::new("claude"), &env), folder.join("claude"));
        assert_eq!(resolved(Path::new("other"), &env), Path::new("other"));
        assert_eq!(
            resolved(Path::new("/a/claude"), &env),
            Path::new("/a/claude")
        );
    }
}
