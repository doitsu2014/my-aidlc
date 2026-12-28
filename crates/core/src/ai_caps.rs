//! What the hub knows about models: which profile values work and which models see images. Pure
//! rules, no I/O. A value is offered only when it works on every model of the profile; what is not
//! in the table is unknown, and only a recorded Test can then allow a value.
//!
//! A recorded Test (`ai_tests`) is `{at, results, pictures, tried}`:
//! - `pictures`: `[{model, base_url, format, value: "yes"|"no", at}]`
//! - `tried`: `[{model, base_url, format, key, value, thinking: "on"|"off", result:
//!   "accepted"|"refused", at}]`. `thinking` is the state the call had. Only temperature and top_p
//!   have it, because they depend on it; without it their result counts for neither state.

use crate::ai::{Profile, ALIASES};
use serde_json::{json, Value};

const EFFORT: &str = "https://platform.claude.com/docs/en/build-with-claude/effort";
const MODEL_CONFIG: &str = "https://code.claude.com/docs/en/model-config";
const THINKING: &str =
    "https://platform.claude.com/docs/en/build-with-claude/thinking/reference/configuration";
const VISION: &str = "https://platform.claude.com/docs/en/build-with-claude/vision";
const DEEPSEEK_THINKING: &str = "https://api-docs.deepseek.com/guides/thinking_mode/";
const DEEPSEEK_VISION: &str = "https://api-docs.deepseek.com/guides/vision/";
const DEEPSEEK_ANTHROPIC: &str = "https://api-docs.deepseek.com/guides/anthropic_api/";

pub const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// The keys this table answers for.
pub const KEYS: [&str; 5] = [
    "reasoning",
    "thinking",
    "max_output_tokens",
    "temperature",
    "top_p",
];
/// Claude Code caps an unknown model name at 128,000.
pub const OUTPUT_TOKENS: (f64, f64) = (1_000.0, 128_000.0);
pub const TEMPERATURE: (f64, f64) = (0.0, 2.0);
pub const TOP_P: (f64, f64) = (0.0, 1.0);
pub const TOP_P_THINKING: (f64, f64) = (0.95, 1.0);

const DEEPSEEK_HOST: &str = "https://api.deepseek.com";

/// Who answers the requests of a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Claude,
    /// `api.deepseek.com` in the Anthropic format.
    DeepSeek,
    /// `api.deepseek.com` in the OpenAI format: only its blind model is known.
    DeepSeekOpenAi,
    Unknown,
}

impl Provider {
    pub fn of(p: &Profile) -> Provider {
        if p.kind != "endpoint" {
            return Provider::Claude;
        }
        let rest = p
            .base_url
            .as_deref()
            .and_then(|u| u.strip_prefix(DEEPSEEK_HOST));
        let deepseek =
            rest.is_some_and(|r| r.is_empty() || r.starts_with('/') || r.starts_with(":443"));
        match (deepseek, p.is_openai()) {
            (true, false) => Provider::DeepSeek,
            (true, true) => Provider::DeepSeekOpenAi,
            (false, _) => Provider::Unknown,
        }
    }
}

/// What is known about a value on one model.
#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    Yes,
    /// Not in the table, but a Test was answered without an error at this time.
    Accepted(String),
    No,
    /// Left out on purpose until the hub's makers checked it. A Test does not change that.
    NotChecked,
    Unknown,
}

impl Known {
    pub fn works(&self) -> bool {
        matches!(self, Known::Yes | Known::Accepted(_))
    }
}

/// When temperature or top_p has an effect.
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Never,
    ThinkingOn,
    ThinkingOff,
}

/// One line of the capability table.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub name: &'static str,
    pub levels: &'static [&'static str],
    /// `false`: not offered, because the hub has not checked it.
    pub thinking_off: bool,
    temperature: When,
    top_p: When,
    pub images: bool,
    pub sources: &'static [&'static str],
}

const CLAUDE_SOURCES: &[&str] = &[EFFORT, MODEL_CONFIG, THINKING, VISION];

const fn claude(name: &'static str, levels: &'static [&'static str], thinking_off: bool) -> Row {
    Row {
        name,
        levels,
        thinking_off,
        temperature: When::Never,
        top_p: When::Never,
        images: true,
        sources: CLAUDE_SOURCES,
    }
}

static CLAUDE_CURRENT: Row = claude("current Claude models", &LEVELS, false);
static CLAUDE_OPUS_4_7: Row = claude("Opus 4.7 and 4.8", &LEVELS, true);
static CLAUDE_UNSET: Row = claude("no model set", &LEVELS, false);
static CLAUDE_4_6: Row = claude(
    "Opus 4.6 and Sonnet 4.6",
    &["low", "medium", "high", "max"],
    true,
);
static CLAUDE_OPUS_4_5: Row = claude("Opus 4.5", &["low", "medium", "high"], true);
static CLAUDE_HAIKU_4_5: Row = claude("Haiku 4.5", &[], true);
static DEEPSEEK_FLASH: Row = Row {
    name: "deepseek-flash",
    levels: &["low", "high", "max"],
    thinking_off: true,
    temperature: When::ThinkingOff,
    top_p: When::ThinkingOn,
    images: true,
    sources: &[DEEPSEEK_THINKING, DEEPSEEK_VISION, DEEPSEEK_ANTHROPIC],
};
static DEEPSEEK_PRO: Row = Row {
    name: "deepseek-v4-pro",
    levels: &["low", "high", "max"],
    thinking_off: true,
    temperature: When::ThinkingOff,
    top_p: When::ThinkingOff,
    images: false,
    sources: &[DEEPSEEK_THINKING, DEEPSEEK_ANTHROPIC],
};

/// Every row, for the page and the tests.
pub static ROWS: [&Row; 8] = [
    &CLAUDE_CURRENT,
    &CLAUDE_OPUS_4_7,
    &CLAUDE_UNSET,
    &CLAUDE_4_6,
    &CLAUDE_OPUS_4_5,
    &CLAUDE_HAIKU_4_5,
    &DEEPSEEK_FLASH,
    &DEEPSEEK_PRO,
];

/// Whether `model` stands for "Claude Code chooses" (`resolve_model` and the Test name it so).
pub fn is_unset(model: &str) -> bool {
    matches!(model, "inherit" | "default")
}

/// How a text names the model.
pub fn shown(model: &str) -> &str {
    if is_unset(model) {
        "the model Claude Code chooses"
    } else {
        model
    }
}

/// The model id without its context suffix, such as `[1m]`.
fn base(model: &str) -> &str {
    match model.strip_suffix(']').and_then(|m| m.rsplit_once('[')) {
        Some((id, _)) => id,
        None => model,
    }
}

/// `claude-opus-4-6-20260101` → `("opus", 4, 6)`.
fn claude_version(model: &str) -> Option<(&str, u32, u32)> {
    let mut parts = model.strip_prefix("claude-")?.split('-');
    let family = parts.next()?;
    // A longer number is a date.
    let mut number = || {
        let part = parts.next().filter(|p| p.len() <= 2)?;
        part.parse::<u32>().ok()
    };
    let major = number()?;
    Some((family, major, number().unwrap_or(0)))
}

fn claude_row(model: &str) -> Option<&'static Row> {
    if is_unset(model) {
        return Some(&CLAUDE_UNSET);
    }
    if ALIASES.contains(&model) {
        return Some(&CLAUDE_CURRENT);
    }
    match claude_version(model)? {
        ("opus", 4, 7 | 8) => Some(&CLAUDE_OPUS_4_7),
        ("opus" | "sonnet", 4, 6) => Some(&CLAUDE_4_6),
        ("opus", 4, 5) => Some(&CLAUDE_OPUS_4_5),
        ("haiku", 4, 5) => Some(&CLAUDE_HAIKU_4_5),
        ("fable", _, _) | ("haiku", 5, 5) => Some(&CLAUDE_CURRENT),
        ("opus", major, minor) if (major, minor) >= (4, 7) => Some(&CLAUDE_CURRENT),
        ("sonnet", major, _) if major >= 5 => Some(&CLAUDE_CURRENT),
        _ => None,
    }
}

fn deepseek_row(model: &str) -> Option<&'static Row> {
    match model {
        "deepseek-flash"
        | "deepseek-v4-flash"
        | "deepseek-v4-flash-vision-exp"
        | "sonnet"
        | "haiku" => Some(&DEEPSEEK_FLASH),
        "deepseek-v4-pro" | "opus" => Some(&DEEPSEEK_PRO),
        m if m.starts_with("claude-sonnet") || m.starts_with("claude-haiku") => {
            Some(&DEEPSEEK_FLASH)
        }
        m if m.starts_with("claude-opus") => Some(&DEEPSEEK_PRO),
        _ => None,
    }
}

/// The table's row for a resolved model; `None` when the hub knows nothing about it.
pub fn row(provider: Provider, model: &str) -> Option<&'static Row> {
    match provider {
        Provider::Claude => claude_row(base(model)),
        Provider::DeepSeek => deepseek_row(base(model)),
        Provider::DeepSeekOpenAi | Provider::Unknown => None,
    }
}

/// The recorded Tests that count for a profile: those of its address and format.
#[derive(Clone, Debug, Default)]
pub struct Tests {
    pictures: Vec<Value>,
    tried: Vec<Value>,
}

impl Tests {
    pub fn of(p: &Profile, stored: &Value) -> Tests {
        let format = |f: Option<&str>| f.unwrap_or("anthropic").to_owned();
        let rows = |key: &str| {
            let all = stored[key].as_array().into_iter().flatten();
            all.filter(|t| {
                t["base_url"].as_str() == p.base_url.as_deref()
                    && format(t["format"].as_str()) == format(p.format.as_deref())
            })
            .cloned()
            .collect()
        };
        Tests {
            pictures: rows("pictures"),
            tried: rows("tried"),
        }
    }

    /// The newest result of trying `value` in this thinking state.
    fn tried(&self, key: &str, value: &Value, model: &str, thinking: bool) -> Option<&Value> {
        self.tried
            .iter()
            .filter(|t| t["key"] == key && same_value(&t["value"], value))
            .filter(|t| !depends_on_thinking(key) || t["thinking"] == thinking_state(thinking))
            .filter(|t| same_model(t["model"].as_str(), model))
            .max_by_key(|t| t["at"].as_str().unwrap_or_default())
    }

    fn picture(&self, model: &str) -> Option<&Value> {
        self.pictures
            .iter()
            .filter(|t| same_model(t["model"].as_str(), model))
            .max_by_key(|t| t["at"].as_str().unwrap_or_default())
    }
}

/// Whether a value of `key` can work with thinking on and not with it off, or the other way round.
pub fn depends_on_thinking(key: &str) -> bool {
    matches!(key, "temperature" | "top_p")
}

/// How a recorded Test names the thinking state.
pub fn thinking_state(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// `1` and `1.0` are one value.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn same_model(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| a == b || (is_unset(a) && is_unset(b)))
}

fn within(value: &Value, (min, max): (f64, f64)) -> bool {
    value.as_f64().is_some_and(|v| (min..=max).contains(&v))
}

fn yes_or_no(yes: bool) -> Known {
    if yes {
        Known::Yes
    } else {
        Known::No
    }
}

/// Whether `value` of `key` works on `model`. `thinking` is false when the profile turns it off.
pub fn works(
    key: &str,
    value: &Value,
    provider: Provider,
    model: &str,
    thinking: bool,
    tests: &Tests,
) -> Known {
    let row = row(provider, model);
    // Checked for one row only, so no Test of another model can allow it.
    if key == "top_p" && thinking && !row.is_some_and(|r| r.top_p == When::ThinkingOn) {
        return Known::No;
    }
    let Some(row) = row else {
        return match tests.tried(key, value, model, thinking) {
            Some(t) if t["result"] == "accepted" => {
                Known::Accepted(t["at"].as_str().unwrap_or_default().to_owned())
            }
            Some(_) => Known::No,
            None => Known::Unknown,
        };
    };
    let on = |when: When| match when {
        When::Never => false,
        When::ThinkingOn => thinking,
        When::ThinkingOff => !thinking,
    };
    match key {
        "reasoning" => {
            let known = value.as_str().is_some_and(|v| row.levels.contains(&v));
            yes_or_no(thinking && known)
        }
        "thinking" if value != "off" => Known::No,
        "thinking" if row.thinking_off => Known::Yes,
        "thinking" => Known::NotChecked,
        "max_output_tokens" => yes_or_no(within(value, OUTPUT_TOKENS)),
        "temperature" => yes_or_no(on(row.temperature) && within(value, TEMPERATURE)),
        "top_p" => {
            let range = if thinking { TOP_P_THINKING } else { TOP_P };
            yes_or_no(on(row.top_p) && within(value, range))
        }
        _ => Known::Unknown,
    }
}

/// Why `key` is not offered on `model`, for the page and for a refusal.
pub fn why_not(key: &str, provider: Provider, model: &str, thinking: bool) -> String {
    let shown = shown(model);
    let Some(row) = row(provider, model) else {
        if key == "top_p" && thinking {
            return format!(
                "Not offered: with thinking on it is only known to work with deepseek-flash, not with {shown}."
            );
        }
        return format!(
            "Not offered: the hub does not know whether it works with {shown}. Test can try a value."
        );
    };
    match key {
        "reasoning" if !thinking => "Not offered: thinking is off.".to_owned(),
        "reasoning" if row.levels.is_empty() => {
            format!("Not offered: {shown} has no reasoning levels.")
        }
        "reasoning" => format!("{shown} takes only {}.", row.levels.join(", ")),
        "thinking" => format!("Not offered: the hub has not checked it for {shown}."),
        "temperature" | "top_p" if provider == Provider::Claude => {
            "Not offered: newer Claude models refuse it, and one session can use several models."
                .to_owned()
        }
        "temperature" | "top_p" => {
            let state = thinking_state(thinking);
            format!("Not offered: it has no effect on {shown} while thinking is {state}.")
        }
        _ => format!("Not offered for {shown}."),
    }
}

/// The models to check: a profile without any stands for "no model set".
fn or_unset(models: &[String]) -> Vec<&str> {
    if models.is_empty() {
        return vec!["inherit"];
    }
    models.iter().map(String::as_str).collect()
}

/// The first model on which `value` does not work.
pub fn blocking<'a>(
    key: &str,
    value: &Value,
    provider: Provider,
    models: &'a [String],
    thinking: bool,
    tests: &Tests,
) -> Option<&'a str> {
    or_unset(models)
        .into_iter()
        .find(|m| !works(key, value, provider, m, thinking, tests).works())
}

/// What the page may offer for `key`: `{values, range, accepted: [{value, at}], help, try}`. `values`
/// and `range` come from the table, `accepted` from Tests, `help` says what blocks the rest, and
/// `try: {values, range}` is what only a Test can tell.
fn offer(key: &str, p: &Profile, models: &[String], thinking: bool, tests: &Tests) -> Value {
    let provider = Provider::of(p);
    let known: Vec<Value> = match key {
        "reasoning" => LEVELS.iter().map(|l| json!(l)).collect(),
        "thinking" => vec![json!("off")],
        _ => vec![],
    };
    let range = match key {
        "max_output_tokens" => Some(OUTPUT_TOKENS),
        "temperature" => Some(TEMPERATURE),
        "top_p" if thinking => Some(TOP_P_THINKING),
        "top_p" => Some(TOP_P),
        _ => None,
    };
    let names = or_unset(models);
    let state = |v: &Value| -> Option<Option<String>> {
        let mut oldest = None;
        for m in &names {
            match works(key, v, provider, m, thinking, tests) {
                Known::Yes => {}
                Known::Accepted(at) => {
                    oldest = Some(oldest.map_or(at.clone(), |o: String| o.min(at)));
                }
                _ => return None,
            }
        }
        Some(oldest)
    };
    let mut blocker = None;
    let mut block = |v: &Value| {
        blocker = blocker.or(blocking(key, v, provider, models, thinking, tests));
    };
    let (mut values, mut accepted) = (Vec::new(), Vec::<Value>::new());
    for v in &known {
        match state(v) {
            Some(None) => values.push(v.clone()),
            Some(Some(at)) => accepted.push(json!({"value": v, "at": at})),
            None => block(v),
        }
    }
    let mut offered_range = Value::Null;
    if let Some((min, max)) = range {
        // The upper end is in every range, so it stands for the whole range.
        let end = json!(max);
        if names
            .iter()
            .all(|m| works(key, &end, provider, m, thinking, &Tests::default()) == Known::Yes)
        {
            offered_range = json!([min, max]);
        } else {
            for t in tests.tried.iter().filter(|t| t["key"] == key) {
                let v = &t["value"];
                let seen = accepted.iter().any(|a| same_value(&a["value"], v));
                if let (false, Some(Some(at))) = (seen, state(v)) {
                    accepted.push(json!({"value": v, "at": at}));
                }
            }
            let unknown = names
                .iter()
                .copied()
                .find(|m| works(key, &end, provider, m, thinking, &Tests::default()) != Known::Yes);
            blocker = blocker.or(unknown);
        }
    }
    let help = blocker.map(|m| why_not(key, provider, m, thinking));
    // Not when a model of the table refuses it: then no Test can make it work on every model.
    let open = |v: &Value| {
        let known = |m: &&str| works(key, v, provider, m, thinking, &Tests::default());
        let all: Vec<Known> = names.iter().map(known).collect();
        all.contains(&Known::Unknown) && all.iter().all(|k| k.works() || *k == Known::Unknown)
    };
    let to_try: Vec<&Value> = known.iter().filter(|v| open(v)).collect();
    let range_to_try = range.filter(|(_, max)| open(&json!(max)));
    json!({"values": values, "range": offered_range, "accepted": accepted, "help": help,
        "try": {"values": to_try, "range": range_to_try.map(|(min, max)| [min, max])}})
}

/// What the page may offer for a profile whose sessions use `models` (resolved names): per key an
/// offer, once with thinking on and once with it off.
pub fn offers(p: &Profile, models: &[String], tests: &Tests) -> Value {
    let set = |thinking: bool| -> Value {
        KEYS.iter()
            .map(|k| ((*k).to_owned(), offer(k, p, models, thinking, tests)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    json!({"thinking_on": set(true), "thinking_off": set(false)})
}

/// Whether a model sees images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sees {
    Yes,
    No,
    Unknown,
}

impl Sees {
    pub fn as_str(self) -> &'static str {
        match self {
            Sees::Yes => "yes",
            Sees::No => "no",
            Sees::Unknown => "unknown",
        }
    }

    fn parse(v: &Value) -> Option<Sees> {
        match v.as_str() {
            Some("yes") => Some(Sees::Yes),
            Some("no") => Some(Sees::No),
            _ => None,
        }
    }
}

/// The image mark of a model and where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageMark {
    pub value: Sees,
    /// `person`, `test`, `table` or `unknown`.
    pub source: &'static str,
    pub at: Option<String>,
}

impl ImageMark {
    pub fn to_json(&self) -> Value {
        json!({"value": self.value.as_str(), "source": self.source, "at": self.at})
    }
}

/// First match wins: the person's mark, the newest Test, the table.
pub fn image_mark(p: &Profile, model: &str, tests: &Tests) -> ImageMark {
    let mark = |v: &Value, source| {
        Sees::parse(&v["value"]).map(|value| ImageMark {
            value,
            source,
            at: v["at"].as_str().map(str::to_owned),
        })
    };
    let marks = p.image_marks.iter();
    let person = marks
        .filter(|(m, _)| same_model(Some(m.as_str()), model))
        .find_map(|(_, v)| mark(v, "person"));
    let provider = Provider::of(p);
    let table = || {
        let sees = match row(provider, model) {
            Some(r) => r.images,
            None if provider == Provider::DeepSeekOpenAi && base(model) == "deepseek-v4-pro" => {
                false
            }
            None => return None,
        };
        Some(ImageMark {
            value: if sees { Sees::Yes } else { Sees::No },
            source: "table",
            at: None,
        })
    };
    person
        .or_else(|| tests.picture(model).and_then(|t| mark(t, "test")))
        .or_else(table)
        .unwrap_or(ImageMark {
            value: Sees::Unknown,
            source: "unknown",
            at: None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(v: Value) -> Profile {
        Profile::from_json("p", &v)
    }

    fn deepseek() -> Profile {
        profile(json!({"kind": "endpoint", "base_url": "https://api.deepseek.com/anthropic"}))
    }

    fn known(p: &Profile, model: &str, key: &str, value: Value, thinking: bool) -> Known {
        works(
            key,
            &value,
            Provider::of(p),
            model,
            thinking,
            &Tests::default(),
        )
    }

    #[test]
    fn every_row_has_a_source() {
        for r in ROWS {
            assert!(!r.sources.is_empty(), "{}", r.name);
            assert!(r.sources.iter().all(|s| s.starts_with("https://")));
        }
    }

    #[test]
    fn table_offers_match_the_spec() {
        let claude = profile(json!({"kind": "machine"}));
        let all = &LEVELS[..];
        let no4_6 = &["low", "medium", "high", "max"][..];
        let ds = &["low", "high", "max"][..];
        // model, levels, thinking off, temperature on/off, top_p on/off, images
        type Case<'a> = (&'a str, &'a [&'a str], Known, [bool; 2], [bool; 2], Sees);
        let none = [false, false];
        let not = Known::NotChecked;
        let cases: Vec<(Profile, Vec<Case>)> = vec![
            (
                claude,
                vec![
                    ("inherit", all, not.clone(), none, none, Sees::Yes),
                    ("default", all, not.clone(), none, none, Sees::Yes),
                    ("opus", all, not.clone(), none, none, Sees::Yes),
                    ("claude-opus-5-6", all, not.clone(), none, none, Sees::Yes),
                    ("claude-fable-5-1", all, not.clone(), none, none, Sees::Yes),
                    ("claude-sonnet-5", all, not.clone(), none, none, Sees::Yes),
                    ("claude-haiku-5-5", all, not, none, none, Sees::Yes),
                    ("claude-opus-4-7", all, Known::Yes, none, none, Sees::Yes),
                    ("claude-opus-4-8", all, Known::Yes, none, none, Sees::Yes),
                    ("claude-opus-4-6", no4_6, Known::Yes, none, none, Sees::Yes),
                    (
                        "claude-sonnet-4-6",
                        no4_6,
                        Known::Yes,
                        none,
                        none,
                        Sees::Yes,
                    ),
                    (
                        "claude-opus-4-5-20251101",
                        &all[..3],
                        Known::Yes,
                        none,
                        none,
                        Sees::Yes,
                    ),
                    ("claude-haiku-4-5", &[], Known::Yes, none, none, Sees::Yes),
                    (
                        "claude-opus-4-1",
                        &[],
                        Known::Unknown,
                        none,
                        none,
                        Sees::Unknown,
                    ),
                ],
            ),
            (
                deepseek(),
                vec![
                    (
                        "deepseek-flash",
                        ds,
                        Known::Yes,
                        [false, true],
                        [true, false],
                        Sees::Yes,
                    ),
                    (
                        "deepseek-v4-pro",
                        ds,
                        Known::Yes,
                        [false, true],
                        [false, true],
                        Sees::No,
                    ),
                    ("fable", &[], Known::Unknown, none, none, Sees::Unknown),
                ],
            ),
        ];
        for (p, rows) in cases {
            for (model, levels, off, temperature, top_p, sees) in rows {
                for l in LEVELS {
                    let works = known(&p, model, "reasoning", json!(l), true).works();
                    assert_eq!(works, levels.contains(&l), "{model} {l}");
                }
                assert_eq!(
                    known(&p, model, "thinking", json!("off"), false),
                    off,
                    "{model}"
                );
                for (i, thinking) in [true, false].into_iter().enumerate() {
                    let works = |key| known(&p, model, key, json!(0.97), thinking).works();
                    assert_eq!(works("temperature"), temperature[i], "{model} {thinking}");
                    assert_eq!(works("top_p"), top_p[i], "{model} {thinking}");
                }
                let mark = image_mark(&p, model, &Tests::default());
                assert_eq!(mark.value, sees, "{model}");
            }
        }
        let tokens = |n: u32| {
            known(
                &deepseek(),
                "deepseek-flash",
                "max_output_tokens",
                json!(n),
                true,
            )
        };
        assert_eq!((tokens(128_000), tokens(128_001)), (Known::Yes, Known::No));
        assert_eq!(tokens(999), Known::No);
        let openai = profile(json!({"kind": "endpoint", "format": "openai",
            "base_url": "https://api.deepseek.com"}));
        let mark = |m| image_mark(&openai, m, &Tests::default()).value;
        assert_eq!(
            (mark("deepseek-v4-pro"), mark("deepseek-flash")),
            (Sees::No, Sees::Unknown)
        );
    }

    #[test]
    fn top_p_with_thinking_needs_flash_everywhere() {
        let p = deepseek();
        let range = |models: &[&str]| {
            let models: Vec<String> = models.iter().map(|m| (*m).to_owned()).collect();
            offers(&p, &models, &Tests::default())["thinking_on"]["top_p"]["range"].clone()
        };
        assert_eq!(range(&["deepseek-flash", "sonnet"]), json!([0.95, 1.0]));
        assert_eq!(range(&["deepseek-flash", "deepseek-v4-pro"]), Value::Null);
        assert_eq!(range(&["deepseek-flash", "other"]), Value::Null);
    }

    #[test]
    fn help_never_says_unsupported_for_thinking_off() {
        let p = profile(json!({"kind": "apikey"}));
        let o = offers(&p, &["claude-opus-5-6".to_owned()], &Tests::default());
        let help = o["thinking_on"]["thinking"]["help"].as_str().unwrap();
        assert_eq!(
            help,
            "Not offered: the hub has not checked it for claude-opus-5-6."
        );
        for r in ["inherit", "opus", "other", "claude-haiku-5-5"] {
            let text = why_not("thinking", Provider::Claude, r, true);
            assert!(!text.contains("support"), "{text}");
        }
    }

    #[test]
    fn no_model_set_is_claude_only() {
        assert!(row(Provider::Claude, "inherit").is_some());
        for provider in [Provider::DeepSeek, Provider::Unknown] {
            assert_eq!(row(provider, "inherit"), None);
            assert_eq!(row(provider, "default"), None);
        }
        let none = offers(&deepseek(), &[], &Tests::default());
        assert_eq!(none["thinking_on"]["reasoning"]["values"], json!([]));
    }

    #[test]
    fn suffix_and_aliases_find_their_row() {
        let name = |provider, m| row(provider, m).map(|r| r.name);
        for m in [
            "deepseek-flash[1m]",
            "sonnet",
            "haiku",
            "claude-sonnet-5-5[1m]",
        ] {
            assert_eq!(name(Provider::DeepSeek, m), Some("deepseek-flash"), "{m}");
        }
        assert_eq!(name(Provider::DeepSeek, "opus"), Some("deepseek-v4-pro"));
        assert_eq!(name(Provider::DeepSeek, "fable"), None);
        assert_eq!(
            name(Provider::Claude, "claude-opus-4-5[1m]"),
            Some("Opus 4.5")
        );
        for (url, provider) in [
            ("https://api.deepseek.com", Provider::DeepSeek),
            ("https://api.deepseek.com.evil.example", Provider::Unknown),
            ("https://gw.example/api.deepseek.com", Provider::Unknown),
        ] {
            let p = profile(json!({"kind": "endpoint", "base_url": url}));
            assert_eq!(Provider::of(&p), provider, "{url}");
        }
    }

    #[test]
    fn person_mark_beats_test_beats_table() {
        let mut p = deepseek();
        let picture = |value: &str, at: &str| {
            json!({"model": "deepseek-flash", "value": value, "at": at,
            "base_url": "https://api.deepseek.com/anthropic"})
        };
        let stored = json!({"pictures": [picture("no", "2"), picture("yes", "1")]});
        let mark = |p: &Profile, stored: &Value| {
            let m = image_mark(p, "deepseek-flash", &Tests::of(p, stored));
            (m.value, m.source)
        };
        assert_eq!(mark(&p, &Value::Null), (Sees::Yes, "table"));
        assert_eq!(mark(&p, &stored), (Sees::No, "test"));
        p.image_marks = json!({"deepseek-flash": {"value": "yes", "by": "a", "at": "3"}})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(mark(&p, &stored), (Sees::Yes, "person"));
        p.base_url = Some("https://other.example".into());
        assert_eq!(Tests::of(&p, &stored).pictures.len(), 0);
    }

    #[test]
    fn recorded_value_is_offered_on_an_unknown_model() {
        let p = profile(json!({"kind": "endpoint", "base_url": "https://gw.example"}));
        let tried = |key: &str, value: Value, result: &str| {
            json!({"model": "m", "key": key, "value": value,
            "result": result, "at": "1", "base_url": "https://gw.example"})
        };
        let mut temperature = tried("temperature", json!(0.3), "accepted");
        temperature["thinking"] = json!("on");
        let stored = json!({"tried": [tried("reasoning", json!("high"), "accepted"),
            tried("reasoning", json!("low"), "refused"), temperature]});
        let o = offers(&p, &["m".to_owned()], &Tests::of(&p, &stored));
        let on = &o["thinking_on"];
        assert_eq!(on["reasoning"]["values"], json!([]));
        assert_eq!(
            on["reasoning"]["accepted"],
            json!([{"value": "high", "at": "1"}])
        );
        assert_eq!(
            on["temperature"]["accepted"],
            json!([{"value": 0.3, "at": "1"}])
        );
        assert_eq!(on["temperature"]["range"], Value::Null);
    }

    /// A record from before the state was stored counts for neither.
    #[test]
    fn tried_temperature_counts_only_for_its_thinking_state() {
        let p = profile(json!({"kind": "endpoint", "base_url": "https://gw.example"}));
        let accepted = |state: Value| {
            let mut tried = json!({"model": "m", "key": "temperature", "value": 0.3,
                "result": "accepted", "at": "1", "base_url": "https://gw.example"});
            if state != Value::Null {
                tried["thinking"] = state;
            }
            let tests = Tests::of(&p, &json!({"tried": [tried]}));
            let offers = offers(&p, &["m".to_owned()], &tests);
            ["thinking_on", "thinking_off"].map(|set| {
                let accepted = offers[set]["temperature"]["accepted"].as_array();
                accepted.is_some_and(|a| !a.is_empty())
            })
        };
        assert_eq!(accepted(json!("on")), [true, false]);
        assert_eq!(accepted(json!("off")), [false, true]);
        assert_eq!(accepted(Value::Null), [false, false]);
    }

    #[test]
    fn a_test_can_try_only_what_no_known_model_refuses() {
        let gw = profile(json!({"kind": "endpoint", "base_url": "https://gw.example"}));
        let unknown = offers(&gw, &["m".to_owned()], &Tests::default());
        assert_eq!(
            unknown["thinking_on"]["reasoning"]["try"]["values"],
            json!(LEVELS)
        );
        assert_eq!(
            unknown["thinking_on"]["temperature"]["try"]["range"],
            json!([0.0, 2.0])
        );
        // N3: only `deepseek-flash` takes it while thinking is on.
        assert_eq!(unknown["thinking_on"]["top_p"]["try"]["range"], Value::Null);
        let mixed = ["deepseek-flash", "other"].map(str::to_owned);
        let mixed = offers(&deepseek(), &mixed, &Tests::default());
        assert_eq!(
            mixed["thinking_on"]["reasoning"]["try"]["values"],
            json!(["low", "high", "max"])
        );
        let known = offers(
            &deepseek(),
            &["deepseek-flash".to_owned()],
            &Tests::default(),
        );
        assert_eq!(
            known["thinking_on"]["reasoning"]["try"]["values"],
            json!([])
        );
    }
}
