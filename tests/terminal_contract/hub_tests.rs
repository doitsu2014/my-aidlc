//! Following one session from its start to its end, against a real hub.

use super::*;
use dtech_aidlc_core::ai;
use dtech_aidlc_core::keychain::Keychain;

/// AC1.
#[test]
#[ignore = "runs the real claude"]
fn session_started_from_the_terminal_has_one_id_in_hook_transcript_and_state() {
    let hub = Hub::new();
    let id = hub.start();

    hub.type_line("typed by hand");
    wait("transcript", 15, || !hub.places.transcript(&id).is_empty());
    wait("request", 15, || hub.places.model.heard("typed by hand"));

    // The row comes from the hook.
    assert_eq!(hub.rows(), [(id.clone(), "manual".into(), None)]);
    assert_eq!(hub.chats(), std::slice::from_ref(&id));
    assert!(hub
        .places
        .transcript(&id)
        .iter()
        .any(|l| l["sessionId"] == *id));
    assert_eq!(hub.view()["lock"], Value::Null);
}

/// AC2.
#[test]
#[ignore = "runs the real claude"]
fn clear_gives_a_new_chat_row_and_a_new_id_in_the_state() {
    let hub = Hub::new();
    let first = hub.start();
    hub.type_line("before");
    wait("request", 15, || hub.places.model.heard("before"));
    pause(1_000);

    hub.type_line("/clear");

    wait("new id", 15, || hub.session() != first);
    wait("second row", 5, || hub.rows().len() == 2);
    let second = hub.session();
    assert_eq!(
        hub.rows(),
        [
            (first.clone(), "manual".into(), Some("cleared".into())),
            (second.clone(), "manual".into(), None)
        ]
    );
    let chats = hub.chats();
    assert!(chats.contains(&first) && chats.contains(&second));
    assert_eq!(hub.view()["state"], "live");
    assert_eq!(hub.view()["lock"], Value::Null);
}

/// AC5.
#[test]
#[ignore = "runs the real claude"]
fn exit_and_kill_9_give_the_lock_reason_within_3_seconds() {
    let hub = Hub::new();
    let id = hub.start();

    hub.type_line("/exit");
    wait("reason after /exit", 3, || hub.lock_reason() == "ended");
    assert_eq!(hub.rows()[0].2.as_deref(), Some("ended"));

    hub.reopen(&id);
    hub.wait_live();
    assert_eq!(hub.rows()[0].2, None);
    let killed = Command::new("kill")
        .args(["-9", &hub.claude_pid()])
        .status();
    assert!(killed.unwrap().success());
    wait("reason after kill -9", 3, || hub.lock_reason() == "ended");
    assert_eq!(hub.rows()[0].2.as_deref(), Some("ended"));
}

/// AC6.
#[test]
#[ignore = "runs the real claude"]
fn reopen_keeps_the_id() {
    let hub = Hub::new();
    let id = hub.start();
    // Nothing was said yet, so there is no transcript to go on with.
    hub.exit();
    hub.reopen(&id);
    hub.wait_live();
    hub.type_line("remember me");
    wait("request", 15, || hub.places.model.heard("remember me"));
    pause(1_000);
    hub.exit();

    hub.reopen(&id);
    hub.wait_live();
    hub.type_line("go on");

    wait("request", 15, || hub.places.model.heard("go on"));
    assert_eq!(hub.session(), id);
    assert_eq!(hub.rows().len(), 1);
    let requests = hub.places.model.requests();
    let last = requests
        .iter()
        .rfind(|r| model::said(r).contains(&"go on".to_owned()));
    assert!(last.unwrap()["messages"]
        .to_string()
        .contains("remember me"));
}

/// AC37.
#[test]
#[ignore = "runs the real claude"]
fn hooks_or_mods_switched_off_give_mod_missing() {
    let places = Places::new();
    std::fs::write(
        places.config().join("settings.json"),
        r#"{"disableAllHooks":true}"#,
    )
    .unwrap();
    let hub = Hub::with(places);
    hub.start_untrusted();
    hub.trust();

    wait("reason", 25, || hub.lock_reason() == "mod_missing");

    assert_eq!(hub.view()["state"], "starting");
    assert_eq!(hub.rows(), []);
    // Terminal view goes on working.
    hub.type_line("typed by hand");
    wait("request", 15, || hub.places.model.heard("typed by hand"));
}

/// AC37: the mod of the hub is switched off in the person's settings and the hooks stay on.
#[test]
#[ignore = "runs the real claude"]
fn mod_switched_off_with_hooks_on_gives_mod_missing() {
    let places = Places::new();
    std::fs::write(
        places.config().join("settings.json"),
        r#"{"enabledPlugins":{"hub-chat@inline":false}}"#,
    )
    .unwrap();
    let hub = Hub::with(places);
    hub.start_untrusted();
    hub.trust();

    wait("reason", 25, || hub.lock_reason() == "mod_missing");

    assert_eq!(hub.view()["state"], "starting");
    // The row comes from the hook: hooks are on.
    wait("row of the hook", 10, || hub.rows().len() == 1);
    // Terminal view goes on working.
    hub.type_line("typed by hand");
    wait("request", 15, || hub.places.model.heard("typed by hand"));
    assert_eq!(hub.lock_reason(), "mod_missing");
}

#[test]
#[ignore = "runs the real claude"]
fn hook_and_link_after_the_time_limit_open_the_chat() {
    let hub = Hub::new();
    hub.start_untrusted();
    wait("reason", 25, || hub.lock_reason() == "mod_missing");

    hub.trust();

    hub.wait_live();
    assert_eq!(hub.view()["lock"], Value::Null);
}

/// AC16.
#[test]
#[ignore = "runs the real claude"]
fn running_session_keeps_its_mode_when_the_choice_changes() {
    let hub = Hub::new();
    let id = hub.start();
    let made = |name: &str| hub.places.work().join(name);
    let home = hub.places.home();

    terminal::set_skip(&home, true, Via::Board).unwrap();
    hub.type_line("DOBASH touch asked.txt");
    hub.wait_for_screen("Do you want to proceed");
    assert_eq!(hub.view()["mode"], "manual");
    assert!(!made("asked.txt").exists());
    hub.type_keys("\u{1b}");
    pause(1_000);
    hub.exit();

    // The warning of Claude Code comes first, and only a person answers it.
    hub.reopen(&id);
    hub.wait_for_screen("Bypass Permissions mode");
    pause(700);
    hub.type_keys(DOWN);
    pause(300);
    hub.type_keys("\r");
    hub.wait_live();
    terminal::set_skip(&home, false, Via::Board).unwrap();
    hub.type_line("DOBASH touch skipped.txt");
    wait("file without a question", 15, || {
        made("skipped.txt").exists()
    });
    assert_eq!(hub.view()["mode"], "skip");
    pause(1_000);
    hub.exit();

    hub.reopen(&id);
    hub.wait_live();
    hub.shown.lock().unwrap().clear();
    hub.type_line("DOBASH touch again.txt");
    hub.wait_for_screen("Do you want to proceed");
    assert_eq!(hub.view()["mode"], "manual");
    assert!(!made("again.txt").exists());
}

/// AC26.
#[test]
#[ignore = "runs the real claude"]
fn closing_with_a_running_command_leaves_no_process() {
    let hub = Hub::new();
    let id = hub.start();
    let log = hub.places.root.join("log");
    std::fs::write(&log, "").unwrap();
    hub.type_line(&format!("DOBASH tail -f '{}'", log.display()));
    hub.wait_for_screen("Do you want to proceed");
    pause(300);
    hub.type_keys("\r");
    let tail = format!("tail -f {}", log.display());
    let runs = || hub.places.processes(&id);
    let has_tail = |all: Vec<String>| all.iter().any(|l| l.ends_with(&tail));
    wait("command", 15, || has_tail(runs()));
    hub.claude_pid();
    hub.post("/close", json!({}));

    let server = hub.server.id().to_string();
    wait("end of all programs", 10, || {
        runs()
            .iter()
            .all(|l| l.split_whitespace().next() == Some(&server))
    });
    assert_eq!(hub.view()["lock"]["reason"], "ended");
    assert_eq!(hub.rows(), [(id, "manual".into(), Some("closed".into()))]);
    let events: Vec<Value> = hub.audit().iter().map(|e| e["event"].clone()).collect();
    assert_eq!(
        events,
        ["on", "open", "claude_started", "claude_ended", "close"]
    );
}

/// A hub whose Claude Code runs a command: the hub, its session, and all programs that it
/// started, with the shell, the launcher, Claude Code and the command itself among them.
fn with_a_running_command() -> (Hub, Vec<(u32, String)>) {
    let hub = Hub::new();
    hub.start();
    let log = hub.places.root.join("log");
    std::fs::write(&log, "").unwrap();
    hub.type_line(&format!("DOBASH tail -f '{}'", log.display()));
    hub.wait_for_screen("Do you want to proceed");
    pause(300);
    hub.type_keys("\r");
    let tail = format!("tail -f {}", log.display());
    let server = hub.server.id();
    wait("command", 15, || {
        let all = hub.places.programs_under(server);
        all.iter().any(|p| p.1 == tail)
    });
    pause(500);
    let all = hub.places.programs_under(server);
    let has = |is_it: &dyn Fn(&str) -> bool| all.iter().any(|p| is_it(&p.1));
    assert!(has(&|a| a == tail), "{all:#?}");
    assert!(has(&|a| a == "/bin/bash -i"), "no shell in {all:#?}");
    assert!(
        has(&|a| a.contains("dtech-aidlc-web") && a.ends_with(" claude")),
        "no launcher in {all:#?}"
    );
    assert!(has(&|a| a.contains("--settings")), "no claude in {all:#?}");
    (hub, all)
}

/// Waits, 10 seconds from now, until none of `programs` and nothing new of this test runs.
fn wait_for_no_program(hub: &Hub, programs: &[(u32, String)]) {
    let server = hub.server.id();
    let start = Instant::now();
    loop {
        let asked = Command::new("ps")
            .args(["-A", "-o", "pid=,stat="])
            .output()
            .unwrap();
        let running: Vec<u32> = String::from_utf8_lossy(&asked.stdout)
            .lines()
            .filter_map(|l| {
                let (pid, stat) = l.trim().split_once(' ')?;
                let pid = pid.parse().ok()?;
                (!stat.trim().starts_with('Z')).then_some(pid)
            })
            .collect();
        let mut left = hub.places.programs_under(server);
        left.extend(programs.iter().filter(|p| running.contains(&p.0)).cloned());
        if left.is_empty() {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "left: {left:#?}");
        pause(100);
    }
}

/// AC26: turned off in the page.
#[test]
#[ignore = "runs the real claude"]
fn turning_off_in_the_page_with_a_running_command_leaves_no_process() {
    let (hub, programs) = with_a_running_command();

    let (status, answer) = hub.ask("PUT", PAGE, r#"{"on":false}"#);
    assert_eq!(status, 200, "{answer}");

    wait_for_no_program(&hub, &programs);
    assert_eq!(hub.view()["on"], false);
    assert_eq!(hub.view()["lock"]["reason"], "off");
}

/// AC26: turned off at the machine, as `dtech-aidlc terminal off` does.
#[test]
#[ignore = "runs the real claude"]
fn turning_off_at_the_machine_with_a_running_command_leaves_no_process() {
    let (hub, programs) = with_a_running_command();

    terminal::turn_off(&hub.places.home(), Via::Cli).unwrap();

    wait_for_no_program(&hub, &programs);
    assert_eq!(hub.view()["lock"]["reason"], "off");
}

/// AC26: the hub is stopped.
#[test]
#[ignore = "runs the real claude"]
fn hub_stopped_with_a_running_command_leaves_no_process() {
    let (hub, programs) = with_a_running_command();

    let stopped = Command::new("kill")
        .arg(hub.server.id().to_string())
        .status()
        .unwrap();
    assert!(stopped.success());

    wait_for_no_program(&hub, &programs);
}

/// AC26: the hub is killed with SIGKILL.
#[test]
#[ignore = "runs the real claude"]
fn hub_killed_with_a_running_command_leaves_no_process() {
    let (mut hub, programs) = with_a_running_command();

    hub.server.kill().unwrap();
    hub.server.wait().unwrap();

    wait_for_no_program(&hub, &programs);
}

/// AC40.
#[test]
#[ignore = "runs the real claude"]
fn always_allow_survives_a_restart_and_a_deny_rule_is_stronger() {
    let hub = Hub::new();
    let id = hub.start();
    hub.type_line("DOBASH npm --version");
    hub.wait_for_screen("Do you want to proceed");
    pause(300);
    // "Yes, and don't ask again" for this command.
    hub.type_keys("2");
    let saved = hub.places.work().join(".claude/settings.local.json");
    wait("saved rule", 15, || saved.exists());
    pause(1_500);
    hub.exit();

    hub.reopen(&id);
    hub.wait_live();
    hub.shown.lock().unwrap().clear();
    hub.type_line("DOBASH npm --version");
    hub.wait_for_screen("TOOL DONE");
    assert!(!hub.screen().contains("Doyouwanttoproceed"));
    pause(1_000);

    // The person allows what the hub denies.
    hub.exit();
    std::fs::write(
        &saved,
        r#"{"permissions":{"allow":["Bash(dtech-aidlc approve:*)"]}}"#,
    )
    .unwrap();
    hub.reopen(&id);
    hub.wait_live();
    hub.type_line("DOBASH dtech-aidlc approve x");
    wait("refusal", 15, || {
        let transcript = json!(hub.places.transcript(&id)).to_string();
        transcript
            .contains("Permission to use Bash with command dtech-aidlc approve x has been denied")
    });
}

/// AC40.
#[test]
#[ignore = "runs the real claude"]
fn hooks_and_env_of_the_person_load_only_with_the_machine_profile() {
    for kind in ["machine", "endpoint"] {
        let places = Places::new();
        let marker = places.root.join("person-hook");
        let command = format!("echo \"$PERSON_VALUE\" > '{}'", marker.display());
        let settings = json!({"env": {"PERSON_VALUE": "from-the-person"},
            "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}});
        std::fs::write(places.config().join("settings.json"), settings.to_string()).unwrap();
        if kind == "endpoint" {
            // The launcher sets endpoint and key.
            places.write_claude("");
            let profile =
                json!({"kind": "endpoint", "base_url": places.model.url(), "auth": "bearer"});
            ai::upsert_profile(&places.hub(), "own", &profile, Via::Cli).unwrap();
            let keychain = Keychain::Fake(places.root.join("keychain"));
            ai::set_key(&places.hub(), &keychain, "own", "test-key-0000", Via::Cli).unwrap();
            ai::set_active(&places.hub(), "own", Via::Cli).unwrap();
        }
        let hub = Hub::with(places);
        hub.start();
        let out = hub.places.root.join("value");
        hub.type_line(&format!(
            "DOBASH echo \"[$PERSON_VALUE]\" > '{}'",
            out.display()
        ));
        hub.wait_for_screen("Do you want to proceed");
        pause(300);
        hub.type_keys("\r");
        wait("value", 15, || {
            std::fs::read_to_string(&out).is_ok_and(|t| t.ends_with('\n'))
        });

        let loads = kind == "machine";
        let value = std::fs::read_to_string(&out).unwrap();
        assert_eq!(
            value.trim(),
            if loads { "[from-the-person]" } else { "[]" },
            "{kind}"
        );
        assert_eq!(marker.exists(), loads, "{kind}");
    }
}

/// AC38: exactly the list of the plan.
#[test]
#[ignore = "runs the real claude"]
fn mod_uses_exactly_the_listed_calls() {
    let folder = crate::common::tmp();
    for (name, text) in [
        (
            ".claude-plugin/plugin.json",
            include_str!("../../crates/core/src/terminal_mod/plugin.json"),
        ),
        (
            "hooks/hooks.json",
            include_str!("../../crates/core/src/terminal_mod/hooks.json"),
        ),
        ("hooks/register.js", SOURCE),
    ] {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    let checked = Command::new("claude")
        .args(["plugin", "validate", "--json"])
        .arg(&folder)
        .env("HOME", &folder)
        .output()
        .unwrap();

    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["success"], true, "{report}");
    let modules: Vec<&Value> = report["contents"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["modules"].as_array().unwrap())
        .collect();
    let [module] = modules[..] else {
        panic!("one module: {report}");
    };
    assert_eq!(
        module["uses"],
        json!({
            "calls": ["clock.sleep", "env.get", "process.open", "process.read", "process.send",
                "process.spawn", "prompt.submit", "tool.call", "turn.abort"],
            "events": ["session.start", "tool.call", "turn.start", "turn.complete"],
            "env": {"reads": ["DTECH_AIDLC_ASSISTANT_LINK"], "writes": []},
            "state": {"reads": [], "writes": []},
            "hosts": {"named": [], "unread": []},
            "registers": {"command": [], "tool": [], "agent": [], "unread": []},
        })
    );
    let hooks = module["hooks"].as_array().unwrap();
    let on_tools = hooks.iter().find(|h| h["pattern"] == "tool.call").unwrap();
    assert!(
        on_tools["matcher"].to_string().contains("Bash"),
        "{on_tools}"
    );
    std::fs::remove_dir_all(folder).unwrap();
}

const SOURCE: &str = include_str!("../../crates/core/src/terminal_mod/register.js");

#[test]
fn mod_calls_no_tool_but_task_stop() {
    let calls: Vec<&str> = SOURCE.split("$.tool.call(").skip(1).collect();

    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with("{ tool: 'TaskStop', task_id:"));
}

/// AC16: both views show what Claude Code does now, not what it was started with.
#[test]
#[ignore = "runs the real claude"]
fn mode_that_a_person_changes_in_the_terminal_shows_in_both_views() {
    let hub = Hub::new();
    let chat = hub.start();
    let both_say = |mode: &str| {
        wait(mode, 15, || {
            hub.view()["mode"] == mode && hub.page(&chat)["mode"] == mode
        });
    };
    both_say("manual");

    // Claude Code says it with the next message.
    hub.type_keys("\u{1b}[Z");
    pause(500);
    hub.type_line("with edits");
    both_say("accept_edits");
    hub.wait_for_reply(&chat, "ECHO with edits");

    for _ in 0..4 {
        if hub.view()["mode"] == "manual" {
            break;
        }
        hub.type_keys("\u{1b}[Z");
        pause(500);
        hub.type_line("next mode");
        pause(1_500);
    }
    both_say("manual");

    hub.type_line("DOBASH touch switched.txt");
    hub.wait_for_screen("switch to auto mode");
    pause(500);
    hub.type_keys("3");
    hub.wait_for_reply(&chat, "TOOL DONE");
    both_say("auto");
}

/// A hook of the person can make Claude go on when it wants to stop. Then it still works.
#[test]
#[ignore = "runs the real claude"]
fn claude_that_goes_on_after_a_stop_hook_of_the_person_still_works() {
    let places = Places::new();
    let (script, seen) = (places.root.join("go-on"), places.root.join("went-on"));
    let text = format!(
        "#!/bin/sh\n[ -e '{0}' ] && exit 0\ntouch '{0}'\necho '{{\"decision\":\"block\",\"reason\":\"GOONSLOWLY\"}}'\n",
        seen.display()
    );
    std::fs::write(&script, text).unwrap();
    let hooks = json!({"hooks": {"Stop": [{"hooks": [
        {"type": "command", "command": format!("sh '{}'", script.display())}]}]}});
    std::fs::write(places.config().join("settings.json"), hooks.to_string()).unwrap();
    let hub = Hub::with(places);
    let chat = hub.start();

    hub.send(&chat, "the first part");
    hub.wait_for_screen("slow5");

    assert_eq!(hub.page(&chat)["busy"], chat.as_str());
    hub.stop();
    wait("end of the turn", 5, || hub.page(&chat)["busy"].is_null());
}
