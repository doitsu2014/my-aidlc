//! A permission prompt or a question of Claude Code. The same one is open in Terminal view, and the
//! first answer counts.

use super::icon::{icon, Icon};
use super::log::Entry;
use super::Chat;
use crate::app::client;
use crate::app::settings::{rows_of, text};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::{json, Map, Value};

/// The prompt that waits for an answer.
pub(super) fn open_one(page: &Value) -> Option<&Value> {
    [&page["permission"], &page["question"]]
        .into_iter()
        .find(|p| p.is_object())
}

/// What became of a prompt.
#[derive(Clone, Debug, PartialEq)]
enum State {
    /// It can be answered here.
    Open,
    /// It can be answered only in the terminal, for this reason.
    OnlyThere(String),
    Closed(String),
}

fn state_of(open: Option<&Value>, answered: &Value) -> State {
    match open {
        Some(p) if p["answerable"] == false => State::OnlyThere(text(&p["message"])),
        Some(_) => State::Open,
        None => State::Closed(text(&answered["answer"])),
    }
}

/// How a card looks: class of its frame, its word, the word's class and icon.
#[derive(Debug, PartialEq)]
struct Look {
    frame: &'static str,
    word: &'static str,
    tone: &'static str,
    icon: Option<Icon>,
}

fn look_of(state: &State) -> Look {
    let (frame, word, tone, icon) = match state {
        State::Open | State::OnlyThere(_) => ("open", "Waiting for you", "badge warn", None),
        State::Closed(answer) => match answer.as_str() {
            "allowed" => ("done", "Allowed here", "badge plain ok", Some(Icon::Check)),
            "answered" => ("done", "Answered here", "badge plain ok", Some(Icon::Check)),
            "denied" => ("dismissed", "Denied here", "badge plain", Some(Icon::Minus)),
            "in_terminal" => (
                "dismissed",
                "Answered in Terminal view",
                "badge plain",
                Some(Icon::Check),
            ),
            // `closed`, and any answer this page does not know.
            _ => (
                "dismissed",
                "Closed by Stop",
                "badge plain",
                Some(Icon::Stop),
            ),
        },
    };
    Look {
        frame,
        word,
        tone,
        icon,
    }
}

/// The choices of a person, one list of option numbers per question.
type Chosen = Vec<Vec<usize>>;

/// The first option of each question with one answer, as Claude Code marks it in the terminal.
fn first_choices(questions: &[Value]) -> Chosen {
    let first = |q: &Value| match q["multi"] == true {
        true => vec![],
        false => vec![0],
    };
    questions.iter().map(first).collect()
}

/// The request body, once every question has an answer.
fn answers(chosen: &Chosen) -> Option<Value> {
    if chosen.iter().any(Vec::is_empty) {
        return None;
    }
    let all: Map<String, Value> = chosen
        .iter()
        .enumerate()
        .map(|(question, options)| (question.to_string(), json!(options)))
        .collect();
    Some(json!({ "answers": all }))
}

pub(super) fn card_id(prompt: &str) -> String {
    format!("prompt-{prompt}")
}

#[component]
pub(super) fn PromptCard(chat: Chat, id: String) -> impl IntoView {
    let id = StoredValue::new(id);
    let is_this = move |p: &&Value| id.with_value(|id| p["id"] == *id);
    let open = Memo::new(move |_| chat.page.with(|p| open_one(p).filter(is_this).cloned()));
    let answered = Memo::new(move |_| {
        let found = chat
            .page
            .with(|p| Some(&p["answered"]).filter(is_this).cloned());
        found.unwrap_or_default()
    });
    // The answer names only the tool and its text; the rest is kept from before.
    let before = StoredValue::new(Value::Null);
    let now = Memo::new(move |_| {
        let open = open.get();
        let state = answered.with(|a| state_of(open.as_ref(), a));
        if let Some(open) = open {
            before.set_value(open);
        }
        state
    });
    let is_question = move || {
        before.with_value(|b| b["questions"].is_array())
            || answered.with(|a| a["kind"] == "question")
    };
    let heading = move || match is_question() {
        true => "Claude Code asks a question",
        false => "Claude Code asks for permission",
    };
    let entry = Entry::Prompt(id.get_value());
    let decides = Memo::new(move |_| chat.decides(&entry));
    let answer = Callback::new(move |body: Value| {
        let id = id.get_value();
        let path = format!("permissions/{id}");
        chat.decide(Entry::Prompt(id.clone()), path, body, "Not answered");
        // The buttons go away.
        client::focus(&card_id(&id));
    });
    let body = move || {
        let state = now.get();
        let prompt = before.get_value();
        let about = match is_question() {
            true if state == State::Open => {
                return ui! { <Questions chat prompt decides answer/> }.into_any()
            }
            true => asked_before(&prompt, &answered.get()),
            false => permission(&prompt, &answered.get()),
        };
        let acts = match state {
            State::Open => allow_or_deny(decides, answer),
            State::OnlyThere(why) => only_there(chat, why),
            State::Closed(_) => ().into_any(),
        };
        ui! { {about}{acts} }.into_any()
    };
    let badge = move || {
        let look = now.with(look_of);
        ui! { <span class=look.tone>{look.icon.map(icon)}{look.word}</span> }
    };
    ui! {
        <article class=move || format!("proposal {}", now.with(look_of).frame) id=id.with_value(|id| card_id(id)) tabindex="-1" aria-label=heading>
            <div class="proposal-hd"><h3>{heading}</h3>{badge}</div>
            <div class="proposal-bd">{body}</div>
        </article>
    }
    .into_any()
}

/// Invisible characters could hide a part of a command, so the hub shows them as marks.
pub(super) fn marks_note(prompt: &Value) -> Option<AnyView> {
    (prompt["marked"] == true).then(|| {
        ui! { <p class="m-0 text-xs text-warn">"It has invisible characters. They are shown as marks, such as ⟨U+202E⟩."</p> }.into_any()
    })
}

fn permission(prompt: &Value, answered: &Value) -> AnyView {
    let known = if prompt.is_object() { prompt } else { answered };
    let folder = prompt["folder"].as_str().map(|folder| {
        let words = format!("Runs in {folder} as the user who runs the hub, with full rights.");
        ui! { <p class="m-0 text-xs text-muted">{words}</p> }
    });
    let more = rows_of(&prompt["more"]);
    let more = (!more.is_empty()).then(|| {
        let rows = more
            .iter()
            .map(|f| ui! { <div><dt>{text(&f["name"])}</dt><dd>{text(&f["value"])}</dd></div> });
        ui! { <dl class="proposal-fields">{rows.collect_view()}</dl> }
    });
    let cut = (prompt["is_cut"] == true).then(|| {
        ui! { <p class="m-0 text-xs text-warn">"This is not all: a field is too long to show here. Look at the rest in Terminal view before you allow it."</p> }
    });
    ui! {
        <p class="m-0">"It wants to use "<b>{text(&known["tool"])}</b>":"</p>
        <pre class="chat-cmd" tabindex="0">{text(&known["text"])}</pre>
        {more}
        {cut}
        {marks_note(prompt)}
        {folder}
    }
    .into_any()
}

/// The questions of a card that cannot be answered here any more.
fn asked_before(prompt: &Value, answered: &Value) -> AnyView {
    let mut words: Vec<String> = rows_of(&prompt["questions"])
        .iter()
        .map(|q| text(&q["question"]))
        .collect();
    if words.is_empty() {
        words.push(text(&answered["text"]));
    }
    let words = words.into_iter();
    let words = words.map(|w| ui! { <p class="m-0">{w}</p> }).collect_view();
    ui! { {words}{marks_note(prompt)} }.into_any()
}

fn allow_or_deny(decides: Memo<bool>, answer: Callback<Value>) -> AnyView {
    ui! {
        <div class="acts">
            <button type="button" class="btn btn-primary" disabled=decides on:click=move |_| answer.run(json!({"answer": "allow"}))>"Allow once"</button>
            <button type="button" class="btn" disabled=decides on:click=move |_| answer.run(json!({"answer": "deny"}))>"Deny"</button>
        </div>
        <p class="m-0 text-xs text-muted">"The same question is open in Terminal view. The first answer counts. \"Always allow\" is only there."</p>
        // Claude Code does not tell the hub about an answer in the terminal before the tool ends.
        <p class="m-0 text-xs text-muted">"If it was already answered in Terminal view, the buttons here have no effect. To stop the command, press Stop."</p>
    }
    .into_any()
}

fn only_there(chat: Chat, why: String) -> AnyView {
    ui! {
        <p class="m-0">{why}</p>
        <div class="acts"><button type="button" class="btn" on:click=move |_| chat.open_terminal()>"Open Terminal view"</button></div>
    }
    .into_any()
}

#[component]
fn Questions(
    chat: Chat,
    prompt: Value,
    decides: Memo<bool>,
    answer: Callback<Value>,
) -> impl IntoView {
    let questions = rows_of(&prompt["questions"]);
    let chosen = RwSignal::new(first_choices(&questions));
    // The questions whose answer is none of the options.
    let elsewhere = RwSignal::new(vec![false; questions.len()]);
    let group = text(&prompt["id"]);
    let fields = questions
        .iter()
        .enumerate()
        .map(|(q, question)| question_field(&group, q, question, chosen, elsewhere))
        .collect_view();
    let is_there = Memo::new(move |_| elsewhere.with(|all| all.contains(&true)));
    let send = move || {
        let is_off = move || decides.get() || chosen.with(|c| answers(c).is_none());
        let press = move |_| {
            if let Some(body) = chosen.with_untracked(answers) {
                answer.run(body);
            }
        };
        ui! { <button type="button" class="btn btn-primary" disabled=is_off on:click=press>"Send answer"</button> }
    };
    let go = move || {
        ui! { <button type="button" class="btn btn-primary" on:click=move |_| chat.open_terminal()>"Open Terminal view"</button> }
    };
    ui! {
        {fields}
        {marks_note(&prompt)}
        <div class="acts"><Show when=move || is_there.get() fallback=send>{go}</Show></div>
    }
    .into_any()
}

/// One question with its options; the last choice leads to the terminal, where any text can be given.
fn question_field(
    group: &str,
    q: usize,
    question: &Value,
    chosen: RwSignal<Chosen>,
    elsewhere: RwSignal<Vec<bool>>,
) -> AnyView {
    let is_multi = question["multi"] == true;
    let kind = if is_multi { "checkbox" } else { "radio" };
    let name = format!("{group}-{q}");
    let choose = move |option: usize| {
        elsewhere.update(|all| all[q] = false);
        chosen.update(|all| match all[q].iter().position(|o| *o == option) {
            Some(at) if is_multi => {
                all[q].remove(at);
            }
            _ if is_multi => all[q].push(option),
            _ => all[q] = vec![option],
        });
    };
    let options = rows_of(&question["options"]);
    let options = options
        .iter()
        .enumerate()
        .map(|(i, option)| {
            let is_on = move || {
                !elsewhere.with(|all| all[q]) && chosen.with(|all| all[q].contains(&i))
            };
            let more = option["description"].as_str().filter(|d| !d.is_empty());
            let more = more.map(|d| ui! { <small>{d.to_owned()}</small> });
            ui! { <label><input type=kind name=name.clone() prop:checked=is_on on:change=move |_| choose(i)/><span>{text(&option["label"])}{more}</span></label> }
        })
        .collect_view();
    let there = move |_| elsewhere.update(|all| all[q] = !all[q]);
    ui! {
        <fieldset class="chat-options">
            <legend>{text(&question["question"])}</legend>
            {options}
            <label><input type=kind name=name prop:checked=move || elsewhere.with(|all| all[q]) on:change=there/><span>"Something else: answer in Terminal view"</span></label>
        </fieldset>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC13: what each state says, and that only an open card can be answered.
    #[test]
    fn card_for_each_permission_state() {
        let open = json!({"id": "p", "answerable": true});
        let late = json!({"id": "p", "answerable": false, "message": "Answer in Terminal view."});
        assert_eq!(state_of(Some(&open), &Value::Null), State::Open);
        assert_eq!(
            state_of(Some(&late), &Value::Null),
            State::OnlyThere("Answer in Terminal view.".into())
        );
        for (answer, frame, word) in [
            ("allowed", "done", "Allowed here"),
            ("denied", "dismissed", "Denied here"),
            ("answered", "done", "Answered here"),
            ("in_terminal", "dismissed", "Answered in Terminal view"),
            ("closed", "dismissed", "Closed by Stop"),
        ] {
            let state = state_of(None, &json!({ "answer": answer }));
            let look = look_of(&state);
            assert_eq!((look.frame, look.word), (frame, word), "{answer}");
        }
        assert_eq!(look_of(&State::Open).word, "Waiting for you");
    }

    #[test]
    fn answers_name_each_question_by_its_number() {
        let questions = [json!({"multi": false}), json!({"multi": true})];
        let mut chosen = first_choices(&questions);
        assert_eq!(
            answers(&chosen),
            None,
            "the second question has no answer yet"
        );
        chosen[1] = vec![0, 2];
        assert_eq!(
            answers(&chosen),
            Some(json!({"answers": {"0": [0], "1": [0, 2]}}))
        );
    }

    #[test]
    fn open_one_is_the_permission_or_the_question() {
        let of = |page: Value| open_one(&page).map(|p| text(&p["id"]));
        assert_eq!(of(json!({"permission": null, "question": null})), None);
        assert_eq!(of(json!({"permission": {"id": "a"}})), Some("a".into()));
        assert_eq!(of(json!({"question": {"id": "b"}})), Some("b".into()));
    }
}
