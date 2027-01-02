//! Chat messages and Stop, against the real Claude Code and its terminal.

use super::bench::{newest_part, settings, Bench, OnPrompt};
use super::{pause, wait};
use dtech_aidlc_core::terminal::{Delivery, Why, STOP_NOTE};
use serde_json::{json, Value};
use std::process::Command;
use std::time::{Duration, Instant};

fn has_note(bench: &Bench, text: &str) -> bool {
    wait("request", 15, || newest_part(&bench.places, text).is_some());
    let part = newest_part(&bench.places, text).unwrap();
    part.iter().any(|t| t != text && t.contains(STOP_NOTE))
}

/// AC10.
#[test]
#[ignore = "runs the real claude"]
fn texts_arrive_unchanged() {
    let bench = Bench::new();
    let long = "ế".repeat(8_000);
    for text in [
        "1",
        "3",
        "!ls",
        "# note",
        "@README.md",
        "two\nlines\n\nand more",
        "  spaces around  ",
        "a\ttab",
        "it's \"$HOME\" `id` \\ $(id)",
        "a last backslash \\",
        "C:\\work\\\n\\",
        "Ti\u{1ebf}ng Vi\u{1ec7}t \u{1f44d}",
        &long,
    ] {
        let id = bench.send(text);

        bench.wait_for(id, Delivery::Delivered, 15);
        wait("request with the text", 15, || {
            newest_part(&bench.places, text).is_some()
        });
        bench.wait_until_idle(15);
        pause(200);
    }
}

/// The messages of AC9: in a dialog or a menu each of them could choose something, if it was typed.
const LIKE_KEYS: [&str; 5] = ["1", "2", "3", "2. second point", "2 apples"];

/// What no chat message may change: the settings that Claude Code saves, the model that it asks, and
/// its permission mode.
fn choices(bench: &Bench) -> [Value; 4] {
    let local = bench.places.work().join(".claude/settings.local.json");
    let local = std::fs::read_to_string(local).unwrap_or_default();
    let model = bench.places.model.requests().last().unwrap()["model"].clone();
    let hub = bench.hub();
    let modes = hub.hooks.iter().map(|h| &h["permission_mode"]);
    let mode = modes.rev().find(|m| m.is_string()).unwrap().clone();
    [settings(&bench.places), json!(local), model, mode]
}

/// Waits until the message `id` has an end: Claude Code took exactly its text, or it came back.
/// Whether it was taken.
fn is_taken(bench: &Bench, id: i64, text: &str) -> bool {
    let entered = || {
        let hub = bench.hub();
        let line = hub
            .mod_lines
            .iter()
            .find(|l| l["id"] == id && l["entered"].is_string());
        line.map(|l| l["entered"].clone())
    };
    let start = Instant::now();
    while !bench.is_dropped(id) && entered().is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "no end of message {id} {text}: {:?}\n{}",
            bench.hub().mod_lines,
            bench.screen(bench.position().saturating_sub(3_000))
        );
        pause(50);
    }
    let Some(taken) = entered() else {
        return false;
    };
    assert_eq!(taken, text);
    wait("request with the text", 15, || {
        newest_part(&bench.places, text).is_some()
    });
    true
}

fn stop(bench: &Bench) {
    bench.stop();
    bench.wait_until_idle(10);
    pause(300);
}

/// AC9. The tests leave out the refusal of the hub, so only the way of the text protects.
#[test]
#[ignore = "runs the real claude"]
fn messages_on_their_way_when_a_prompt_opens_change_nothing() {
    let bench = Bench::new();
    bench.send("first");
    wait("first reply", 15, || bench.places.model.heard("first"));
    bench.wait_until_idle(15);
    let before = choices(&bench);
    for (n, text) in (0..20).zip(LIKE_KEYS.into_iter().cycle()) {
        let file = format!("prompt-{n}.txt");
        bench.type_keys(&format!("DOBASH touch {file}"));
        pause(300);
        let mut id = 0;
        bench.open_prompt(|| {
            bench.type_keys("\r");
            pause(n * 40);
            id = bench.send_without_a_check(text);
        });
        assert!(!bench.made(&file), "{n}");
        stop(&bench);
        is_taken(&bench, id, text);
        bench.wait_until_idle(15);
        assert!(!bench.made(&file), "{n}");
        assert_eq!(choices(&bench), before, "{n}");
    }
}

/// AC9: each message while each dialog is open.
#[test]
#[ignore = "runs the real claude"]
fn messages_during_prompt_question_or_plan_change_nothing() {
    let bench = Bench::new();
    bench.send("first");
    wait("first reply", 15, || bench.places.model.heard("first"));
    bench.wait_until_idle(15);
    let before = choices(&bench);

    for (n, text) in LIKE_KEYS.into_iter().enumerate() {
        let file = format!("open-{n}.txt");
        bench.open_prompt(|| bench.type_line(&format!("DOBASH touch {file}")));
        let id = bench.send_without_a_check(text);
        pause(1_000);
        assert!(!bench.made(&file), "{text}");
        assert_eq!(choices(&bench), before, "{text}");
        // The person answers in the terminal; only then it arrives.
        bench.type_keys("\r");
        wait("file", 15, || bench.made(&file));
        assert!(is_taken(&bench, id, text), "{text}");
        bench.wait_until_idle(15);
        pause(500);

        let answered = bench.hooks("PostToolUse", "AskUserQuestion");
        bench.open_prompt(|| bench.type_line("DOASK"));
        let id = bench.send_without_a_check(text);
        pause(1_000);
        assert_eq!(
            bench.hooks("PostToolUse", "AskUserQuestion"),
            answered,
            "{text}"
        );
        stop(&bench);
        assert!(!is_taken(&bench, id, text), "{text}");
        assert_eq!(choices(&bench), before, "{text}");
    }

    // Manual, accept edits, plan.
    bench.type_keys("\u{1b}[Z");
    pause(300);
    bench.type_keys("\u{1b}[Z");
    pause(300);
    // The first try names the file that the plan must be in.
    bench.type_line("DOPLAN");
    let plan_file = || {
        let asked = bench.places.model.requests().last()?.to_string();
        let (_, after) = asked.rsplit_once("there is no file at ")?;
        Some(after[..after.find(".md")? + 3].to_owned())
    };
    wait("name of the plan file", 15, || plan_file().is_some());
    let file = std::path::PathBuf::from(plan_file().unwrap());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "# Plan\n\nstep one\n").unwrap();
    bench.wait_until_idle(15);
    pause(500);
    let before = choices(&bench);
    assert_eq!(before[3], "plan");
    for (n, text) in LIKE_KEYS.into_iter().enumerate() {
        bench.open_prompt(|| bench.type_line("DOPLAN"));
        assert_eq!(bench.hooks("PermissionRequest", "ExitPlanMode"), n + 1);
        let id = bench.send_without_a_check(text);
        pause(1_000);
        assert_eq!(bench.hooks("PostToolUse", "ExitPlanMode"), 0, "{text}");
        stop(&bench);
        assert!(!is_taken(&bench, id, text), "{text}");
        assert_eq!(choices(&bench), before, "{text}");
    }
}

/// AC9: each message while each menu is open. Claude Code takes them when the menu is closed.
#[test]
#[ignore = "runs the real claude"]
fn messages_during_a_menu_change_nothing() {
    let bench = Bench::new();
    bench.send("first");
    wait("first reply", 15, || bench.places.model.heard("first"));
    bench.wait_until_idle(15);
    let before = choices(&bench);
    for (menu, shown) in [
        ("/model", "Select model"),
        ("/config", "Editor mode"),
        ("/permissions", "to switch"),
    ] {
        let from = bench.position();
        bench.type_line(menu);
        bench.wait_for_screen(from, shown);
        pause(500);
        let sent = LIKE_KEYS.map(|text| {
            let id = bench.send_without_a_check(text);
            pause(700);
            assert_eq!(choices(&bench), before, "{menu} {text}");
            (id, text)
        });
        for _ in 0..2 {
            bench.type_keys("\u{1b}");
            pause(800);
        }
        for (id, text) in sent {
            assert!(is_taken(&bench, id, text), "{menu} {text}");
        }
        bench.wait_until_idle(15);
        pause(300);
        // What a menu changed would show in the next request.
        let after = format!("after {menu}");
        let id = bench.send(&after);
        assert!(is_taken(&bench, id, &after));
        bench.wait_until_idle(15);
        pause(300);
        assert_eq!(choices(&bench), before, "{menu}");
    }
}

/// AC9.
#[test]
#[ignore = "runs the real claude"]
fn unfinished_text_in_the_terminal_stays_when_a_message_comes() {
    let bench = Bench::new();
    bench.type_keys("half a");
    pause(300);

    let id = bench.send("from the chat");
    bench.wait_for(id, Delivery::Delivered, 15);
    bench.wait_until_idle(15);
    pause(500);

    bench.type_line(" line");
    wait("the whole line", 15, || {
        bench.places.model.heard("half a line")
    });
}

/// AC7.
#[test]
#[ignore = "runs the real claude"]
fn claude_killed_with_a_message_under_way_runs_nothing_in_the_shell() {
    let bench = Bench::new();
    let marker = bench.places.root.join("marker");
    bench.send("DOSLOW");
    wait("turn", 15, || bench.is_working());
    pause(500);
    let id = bench.send(&format!("touch '{}'\n", marker.display()));
    bench.wait_for(id, Delivery::Waiting, 5);

    let killed = Command::new("kill")
        .args(["-9", &bench.claude_pid()])
        .status();
    assert!(killed.unwrap().success());

    bench.wait_for(id, Delivery::NotTaken, 3);
    bench.wait_for_end();
    pause(1_500);
    assert!(!marker.exists());
}

/// AC8.
#[test]
#[ignore = "runs the real claude"]
fn waiting_message_when_claude_ends_is_not_taken() {
    let bench = Bench::new();
    bench.send("DOSLOW");
    wait("turn", 15, || bench.is_working());
    pause(500);
    let id = bench.send("never read");
    bench.wait_for(id, Delivery::Waiting, 5);

    let ended = Command::new("kill").arg(bench.claude_pid()).status();
    assert!(ended.unwrap().success());

    bench.wait_for(id, Delivery::NotTaken, 10);
    // Nothing is sent again by itself.
    bench.reopen();
    pause(1_500);
    assert!(!bench.places.model.heard("never read"));
}

/// AC8.
#[test]
#[ignore = "runs the real claude"]
fn no_answer_in_10_seconds_is_not_confirmed() {
    let bench = Bench::new();
    bench.hub().withhold = true;
    let id = bench.send("slow way");
    pause(9_000);
    assert_eq!(bench.delivery(id), Some(Delivery::Sending));
    bench.wait_for(id, Delivery::NotConfirmed, 3);

    bench.hand_over();

    bench.wait_for(id, Delivery::Delivered, 15);
}

/// The helper can be killed, and a line can arrive broken; the chat must not stay dead and silent.
#[test]
#[ignore = "runs the real claude"]
fn chat_mod_opens_a_new_link_after_a_lost_one() {
    let bench = Bench::new();
    let lose: [(&str, &dyn Fn()); 2] = [
        ("broken line", &|| bench.send_nonsense()),
        ("killed helper", &|| {
            let id = bench.hub().id.clone();
            let all = bench.places.children_of(&bench.places.claude_pid(&id));
            let helper = all.iter().find(|l| l.contains("assistant-link")).unwrap();
            let pid = helper.split_whitespace().next().unwrap();
            assert!(Command::new("kill")
                .args(["-9", pid])
                .status()
                .unwrap()
                .success());
        }),
    ];
    for (how, lose) in lose {
        let from = bench.hub().links;
        lose();
        wait(how, 10, || bench.hub().links > from && bench.is_linked());

        let id = bench.send(how);

        bench.wait_for(id, Delivery::Delivered, 15);
        bench.wait_until_idle(15);
    }
}

/// AC35.
#[test]
#[ignore = "runs the real claude"]
fn stop_ends_reply_command_and_prompt() {
    let bench = Bench::new();
    let from = bench.position();
    bench.send("DOSLOW");
    bench.wait_for_screen(from, "slow0");
    pause(600);
    bench.stop();
    bench.wait_until_idle(3);

    let log = bench.places.root.join("log");
    std::fs::write(&log, "").unwrap();
    let from = bench.position();
    bench.open_prompt(|| {
        bench.send(&format!("DOBASH tail -f '{}'", log.display()));
    });
    bench.wait_for_screen(from, "Do you want to proceed");
    pause(300);
    bench.type_keys("\r");
    let tail = format!("tail -f {}", log.display());
    let runs = || {
        let all = bench.places.processes(&tail);
        all.iter().any(|l| l.ends_with(&tail))
    };
    wait("command", 15, runs);
    pause(300);
    bench.stop();
    wait("end of the command", 3, || !runs());
    bench.wait_until_idle(3);

    bench.open_prompt(|| {
        bench.send("DOBASH touch stopped.txt");
    });
    bench.stop();
    bench.wait_until_idle(3);
    pause(500);
    assert!(!bench.made("stopped.txt"));
    assert_eq!(bench.hub().commands_may_run, 0);

    let id = bench.send("still there?");
    bench.wait_for(id, Delivery::Delivered, 15);
}

/// AC35.
#[test]
#[ignore = "runs the real claude"]
fn stop_gives_a_waiting_message_back() {
    let bench = Bench::new();
    bench.send("DOSLOW");
    wait("turn", 15, || bench.is_working());
    pause(500);
    let id = bench.send("back to the box");
    bench.wait_for(id, Delivery::Waiting, 5);

    bench.stop();

    bench.wait_for(id, Delivery::NotSent(Why::Stopped), 3);
    bench.wait_until_idle(3);
    let next = bench.send("the next one");
    bench.wait_for(next, Delivery::Delivered, 15);
    assert!(!bench.places.model.heard("back to the box"));
}

/// AC35. The message comes while the turn of a typed line starts, so Claude Code has it already.
#[test]
#[ignore = "runs the real claude"]
fn stop_too_late_ends_as_delivered_and_a_second_stop_ends_it() {
    let bench = Bench::new();
    bench.hub().hold_prompts = true;
    bench.type_line("DOSLOW typed");
    wait("hook of the typed line", 15, || {
        bench.hooks("UserPromptSubmit", "") == 1
    });
    let id = bench.send("DOSLOW from the chat");
    pause(500);
    bench.hub().hold_prompts = false;
    wait("turn", 15, || bench.is_working());
    pause(700);

    bench.stop();
    wait("answer to Stop", 3, || bench.answer_to_stop().is_some());
    let answer = bench.answer_to_stop().unwrap();
    assert_eq!(answer["held"], serde_json::json!([id]), "{answer}");
    assert!(!bench.is_dropped(id));

    bench.wait_for(id, Delivery::DeliveredAfterStop, 15);
    wait("its request", 15, || {
        bench.places.model.heard("DOSLOW from the chat")
    });
    wait("its turn", 5, || bench.is_working());
    pause(700);
    bench.stop();
    bench.wait_until_idle(3);
}

/// AC37.
#[test]
#[ignore = "runs the real claude"]
fn escape_in_the_terminal_gives_not_sent_until_typed_or_reopened() {
    let bench = Bench::new();
    let escape = || {
        let from = bench.position();
        bench.send("DOSLOW");
        bench.wait_for_screen(from, "slow0");
        pause(600);
        bench.type_keys("\u{1b}");
        bench.wait_until_idle(5);
        pause(500);
        let id = bench.send("after Esc");
        bench.wait_for(id, Delivery::NotSent(Why::EscPressed), 5);
    };
    let is_sent = |text: &str| {
        let id = bench.send(text);
        bench.wait_for(id, Delivery::Delivered, 15);
        bench.wait_until_idle(15);
        pause(300);
    };

    escape();
    // Claude Code puts the stopped text back into its input.
    bench.type_keys("\u{15}");
    bench.type_line("typed by hand");
    wait("request", 15, || {
        let requests = bench.places.model.requests();
        requests
            .iter()
            .any(|r| r.to_string().contains("typed by hand"))
    });
    pause(500);
    bench.wait_until_idle(20);
    pause(500);
    is_sent("sent again");

    escape();
    bench.type_keys("\u{15}");
    bench.exit();
    bench.reopen();
    is_sent("sent after reopen");
}

/// AC39.
#[test]
#[ignore = "runs the real claude"]
fn note_after_stop_reaches_the_next_message_once() {
    let bench = Bench::new();
    let stopped_reply = || {
        let from = bench.position();
        bench.send("DOSLOW");
        bench.wait_for_screen(from, "slow0");
        pause(600);
        bench.stop();
        bench.wait_until_idle(3);
        pause(500);
        assert!(bench.hub().note);
    };
    let sent = |text: &str| {
        let id = bench.send(text);
        bench.wait_for(id, Delivery::Delivered, 15);
        let has = has_note(&bench, text);
        bench.wait_until_idle(15);
        pause(300);
        has
    };

    stopped_reply();
    assert!(sent("first after Stop"));
    assert!(!sent("second after Stop"));

    bench.open_prompt(|| {
        bench.send("DOBASH touch note.txt");
    });
    bench.stop();
    bench.wait_until_idle(3);
    pause(500);
    bench.type_line("typed after Stop");
    assert!(has_note(&bench, "typed after Stop"));
    bench.wait_until_idle(15);
    pause(300);
    assert!(!sent("after the typed one"));

    stopped_reply();
    bench.exit();
    bench.reopen();
    assert!(sent("after reopen"));
    assert!(!sent("and the last"));
}

/// AC11.
#[test]
#[ignore = "runs the real claude"]
fn claude_creates_a_file_from_terminal_view() {
    let bench = Bench::new();
    let from = bench.position();

    bench.open_prompt(|| bench.type_line("DOBASH echo made > made.txt"));
    bench.wait_for_screen(from, "Do you want to");
    pause(300);
    assert!(!bench.made("made.txt"));
    bench.type_keys("\r");

    wait("file", 15, || bench.made("made.txt"));
    let text = std::fs::read_to_string(bench.places.work().join("made.txt")).unwrap();
    assert_eq!(text, "made\n");
}

/// AC39: Stop during a running command.
#[test]
#[ignore = "runs the real claude"]
fn note_after_stop_of_a_command_reaches_the_next_message_once() {
    let bench = Bench::new();
    let log = bench.places.root.join("log");
    std::fs::write(&log, "").unwrap();
    let from = bench.position();
    bench.open_prompt(|| {
        bench.send(&format!("DOBASH tail -f '{}'", log.display()));
    });
    bench.wait_for_screen(from, "Do you want to proceed");
    pause(300);
    bench.type_keys("\r");
    let tail = format!("tail -f {}", log.display());
    let runs = || {
        bench
            .places
            .processes(&tail)
            .iter()
            .any(|l| l.ends_with(&tail))
    };
    wait("command", 15, runs);
    pause(300);
    bench.stop();
    wait("end of the command", 3, || !runs());
    bench.wait_until_idle(3);
    pause(500);

    for (text, noted) in [("after the command", true), ("one more", false)] {
        let id = bench.send(text);
        bench.wait_for(id, Delivery::Delivered, 15);
        assert_eq!(has_note(&bench, text), noted, "{text}");
        bench.wait_until_idle(15);
        pause(300);
    }
}

/// AC13. The hook of a prompt ends without an allow: with the answer that the hub gives when its
/// time limit is over, without any answer as from a hub that is gone, and not at all. Each time
/// nothing runs, and the prompt is still open in the terminal: an answer there still runs it.
#[test]
#[ignore = "runs the real claude"]
fn prompt_without_an_answer_of_the_hub_stays_open_in_the_terminal() {
    let bench = Bench::new();
    let cases = [
        (OnPrompt::NoAnswer, "late.txt"),
        (OnPrompt::Gone, "gone.txt"),
        (OnPrompt::Silent, "silent.txt"),
    ];
    for (hub_does, file) in cases {
        bench.hub().on_prompt = hub_does;
        let from = bench.position();
        bench.open_prompt(|| bench.type_line(&format!("DOBASH touch {file}")));
        bench.wait_for_screen(from, "Do you want to proceed");
        pause(3000);
        assert!(!bench.made(file), "{hub_does:?}");

        bench.type_keys("\r");

        wait("the command", 10, || bench.made(file));
        bench.wait_until_idle(15);
        pause(500);
    }
}
