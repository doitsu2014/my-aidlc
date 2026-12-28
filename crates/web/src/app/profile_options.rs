//! What a saved AI profile sends with each request, and which of its models see images. What can be
//! chosen is what the server offers (`ai_caps`); this file holds no rule about models.

use super::client::{spawn, use_session, ApiError, Session};
use super::settings::{rows_of, text};
use super::{ui, Field};
use leptos::prelude::*;
use serde_json::{json, Map, Value};

const API: &str = "/api/settings/ai";
/// `(key, label)` in the order of the page.
const KEYS: [(&str, &str); 5] = [
    ("thinking", "Thinking"),
    ("reasoning", "Reasoning level"),
    ("max_output_tokens", "Maximum output tokens"),
    ("temperature", "Temperature"),
    ("top_p", "top_p"),
];
const THINKING: usize = 0;

/// The profile as a save has to send it: a save replaces everything but the image marks.
pub fn stored_body(row: &Value) -> Value {
    let mut body = Map::new();
    for key in [
        "name",
        "kind",
        "base_url",
        "format",
        "auth",
        "models",
        "default_model",
    ] {
        let set = match &row[key] {
            Value::Null => false,
            Value::Object(models) => !models.is_empty(),
            _ => true,
        };
        if set {
            body.insert(key.to_owned(), row[key].clone());
        }
    }
    body.into()
}

/// `body` with the keys that this file edits, as they are stored.
pub fn with_stored_options(mut body: Value, row: &Value) -> Value {
    for (key, value) in row["options"].as_object().into_iter().flatten() {
        body[key] = value.clone();
    }
    body
}

/// What a person typed or chose: a number when it is one, else a word the server can refuse.
fn typed(value: &str) -> Value {
    serde_json::from_str(value)
        .ok()
        .filter(Value::is_number)
        .unwrap_or_else(|| value.into())
}

/// The day of a time in UTC.
fn day(at: &Value) -> String {
    text(at).chars().take(10).collect()
}

/// The single values of an offer: `(value, when a Test accepted it)`.
fn choices(offer: &Value) -> Vec<(String, Option<String>)> {
    let known = rows_of(&offer["values"]);
    let known = known.iter().map(|v| (text(v), None));
    let accepted = rows_of(&offer["accepted"]);
    let accepted = accepted
        .iter()
        .map(|a| (text(&a["value"]), Some(day(&a["at"]))));
    known.chain(accepted).collect()
}

/// Whether `value` can stay chosen; an empty one is Default. The server checks a number itself.
fn is_offered(offer: &Value, value: &str) -> bool {
    value.is_empty() || !offer["range"].is_null() || choices(offer).iter().any(|(v, _)| v == value)
}

/// A number with a comma between thousands.
fn grouped(n: &Value) -> String {
    let Some(whole) = n.as_f64().filter(|n| *n >= 1000.0) else {
        return n.as_f64().map(|n| n.to_string()).unwrap_or_default();
    };
    let whole = whole as u64;
    format!("{},{:03}", whole / 1000, whole % 1000)
}

/// The text under a field: what can be chosen, what blocks the rest, and what became of `value`.
fn help(key: &str, offer: &Value, value: &str, deepseek: bool) -> String {
    let mut out = Vec::new();
    let choices = choices(offer);
    let accepted = choices.iter().find(|(v, at)| v == value && at.is_some());
    if let Some((_, Some(at))) = accepted {
        out.push(format!("Accepted on {at}. It may still have no effect."));
    }
    if !is_offered(offer, value) {
        out.push(format!(
            "The saved value {value} cannot be used now. Save sets it to Default."
        ));
    }
    if key == "reasoning" && !choices.is_empty() {
        out.push("Default: the hub sends nothing. Claude Code then uses your own Claude Code settings, or its built-in level for the model.".to_owned());
        out.push(if deepseek {
            "\"medium\" and \"xhigh\" are not listed, because DeepSeek runs them as \"high\"."
                .to_owned()
        } else {
            "Claude Code lowers a level, or leaves it out, for a model that lacks it.".to_owned()
        });
    }
    if let Some([min, max]) = offer["range"].as_array().map(Vec::as_slice) {
        let (min, max) = (grouped(min), grouped(max));
        out.push(match (key, deepseek) {
            ("max_output_tokens", true) => format!("{min} to {max}. Claude Code cannot ask for more, although DeepSeek allows 384,000."),
            ("max_output_tokens", false) => format!("{min} to {max}. Claude Code lowers it for a model with a smaller limit."),
            _ => format!("{min} to {max}."),
        });
    }
    // On DeepSeek the sentence above already says why levels are missing.
    if !(key == "reasoning" && deepseek && !choices.is_empty()) {
        let why = offer["help"].as_str();
        out.extend(why.map(|why| match why.strip_prefix("Not offered") {
            // An accepted value can be chosen, so the reason is about the rest.
            Some(rest) if choices.iter().any(|(_, at)| at.is_some()) => {
                format!("Other values are not offered{rest}")
            }
            _ => why.to_owned(),
        }));
    }
    out.join(" ")
}

/// What a Test can try: `(key=value, label)`. The value is empty where a number is typed.
fn tries(offers: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, label) in KEYS {
        let can = &offers[key]["try"];
        for v in rows_of(&can["values"]) {
            let v = text(&v);
            out.push((format!("{key}={v}"), format!("{label}: {v}")));
        }
        if !can["range"].is_null() {
            out.push((format!("{key}="), format!("{label}…")));
        }
    }
    out
}

/// Where the mark of a model comes from.
fn known_from(image: &Value, deepseek: bool) -> String {
    match image["source"].as_str().unwrap_or_default() {
        "person" => format!("a person, {}", day(&image["at"])),
        "test" => format!("Test, {}", day(&image["at"])),
        "table" if deepseek => "DeepSeek documentation".to_owned(),
        "table" => "Claude documentation".to_owned(),
        _ => "not tested".to_owned(),
    }
}

/// The name of a resolved model; without one Claude Code chooses it.
fn model_name(model: &Value) -> String {
    match model.as_str() {
        Some("inherit" | "default") => "the model Claude Code chooses".to_owned(),
        _ => text(model),
    }
}

/// The mark a person set, or nothing.
fn own_mark(image: &Value) -> String {
    if image["source"] == "person" {
        text(&image["value"])
    } else {
        String::new()
    }
}

/// One line per model of a Test's answer.
fn result_lines(results: &Value) -> Vec<String> {
    let learned = |name: &str, l: &Value| {
        let detail = l["detail"].as_str().filter(|d| !d.is_empty());
        let detail = detail.map(|d| format!(" ({d})")).unwrap_or_default();
        let value = l["value"].as_str().unwrap_or("not known");
        l.is_object().then(|| format!(" {name}: {value}{detail}."))
    };
    rows_of(results)
        .iter()
        .map(|r| {
            let answer = match r["status"].as_str() {
                Some("ok") => format!("answered in {} ms.", text(&r["ms"])),
                _ => format!("{} {}", text(&r["status"]), text(&r["detail"])),
            };
            let more = [("Sees images", "picture"), ("Tried value", "tried")]
                .into_iter()
                .filter_map(|(name, key)| learned(name, &r[key]));
            format!(
                "{}: {answer}{}",
                model_name(&r["model"]),
                more.collect::<String>()
            )
        })
        .collect()
}

/// The state of the form.
#[derive(Clone, Copy)]
struct Form {
    /// The profile as the server last sent it.
    profile: RwSignal<Value>,
    /// In the order of [`KEYS`]; empty is Default.
    values: [RwSignal<String>; 5],
    /// Only the marks that the person changed; `null` for Automatic.
    marks: RwSignal<Map<String, Value>>,
}

impl Form {
    fn new(profile: Value) -> Form {
        let value = |(key, _): (&str, &str)| match &profile["options"][key] {
            Value::Null => String::new(),
            v => text(v),
        };
        Form {
            values: KEYS.map(|k| RwSignal::new(value(k))),
            marks: RwSignal::new(Map::new()),
            profile: RwSignal::new(profile),
        }
    }

    fn deepseek(self) -> bool {
        self.profile.with(|p| p["deepseek"] == true)
    }

    /// The offers for the chosen state of thinking.
    fn offers(self) -> Value {
        let on = self.values[THINKING].with(|t| t != "off");
        let state = if on { "thinking_on" } else { "thinking_off" };
        self.profile.with(|p| p["offers"][state].clone())
    }

    /// The profile with what is chosen here. A value that is not offered is not sent.
    fn body(self) -> Value {
        let mut body = self.profile.with_untracked(stored_body);
        let offers = untrack(|| self.offers());
        for ((key, _), value) in KEYS.iter().zip(self.values) {
            let value = value.get_untracked();
            let value = value.trim();
            if !value.is_empty() && is_offered(&offers[key], value) {
                body[key] = typed(value);
            }
        }
        let marks = self.marks.get_untracked();
        if !marks.is_empty() {
            body["image_marks"] = marks.into();
        }
        body
    }

    fn mark(self, image: &Value, value: String) {
        let model = text(&image["model"]);
        self.marks.update(|marks| {
            if value == own_mark(image) {
                marks.remove(&model);
            } else if value.is_empty() {
                marks.insert(model, Value::Null);
            } else {
                marks.insert(model, value.into());
            }
        });
    }
}

/// The form of a saved profile: its level, its parameters, its image marks, and a Test. `saved`
/// gets the new AI view.
#[component]
pub fn ProfileOptions(
    profile: Value,
    #[prop(into)] saved: Callback<Value>,
    #[prop(into)] cancel: Callback<()>,
) -> impl IntoView {
    let session = use_session();
    let problem = RwSignal::new(String::new());
    let no_default = profile["kind"] == "endpoint" && !profile["default_model"].is_string();
    let of = match profile["base_url"].as_str() {
        Some(url) => format!("{} · {url}", text(&profile["name"])),
        None => text(&profile["name"]),
    };
    let form = Form::new(profile);
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let body = json!({"profile": form.body()});
        spawn(async move {
            match session.send("PUT", API, &body).await {
                Ok(view) => saved.run(view),
                Err(e) => problem.set(e.to_string()),
            }
        });
    };
    let fields = (0..KEYS.len())
        .map(|i| ui! { <OptionField form at=i/> })
        .collect_view();
    ui! {
        <form class="modal-form" on:submit=save>
            <div class="modal-bd">
                <p class="m-0 text-sm font-semibold break-words">{of}</p>
                {no_default.then(|| ui! { <p class="m-0 callout warn">"This profile has no default model, so the hub does not know which model answers. Set one under Edit."</p> })}
                {fields}
                <ImageMarks form/>
                <TestPart form session/>
                <p class="m-0 text-sm text-err-text" role="alert">{move || problem.get()}</p>
            </div>
            <div class="modal-ft">
                <button type="button" class="btn btn-ghost" on:click=move |_| cancel.run(())>"Close"</button>
                <button type="submit" class="btn btn-primary">"Save"</button>
            </div>
        </form>
    }
    .into_any()
}

/// One key of [`KEYS`]: a list where single values work, a field where a range does, and only
/// Default where nothing does.
#[component]
fn OptionField(form: Form, at: usize) -> impl IntoView {
    let (key, label) = KEYS[at];
    let value = form.values[at];
    let id = format!("option-{}", key.replace('_', "-"));
    let help_id = format!("{id}-help");
    let offer = Memo::new(move |_| form.offers()[key].clone());
    let shown = move || {
        let value = value.get();
        offer.with(|o| {
            if is_offered(o, &value) {
                value
            } else {
                String::new()
            }
        })
    };
    let control = {
        let help_id = help_id.clone();
        move || {
            let choices = offer.with(choices);
            let typed = matches!(key, "max_output_tokens" | "temperature" | "top_p");
            let is_range = offer.with(|o| !o["range"].is_null());
            if is_range || (typed && choices.is_empty()) {
                return ui! {
                    <input id=id.clone() inputmode="decimal" autocomplete="off" placeholder="Default" disabled=!is_range aria-describedby=help_id.clone()
                        prop:value=shown on:input=move |ev| value.set(event_target_value(&ev))/>
                }
                .into_any();
            }
            let none = choices.is_empty();
            let options = std::iter::once((String::new(), "Default".to_owned()))
                .chain(choices.into_iter().map(|(v, at)| {
                    let name = at.map_or_else(|| v.clone(), |at| format!("{v} (accepted on {at})"));
                    (v, name)
                }))
                .map(|(v, name)| {
                    let own = v.clone();
                    ui! { <option value=v prop:selected=move || shown() == own>{name}</option> }
                })
                .collect_view();
            ui! {
                <select id=id.clone() disabled=none aria-describedby=help_id.clone()
                    on:change=move |ev| value.set(event_target_value(&ev))>{options}</select>
            }
            .into_any()
        }
    };
    let help = move || offer.with(|o| help(key, o, value.get().trim(), form.deepseek()));
    ui! {
        <div class="flex flex-col gap-1">
            <Field label=label>{control}</Field>
            <p id=help_id class="m-0 text-xs text-muted">{help}</p>
        </div>
    }
    .into_any()
}

/// Per model whether it sees images, and who says so.
#[component]
fn ImageMarks(form: Form) -> impl IntoView {
    let rows = move || {
        let deepseek = form.deepseek();
        form.profile
            .with(|p| rows_of(&p["images"]))
            .into_iter()
            .map(|image| {
                let name = model_name(&image["model"]);
                let from = known_from(&image, deepseek);
                let automatic = match image["source"].as_str() {
                    Some("person") => "Automatic".to_owned(),
                    _ => format!("Automatic ({})", text(&image["value"])),
                };
                let model = text(&image["model"]);
                let changed = form.marks.with_untracked(|m| m.get(&model).cloned());
                let now = changed.map_or_else(|| own_mark(&image), |m| m.as_str().unwrap_or_default().to_owned());
                let options = [("", automatic), ("yes", "Yes".to_owned()), ("no", "No".to_owned())]
                    .map(|(v, name)| ui! { <option value=v prop:selected=now == v>{name}</option> })
                    .into_iter()
                    .collect_view();
                ui! {
                    <tr>
                        <td data-label="Model" class="font-mono">{name.clone()}</td>
                        <td data-label="Sees images"><select aria-label=format!("{name} sees images") on:change=move |ev| form.mark(&image, event_target_value(&ev))>{options}</select></td>
                        <td data-label="Known from">{from}</td>
                    </tr>
                }
            })
            .collect_view()
    };
    ui! {
        <h3 class="m-0 text-sm font-semibold">"Models and images"</h3>
        <table id="option-images" class="stacked tight w-full border-collapse">
            <thead><tr><th>"Model"</th><th>"Sees images"</th><th>"Known from"</th></tr></thead>
            <tbody>{rows}</tbody>
        </table>
    }
    .into_any()
}

/// The Test of the saved profile, with one value to try where the hub knows too little.
#[component]
fn TestPart(form: Form, session: Session) -> impl IntoView {
    let tried = RwSignal::new(String::new());
    let number = RwSignal::new(String::new());
    let running = RwSignal::new(false);
    let lines = RwSignal::new(Vec::<String>::new());
    // A Test uses the saved profile, so what can be tried depends on its thinking.
    let tries = Memo::new(move |_| {
        form.profile.with(|p| {
            let off = p["options"]["thinking"] == "off";
            tries(&p["offers"][if off { "thinking_off" } else { "thinking_on" }])
        })
    });
    let test = move |_| {
        let name = form.profile.with_untracked(|p| p["name"].clone());
        let mut body = json!({"profile": name});
        if let Some((key, value)) = tried.get_untracked().split_once('=') {
            let value = match value {
                "" => typed(number.get_untracked().trim()),
                v => v.into(),
            };
            body["try"] = json!({key: value});
        }
        running.set(true);
        lines.set(vec!["Testing…".to_owned()]);
        spawn(async move {
            let answer = session.send("POST", &format!("{API}/test"), &body).await;
            let said = match answer {
                Ok(v) => result_lines(&v["results"]),
                Err(ApiError::Status(_, b)) if b["message"].is_string() => {
                    vec![text(&b["message"])]
                }
                Err(e) => vec![e.to_string()],
            };
            if let Ok(view) = session.get(API).await {
                let rows = rows_of(&view["profiles"]);
                if let Some(row) = rows.into_iter().find(|p| p["name"] == name) {
                    let _ = form.profile.try_set(row);
                }
            }
            // The dialog may be closed by now.
            let _ = lines.try_set(said);
            let _ = running.try_set(false);
        });
    };
    let choice = move || {
        let options = std::iter::once((String::new(), "Nothing".to_owned()))
            .chain(tries.get())
            .map(|(v, name)| {
                let own = v.clone();
                ui! { <option value=v prop:selected=move || tried.with(|t| *t == own)>{name}</option> }
            })
            .collect_view();
        let types = move || tried.with(|t| t.ends_with('='));
        ui! {
            <p class="m-0 callout info">"Little is documented for some models of this profile. A value that is not listed above can be chosen once a Test shows that every model accepts it."</p>
            <Field label="Try a value in the Test"><select id="option-try" on:change=move |ev| tried.set(event_target_value(&ev))>{options}</select></Field>
            <Show when=types>
                <Field label="Value to try"><input id="option-try-value" inputmode="decimal" autocomplete="off" bind:value=number/></Field>
            </Show>
        }
    };
    let result = move || {
        let lines = lines.get();
        (!lines.is_empty()).then(|| {
            let lines = lines
                .into_iter()
                .map(|l| ui! { <p class="m-0 break-words">{l}</p> })
                .collect_view();
            ui! { <div class="callout accent flex-col">{lines}</div> }
        })
    };
    ui! {
        <Show when=move || tries.with(|t| !t.is_empty())>{choice}</Show>
        <div class="flex flex-wrap gap-2 items-center">
            <button type="button" id="option-test" class="btn" disabled=move || running.get() on:click=test>"Test (costs a few tokens)"</button>
            <span class="text-xs text-muted">"Tests the saved profile: a short answer and a picture per model."</span>
        </div>
        <div id="option-result" role="status">{result}</div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_text_names_the_blocking_model() {
        let blocked = json!({"values": [], "range": null, "accepted": [],
            "help": "Not offered: the hub has not checked it for claude-opus-5-6."});
        let text = help("thinking", &blocked, "", false);
        assert!(text.contains("claude-opus-5-6"), "{text}");
        assert!(!is_offered(&blocked, "off"));
        // A saved value that no longer works is named, not dropped in silence.
        let text = help("thinking", &blocked, "off", false);
        assert!(text.starts_with("The saved value off cannot be used now."));
    }

    #[test]
    fn deepseek_help_explains_the_token_limit() {
        let offer =
            json!({"values": [], "range": [1000.0, 128_000.0], "accepted": [], "help": null});
        assert_eq!(
            help("max_output_tokens", &offer, "", true),
            "1,000 to 128,000. Claude Code cannot ask for more, although DeepSeek allows 384,000."
        );
        assert!(!help("max_output_tokens", &offer, "", false).contains("DeepSeek"));
    }

    #[test]
    fn accepted_value_says_it_may_have_no_effect() {
        let offer = json!({"values": [], "range": null, "help": "Not offered.",
            "accepted": [{"value": 0.3, "at": "2026-12-28T10:00:00Z"}]});
        assert!(is_offered(&offer, "0.3") && !is_offered(&offer, "0.4"));
        let text = help("temperature", &offer, "0.3", false);
        assert!(text.starts_with("Accepted on 2026-12-28. It may still have no effect."));
    }

    #[test]
    fn help_with_an_accepted_value_calls_only_the_others_not_offered() {
        let reason = "Not offered: the hub does not know whether it works with m.";
        let offer = json!({"values": [], "range": null, "help": reason,
            "accepted": [{"value": 0.3, "at": "2026-12-28T10:00:00Z"}]});
        let others = "Other values are not offered: the hub does not know whether it works with m.";
        for value in ["", "0.3"] {
            let text = help("temperature", &offer, value, false);
            assert!(
                text.ends_with(others) && !text.contains("Not offered"),
                "{text}"
            );
        }
        let nothing = json!({"values": [], "range": null, "accepted": [], "help": reason});
        assert_eq!(help("temperature", &nothing, "", false), reason);
    }

    /// A save replaces the profile, so what this form does not show has to be sent back.
    #[test]
    fn body_keeps_the_profile_and_sends_only_changed_marks() {
        let _owner = Owner::new_root(None);
        let marked = json!({"model": "m", "value": "no", "source": "person", "at": "1"});
        let known = json!({"model": "n", "value": "yes", "source": "table", "at": null});
        let list = |values: Value| json!({"values": values, "range": null, "accepted": []});
        let row = json!({"name": "p", "kind": "endpoint", "base_url": "gw.example", "auth": "bearer",
            "format": null, "models": {}, "default_model": "m", "images": [marked, known],
            "options": {"reasoning": "high", "temperature": 0.5},
            "offers": {"thinking_on": {"reasoning": list(json!(["high"])), "temperature": list(json!([]))}}});
        let form = Form::new(row.clone());
        let kept = json!({"name": "p", "kind": "endpoint", "base_url": "gw.example", "auth": "bearer",
            "default_model": "m", "reasoning": "high"});
        assert_eq!(form.body(), kept);
        form.mark(&marked, String::new());
        form.mark(&known, "no".to_owned());
        assert_eq!(form.body()["image_marks"], json!({"m": null, "n": "no"}));
        form.mark(&marked, "no".to_owned());
        assert_eq!(form.body()["image_marks"], json!({"n": "no"}));
        let edited = with_stored_options(json!({"name": "p"}), &row);
        assert_eq!(
            edited,
            json!({"name": "p", "reasoning": "high", "temperature": 0.5})
        );
    }
}
