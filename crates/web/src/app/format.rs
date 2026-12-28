//! Pure presentation helpers ported from the old app.js. They compile under both features and are
//! tested natively. Times are shown in the browser's local time: the client passes its UTC offset.

use serde_json::Value;

/// The six workflow stages, in order.
pub const STAGES: [&str; 6] = ["plan", "design", "build", "test", "deploy", "maintain"];

/// The tab a key press selects in a WAI-ARIA tablist of `count` tabs (R6): arrows wrap, Home and
/// End jump, any other key keeps `current`.
pub fn next_tab(current: usize, key: &str, count: usize) -> usize {
    if count == 0 {
        return current;
    }
    match key {
        "ArrowRight" | "ArrowDown" => (current + 1) % count,
        "ArrowLeft" | "ArrowUp" => (current + count - 1) % count,
        "Home" => 0,
        "End" => count - 1,
        _ => current,
    }
}

/// Milliseconds since the epoch of an RFC 3339 time (`2026-01-02T03:04:05.678Z`, `…+02:00`, or no
/// zone = UTC); `None` when it is not one.
pub fn parse_ts(ts: &str) -> Option<f64> {
    let b = ts.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let s = ts.get(from..from + len)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (y, mo, d, h, mi, s) = (
        num(0, 4)?,
        num(5, 2)?,
        num(8, 2)?,
        num(11, 2)?,
        num(14, 2)?,
        num(17, 2)?,
    );
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut i = 19;
    let mut frac: f64 = 0.0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        frac = format!("0.{}", &ts[start..i]).parse().ok()?;
    }
    let offset_min = match &ts[i..] {
        "" | "Z" | "z" => 0,
        z if z.len() == 6 && matches!(z.as_bytes()[0], b'+' | b'-') && z.as_bytes()[3] == b':' => {
            let m = num(i + 1, 2)? * 60 + num(i + 4, 2)?;
            if z.starts_with('-') {
                -m
            } else {
                m
            }
        }
        _ => return None,
    };
    let days = days_from_civil(y, mo, d);
    let secs = days * 86_400 + h * 3600 + mi * 60 + s - offset_min * 60;
    Some(secs as f64 * 1000.0 + (frac * 1000.0).round())
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day number (inverse of `days_from_civil`).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYY-MM-DD HH:MM:SS` in local time (`offset_min` east of UTC).
pub fn fmt_ms(ms: f64, offset_min: i32) -> String {
    let secs = (ms / 1000.0).floor() as i64 + i64::from(offset_min) * 60;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        t / 3600,
        t % 3600 / 60,
        t % 60
    )
}

/// `fmt_ms` of an RFC 3339 string; empty when it is not one.
pub fn fmt(ts: &str, offset_min: i32) -> String {
    parse_ts(ts)
        .map(|ms| fmt_ms(ms, offset_min))
        .unwrap_or_default()
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A time beside a chat or a message, as short as it is clear at `now`: `14:02`, `Yesterday`,
/// `22 Dec` or `22 Dec 2025`, in local time (`offset_min` east of UTC).
pub fn short_time(ms: f64, now: f64, offset_min: i32) -> String {
    let day = |ms: f64| {
        let secs = (ms / 1000.0).floor() as i64 + i64::from(offset_min) * 60;
        secs.div_euclid(86_400)
    };
    let (that, today) = (day(ms), day(now));
    if that == today {
        return fmt_ms(ms, offset_min)[11..16].to_owned();
    }
    if that == today - 1 {
        return "Yesterday".to_owned();
    }
    let ((year, month, date), (this_year, ..)) = (civil_from_days(that), civil_from_days(today));
    let month = MONTHS[month as usize - 1];
    if year == this_year {
        format!("{date} {month}")
    } else {
        format!("{date} {month} {year}")
    }
}

/// The Monitor's last-load line in local time: `Updated 15:55 · UTC+7` (`UTC+5:30`, `UTC-3:30`,
/// `UTC+0`: minutes only when not zero).
pub fn updated_label(ms: f64, offset_min: i32) -> String {
    let sign = if offset_min < 0 { '-' } else { '+' };
    let a = offset_min.unsigned_abs();
    let mm = if a.is_multiple_of(60) {
        String::new()
    } else {
        format!(":{:02}", a % 60)
    };
    format!(
        "Updated {} · UTC{sign}{}{mm}",
        &fmt_ms(ms, offset_min)[11..16],
        a / 60
    )
}

/// Rows per page of the Events table.
pub const EVENTS_PAGE_SIZE: usize = 50;

/// Rows per page of the Board's task table.
pub const TASKS_PAGE_SIZE: usize = 25;

/// The rows one page shows: `start..end` of the list, and where the page sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageWindow {
    pub start: usize,
    pub end: usize,
    /// Zero-based, clamped to the last page.
    pub page: usize,
    /// At least 1, even for an empty list.
    pub pages: usize,
}

/// The window for `page` (zero-based) of `total` rows; an out-of-range page clamps to the last one.
/// `size` must be greater than 0.
pub fn page_window(total: usize, page: usize, size: usize) -> PageWindow {
    let pages = total.div_ceil(size).max(1);
    let page = page.min(pages - 1);
    let start = page * size;
    PageWindow {
        start,
        end: (start + size).min(total),
        page,
        pages,
    }
}

/// A duration: `950 ms`, `12 s`, `3 m 4 s`, `2 h 5 m`.
pub fn dur(ms: f64) -> String {
    let ms = ms.max(0.0).round() as u64;
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} m {} s", s / 60, s % 60),
        _ => format!("{} h {} m", s / 3600, s % 3600 / 60),
    }
}

/// `12,345` (en-US grouping), rounded to a whole number.
pub fn full(n: f64) -> String {
    let v = n.round() as i64;
    let digits = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// `950`, `1.2K`, `3.4M`, `5B` (en-US compact notation, at most one decimal).
pub fn compact(n: f64) -> String {
    let a = n.abs();
    let (v, unit) = match a {
        x if x >= 1e12 => (n / 1e12, "T"),
        x if x >= 1e9 => (n / 1e9, "B"),
        x if x >= 1e6 => (n / 1e6, "M"),
        x if x >= 1e3 => (n / 1e3, "K"),
        // `+ 0.0` turns `-0` into `0`.
        _ => return format!("{}", n.round() + 0.0),
    };
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0}{unit}")
    } else {
        format!("{r:.1}{unit}")
    }
}

/// How full an agent's context is: `131K of 1M (13%)`. What is not known reads "unknown", never 0.
pub fn context_text(agent: &Value) -> String {
    match (agent["tokens"].as_f64(), agent["window"].as_f64()) {
        (None, _) => "unknown".to_owned(),
        (Some(tokens), None) => format!("{} of unknown", compact(tokens)),
        (Some(tokens), Some(window)) => {
            let percent = agent["percent"]
                .as_u64()
                .map_or_else(String::new, |p| format!(" ({p}%)"));
            format!("{} of {}{percent}", compact(tokens), compact(window))
        }
    }
}

/// What came of the last compaction request of the session; `None` when there is none.
pub fn compaction_text(request: &Value) -> Option<String> {
    let result = match request["state"].as_str()? {
        "requested" => {
            "Requested. The working agent compacts when its current step ends.".to_owned()
        }
        "done" => {
            let size = |v: &Value| v.as_f64().map_or_else(|| "unknown".to_owned(), compact);
            let agents = request["compacted"].as_array().into_iter().flatten();
            let went = agents.map(|a| {
                let name = a["name"].as_str().unwrap_or("An agent");
                let (before, after) = (size(&a["before"]), size(&a["after"]));
                format!("{name} went from {before} to {after} tokens")
            });
            format!("Done: {}.", went.collect::<Vec<_>>().join("; "))
        }
        _ => {
            let why = request["reason"].as_str().unwrap_or("Reason unknown.");
            format!("Failed: {why} The stage was not affected.")
        }
    };
    Some(match request["note"].as_str() {
        Some(note) => format!("{result} {note}"),
        None => result,
    })
}

/// Why Compact is off, when nothing else on the panel says it.
pub fn compact_off_text(live: &Value) -> Option<&str> {
    if live["reason"].is_string() || live["request"]["state"] == "requested" {
        return None;
    }
    live["compact_reason"].as_str()
}

/// The one line of the status panel about the running session: the context of the subagent that
/// works, else of the main session. `None` when no hub session runs.
pub fn context_line(live: &Value) -> Option<String> {
    if !live["reason"].is_null() {
        return None;
    }
    let agents = live["session"]["agents"].as_array()?;
    let agent = agents.get(1).or_else(|| agents.first())?;
    let name = agent["name"].as_str().unwrap_or("session");
    Some(format!("Context {} · {name}", context_text(agent)))
}

/// A revision for display: the hash part, 10 characters, or `-`.
pub fn short(rev: Option<&str>) -> String {
    match rev {
        Some(r) if !r.is_empty() => r
            .trim_start_matches("plan:")
            .trim_start_matches("fnv1a64:")
            .chars()
            .take(10)
            .collect(),
        _ => "-".to_owned(),
    }
}

/// The events table headers: `Repo` first only under "All repos" (`repo_filter` empty).
pub fn event_columns(repo_filter: &str) -> Vec<&'static str> {
    with_repo(
        repo_filter,
        &[
            "Time", "Event", "Intent", "Stage", "Agent", "Model", "Via", "Outcome", "ms",
        ],
    )
}

/// The intents table headers: `Repo` first only under "All repos".
pub fn intent_columns(repo_filter: &str) -> Vec<&'static str> {
    with_repo(
        repo_filter,
        &[
            "Intent",
            "Progress",
            "Last event",
            "Events",
            "Errors",
            "Input",
            "Output",
            "Cache read",
            "Cache write",
        ],
    )
}

/// Whether an intents row can be picked for removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Not an intent of the open hub.
    None,
    /// Not finished, so it cannot be removed.
    Open,
    Finished,
}

/// Only finished intents of the open hub can be removed. `hub_root` is the open hub's registry
/// name (`None` outside a hub), `status` the intent's status there.
pub fn pick(hub_root: Option<&str>, row_repo: &str, status: Option<&str>) -> Pick {
    match status {
        Some(s) if hub_root == Some(row_repo) => match s {
            "done" | "closed" => Pick::Finished,
            _ => Pick::Open,
        },
        _ => Pick::None,
    }
}

/// `1 intent`, `2 intents`.
pub fn intents_of(n: usize) -> String {
    format!("{n} {}", if n == 1 { "intent" } else { "intents" })
}

/// The line under the intents table while a person has removed some of them.
pub fn removed_note(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => {
            Some("1 removed intent is not listed. Tiles, charts and events still count it.".into())
        }
        n => Some(format!(
            "{n} removed intents are not listed. Tiles, charts and events still count them."
        )),
    }
}

fn with_repo(repo_filter: &str, cols: &[&'static str]) -> Vec<&'static str> {
    repo_filter
        .is_empty()
        .then_some("Repo")
        .into_iter()
        .chain(cols.iter().copied())
        .collect()
}

/// One token amount: the rise of a session's running total at one `session.usage` snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub ts: f64,
    pub session: String,
    pub v: f64,
}

/// Token amounts per snapshot: each `session.usage` snapshot with known input and output counts
/// adds its rise over the session's previous known total (never below zero).
pub fn token_deltas(events: &[Value]) -> Vec<Delta> {
    let mut by: Vec<(String, Vec<(f64, f64)>)> = Vec::new();
    for e in events {
        let (Some(session), Some(i), Some(o)) = (
            e["session_id"].as_str(),
            e["input_tokens"].as_f64(),
            e["output_tokens"].as_f64(),
        ) else {
            continue;
        };
        if e["event"] != "session.usage" || session.is_empty() {
            continue;
        }
        let t = e["ts"].as_str().and_then(parse_ts).unwrap_or(0.0);
        match by.iter_mut().find(|(s, _)| s == session) {
            Some((_, list)) => list.push((t, i + o)),
            None => by.push((session.to_owned(), vec![(t, i + o)])),
        }
    }
    let mut out = Vec::new();
    for (session, mut list) in by {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut prev = 0.0;
        for (ts, total) in list {
            out.push(Delta {
                ts,
                session: session.clone(),
                v: (total - prev).max(0.0),
            });
            prev = total;
        }
    }
    out
}

const DAY: f64 = 86_400_000.0;

/// Bucket starts from `lo` to `hi`: local hours when `hourly`, else local days.
pub fn buckets(lo: f64, hi: f64, hourly: bool, offset_min: i32) -> Vec<f64> {
    let step = if hourly { 3_600_000.0 } else { DAY };
    let off = f64::from(offset_min) * 60_000.0;
    let mut t = ((lo + off) / step).floor() * step - off;
    let mut out = Vec::new();
    while t <= hi && out.len() < 100_000 {
        out.push(t);
        t += step;
    }
    out
}

/// Index of the last bucket that starts at or before `t`; `None` when none.
pub fn slot(starts: &[f64], t: f64) -> Option<usize> {
    starts.partition_point(|s| *s <= t).checked_sub(1)
}

/// A bucket label: `HH:00` hourly, else `MM-DD` (local time).
pub fn bucket_label(t: f64, hourly: bool, offset_min: i32) -> String {
    let f = fmt_ms(t, offset_min);
    if hourly {
        format!("{}:00", &f[11..13])
    } else {
        f[5..10].to_owned()
    }
}

/// The stage position of one intent from its events, for the Monitor rail: the rail stage
/// (`closed`, `done` once maintain is approved, the current stage, or `""` with no stage event),
/// Done or Current (usage events carry no runner state, so never Waiting or Blocked) and the label
/// (`design 2/6`, `done 6/6`, `, closed`).
pub fn progress(list: &[&Value]) -> (&'static str, RailState, String) {
    let cur = list
        .iter()
        .filter_map(|e| STAGES.iter().position(|s| e["stage"] == *s))
        .max();
    let ok_at = |name: &str, stage: &str| {
        list.iter()
            .any(|e| e["event"] == name && e["outcome"] == "ok" && e["stage"] == stage)
    };
    let cur_done =
        cur.is_some_and(|c| ok_at("gate.approved", STAGES[c]) || ok_at("stage.skipped", STAGES[c]));
    let closed = list
        .iter()
        .any(|e| e["event"] == "intent.closed" && e["outcome"] == "ok");
    let stage = match cur {
        _ if closed => "closed",
        Some(c) if cur_done && c == STAGES.len() - 1 => "done",
        Some(c) => STAGES[c],
        None => "",
    };
    let state = if cur_done {
        RailState::Done
    } else {
        RailState::Current
    };
    let mut label = match cur {
        None => String::new(),
        Some(c) if cur_done && c == STAGES.len() - 1 => "done 6/6".to_owned(),
        Some(c) => format!("{} {}/6", STAGES[c], c + 1),
    };
    if closed {
        label += if label.is_empty() {
            "closed"
        } else {
            ", closed"
        };
    }
    (stage, state, label)
}

/// Where an intent stands in its current stage, as the stage rail and stepper show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailState {
    Current,
    Waiting,
    Blocked,
    Done,
}

/// The six rail segment classes (`done`, `cur`, `wait`, `blocked` or none) and the aria label
/// (`deploy 5/6, awaiting you`) for an intent at `stage`. `done` and `closed` fill every segment;
/// an unknown stage (unreadable intent) shows an empty rail with no label.
pub fn rail(stage: &str, state: RailState) -> ([&'static str; 6], String) {
    if stage == "done" || stage == "closed" {
        return (["done"; 6], format!("{stage} 6/6"));
    }
    let Some(at) = STAGES.iter().position(|s| *s == stage) else {
        return ([""; 6], String::new());
    };
    let (class, suffix) = match state {
        RailState::Current => ("cur", ""),
        RailState::Waiting => ("wait", ", awaiting you"),
        RailState::Blocked => ("blocked", ", blocked"),
        RailState::Done => ("done", ", done"),
    };
    let mut segs = [""; 6];
    segs[..at].fill("done");
    segs[at] = class;
    (segs, format!("{stage} {}/6{suffix}", at + 1))
}

/// The rail state of an intent from its current stage status and its runner state (`""` when the
/// runner does not manage it). The runner wins; without one, `ready` is the stage waiting on its
/// gate decision.
pub fn rail_state(status: &str, runner: &str) -> RailState {
    match (status, runner) {
        (_, "blocked") => RailState::Blocked,
        (_, "awaiting_approval" | "needs_input") | ("ready", "") => RailState::Waiting,
        ("approved" | "skipped", _) => RailState::Done,
        _ => RailState::Current,
    }
}

/// The label after a task card's stage rail and its text colour class: `deploy · you` when the
/// gate waits on a human, `test · blocked`, the bare stage, or `unreadable` without a stage.
pub fn rail_label(stage: &str, state: RailState) -> (String, &'static str) {
    if stage.is_empty() {
        return ("unreadable".to_owned(), "text-muted");
    }
    match state {
        RailState::Waiting => (format!("{stage} · you"), "text-warn"),
        RailState::Blocked => (format!("{stage} · blocked"), "text-err-text"),
        _ => (stage.to_owned(), "text-muted"),
    }
}

/// The CSS variable of Activity series `index`: `--color-series-other` past the `top` series,
/// the stage hue when the chart is by stage (Agent time) and `name` is a stage, else the series
/// palette. Tokens (series per session) never take stage hues.
pub fn series_var(by_stage: bool, index: usize, top: usize, name: &str) -> String {
    if index >= top {
        "--color-series-other".to_owned()
    } else if by_stage && STAGES.contains(&name) {
        format!("--color-st-{name}")
    } else {
        format!("--color-series-{}", index + 1)
    }
}

/// The `.badge` class for a runner, stage, outcome or CI state, as `design-system.html#status`
/// shows it. `ready` is the stage waiting on a gate decision, so it shares `warn` with
/// `awaiting_approval`. `pass` and `fail` are the `pr_status` CI results. `rejected` is never
/// stored (a rejection resets the stage to `pending`), so it, `pending`, `skipped` and any other
/// state get the neutral badge.
pub fn badge_class(state: &str) -> &'static str {
    match state {
        "queued" => "badge info",
        "running" => "badge info live",
        "awaiting_approval" | "needs_input" | "ready" | "paused" => "badge warn",
        "blocked" | "error" | "fail" => "badge err",
        "approved" | "done" | "ok" | "pass" => "badge ok",
        _ => "badge",
    }
}

/// Why an item is in the Needs-you inbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The session asked questions (`needs_input`).
    Input,
    Awaiting,
    Blocked,
    ReadyToClose,
}

/// One Needs-you item. `id`/`title`/`stage` are the intent's, except for `ReadyToClose`, where
/// they are the task's (no stage) and `intents` is the task's intent count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeedItem {
    pub need: Need,
    pub id: String,
    pub title: String,
    pub stage: String,
    pub task_id: String,
    pub task_title: String,
    pub intents: usize,
    /// The runner's reason (why it is blocked or waits); empty when there is none.
    pub reason: String,
    /// The plain-language explanation of a blocked run (`runner_block`); `None` otherwise.
    pub notice: Option<BlockNotice>,
    /// The intent's situation; `None` for a task, or when the kind is unknown.
    pub situation: Option<&'static Situation>,
}

/// Needs-you items the strip shows before "+n more".
pub const STRIP_MAX: usize = 3;

/// Task types as `(value, label, badge class)`, in the New task control's order. Tasks made
/// before types existed have no `type` and show no chip.
pub const TASK_TYPES: [(&str, &str, &str); 3] = [
    ("feature", "Feature", "badge plain accent"),
    ("story", "Story", "badge plain info"),
    ("bug", "Bug", "badge plain err"),
];

/// The `(label, badge class)` of a task's type chip; `None` when it is untyped or unknown.
pub fn type_chip(task: &Value) -> Option<(&'static str, &'static str)> {
    TASK_TYPES
        .iter()
        .find(|(value, ..)| task["type"] == *value)
        .map(|&(_, label, class)| (label, class))
}

/// Whether the Board's type filter shows `task`: `""` (All) shows every task, untyped ones
/// included; a type shows only the tasks of that type.
pub fn type_matches(task: &Value, filter: &str) -> bool {
    filter.is_empty() || task["type"] == filter
}

/// The Board's task filters. An empty value shows every task.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskFilter {
    pub text: String,
    pub status: String,
    /// A `TASK_TYPES` value; the columns use it too.
    pub kind: String,
    /// A repo name.
    pub hint: String,
}

impl TaskFilter {
    pub fn is_empty(&self) -> bool {
        let TaskFilter {
            text,
            status,
            kind,
            hint,
        } = self;
        [text.trim(), status, kind, hint]
            .iter()
            .all(|v| v.is_empty())
    }
}

/// Whether `task` passes every filter. The text is looked for in its id, title and description.
pub fn task_matches(task: &Value, filter: &TaskFilter) -> bool {
    let wanted = filter.text.trim().to_lowercase();
    let has_text = ["id", "title", "description"]
        .iter()
        .filter_map(|k| task[*k].as_str())
        .any(|v| v.to_lowercase().contains(&wanted));
    let has_hint = || rows(&task["repo_hints"]).any(|h| *h == *filter.hint);
    (wanted.is_empty() || has_text)
        && (filter.status.is_empty() || task["status"] == *filter.status)
        && type_matches(task, &filter.kind)
        && (filter.hint.is_empty() || has_hint())
}

/// The tasks of a `/api/tasks` list that pass `filter`, newest first.
pub fn newest_first(tasks: &Value, filter: &TaskFilter) -> Vec<Value> {
    let mut out: Vec<Value> = rows(tasks)
        .filter(|t| task_matches(t, filter))
        .cloned()
        .collect();
    out.reverse();
    out
}

/// The repo hints of all tasks, each once, by name.
pub fn hint_options(tasks: &Value) -> Vec<String> {
    let names = rows(tasks).flat_map(|t| rows(&t["repo_hints"]));
    let names: std::collections::BTreeSet<&str> = names.filter_map(Value::as_str).collect();
    names.into_iter().map(str::to_owned).collect()
}

/// The Needs-you inbox of a `/api/tasks` list: intents with questions, then intents awaiting
/// approval, then blocked intents, then tasks ready to close; each group in list order (task, then the task's intent order).
pub fn needs_you(tasks: &Value) -> Vec<NeedItem> {
    let tasks = tasks.as_array().map(Vec::as_slice).unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let rows_with = |runner: &str, need: Need| {
        tasks
            .iter()
            .flat_map(|t| {
                t["intents_detail"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(move |r| r["runner"] == runner)
                    .map(move |r| NeedItem {
                        need,
                        id: text(&r["id"]),
                        title: text(&r["title"]),
                        stage: text(&r["stage"]),
                        task_id: text(&t["id"]),
                        task_title: text(&t["title"]),
                        intents: 0,
                        reason: text(&r["runner_reason"]),
                        notice: block_notice(&r["runner_block"], &text(&r["runner_reason"])),
                        situation: situation(r),
                    })
            })
            .collect::<Vec<_>>()
    };
    let ready = tasks
        .iter()
        .filter(|t| t["suggest_done"] == true)
        .map(|t| NeedItem {
            need: Need::ReadyToClose,
            id: text(&t["id"]),
            title: text(&t["title"]),
            stage: String::new(),
            task_id: text(&t["id"]),
            task_title: text(&t["title"]),
            intents: t["intents"].as_array().map_or(0, Vec::len),
            reason: String::new(),
            notice: None,
            situation: None,
        });
    let mut items = rows_with("needs_input", Need::Input);
    items.extend(rows_with("awaiting_approval", Need::Awaiting));
    items.extend(rows_with("blocked", Need::Blocked));
    items.extend(ready);
    items
}

/// One suggested way out of a block; `href` links a page that helps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextStep {
    pub label: String,
    pub href: Option<&'static str>,
}

/// Why a run is blocked, in plain language (spec R6): a headline, the facts behind it and at
/// least one next step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockNotice {
    pub headline: String,
    pub facts: Vec<String>,
    pub next_steps: Vec<NextStep>,
}

/// `1 time`, `2 times`.
fn counted(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `build` → `Build`.
pub fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn step(label: impl Into<String>, href: Option<&'static str>) -> NextStep {
    NextStep {
        label: label.into(),
        href,
    }
}

/// The plain-language notice for the runner's `block` info (`runner::block_info`) and its raw
/// `reason`; `None` without block info.
pub fn block_notice(block: &Value, reason: &str) -> Option<BlockNotice> {
    let kind = block["kind"].as_str()?;
    let stage = block["stage"].as_str().unwrap_or("");
    let stage_name = capitalised(stage);
    let num = |k: &str| block[k].as_u64().unwrap_or(0);
    let log = block["log"].as_str().filter(|l| !l.is_empty());
    let read_log = |what: &str| log.map(|l| step(format!("{what} ({l})"), None));
    let retry = || step("Retry runs the stage again", None);
    let mut facts = vec![match (num("count"), block["last_at"].as_str()) {
        (n, Some(at)) if n > 0 => format!(
            "Blocked {} at {stage}, last {}",
            counted(n, "time", "times"),
            super::client::local(at)
        ),
        _ => format!(
            "Retried {}; {} started at this stage",
            counted(num("retries"), "time", "times"),
            counted(num("spawns"), "session", "sessions")
        ),
    }];
    let mut next_steps = Vec::new();
    let repo = block["repo"].as_str().unwrap_or("a repo");
    let message = block["message"].as_str().unwrap_or(reason);
    let refused = |what: &str| {
        format!("GitHub refused the push of {repo}: the {what} has no workflow permission. The intent is still open and nothing was lost.")
    };
    let headline = match kind {
        "push_workflow_login" => {
            next_steps.push(step(
                "Sign in again in Settings → GitHub, or run gh auth refresh -h github.com -s workflow",
                Some("/settings#github"),
            ));
            next_steps.push(step(
                "Still refused? Git may use another sign-in: run gh auth setup-git",
                None,
            ));
            next_steps.push(step("Press Retry push", None));
            refused("login")
        }
        "push_workflow_token" => {
            next_steps.push(step(
                "Fine-grained token: give it Workflows: Read and write, with Contents and Pull requests",
                None,
            ));
            next_steps.push(step("Classic token: give it the workflow scope", None));
            next_steps.push(step(
                "Save a new token in Settings → GitHub",
                Some("/settings#github"),
            ));
            next_steps.push(step("Press Retry push", None));
            refused("saved token")
        }
        "push_failed" => {
            next_steps.push(step("Fix what git says, then press Retry push", None));
            format!("The push of {repo} failed: {message}. No PR was opened.")
        }
        "commit_failed" => {
            next_steps.extend(read_log("Read the last session log below"));
            next_steps.push(retry());
            format!("{stage_name} is not complete: its changes could not be committed. Reason: {message}")
        }
        "stage_timeout" => {
            let timeout = block["timeout"].as_str().unwrap_or("");
            let accepts = num("plan_accepts");
            if accepts >= 2 {
                facts.push(format!(
                    "The Build plan was accepted {accepts} times: each session started again from plan review."
                ));
            }
            next_steps.push(step(
                format!("Raise stage_timeout in Settings → Workflow (now {timeout})"),
                Some("/settings#workflow"),
            ));
            next_steps.extend(read_log("Read the last session log below"));
            next_steps.push(retry());
            format!("{stage_name} ran past the {timeout} limit and was stopped.")
        }
        "session_exit" => {
            next_steps.push(step(
                "Read its last message below, then reply or retry",
                None,
            ));
            next_steps.extend(read_log("The session log"));
            format!("The {stage_name} session ended without a report or a question.")
        }
        "repos_change" => {
            next_steps.push(step(
                "Go back to Design: it reads your reason and chooses the repos again",
                None,
            ));
            "Build needs other repos than Design chose.".to_owned()
        }
        "stopped" | "restarted" => {
            next_steps.push(retry());
            format!("The hub stopped while {stage_name} was running.")
        }
        _ => {
            next_steps.extend(read_log("Read the last session log below"));
            next_steps.push(retry());
            if reason.trim().is_empty() {
                format!("The runner blocked the {stage_name} stage.")
            } else {
                reason.to_owned()
            }
        }
    };
    Some(BlockNotice {
        headline,
        facts,
        next_steps,
    })
}

// ---- Situations (spec D5; the server decides the kind) ----

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// A tab of the intent page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentTab {
    Report,
    Changes,
    Repos,
    Log,
    History,
    Telemetry,
}

/// A form of the status panel. Each keeps its own draft, so a hidden text is never sent by
/// another button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A note with a clean approval.
    Note,
    /// The reason to approve over the risks.
    Override,
    Reject,
    Back,
    /// Back to Build, with the CI failure as the reason.
    BackCi,
    /// A reply to a session that stopped.
    Reply,
    /// The answers to a session's questions, with a note.
    Answer,
}

impl Form {
    pub const ALL: [Form; 7] = [
        Form::Note,
        Form::Override,
        Form::Reject,
        Form::Back,
        Form::BackCi,
        Form::Reply,
        Form::Answer,
    ];

    /// Its text belongs to a decision about the revision the page shows.
    pub fn decides(self) -> bool {
        !matches!(self, Form::Reply | Form::Answer)
    }
}

/// What a button of the status panel does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Posts to this route of the intent.
    Post(&'static str),
    OpenExtensions,
    /// Opens the Commit, PR or close dialog; `OpenPr` also presses its Open draft PR.
    OpenWip,
    OpenPr,
    CopyCommand,
    FollowUp,
    /// Approves at once, or opens the reason form when there is a risk (`press`).
    Approve,
    SendAnswers,
    Open(Form),
}

/// How one kind reads on the board, which action leads its page and which tab is open.
#[derive(Debug, PartialEq, Eq)]
pub struct Situation {
    pub kind: &'static str,
    /// The board label; capitalised it is the panel's heading.
    pub board: &'static str,
    /// `err`, `warn`, `info`, `ok` or none: the badge and panel colour class.
    pub tone: &'static str,
    /// `None` when there is nothing to do: the open tab already shows what matters.
    pub primary: Option<(Act, &'static str)>,
    pub tab: IntentTab,
}

const fn sit(
    kind: &'static str,
    board: &'static str,
    tone: &'static str,
    primary: Option<(Act, &'static str)>,
    tab: IntentTab,
) -> Situation {
    Situation {
        kind,
        board,
        tone,
        primary,
        tab,
    }
}

const RETRY: Option<(Act, &str)> = Some((Act::Post("retry"), "Retry"));
const RETRY_PUSH: Option<(Act, &str)> = Some((Act::Post("retry"), "Retry push"));
const RELOAD_CI: Option<(Act, &str)> = Some((Act::Post("ci"), "Reload CI"));

/// Every kind of `situation::Kind`, in its order.
#[rustfmt::skip]
pub const SITUATIONS: [Situation; 27] = [
    sit("closed_no_pr", "closed · not shipped", "err", None, IntentTab::Changes),
    sit("closed", "closed", "", None, IntentTab::Report),
    sit("ci_failed_after_merge", "CI failed after merge", "err", Some((Act::FollowUp, "Start follow-up intent")), IntentTab::Report),
    sit("finished_no_pr", "done · no PR", "warn", None, IntentTab::Changes),
    sit("finished", "done", "ok", None, IntentTab::Report),
    sit("extensions_invalid", "blocked · extensions", "err", Some((Act::OpenExtensions, "Open Extensions")), IntentTab::Report),
    sit("running", "running", "info", None, IntentTab::Log),
    sit("waiting_answers", "needs answers", "warn", Some((Act::SendAnswers, "Send answers and continue")), IntentTab::Report),
    sit("push_refused_workflow", "push refused", "err", RETRY_PUSH, IntentTab::Report),
    sit("push_failed", "push failed", "err", RETRY_PUSH, IntentTab::Report),
    sit("commit_failed", "commit failed", "err", RETRY, IntentTab::Report),
    sit("repos_change", "needs go back", "err", Some((Act::Open(Form::Back), "Go back to Design…")), IntentTab::Report),
    sit("timed_out", "blocked · timeout", "err", RETRY, IntentTab::Log),
    sit("interrupted", "blocked · stopped", "err", RETRY, IntentTab::Log),
    sit("session_ended", "blocked", "err", RETRY, IntentTab::Log),
    sit("blocked", "blocked", "err", RETRY, IntentTab::Log),
    sit("paused", "paused", "warn", Some((Act::Post("resume"), "Resume")), IntentTab::Log),
    sit("sent_back", "sent back", "warn", None, IntentTab::Report),
    sit("queued", "queued", "info", None, IntentTab::Log),
    sit("ci_failed", "CI failed", "err", Some((Act::Open(Form::BackCi), "Back to Build with the CI failure…")), IntentTab::Report),
    sit("ci_pending", "CI running", "info", RELOAD_CI, IntentTab::Report),
    sit("ci_unknown", "CI unknown", "warn", RELOAD_CI, IntentTab::Report),
    sit("no_pr", "no PR", "warn", Some((Act::OpenPr, "Open draft PR")), IntentTab::Report),
    sit("decide_in_terminal", "needs you", "warn", Some((Act::CopyCommand, "Copy command")), IntentTab::Report),
    sit("waiting_approval", "needs approval", "warn", Some((Act::Approve, "Approve")), IntentTab::Report),
    sit("in_review", "in review", "info", None, IntentTab::Report),
    sit("not_started", "not started", "", Some((Act::Post("run"), "Run")), IntentTab::Report),
];

/// The situation the server put on an intent or a board row; `None` for a kind this page does not
/// know, and for a server that sends none.
pub fn situation(v: &Value) -> Option<&'static Situation> {
    let kind = v["situation"]["kind"].as_str()?;
    SITUATIONS.iter().find(|s| s.kind == kind)
}

/// The intent ended: no stage runs any more.
pub fn finished(intent: &Value) -> bool {
    matches!(intent["stage"].as_str(), Some("done" | "closed"))
}

/// `deploy · CI failed` on a board row; a finished intent shows only the label.
pub fn board_label(stage: &str, s: &Situation) -> String {
    if matches!(stage, "done" | "closed") {
        s.board.to_owned()
    } else {
        format!("{stage} · {}", s.board)
    }
}

/// `api, web have no pull request`, for the repos with commits and none.
fn without_pr(repos: &Value) -> String {
    let has = if rows(repos).filter(no_pr).count() == 1 {
        "has"
    } else {
        "have"
    };
    format!("{} {has} no pull request", named(rows(repos).filter(no_pr)))
}

/// `api #12, web`: the names of `repos`, with the PR number when there is one.
fn named<'a>(repos: impl Iterator<Item = &'a Value>) -> String {
    let name = |r: &Value| {
        let name = r["name"].as_str().unwrap_or_default();
        match r["pr"]["number"].as_u64() {
            Some(n) => format!("{name} #{n}"),
            None => name.to_owned(),
        }
    };
    repos.map(name).collect::<Vec<_>>().join(", ")
}

/// The branch has commits the default branch does not have; a repo git could not read may have.
fn has_work(r: &Value) -> bool {
    r["ahead"].as_u64().is_some_and(|n| n > 0) || r["git_error"].is_string()
}

fn pr_unknown(r: &Value) -> bool {
    !r["pr_error"].is_null()
}

fn no_pr(r: &&Value) -> bool {
    has_work(r) && !pr_unknown(r) && r["pr"].is_null()
}

/// `Pull request status unknown for api`, for a repo with commits GitHub could not be asked about.
fn unknown_prs(repos: &Value) -> Option<String> {
    let names = named(rows(repos).filter(|r| has_work(r) && pr_unknown(r)));
    (!names.is_empty()).then(|| format!("Pull request status unknown for {names}."))
}

/// What closing now would leave behind, for the Close question; empty when everything is shipped.
pub fn close_warning(repos: &Value) -> String {
    let mut out = Vec::new();
    let none = named(rows(repos).filter(no_pr));
    if !none.is_empty() {
        out.push(format!("No pull request exists for {none}."));
    }
    out.extend(unknown_prs(repos));
    let unpushed: u64 = rows(repos).filter_map(|r| r["unpushed"].as_u64()).sum();
    if unpushed > 0 {
        out.push(match unpushed {
            1 => "1 commit is not pushed.".to_owned(),
            n => format!("{n} commits are not pushed."),
        });
    }
    let unread = named(rows(repos).filter(|r| !r["git_error"].is_null()));
    if !unread.is_empty() {
        out.push(format!("Git could not read {unread}."));
    }
    out.join(" ")
}

/// `api: 2 uncommitted files`, for the warning on the decision card.
pub fn uncommitted_repos(repos: &Value) -> Option<String> {
    let list: Vec<String> = rows(repos)
        .filter_map(|r| {
            let n = r["uncommitted"].as_u64().filter(|n| *n > 0)?;
            let files = counted(n, "uncommitted file", "uncommitted files");
            Some(format!(
                "{}: {files}",
                r["name"].as_str().unwrap_or_default()
            ))
        })
        .collect();
    (!list.is_empty()).then(|| list.join(", "))
}

/// The newest return of the current stage: the entry whose note the next session reads.
pub fn sent_back_entry(intent: &Value) -> Option<&Value> {
    intent["history"].as_array()?.iter().rev().find(|e| {
        e["stage"] == intent["stage"] && matches!(e["action"].as_str(), Some("back" | "reject"))
    })
}

/// The oldest time the CI rows were read, in local time.
pub fn checked_at(repos: &Value) -> Option<String> {
    rows(repos)
        .filter_map(|r| r["checked_at"].as_str())
        .min()
        .map(super::client::local)
}

/// Why a follow-up intent is offered.
pub const FOLLOW_UP_WHY: &str = "The default branch may be broken. A follow-up intent in the same task gets the CI failure as input for Plan.";

/// `Merged while CI fails: api #12 (test (ubuntu))`.
pub fn merged_failing_text(repos: &Value, checks: &[Check]) -> String {
    let broken = merged_failing(repos);
    let prs = named(broken.iter());
    match check_names(checks, broken.len() > 1) {
        names if names.is_empty() => format!("Merged while CI fails: {prs}"),
        names => format!("Merged while CI fails: {prs} ({names})"),
    }
}

/// What happened, in one or two sentences: the text of the status panel.
pub fn happened(intent: &Value) -> String {
    let repos = &intent["repos"];
    let runner = &intent["runner"];
    let str_of = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let stage = capitalised(intent["stage"].as_str().unwrap_or_default());
    let kind = intent["situation"]["kind"].as_str().unwrap_or_default();
    if let Some(n) = block_notice(&runner["block"], &str_of(&runner["reason"])) {
        if situation(intent).is_none_or(|s| s.tone == "err") && kind != "extensions_invalid" {
            return n.headline;
        }
    }
    let unknown = unknown_prs(repos).map_or(String::new(), |t| format!(" {t}"));
    let free = if runner["state"] == "queued" {
        " Waiting for a free slot."
    } else {
        ""
    };
    match kind {
        "closed" | "closed_no_pr" => {
            let closed = &intent["closed"];
            let by = closed["by"].as_str().unwrap_or("a person");
            let at = capitalised(closed["at_stage"].as_str().unwrap_or_default());
            let how = if kind == "closed" {
                format!("Closed at {at} by {by}.")
            } else {
                let left: Vec<&str> = rows(&closed["unpushed"])
                    .filter_map(Value::as_str)
                    .collect();
                let none = named(rows(repos).filter(no_pr));
                if left.is_empty() {
                    format!("Closed without shipping {none}: no pull request.")
                } else {
                    format!(
                        "Closed without shipping {}: commits not pushed.",
                        left.join(", ")
                    )
                }
            };
            format!("{how}{unknown} Reason: {}", str_of(&closed["reason"]))
        }
        "ci_failed_after_merge" => format!(
            "{}. {FOLLOW_UP_WHY}",
            merged_failing_text(repos, &named_checks(intent))
        ),
        "finished_no_pr" => format!("Finished, but {}.{unknown}", without_pr(repos)),
        "finished" => format!("All stages are complete.{unknown}"),
        "extensions_invalid" => format!(
            "The extension files conflict, so no stage can start. {}",
            str_of(&intent["extension_error"])
        ),
        "running" => {
            let long = runner["elapsed_ms"]
                .as_f64()
                .map_or(String::new(), |ms| format!(" for {}", dur(ms)));
            format!("{stage} has been running{long}. Nothing for you to do.")
        }
        "waiting_answers" => format!("The {stage} session needs your answers."),
        "paused" => {
            let reason = str_of(&runner["reason"]);
            match reason.strip_prefix("paused by a person at ") {
                Some(at) => format!("Paused by a person at {}.", super::client::local(at)),
                None => "Paused by a person.".to_owned(),
            }
        }
        "sent_back" => {
            let by = match sent_back_entry(intent).map(|e| &e["via"]) {
                Some(v) if v == "runner" => "the hub after failed CI",
                Some(v) if v == "agent-review" => "the loop's reviewer",
                _ => "a person",
            };
            format!("Sent back to {stage} by {by}.{free}")
        }
        "queued" => format!("{stage} waits for a free slot."),
        "ci_failed" => {
            let failing: Vec<&Value> = rows(repos).filter(|r| r["ci"] == "fail").collect();
            let checks = check_names(&named_checks(intent), failing.len() > 1);
            format!("CI failed on {}: {checks}.", named(failing.into_iter()))
        }
        "ci_pending" => format!(
            "Waiting for CI: {}.",
            check_names(&named_checks(intent), true)
        ),
        "ci_unknown" => {
            let why = rows(repos).find_map(|r| r["pr_error"].as_str());
            format!("GitHub could not be read: {}.", why.unwrap_or("no answer"))
        }
        "no_pr" => format!("{stage} is ready, but {}.", without_pr(repos)),
        "decide_in_terminal" => {
            format!("{stage} waits for a decision that this hub allows only in a terminal.")
        }
        "waiting_approval" => {
            let ci = if deploy_waits(intent) && ci_rollup(repos) == "pass" {
                " CI passed on every PR."
            } else {
                ""
            };
            format!("{stage} is ready for your decision.{ci}")
        }
        "in_review" => format!("The loop's reviewer checks {stage}."),
        "not_started" => format!("{stage} has not started."),
        _ => {
            let status = rows(&intent["stages"])
                .find(|r| r["stage"] == intent["stage"])
                .map(|r| str_of(&r["status"]))
                .unwrap_or_default();
            format!("Stage {}, status {status}.", str_of(&intent["stage"]))
        }
    }
}

// ---- Task description limit (`task::DESCRIPTION_MAX` on the server) ----

pub const DESCRIPTION_MAX: usize = 65_536;

/// The server's refusal of a longer description, shown before anything is sent.
pub fn description_error(text: &str) -> Option<String> {
    (text.len() > DESCRIPTION_MAX).then(|| {
        format!(
            "the description is {} bytes; the limit is 65,536 bytes (64 KiB)",
            full(text.len() as f64)
        )
    })
}

/// `50,000 of 65,536 bytes`, from three quarters of the limit.
pub fn description_count(text: &str) -> Option<String> {
    (text.len() * 4 >= DESCRIPTION_MAX * 3)
        .then(|| format!("{} of 65,536 bytes", full(text.len() as f64)))
}

/// The current stage row of an intent (`/api/intents/<id>`) when it waits on a human gate
/// decision: the runner is not running it, its status is `ready`, and its policy is `human` or
/// the runner handed it to a person because the loop's review made no decision.
pub fn decision_row(intent: &Value) -> Option<Value> {
    if intent["runner"]["state"] == "running" {
        return None;
    }
    let escalated = intent["runner"]["state"] == "awaiting_approval"
        && intent["runner"]["reason"] == NO_DECISION;
    intent["stages"]
        .as_array()?
        .iter()
        .find(|r| r["stage"] == intent["stage"])
        .filter(|r| r["status"] == "ready" && (r["policy"] == "human" || escalated))
        .cloned()
}

/// The runner's reason when the loop's review made no decision (`runner::NO_DECISION`).
pub const NO_DECISION: &str = "the delegated review made no decision; approve or reject it here";

/// The intent's questions still waiting for answers (`ask.questions` without `answered_at`).
pub fn pending_questions(intent: &Value) -> Option<Value> {
    let q = &intent["ask"]["questions"];
    (q.is_object() && q["answered_at"].is_null()).then(|| q.clone())
}

/// The `/answer` body from each question's `(id, choices, text)` and a note. Every question needs
/// a choice or text.
pub fn answer_body(
    picks: &[(String, Vec<String>, String)],
    note: &str,
) -> Result<Value, &'static str> {
    let mut answers = serde_json::Map::new();
    for (id, choices, text) in picks {
        let text = text.trim();
        if choices.is_empty() && text.is_empty() {
            return Err("Answer every question first.");
        }
        answers.insert(
            id.clone(),
            serde_json::json!({"choices": choices, "text": text}),
        );
    }
    let note = note.trim();
    if answers.is_empty() && note.is_empty() {
        return Err("Write a reply first.");
    }
    let mut body = serde_json::json!({"answers": answers});
    if !note.is_empty() {
        body["note"] = serde_json::json!(note);
    }
    Ok(body)
}

/// A file size as "26 MB" or "20.1 MB".
pub fn megabytes(bytes: u64) -> String {
    let n = format!("{:.1}", bytes as f64 / (1024.0 * 1024.0));
    format!("{} MB", n.strip_suffix(".0").unwrap_or(&n))
}

/// The row of each stage in order (null when the server sent none), whether its card opens a
/// report, and the index of the card to open: the current stage's, else the last with a report.
/// A stage opens once it has a result, an artifact from before a return, images or mockups.
pub fn stage_cards(intent: &Value) -> (Vec<(Value, bool)>, Option<usize>) {
    let cards: Vec<(Value, bool)> = STAGES
        .iter()
        .map(|name| {
            let row = rows(&intent["stages"]).find(|r| r["stage"] == *name);
            let row = row.cloned().unwrap_or(Value::Null);
            let status = row["status"].as_str().unwrap_or("pending");
            let artifact = row["artifact"].as_str().unwrap_or_default();
            let left = |count: &Value| count.as_u64().unwrap_or(0) > 0;
            let images = &row["proof"]["images"];
            let open = status != "pending"
                || !matches!(artifact, "" | "-")
                || left(&row["proof"]["mockups"])
                || ["current", "older", "too_large"]
                    .iter()
                    .any(|k| left(&images[*k]));
            (row, open)
        })
        .collect();
    let at = cards
        .iter()
        .position(|(r, open)| *open && r["stage"] == intent["stage"])
        .or_else(|| cards.iter().rposition(|(_, open)| *open));
    (cards, at)
}

/// A human gate decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Reject,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::Reject => "reject",
        }
    }
}

pub const REASON_REQUIRED: &str = "A reason is required to reject.";

/// The `POST /api/intents/<id>/gate` body. The reason is trimmed, `null` when empty, and required
/// to reject.
pub fn gate_body(
    stage: &str,
    decision: Decision,
    revision: Option<&str>,
    reason: &str,
) -> Result<Value, &'static str> {
    let reason = reason.trim();
    if decision == Decision::Reject && reason.is_empty() {
        return Err(REASON_REQUIRED);
    }
    Ok(serde_json::json!({
        "stage": stage,
        "decision": decision.as_str(),
        "revision": revision,
        "reason": (!reason.is_empty()).then_some(reason),
    }))
}

pub const REASON_REQUIRED_BACK: &str = "A reason is required to go back.";
pub const REASON_REQUIRED_OVERRIDE: &str =
    "A reason is required to approve over the risks shown above.";

/// The approve body when approving overrides `risks` (CI failing or pending, a `not-ready`
/// release decision): a reason is then required, as the server requires it too.
pub fn approve_body(
    stage: &str,
    revision: Option<&str>,
    reason: &str,
    risks: &[&str],
) -> Result<Value, &'static str> {
    if !risks.is_empty() && reason.trim().is_empty() {
        return Err(REASON_REQUIRED_OVERRIDE);
    }
    gate_body(stage, Decision::Approve, revision, reason)
}

/// The `POST /api/intents/<id>/gate` body that goes back from `stage` to the earlier `to`.
pub fn back_body(
    stage: &str,
    revision: Option<&str>,
    to: &str,
    reason: &str,
) -> Result<Value, &'static str> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(REASON_REQUIRED_BACK);
    }
    Ok(serde_json::json!({
        "stage": stage, "decision": "back", "revision": revision, "to": to, "reason": reason,
    }))
}

/// The stages before `stage`, latest first: where a gate can send the intent back to.
pub fn earlier_stages(stage: &str) -> Vec<&'static str> {
    let at = STAGES.iter().position(|s| *s == stage).unwrap_or(0);
    STAGES[..at].iter().rev().copied().collect()
}

/// The CI of an intent's repos: `fail` when any fails, else `pending`, else `pass`, else `none`
/// (repos without a PR or CI do not count), as `pr_status::rollup` on the server.
pub fn ci_rollup(repos: &Value) -> &'static str {
    let states: Vec<&str> = repos
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["ci"].as_str())
        .collect();
    ["fail", "pending", "pass"]
        .into_iter()
        .find(|s| states.contains(s))
        .unwrap_or("none")
}

/// What approving a deploy overrides, as `pr_status::deploy_risks` on the server.
pub fn deploy_risks(intent: &Value) -> Vec<&'static str> {
    let mut risks = Vec::new();
    let work: Vec<&Value> = rows(&intent["repos"]).filter(|r| has_work(r)).collect();
    if work.iter().any(|r| r["unpushed"] != 0) {
        risks.push("commits not pushed");
    }
    if work.iter().any(|r| pr_unknown(r)) {
        risks.push("pull request status unknown");
    }
    if work.iter().any(no_pr) {
        risks.push("no pull request");
    }
    match ci_rollup(&intent["repos"]) {
        "fail" => risks.push("CI failing"),
        "pending" => risks.push("CI pending"),
        _ => {}
    }
    if intent["release_decision"] == "not-ready" {
        risks.push("release decision not-ready");
    }
    risks
}

// ---- Decisions (the only place that says what a button or a key may send) ----

pub const NO_REVISION: &str = "No reported revision yet.";
const NOT_REVIEWED: &str = "The artifact changed. Review the new revision first.";
const BUSY: &str = "The last request is still being sent.";

/// Whether a decision may be sent about what the page shows. `after_load`, a refused revision and
/// the two review buttons are all that change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Current,
    /// The hub refused the revision, or the report could not be loaded.
    Locked,
    /// A new revision arrived while the person had a form open or a draft.
    Changed,
}

/// What one finished load of the page means for `Review`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    /// The person pressed "Reload to review".
    pub asked: bool,
    pub stage_changed: bool,
    /// `bound_revision` differs from the one shown before.
    pub revision_changed: bool,
    /// A decision form is open, or a decision draft has text.
    pub work_open: bool,
}

/// `review` after a load that brought the intent and, if a decision waits, its report.
pub fn after_load(review: Review, load: Load) -> Review {
    // A stage change closes the forms and clears the drafts, so there is nothing to protect.
    if load.asked || load.stage_changed {
        return Review::Current;
    }
    match review {
        Review::Current if load.revision_changed && load.work_open => Review::Changed,
        Review::Locked if load.revision_changed => Review::Changed,
        same => same,
    }
}

/// The revision the waiting decision is about, when a decision waits and has one.
pub fn bound_revision(intent: &Value) -> Option<String> {
    decision_row(intent)?["revision"]
        .as_str()
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
}

/// The stage whose decision waits.
pub fn decision_stage(intent: &Value) -> Option<String> {
    decision_row(intent)?["stage"].as_str().map(str::to_owned)
}

/// A decision waits at Deploy: the PRs, their CI and the release decision matter.
pub fn deploy_waits(intent: &Value) -> bool {
    decision_stage(intent).as_deref() == Some("deploy")
}

/// What approving overrides now. The same facts are normal before Deploy, and the server asks for
/// a reason only there.
pub fn gate_risks(intent: &Value) -> Vec<&'static str> {
    if deploy_waits(intent) {
        deploy_risks(intent)
    } else {
        Vec::new()
    }
}

/// What pressing Approve or Reject, or their key, does.
#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    /// Posts the body to this route of the intent.
    Send(&'static str, Value),
    Open(Form),
    Nothing,
}

/// The buttons and the `A` and `R` keys. Only a clean Approve with every form closed sends, and
/// it never sends a draft. With a form open a key can only open another form.
pub fn press(
    decision: Decision,
    intent: &Value,
    review: Review,
    busy: bool,
    open: Option<Form>,
) -> Press {
    let (Some(stage), Some(revision)) = (decision_stage(intent), bound_revision(intent)) else {
        return Press::Nothing;
    };
    if review != Review::Current || busy {
        return Press::Nothing;
    }
    match decision {
        Decision::Reject => Press::Open(Form::Reject),
        Decision::Approve if !gate_risks(intent).is_empty() => Press::Open(Form::Override),
        Decision::Approve if open.is_some() => Press::Nothing,
        Decision::Approve => approve_body(&stage, Some(&revision), "", &[])
            .map_or(Press::Nothing, |body| Press::Send("gate", body)),
    }
}

/// Why the send button of `form` is disabled, if it is.
pub fn may_send(
    form: Form,
    intent: &Value,
    review: Review,
    busy: bool,
) -> Result<(), &'static str> {
    if busy {
        return Err(BUSY);
    }
    if !form.decides() {
        return Ok(());
    }
    if review != Review::Current {
        return Err(NOT_REVIEWED);
    }
    let waits = decision_row(intent).is_some();
    let back = matches!(form, Form::Back | Form::BackCi);
    if bound_revision(intent).is_none() && (waits || !back) {
        return Err(NO_REVISION);
    }
    if back && !waits && intent["runner"]["state"] == "running" {
        return Err("A session is running. Pause it first.");
    }
    Ok(())
}

/// What the person wrote in a form, read when its send button is pressed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    /// The stage to go back to.
    pub to: String,
    /// `(id, choices, text)` of each question.
    pub answers: Vec<(String, Vec<String>, String)>,
}

/// The text that goes out with `form`: a draft kept in a closed form is not sent.
pub fn sent_text(form: Form, open: Option<Form>, draft: String) -> String {
    if open == Some(form) {
        draft
    } else {
        String::new()
    }
}

/// The final send of a form: its route and body, or why it is refused. It checks everything again
/// on the state at that moment: a risk that appeared after the form opened needs a reason too.
pub fn submit(
    form: Form,
    intent: &Value,
    draft: &Draft,
    review: Review,
    busy: bool,
) -> Result<(&'static str, Value), &'static str> {
    may_send(form, intent, review, busy)?;
    let stage = decision_stage(intent).unwrap_or_default();
    let revision = bound_revision(intent);
    let (revision, text) = (revision.as_deref(), draft.text.as_str());
    match form {
        Form::Note | Form::Override => {
            approve_body(&stage, revision, text, &gate_risks(intent)).map(|b| ("gate", b))
        }
        Form::Reject => gate_body(&stage, Decision::Reject, revision, text).map(|b| ("gate", b)),
        Form::Back | Form::BackCi => back_request(intent, &draft.to, text),
        Form::Reply | Form::Answer => answer_body(&draft.answers, text).map(|b| ("answer", b)),
    }
}

/// The route and body that send the intent back to `to`: the only place that picks the route.
/// While a decision waits it is the gate, which binds the revision. `/back` would accept a
/// decision about a report that has changed, so a missing revision never falls back to it.
pub fn back_request(
    intent: &Value,
    to: &str,
    reason: &str,
) -> Result<(&'static str, Value), &'static str> {
    if let Some(stage) = decision_stage(intent) {
        let revision = bound_revision(intent).ok_or(NO_REVISION)?;
        return back_body(&stage, Some(&revision), to, reason).map(|b| ("gate", b));
    }
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(REASON_REQUIRED_BACK);
    }
    let body = serde_json::json!({"from": intent["stage"], "to": to, "reason": reason});
    Ok(("back", body))
}

/// The stage "Back to" starts at.
pub fn back_default(intent: &Value) -> &'static str {
    match situation(intent).map_or("", |s| s.kind) {
        "repos_change" => "design",
        kind if kind == "ci_failed" || deploy_waits(intent) => "build",
        _ => {
            let earlier = earlier_stages(intent["stage"].as_str().unwrap_or_default());
            earlier.first().copied().unwrap_or_default()
        }
    }
}

/// A session's questions are what the person came for: they are in view without a click.
pub fn questions_lead(intent: &Value) -> bool {
    pending_questions(intent).is_some()
        && situation(intent).is_none_or(|s| s.kind == "waiting_answers")
}

/// The part of the intent page that has to open before a link's target can be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Tab(IntentTab),
    Form(Form),
    /// The Commit, PR or close dialog.
    Wip,
    /// Always in view.
    Page,
}

/// Whether the intent offers this form now, so that a link may open it.
pub fn offers(intent: &Value, form: Form) -> bool {
    let kind = situation(intent).map_or("", |s| s.kind);
    let usable = |a: &Action| a.act == Act::Open(form) && !a.disabled;
    !finished(intent) && offered(intent, kind).iter().any(usable)
}

/// Where the target of a link to the intent page is.
pub fn holder(id: &str, intent: &Value) -> Option<Holder> {
    Some(match id {
        "status" | "decision" => Holder::Page,
        "report" => Holder::Tab(IntentTab::Report),
        "changes" => Holder::Tab(IntentTab::Changes),
        "live-log" => Holder::Tab(IntentTab::Log),
        "wip" => Holder::Wip,
        "go-back" if offers_ci_back(intent) && situation(intent)?.kind == "ci_failed" => {
            Holder::Form(Form::BackCi)
        }
        "go-back" => Holder::Form(Form::Back),
        "answer" if pending_questions(intent).is_some() => {
            if questions_lead(intent) {
                Holder::Page
            } else {
                Holder::Form(Form::Answer)
            }
        }
        "answer" if intent["runner"]["state"] == "blocked" => Holder::Form(Form::Reply),
        "answer" => Holder::Tab(IntentTab::History),
        _ => return None,
    })
}

// ---- The actions of the status panel ----

/// One button of the status panel, or one line of its menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub act: Act,
    pub label: String,
    pub hint: Option<&'static str>,
    pub disabled: bool,
}

/// The status panel's buttons: at most one leads, the next ones are beside it, the rest is in the
/// menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actions {
    pub primary: Option<Action>,
    pub visible: Vec<Action>,
    pub menu: Vec<Action>,
}

fn action(act: Act, label: impl Into<String>) -> Action {
    Action {
        act,
        label: label.into(),
        hint: None,
        disabled: false,
    }
}

/// A failed CI can go back to Build: a merged branch is finished, a follow-up intent fixes it.
fn offers_ci_back(intent: &Value) -> bool {
    situation(intent).is_some_and(|s| s.kind == "ci_failed")
        || (deploy_waits(intent)
            && ci_rollup(&intent["repos"]) == "fail"
            && merged_failing(&intent["repos"]).is_empty())
}

/// The gate decides on a plan a person edited: approving accepts the plan, and Build runs next.
fn accepts_plan(intent: &Value) -> bool {
    decision_row(intent).is_some_and(|r| r["stage"] == "build" && r["edited"].is_object())
        && bound_revision(intent).is_some_and(|r| r.starts_with("plan:"))
}

/// The file a stage writes.
pub fn file_of(stage: &str) -> &'static str {
    match stage {
        "plan" => "intent.md",
        "design" => "spec.md",
        "build" => "plan.md",
        "test" => "test-report.md",
        "deploy" => "review.md",
        _ => "maintain.md",
    }
}

/// `Build, Test` for a JSON list of stage ids.
pub fn stage_names(stages: &Value) -> String {
    let names = stages.as_array().into_iter().flatten().filter_map(|s| {
        let mut letters = s.as_str()?.chars();
        let first = letters.next()?.to_uppercase();
        Some(first.chain(letters).collect::<String>())
    });
    names.collect::<Vec<_>>().join(", ")
}

/// What the history says about a stage file a person edited; `None` for any other entry.
pub fn edit_text(entry: &Value) -> Option<String> {
    if entry["action"] != "edit" {
        return None;
    }
    let file = file_of(entry["stage"].as_str()?);
    Some(match stage_names(&entry["reset"]) {
        reset if reset.is_empty() => format!("{file} edited. No later stage was reset."),
        reset => format!("{file} edited. Reset: {reset}."),
    })
}

/// Every action the intent offers now besides the one that leads, in the order of the menu.
fn offered(intent: &Value, kind: &str) -> Vec<Action> {
    let runner = intent["runner"]["state"].as_str().unwrap_or_default();
    let waits = decision_row(intent).is_some();
    let unbound = waits && bound_revision(intent).is_none();
    let risky = !gate_risks(intent).is_empty();
    let asking = pending_questions(intent).is_some();
    let mut out = Vec::new();
    let mut add = |on: bool, hint: Option<&'static str>, disabled: bool, a: Action| {
        if on {
            out.push(Action {
                hint,
                disabled,
                ..a
            });
        }
    };
    let approve = match bound_revision(intent) {
        _ if accepts_plan(intent) => "Accept plan".to_owned(),
        _ if risky => "Approve anyway…".to_owned(),
        Some(r) => format!("Approve {}", short(Some(&r))),
        None => "Approve".to_owned(),
    };
    add(waits, None, unbound, action(Act::Approve, approve));
    let note = action(Act::Open(Form::Note), "Add a note…");
    let note_hint = Some("Recorded with the approval");
    add(waits && !risky, note_hint, unbound, note);
    let reject = action(Act::Open(Form::Reject), "Reject…");
    add(waits, None, unbound, reject);
    let answer = if kind == "waiting_answers" {
        "Add a note…"
    } else {
        "Answer…"
    };
    add(asking, None, false, action(Act::Open(Form::Answer), answer));
    add(
        runner == "blocked" && !asking,
        Some("Tell the next session what to do"),
        false,
        action(Act::Open(Form::Reply), "Reply…"),
    );
    add(
        offers_ci_back(intent),
        None,
        unbound,
        action(
            Act::Open(Form::BackCi),
            "Back to Build with the CI failure…",
        ),
    );
    let back = if kind == "waiting_answers" {
        "Go back instead…"
    } else {
        "Go back…"
    };
    let running = runner == "running";
    let back_hint = if running {
        "A session is running. Pause it first."
    } else {
        "Runs an earlier stage and the later ones again"
    };
    // With failed CI in the lead there is one way back; its form can choose another stage too.
    let has_earlier = !earlier_stages(intent["stage"].as_str().unwrap_or_default()).is_empty();
    add(
        has_earlier && kind != "ci_failed",
        Some(back_hint),
        running || unbound,
        action(Act::Open(Form::Back), back),
    );
    add(
        intent["runner"].is_null(),
        None,
        false,
        action(Act::Post("run"), "Run"),
    );
    add(
        runner == "blocked",
        None,
        false,
        action(Act::Post("retry"), "Retry"),
    );
    add(
        matches!(
            runner,
            "queued" | "running" | "awaiting_approval" | "blocked" | "needs_input"
        ),
        Some("The runner stops working on this intent"),
        false,
        action(Act::Post("pause"), "Pause"),
    );
    add(
        runner == "paused",
        None,
        false,
        action(Act::Post("resume"), "Resume"),
    );
    add(
        true,
        Some("Commit and push, open a draft PR, ship or close"),
        false,
        action(Act::OpenWip, "Commit, PR or close…"),
    );
    out
}

/// The buttons of the status panel (the Kind table of the spec). An action is there only when the
/// intent's state offers it; a waiting decision is always in view.
pub fn actions(intent: &Value) -> Actions {
    let sit = situation(intent);
    let kind = sit.map_or("", |s| s.kind);
    let waits = decision_row(intent).is_some();
    let asking = pending_questions(intent).is_some();
    let mut rest = if finished(intent) {
        Vec::new()
    } else {
        offered(intent, kind)
    };
    let mut take = |act: Act| {
        let at = rest.iter().position(|a| a.act == act)?;
        Some(rest.remove(at))
    };
    let led = match sit.and_then(|s| s.primary) {
        Some((Act::FollowUp, _)) if !intent["task"].is_string() => {
            Some((Act::FollowUp, "Copy command"))
        }
        None if kind == "sent_back" && intent["runner"].is_null() => {
            Some((Act::Post("run"), "Run"))
        }
        // A kind this page does not know: its form still has a button that leads.
        None if sit.is_none() && asking => Some((Act::SendAnswers, "Send answers and continue")),
        None if sit.is_none() && waits && gate_risks(intent).is_empty() => {
            Some((Act::Approve, "Approve"))
        }
        led => led,
    };
    let primary = led.and_then(|(act, label)| match (take(act), act) {
        // The label says what the approval is about.
        (Some(a), Act::Approve) => Some(a),
        (None, Act::Approve) => None,
        (Some(a), _) => Some(Action {
            label: label.to_owned(),
            hint: None,
            ..a
        }),
        (None, _) => Some(action(act, label)),
    });
    use Form::{Answer, Back, Note, Reject, Reply};
    let beside: &[Act] = match kind {
        "waiting_approval" => &[Act::Open(Note), Act::Open(Back), Act::Open(Reject)],
        "waiting_answers" => &[Act::Open(Answer), Act::Open(Back)],
        _ if waits => &[
            Act::Open(Answer),
            Act::Approve,
            Act::Open(Back),
            Act::Open(Reject),
        ],
        "running" | "queued" | "sent_back" | "in_review" => {
            &[Act::Open(Answer), Act::Post("pause")]
        }
        "blocked" | "session_ended" | "timed_out" | "interrupted" => {
            &[Act::Open(Answer), Act::Open(Reply), Act::Open(Back)]
        }
        "repos_change" | "extensions_invalid" => &[Act::Open(Answer), Act::Post("retry")],
        "paused" | "decide_in_terminal" => &[Act::Open(Answer), Act::Open(Back)],
        "" => &[
            Act::Post("retry"),
            Act::Post("resume"),
            Act::Open(Reply),
            Act::Open(Back),
        ],
        _ => &[Act::Open(Answer)],
    };
    let visible = beside.iter().filter_map(|a| take(*a)).collect();
    Actions {
        primary,
        visible,
        menu: rest,
    }
}

/// The checks the status panel links: the failing ones, or the running ones while none fails.
/// Before a decision waits at Deploy, only a state about the CI names them.
pub fn named_checks(intent: &Value) -> Vec<Check> {
    let repos = &intent["repos"];
    match situation(intent).map_or("", |s| s.kind) {
        "ci_failed" => ci_checks(repos, "failed"),
        "ci_failed_after_merge" => ci_checks(&Value::Array(merged_failing(repos)), "failed"),
        "ci_pending" => ci_checks(repos, "pending"),
        _ => Vec::new(),
    }
}

/// The CI of a waiting Deploy decision, when the reason above does not already say it:
/// the sentence, its checks and whether it is a failure.
pub fn ci_line(intent: &Value) -> Option<(String, Vec<Check>, bool)> {
    if !deploy_waits(intent) {
        return None;
    }
    const FAILING: &str = "Approving now ships a failing build.";
    let repos = &intent["repos"];
    let kind = situation(intent).map_or("", |s| s.kind);
    let said = named_checks(intent);
    let new = |key: &str| {
        let mut checks = ci_checks(repos, key);
        checks.retain(|c| !said.contains(c));
        checks
    };
    match ci_rollup(repos) {
        "fail" => {
            let checks = new("failed");
            let said_so = matches!(kind, "ci_failed" | "ci_failed_after_merge");
            let text = if said_so && checks.is_empty() {
                FAILING.to_owned()
            } else {
                let failing = named(rows(repos).filter(|r| r["ci"] == "fail"));
                let names = check_names(&checks, true);
                let names = if names.is_empty() {
                    names
                } else {
                    format!(" ({names})")
                };
                format!("CI failed on {failing}{names}. {FAILING}")
            };
            Some((text, checks, true))
        }
        "pending" if kind != "ci_pending" => {
            let checks = new("pending");
            let text = format!("CI is still running: {}.", check_names(&checks, true));
            Some((text, checks, false))
        }
        "pass" if kind != "waiting_approval" => {
            Some(("CI passed on every PR.".to_owned(), Vec::new(), false))
        }
        _ => None,
    }
}

/// `api: test (ubuntu), web: lint`, or without the repos.
fn check_names(checks: &[Check], with_repo: bool) -> String {
    let name = |(repo, name, _): &Check| {
        if with_repo {
            format!("{repo}: {name}")
        } else {
            name.clone()
        }
    };
    checks.iter().map(name).collect::<Vec<_>>().join(", ")
}

/// One CI check: its repo, its name and its page. The server (`pr_status`) passes only https URLs.
pub type Check = (String, String, Option<String>);

/// Each check listed under `key` (`failed` or `pending`).
pub fn ci_checks(repos: &Value, key: &str) -> Vec<Check> {
    repos
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| {
            let repo = r["name"].as_str().unwrap_or_default().to_owned();
            r[key].as_array().into_iter().flatten().map(move |c| {
                (
                    repo.clone(),
                    c["name"].as_str().unwrap_or("check").to_owned(),
                    c["url"].as_str().map(str::to_owned),
                )
            })
        })
        .collect()
}

/// The repos whose PR was merged while its CI fails: after Deploy, a broken default branch.
pub fn merged_failing(repos: &Value) -> Vec<Value> {
    repos
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["pr"]["state"] == "merged" && r["ci"] == "fail")
        .cloned()
        .collect()
}

/// The change text and class of a tile: `▲ +12%`, `▼ 5%`, `new` or `–`. `invert` flips good and
/// bad (Errors).
pub fn change(cur: f64, prev: Option<f64>, invert: bool) -> (String, &'static str) {
    match prev {
        Some(p) if p == 0.0 && cur > 0.0 => {
            ("new".into(), if invert { "chg-down" } else { "chg-up" })
        }
        Some(p) if p > 0.0 => {
            let pct = (cur - p) / p * 100.0;
            let text = if pct >= 0.0 {
                format!("▲ +{}%", pct.round())
            } else {
                format!("▼ {}%", pct.round())
            };
            let class = if pct == 0.0 {
                ""
            } else if (pct > 0.0) != invert {
                "chg-up"
            } else {
                "chg-down"
            };
            (text, class)
        }
        _ => ("–".into(), ""),
    }
}

/// The Workflow preview of a gate policy (`gates` in `STAGES` order) as `(sentence, count)`, shown
/// as `"{sentence}. {count}"`: where runs go unattended, where they wait for a person, and how many
/// human gates an intent has.
pub fn policy_preview(gates: &[&str; 6]) -> (String, String) {
    let cap = |s: &str| s[..1].to_uppercase() + &s[1..];
    let humans: Vec<String> = STAGES
        .iter()
        .zip(gates)
        .filter(|(_, g)| **g == "human")
        .map(|(s, _)| cap(s))
        .collect();
    let at = match humans.as_slice() {
        [init @ .., last] if !init.is_empty() => format!("{} and {last}", init.join(", ")),
        _ => humans.concat(),
    };
    let sentence = match gates.iter().position(|g| *g == "human") {
        None => "Runs go Plan → Maintain unattended and never wait for you".to_owned(),
        Some(0) => format!("Runs wait for you at {at}"),
        Some(1) => format!("Runs go Plan unattended, then wait for you at {at}"),
        Some(i) => format!(
            "Runs go Plan → {} unattended, then wait for you at {at}",
            cap(STAGES[i - 1])
        ),
    };
    let n = humans.len();
    let count = format!(
        "{n} human gate{} per intent{}.",
        if n == 1 { "" } else { "s" },
        if *gates == super::settings::DEFAULT_GATES {
            " (default)"
        } else {
            ""
        }
    );
    (sentence, count)
}

/// The intent model choices of the Runner card: `(value, label)`; `default` clears the override.
pub const MODEL_CHOICES: [(&str, &str); 6] = [
    ("default", "Default (agent config)"),
    ("opus", "opus"),
    ("sonnet", "sonnet"),
    ("haiku", "haiku"),
    ("fable", "fable"),
    ("inherit", "AI profile default"),
];

/// The most bytes of run log the live panel keeps; older whole lines are dropped.
pub const LIVE_MAX: usize = 256 * 1024;

/// The live panel's view of a run log: the log file, the byte offset to read from next (`None`:
/// ask for the tail) and the text shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveLog {
    pub log: String,
    pub next: Option<u64>,
    pub text: String,
}

impl LiveLog {
    /// The query of the next `/log` poll.
    pub fn query(&self) -> String {
        self.next
            .map_or_else(String::new, |n| format!("?after={n}"))
    }

    /// After one `/log` answer: a tail replaces the text, a chunk that continues the same log at
    /// `next` is appended; anything else (a new run's log, a truncated file) asks for the tail again.
    pub fn merge(&self, answer: &Value) -> LiveLog {
        let log = answer["log"].as_str().unwrap_or_default().to_owned();
        let (from, next) = (answer["from"].as_u64(), answer["next"].as_u64());
        let chunk = answer["text"].as_str().unwrap_or_default();
        let text = match self.next {
            None => chunk.to_owned(),
            Some(n) if log == self.log && from == Some(n) => format!("{}{chunk}", self.text),
            Some(_) => {
                return LiveLog {
                    log,
                    next: None,
                    text: self.text.clone(),
                }
            }
        };
        LiveLog {
            log,
            next,
            text: keep_last(text, LIVE_MAX),
        }
    }
}

/// `text` from its first whole line that leaves at most `max` bytes.
fn keep_last(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut cut = text.len() - max;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    match text[cut..].find('\n') {
        Some(i) => text[cut + i + 1..].to_owned(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 57 tasks, oldest first as the hub lists them; every seventh has no type.
    fn many_tasks() -> Value {
        use serde_json::json;
        let status = ["Done", "Active", "New"];
        let hints = [json!(["web"]), json!(["api", "web"]), json!([])];
        (1..=57)
            .map(|n| {
                let mut t = json!({"id": format!("t-{n:04}"), "title": format!("Task {n}"),
                    "description": if n == 3 { "About the Login" } else { "" },
                    "status": status[n % 3], "repo_hints": hints[n % 3]});
                if n % 7 != 0 {
                    t["type"] = json!(if n % 2 == 0 { "bug" } else { "story" });
                }
                t
            })
            .collect()
    }

    fn found(filter: TaskFilter) -> Vec<String> {
        let ids = newest_first(&many_tasks(), &filter);
        ids.iter()
            .map(|t| t["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// AC37: the history shows which file was edited and which stages were reset.
    #[test]
    fn history_names_edit_and_resets() {
        let entry = |reset: Value| json!({"action": "edit", "stage": "design", "by": "ann", "via": "board", "reset": reset});
        assert_eq!(
            edit_text(&entry(json!(["build", "test"]))).as_deref(),
            Some("spec.md edited. Reset: Build, Test.")
        );
        assert_eq!(
            edit_text(&entry(json!([]))).as_deref(),
            Some("spec.md edited. No later stage was reset.")
        );
        assert_eq!(
            edit_text(&json!({"action": "report", "stage": "design"})),
            None
        );
    }

    #[test]
    fn edited_plan_is_accepted_not_approved() {
        let label = |revision: &str, edited: Value| {
            let intent = json!({"stage": "build", "stages": [{"stage": "build", "status": "ready",
                "policy": "human", "revision": revision, "edited": edited}]});
            let a = offered(&intent, "waiting_approval");
            a.into_iter().find(|a| a.act == Act::Approve).unwrap().label
        };
        let edited = json!({"by": "ann", "at": "2026-12-28T10:00:00Z"});
        assert_eq!(label("plan:fnv1a64:1", edited.clone()), "Accept plan");
        assert!(label("build:1:plan:fnv1a64:1", edited).starts_with("Approve"));
        assert!(label("plan:fnv1a64:1", Value::Null).starts_with("Approve"));
    }

    /// AC30
    #[test]
    fn short_time_names_the_day_as_a_person_would() {
        let short = |ts: &str, now: &str, offset| {
            short_time(parse_ts(ts).unwrap(), parse_ts(now).unwrap(), offset)
        };
        let now = "2026-01-02T14:30:00Z";
        for (ts, want) in [
            ("2026-01-02T14:02:59Z", "14:02"),
            ("2026-01-02T00:00:00Z", "00:00"),
            ("2026-01-01T23:59:59Z", "Yesterday"),
            ("2026-01-01T00:00:00Z", "Yesterday"),
            ("2025-12-31T23:59:59Z", "31 Dec 2025"),
            // The clock of this browser is behind.
            ("2026-01-03T00:00:00Z", "3 Jan"),
        ] {
            assert_eq!(short(ts, now, 0), want, "{ts}");
        }
        assert_eq!(
            short("2026-12-22T09:00:00Z", "2026-12-25T09:00:00Z", 0),
            "22 Dec"
        );
        assert_eq!(
            short("2025-12-31T09:00:00Z", "2026-01-01T09:00:00Z", 0),
            "Yesterday"
        );
        // 23:30 UTC is the next morning in UTC+7, and still the day before in UTC-3:30.
        let late = "2026-01-01T23:30:00Z";
        assert_eq!(short(late, now, 420), "06:30");
        assert_eq!(short(late, now, -210), "Yesterday");
    }

    #[test]
    fn context_unknown_parts_read_unknown_never_zero() {
        let agent = |tokens: Value, window: Value, percent: Value| {
            context_text(&json!({"tokens": tokens, "window": window, "percent": percent}))
        };
        assert_eq!(
            agent(json!(131_000), json!(1_000_000), json!(13)),
            "131K of 1M (13%)"
        );
        assert_eq!(
            agent(json!(131_000), Value::Null, Value::Null),
            "131K of unknown"
        );
        assert_eq!(agent(Value::Null, json!(1_000_000), Value::Null), "unknown");
    }

    #[test]
    fn compaction_text_says_what_came_of_the_request() {
        assert_eq!(compaction_text(&Value::Null), None);
        let requested = compaction_text(&json!({"state": "requested"})).unwrap();
        assert!(requested.starts_with("Requested."), "{requested}");
        let done = json!({"state": "done", "note": "The session did not confirm the undo.",
            "compacted": [{"name": "builder", "before": 131_000, "after": 24_000},
                {"name": "Main session", "before": 50_000, "after": null}]});
        assert_eq!(
            compaction_text(&done).as_deref(),
            Some("Done: builder went from 131K to 24K tokens; Main session went from 50K to unknown tokens. The session did not confirm the undo.")
        );
        let failed = json!({"state": "failed", "reason": "The session ended first."});
        assert_eq!(
            compaction_text(&failed).as_deref(),
            Some("Failed: The session ended first. The stage was not affected.")
        );
    }

    #[test]
    fn compact_off_text_is_not_said_twice() {
        let live = |reason: Value, request: Value| {
            let live = json!({"reason": reason, "request": request, "compact_reason": "why"});
            compact_off_text(&live).map(str::to_owned)
        };
        assert_eq!(live(Value::Null, Value::Null).as_deref(), Some("why"));
        assert_eq!(live(json!("No hub session"), Value::Null), None);
        assert_eq!(live(Value::Null, json!({"state": "requested"})), None);
        assert_eq!(compact_off_text(&json!({"compact_reason": null})), None);
    }

    #[test]
    fn context_line_names_the_working_agent_and_is_gone_without_a_session() {
        let main = json!({"name": "Main session", "tokens": 5_000});
        let sub = json!({"name": "builder", "tokens": 9_000});
        let live = |agents: Value, reason: Value| {
            context_line(&json!({"session": {"agents": agents}, "reason": reason}))
        };
        assert_eq!(
            live(json!([main, sub]), Value::Null).as_deref(),
            Some("Context 9K of unknown · builder")
        );
        assert_eq!(
            live(json!([main]), Value::Null).as_deref(),
            Some("Context 5K of unknown · Main session")
        );
        assert_eq!(live(json!([main]), json!("No hub session")), None);
        assert_eq!(context_line(&Value::Null), None);
    }

    #[test]
    fn task_pages_show_every_match_once_newest_first() {
        let typed = TaskFilter {
            kind: "story".into(),
            ..TaskFilter::default()
        };
        for (filter, count) in [(TaskFilter::default(), 57), (typed, 25)] {
            let all = found(filter);
            let pages = page_window(all.len(), 0, TASKS_PAGE_SIZE).pages;
            let read: Vec<String> = (0..pages)
                .flat_map(|p| {
                    let w = page_window(all.len(), p, TASKS_PAGE_SIZE);
                    assert!(w.end - w.start <= 25);
                    all[w.start..w.end].to_vec()
                })
                .collect();
            let mut newest_first = read.clone();
            newest_first.sort_by(|a, b| b.cmp(a));
            newest_first.dedup();
            assert_eq!((read.len(), &read), (count, &newest_first));
        }
        let past_the_end = page_window(57, 9, TASKS_PAGE_SIZE);
        assert_eq!((past_the_end.start, past_the_end.page), (50, 2));
    }

    /// AC31
    #[test]
    fn task_filters_combine_over_all_tasks() {
        let filter = |text: &str, status: &str, kind: &str, hint: &str| {
            let [text, status, kind, hint] = [text, status, kind, hint].map(str::to_owned);
            TaskFilter {
                text,
                status,
                kind,
                hint,
            }
        };
        // Only n % 3 == 1 is Active and has `api`; story is odd and not a multiple of 7.
        let expected: Vec<String> = (1..=57)
            .rev()
            .filter(|n| n % 3 == 1 && n % 2 == 1 && n % 7 != 0)
            .map(|n| format!("t-{n:04}"))
            .collect();
        assert_eq!(found(filter("task", "Active", "story", "api")), expected);
        assert!(found(filter("", "Done", "", "api")).is_empty());
        for text in ["T-0003", " task 3 ", "ABOUT the login"] {
            let ids = found(filter(text, "", "", ""));
            assert!(ids.contains(&"t-0003".to_owned()), "{text}: {ids:?}");
        }
        assert_eq!(found(filter("about the login", "", "", "")), ["t-0003"]);
        // An untyped task shows only under All.
        assert!(found(TaskFilter::default()).contains(&"t-0007".to_owned()));
        for kind in ["feature", "story", "bug"] {
            assert!(!found(filter("", "", kind, "")).contains(&"t-0007".to_owned()));
        }
        assert!(filter("  ", "", "", "").is_empty());
        assert!(!filter("", "", "", "api").is_empty());
        assert_eq!(hint_options(&many_tasks()), ["api", "web"]);
    }

    fn window(start: usize, end: usize, page: usize, pages: usize) -> PageWindow {
        PageWindow {
            start,
            end,
            page,
            pages,
        }
    }

    #[test]
    fn page_window_splits_total_into_full_pages_and_a_short_last_page() {
        assert_eq!(page_window(137, 0, 50), window(0, 50, 0, 3));
        assert_eq!(page_window(137, 1, 50), window(50, 100, 1, 3));
        assert_eq!(page_window(137, 2, 50), window(100, 137, 2, 3));
    }

    #[test]
    fn page_window_clamps_out_of_range_and_handles_empty_and_exact() {
        assert_eq!(page_window(137, 9, 50), window(100, 137, 2, 3));
        assert_eq!(page_window(0, 0, 50), window(0, 0, 0, 1));
        assert_eq!(page_window(0, 4, 50), window(0, 0, 0, 1));
        assert_eq!(page_window(50, 0, 50), window(0, 50, 0, 1));
        assert_eq!(page_window(51, 1, 50), window(50, 51, 1, 2));
    }

    #[test]
    fn live_log_tail_then_appends_contiguous_chunks() {
        let tail =
            serde_json::json!({"log": "runs/plan-1.log", "from": 5, "next": 9, "text": "a\nb\n"});
        let l = LiveLog::default().merge(&tail);
        assert_eq!(
            (l.log.as_str(), l.next, l.text.as_str(), l.query()),
            ("runs/plan-1.log", Some(9), "a\nb\n", "?after=9".into())
        );
        let more =
            serde_json::json!({"log": "runs/plan-1.log", "from": 9, "next": 11, "text": "c\n"});
        assert_eq!(l.merge(&more).text, "a\nb\nc\n");
        let idle = serde_json::json!({"log": "runs/plan-1.log", "from": 9, "next": 9, "text": ""});
        assert_eq!(l.merge(&idle), l);
        assert_eq!(LiveLog::default().query(), "");
    }

    #[test]
    fn live_log_new_log_or_gap_asks_for_the_tail_again() {
        let l = LiveLog {
            log: "runs/plan-1.log".into(),
            next: Some(9),
            text: "old\n".into(),
        };
        let new_run =
            serde_json::json!({"log": "runs/plan-2.log", "from": 9, "next": 20, "text": "mid"});
        let reset = l.merge(&new_run);
        assert_eq!(
            (reset.log.as_str(), reset.next, reset.text.as_str()),
            ("runs/plan-2.log", None, "old\n")
        );
        let truncated =
            serde_json::json!({"log": "runs/plan-1.log", "from": 0, "next": 4, "text": "new\n"});
        assert_eq!(l.merge(&truncated).next, None);
        assert_eq!(reset.merge(&serde_json::json!({"log": "runs/plan-2.log", "from": 0, "next": 4, "text": "new\n"})).text, "new\n");
    }

    #[test]
    fn live_log_keeps_the_last_whole_lines() {
        // "→" is 3 bytes, so the byte cut can fall inside a char.
        let line = "→".repeat(33) + "\n";
        let answer = serde_json::json!({"log": "l", "from": 0, "next": 1, "text": line.repeat(LIVE_MAX / 100 + 7)});
        let l = LiveLog::default().merge(&answer);
        assert!(l.text.len() <= LIVE_MAX && l.text.starts_with('→') && l.text.ends_with('\n'));
        assert_eq!(l.text.len() % 100, 0);
    }

    #[test]
    fn type_matches_all_shows_every_task_a_type_only_its_own() {
        let (bug, untyped) = (serde_json::json!({"type": "bug"}), serde_json::json!({}));

        assert!(type_matches(&bug, "") && type_matches(&untyped, ""));
        assert!(type_matches(&bug, "bug"));
        assert!(!type_matches(&bug, "story"));
        assert!(!type_matches(&untyped, "feature"));
    }

    #[test]
    fn type_chip_maps_known_types_and_skips_untyped() {
        assert_eq!(
            type_chip(&serde_json::json!({"type": "bug"})),
            Some(("Bug", "badge plain err"))
        );
        assert_eq!(
            type_chip(&serde_json::json!({"type": "story"})),
            Some(("Story", "badge plain info"))
        );
        assert_eq!(type_chip(&serde_json::json!({})), None);
        assert_eq!(type_chip(&serde_json::json!({"type": "epic"})), None);
    }

    #[test]
    fn updated_label_formats_local_time_and_offset() {
        let ms = parse_ts("2026-01-01T08:55:00Z").unwrap();
        assert_eq!(updated_label(ms, 420), "Updated 15:55 · UTC+7");
        assert!(updated_label(ms, 330).ends_with("UTC+5:30"));
        assert!(updated_label(ms, -210).ends_with("UTC-3:30"));
        assert!(updated_label(ms, 0).ends_with("UTC+0"));
    }

    #[test]
    fn series_var_picks_stage_hue_series_or_other() {
        for (i, st) in STAGES.iter().enumerate() {
            assert_eq!(series_var(true, i, 8, st), format!("--color-st-{st}"));
        }
        assert_eq!(series_var(true, 8, 8, "Other"), "--color-series-other");
        assert_eq!(series_var(false, 0, 8, "plan"), "--color-series-1");
        assert_eq!(series_var(false, 7, 7, "x"), "--color-series-other");
    }

    /// R12: the vertical section list also moves with ArrowDown and ArrowUp.
    #[test]
    fn next_tab_arrow_up_down() {
        assert_eq!(next_tab(0, "ArrowDown", 8), 1);
        assert_eq!(next_tab(0, "ArrowUp", 8), 7);
        assert_eq!(next_tab(7, "ArrowDown", 8), 0);
    }

    #[test]
    fn next_tab_keys() {
        assert_eq!(next_tab(7, "ArrowRight", 8), 0);
        assert_eq!(next_tab(0, "ArrowLeft", 8), 7);
        assert_eq!(next_tab(3, "ArrowRight", 8), 4);
        assert_eq!(next_tab(3, "ArrowLeft", 8), 2);
        assert_eq!(next_tab(5, "Home", 8), 0);
        assert_eq!(next_tab(2, "End", 8), 7);
        assert_eq!(next_tab(2, "a", 8), 2);
        assert_eq!(next_tab(1, "ArrowRight", 2), 0);
    }

    #[test]
    fn times_parse_and_format_like_app_js() {
        assert_eq!(parse_ts("1970-01-01T00:00:01Z"), Some(1000.0));
        assert_eq!(
            parse_ts("2026-01-02T03:04:05.678Z"),
            Some(1_767_323_045_678.0)
        );
        assert_eq!(
            parse_ts("2026-01-02T05:04:05+02:00"),
            parse_ts("2026-01-02T03:04:05Z")
        );
        assert_eq!(
            parse_ts("2026-01-02T03:04:05"),
            parse_ts("2026-01-02T03:04:05Z")
        );
        assert_eq!(parse_ts("t"), None);
        assert_eq!(parse_ts("2026-13-02T03:04:05Z"), None);
        assert_eq!(fmt("2026-01-02T03:04:05Z", 0), "2026-01-02 03:04:05");
        assert_eq!(fmt("2026-01-02T23:30:00Z", 60), "2026-01-03 00:30:00");
        assert_eq!(fmt("2024-02-29T12:00:00Z", -300), "2024-02-29 07:00:00");
        assert_eq!(fmt("bad", 0), "");
    }

    #[test]
    fn numbers_format_like_app_js() {
        assert_eq!(dur(950.0), "950 ms");
        assert_eq!(dur(12_400.0), "12 s");
        assert_eq!(dur(184_000.0), "3 m 4 s");
        assert_eq!(dur(7_500_000.0), "2 h 5 m");
        assert_eq!(full(1_234_567.0), "1,234,567");
        assert_eq!(full(999.0), "999");
        assert_eq!(compact(950.0), "950");
        assert_eq!(compact(1_234.0), "1.2K");
        assert_eq!(compact(3_000_000.0), "3M");
        assert_eq!(compact(5_460_000_000.0), "5.5B");
        assert_eq!(short(Some("fnv1a64:0123456789abcdef:12")), "0123456789");
        assert_eq!(
            short(Some("plan:fnv1a64:0123456789abcdef:12")),
            "0123456789"
        );
        assert_eq!(short(None), "-");
    }

    #[test]
    fn repo_column_only_under_all_repos() {
        assert_eq!(event_columns("")[0], "Repo");
        assert_eq!(intent_columns("").len(), 10);
        assert!(!event_columns("a").contains(&"Repo") && !intent_columns("a").contains(&"Repo"));
        for h in ["Input", "Output", "Cache read", "Cache write"] {
            assert!(intent_columns("").contains(&h), "{h}");
        }
    }

    #[test]
    fn token_deltas_are_rises_per_session() {
        let e = |ts: &str, s: &str, i: u64, o: u64| serde_json::json!({"event": "session.usage", "ts": ts, "session_id": s, "input_tokens": i, "output_tokens": o});
        let events = [
            e("2026-01-01T00:00:02Z", "a", 30, 10),
            e("2026-01-01T00:00:01Z", "a", 10, 0),
            e("2026-01-01T00:00:03Z", "b", 5, 5),
            serde_json::json!({"event": "session.usage", "session_id": "c", "input_tokens": null, "output_tokens": 1}),
        ];
        let d: Vec<(String, f64)> = token_deltas(&events)
            .into_iter()
            .map(|d| (d.session, d.v))
            .collect();
        assert_eq!(
            d,
            [
                ("a".to_owned(), 10.0),
                ("a".to_owned(), 30.0),
                ("b".to_owned(), 10.0)
            ]
        );
    }

    #[test]
    fn buckets_and_slots_follow_local_days() {
        let lo = parse_ts("2026-01-01T22:30:00Z").unwrap();
        let hi = parse_ts("2026-01-03T01:00:00Z").unwrap();
        let days = buckets(lo, hi, false, 120);
        assert_eq!(
            days.iter()
                .map(|t| bucket_label(*t, false, 120))
                .collect::<Vec<_>>(),
            ["01-02", "01-03"]
        );
        assert_eq!(slot(&days, lo), Some(0));
        assert_eq!(slot(&days, lo - DAY), None);
        let hours = buckets(lo, lo + 7_200_000.0, true, 0);
        assert_eq!(bucket_label(hours[0], true, 0), "22:00");
        assert_eq!(hours.len(), 3);
    }

    #[test]
    fn progress_and_change_like_app_js() {
        let e = |stage: &str, event: &str| serde_json::json!({"stage": stage, "event": event, "outcome": "ok"});
        let (a, b) = (e("plan", "gate.approved"), e("design", "stage.started"));
        assert_eq!(
            progress(&[&a, &b]),
            ("design", RailState::Current, "design 2/6".to_owned())
        );
        let (m, c) = (
            e("maintain", "gate.approved"),
            e("maintain", "intent.closed"),
        );
        assert_eq!(
            progress(&[&m, &c]),
            ("closed", RailState::Done, "done 6/6, closed".to_owned())
        );
        assert_eq!(
            progress(&[&m]),
            ("done", RailState::Done, "done 6/6".to_owned())
        );
        assert_eq!(
            change(12.0, Some(10.0), false),
            ("▲ +20%".to_owned(), "chg-up")
        );
        assert_eq!(
            change(5.0, Some(10.0), true),
            ("▼ -50%".to_owned(), "chg-up")
        );
        assert_eq!(change(3.0, Some(0.0), true), ("new".to_owned(), "chg-down"));
        assert_eq!(change(3.0, None, false), ("–".to_owned(), ""));
    }

    #[test]
    fn rail_covers_six_stages_by_four_states() {
        let cases = [
            (RailState::Current, "cur", ""),
            (RailState::Waiting, "wait", ", awaiting you"),
            (RailState::Blocked, "blocked", ", blocked"),
            (RailState::Done, "done", ", done"),
        ];
        for (at, stage) in STAGES.iter().enumerate() {
            for (state, class, suffix) in cases {
                let (segs, label) = rail(stage, state);
                for (i, seg) in segs.iter().enumerate() {
                    let want = match i.cmp(&at) {
                        std::cmp::Ordering::Less => "done",
                        std::cmp::Ordering::Equal => class,
                        std::cmp::Ordering::Greater => "",
                    };
                    assert_eq!(*seg, want, "{stage} {state:?} segment {i}");
                }
                assert_eq!(label, format!("{stage} {}/6{suffix}", at + 1));
            }
        }
        assert_eq!(
            rail("deploy", RailState::Waiting).1,
            "deploy 5/6, awaiting you"
        );
    }

    #[test]
    fn rail_finished_and_unknown_stages() {
        assert_eq!(
            rail("done", RailState::Current),
            (["done"; 6], "done 6/6".to_owned())
        );
        assert_eq!(
            rail("closed", RailState::Blocked),
            (["done"; 6], "closed 6/6".to_owned())
        );
        for stage in ["", "bogus"] {
            assert_eq!(rail(stage, RailState::Waiting), ([""; 6], String::new()));
        }
    }

    #[test]
    fn rail_state_from_status_and_runner() {
        let cases = [
            ("ready", "blocked", RailState::Blocked),
            ("pending", "awaiting_approval", RailState::Waiting),
            ("ready", "", RailState::Waiting),
            ("ready", "running", RailState::Current),
            ("approved", "", RailState::Done),
            ("skipped", "", RailState::Done),
            ("pending", "queued", RailState::Current),
        ];
        for (status, runner, want) in cases {
            assert_eq!(rail_state(status, runner), want, "{status} {runner}");
        }
    }

    #[test]
    fn badge_class_matches_design_system() {
        let cases = [
            ("queued", "badge info"),
            ("running", "badge info live"),
            ("awaiting_approval", "badge warn"),
            ("blocked", "badge err"),
            ("pending", "badge"),
            ("approved", "badge ok"),
            ("skipped", "badge"),
            ("ready", "badge warn"),
            ("ok", "badge ok"),
            ("error", "badge err"),
            ("done", "badge ok"),
        ];
        for (state, want) in cases {
            assert_eq!(badge_class(state), want, "{state}");
        }
    }

    #[test]
    fn badge_class_ci_pass_fail() {
        assert_eq!(badge_class("pass"), "badge ok");
        assert_eq!(badge_class("fail"), "badge err");
    }

    fn intent(runner: &str, status: &str, policy: &str) -> Value {
        serde_json::json!({
            "stage": "deploy",
            "runner": if runner.is_empty() { Value::Null } else { serde_json::json!({"state": runner}) },
            "stages": [
                {"stage": "test", "status": "approved", "policy": "human"},
                {"stage": "deploy", "status": status, "policy": policy, "revision": "fnv1a64:abc"},
            ],
        })
    }

    #[test]
    fn decision_row_awaiting_approval_ready_human_returns_row() {
        let row = decision_row(&intent("awaiting_approval", "ready", "human"));
        assert_eq!(row.map(|r| r["stage"].clone()), Some("deploy".into()));
        assert!(decision_row(&intent("", "ready", "human")).is_some());
    }

    #[test]
    fn decision_row_delegated_policy_returns_none() {
        assert_eq!(
            decision_row(&intent("awaiting_approval", "ready", "delegated")),
            None
        );
    }

    #[test]
    fn decision_row_pending_status_returns_none() {
        assert_eq!(
            decision_row(&intent("awaiting_approval", "pending", "human")),
            None
        );
    }

    #[test]
    fn decision_row_runner_running_returns_none() {
        assert_eq!(decision_row(&intent("running", "ready", "human")), None);
    }

    #[test]
    fn gate_body_approve_trims_reason() {
        assert_eq!(
            gate_body("deploy", Decision::Approve, Some("fnv1a64:abc"), "  ok  "),
            Ok(
                serde_json::json!({"stage": "deploy", "decision": "approve", "revision": "fnv1a64:abc", "reason": "ok"})
            )
        );
    }

    #[test]
    fn gate_body_approve_empty_reason_is_null() {
        let body = gate_body("deploy", Decision::Approve, Some("fnv1a64:abc"), "").unwrap();
        assert_eq!(
            body.to_string(),
            r#"{"stage":"deploy","decision":"approve","revision":"fnv1a64:abc","reason":null}"#
        );
    }

    #[test]
    fn gate_body_reject_blank_reason_is_reason_required() {
        assert_eq!(
            gate_body("deploy", Decision::Reject, Some("fnv1a64:abc"), "   "),
            Err(REASON_REQUIRED)
        );
        assert_eq!(
            gate_body("deploy", Decision::Reject, None, " fix X ").map(|b| b["reason"].clone()),
            Ok("fix X".into())
        );
    }

    #[test]
    fn stage_cards_open_the_current_report_else_the_last() {
        let intent = |stage: &str| {
            serde_json::json!({"stage": stage, "stages": [
                {"stage": "plan", "status": "approved", "artifact": "intent.md"},
                {"stage": "design", "status": "skipped", "artifact": "-"},
                {"stage": "build", "status": "pending", "artifact": "plan.md"},
                {"stage": "test", "status": "pending", "artifact": "-"}]})
        };
        let (cards, at) = stage_cards(&intent("build"));
        let open: Vec<bool> = cards.iter().map(|c| c.1).collect();
        assert_eq!(open, [true, true, true, false, false, false]);
        assert_eq!(at, Some(2));
        assert_eq!(stage_cards(&intent("plan")).1, Some(0));
        assert_eq!(stage_cards(&intent("test")).1, Some(2));
        assert_eq!(stage_cards(&Value::Null).1, None);
    }

    /// AC26: a running first Build has images and no report yet.
    #[test]
    fn card_with_images_opens_without_report() {
        let intent = |proof: Value| {
            serde_json::json!({"stage": "build", "stages": [
                {"stage": "plan", "status": "approved", "artifact": "intent.md"},
                {"stage": "build", "status": "pending", "artifact": "-", "proof": proof}]})
        };
        for proof in [
            serde_json::json!({"images": {"current": 3, "older": 0, "too_large": 0}, "mockups": 0}),
            serde_json::json!({"images": {"current": 0, "older": 0, "too_large": 1}, "mockups": 0}),
            serde_json::json!({"images": {"current": 0, "older": 0, "too_large": 0}, "mockups": 1}),
        ] {
            assert_eq!(stage_cards(&intent(proof)).1, Some(2));
        }
        let none =
            serde_json::json!({"images": {"current": 0, "older": 0, "too_large": 0}, "mockups": 0});
        assert_eq!(stage_cards(&intent(none)).1, Some(0));
    }

    #[test]
    fn megabytes_drops_a_zero_and_keeps_a_part() {
        assert_eq!(megabytes(26 * 1024 * 1024), "26 MB");
        assert_eq!(megabytes(20 * 1024 * 1024 + 105_000), "20.1 MB");
    }

    #[test]
    fn compact_negative_zero_prints_zero() {
        assert_eq!(compact(-0.0), "0");
        assert_eq!(compact(0.0), "0");
        assert_eq!(compact(-0.4), "0");
        assert_eq!(compact(-1500.0), "-1.5K");
    }

    fn row(id: &str, runner: &str) -> Value {
        serde_json::json!({"id": id, "title": id.to_uppercase(), "stage": "build", "status": "pending", "repos": [], "runner": runner})
    }

    #[test]
    fn needs_you_orders_awaiting_blocked_ready() {
        let tasks = serde_json::json!([
            {"id": "t-0001", "title": "One", "intents": ["a", "b"], "suggest_done": false,
             "intents_detail": [row("a", "blocked"), row("b", "awaiting_approval")]},
            {"id": "t-0002", "title": "Two", "intents": ["x", "y"], "suggest_done": true,
             "intents_detail": [row("x", "done"), row("y", "done")]},
            {"id": "t-0003", "title": "Three", "intents": ["c"], "suggest_done": false,
             "intents_detail": [row("c", "awaiting_approval")]},
        ]);

        let items = needs_you(&tasks);

        let order: Vec<(Need, &str)> = items.iter().map(|i| (i.need, i.id.as_str())).collect();
        assert_eq!(
            order,
            [
                (Need::Awaiting, "b"),
                (Need::Awaiting, "c"),
                (Need::Blocked, "a"),
                (Need::ReadyToClose, "t-0002"),
            ]
        );
        assert_eq!(
            items[0],
            NeedItem {
                need: Need::Awaiting,
                id: "b".into(),
                title: "B".into(),
                stage: "build".into(),
                task_id: "t-0001".into(),
                task_title: "One".into(),
                intents: 0,
                reason: String::new(),
                notice: None,
                situation: None,
            }
        );
        assert_eq!((items[3].title.as_str(), items[3].intents), ("Two", 2));
    }

    #[test]
    fn needs_you_nothing_waiting_is_empty() {
        let quiet = serde_json::json!([{"id": "t-0001", "title": "One", "intents": [], "suggest_done": false}]);
        assert_eq!(needs_you(&quiet), []);
        assert_eq!(needs_you(&Value::Null), []);
        assert_eq!(needs_you(&serde_json::json!({})), []);
    }

    #[test]
    fn rail_label_you_blocked_plain_unreadable() {
        assert_eq!(
            rail_label("deploy", RailState::Waiting),
            ("deploy · you".to_owned(), "text-warn")
        );
        assert_eq!(
            rail_label("test", RailState::Blocked),
            ("test · blocked".to_owned(), "text-err-text")
        );
        assert_eq!(
            rail_label("build", RailState::Current),
            ("build".to_owned(), "text-muted")
        );
        assert_eq!(
            rail_label("", RailState::Blocked),
            ("unreadable".to_owned(), "text-muted")
        );
    }

    /// AC13 / Q3: the preview sentence and the human-gate count for each policy shape.
    #[test]
    fn policy_preview_describes_the_gate_policy() {
        let d = "delegated";
        let h = "human";
        let case = |g: [&str; 6]| policy_preview(&g);
        assert_eq!(
            case([d, d, d, d, h, h]),
            (
                "Runs go Plan → Test unattended, then wait for you at Deploy and Maintain".into(),
                "2 human gates per intent (default).".into()
            )
        );
        assert_eq!(
            case([d; 6]),
            (
                "Runs go Plan → Maintain unattended and never wait for you".into(),
                "0 human gates per intent.".into()
            )
        );
        assert_eq!(
            case([d, d, d, d, d, h]),
            (
                "Runs go Plan → Deploy unattended, then wait for you at Maintain".into(),
                "1 human gate per intent.".into()
            )
        );
        assert_eq!(
            case([h; 6]),
            (
                "Runs wait for you at Plan, Design, Build, Test, Deploy and Maintain".into(),
                "6 human gates per intent.".into()
            )
        );
        assert_eq!(
            case([d, h, d, d, d, d]),
            (
                "Runs go Plan unattended, then wait for you at Design".into(),
                "1 human gate per intent.".into()
            )
        );
    }

    /// The `runner_block` of AC-B1: a Build stage timeout before any block was recorded.
    fn stage_timeout_block() -> Value {
        serde_json::json!({"kind": "stage_timeout", "stage": "build", "timeout": "30m", "count": 0,
            "last_at": "2026-12-20T14:07:00Z", "retries": 1, "spawns": 7, "plan_accepts": 6,
            "log": "runs/build-7.log"})
    }

    /// AC-B3 (R6): every kind has a headline and at least one next step.
    #[test]
    fn block_notice_every_kind_has_headline_and_next_step() {
        for kind in [
            "stage_timeout",
            "session_exit",
            "repos_change",
            "stopped",
            "restarted",
            "push_workflow_login",
            "push_workflow_token",
            "push_failed",
            "commit_failed",
            "other",
        ] {
            let block = serde_json::json!({"kind": kind, "stage": "test", "timeout": "1m", "count": 1,
                "last_at": "2026-12-20T14:07:00Z", "retries": 0, "spawns": 1, "plan_accepts": 0, "log": null});
            for reason in ["why", ""] {
                let n = block_notice(&block, reason).expect(kind);
                assert!(!n.headline.is_empty(), "{kind}");
                assert!(!n.next_steps.is_empty(), "{kind}");
            }
        }
    }

    /// AC-B3 (R6): an unknown block shows the runner's own reason.
    #[test]
    fn block_notice_other_uses_raw_reason() {
        let block =
            serde_json::json!({"kind": "other", "stage": "build", "log": "runs/build-1.log"});
        let n = block_notice(&block, "cannot prepare worktree").unwrap();
        assert_eq!(n.headline, "cannot prepare worktree");
        assert!(n
            .next_steps
            .iter()
            .any(|s| s.label.contains("runs/build-1.log")));
    }

    /// AC-B3 (R6): no block info, no notice.
    #[test]
    fn block_notice_null_block_is_none() {
        assert_eq!(block_notice(&Value::Null, "x"), None);
    }

    /// AC-B2 (R6): a legacy stage timeout states retries, spawns and the repeated plan
    /// acceptance; with recorded blocks it states their count and the last time.
    #[test]
    fn block_notice_stage_timeout_legacy_and_counted_facts() {
        let n = block_notice(&stage_timeout_block(), "stage_timeout 30m exceeded").unwrap();
        assert_eq!(n.headline, "Build ran past the 30m limit and was stopped.");
        assert_eq!(
            n.facts,
            [
                "Retried 1 time; 7 sessions started at this stage",
                "The Build plan was accepted 6 times: each session started again from plan review."
            ]
        );
        assert_eq!(
            n.next_steps[0],
            NextStep {
                label: "Raise stage_timeout in Settings → Workflow (now 30m)".into(),
                href: Some("/settings#workflow")
            }
        );
        assert!(n
            .next_steps
            .iter()
            .any(|s| s.label.contains("runs/build-7.log")));

        let mut counted = stage_timeout_block();
        counted["count"] = serde_json::json!(2);
        counted["plan_accepts"] = serde_json::json!(1);
        let n = block_notice(&counted, "stage_timeout 30m exceeded").unwrap();
        assert_eq!(
            n.facts,
            [format!(
                "Blocked 2 times at build, last {}",
                fmt("2026-12-20T14:07:00Z", 0)
            )]
        );
    }

    /// R8: a blocked row's notice comes from its `runner_block` and `runner_reason`.
    #[test]
    fn needs_you_fills_blocked_notice() {
        let tasks = serde_json::json!([{"id": "t-1", "title": "T", "intents": ["a"], "intents_detail": [
            {"id": "a", "title": "A", "stage": "build", "runner": "blocked",
             "runner_reason": "stage_timeout 30m exceeded", "runner_block": stage_timeout_block()}
        ]}]);
        let items = needs_you(&tasks);
        let notice = items[0].notice.as_ref().expect("notice");
        assert!(notice.headline.starts_with("Build ran past"), "{notice:?}");
        let plain = serde_json::json!([{"id": "t-1", "title": "T", "intents": ["a"], "intents_detail": [
            {"id": "a", "title": "A", "stage": "build", "runner": "blocked", "runner_reason": "x"}
        ]}]);
        assert_eq!(needs_you(&plain)[0].notice, None);
    }

    #[test]
    fn needs_input_comes_first_with_reason() {
        let tasks = serde_json::json!([{"id": "t-1", "title": "T", "intents": ["a", "b"], "intents_detail": [
            {"id": "a", "title": "A", "stage": "build", "runner": "blocked", "runner_reason": "session exited 0"},
            {"id": "b", "title": "B", "stage": "test", "runner": "needs_input", "runner_reason": "waiting"}
        ]}]);
        let items = needs_you(&tasks);
        assert_eq!(
            items
                .iter()
                .map(|i| (i.need, i.id.as_str(), i.reason.as_str()))
                .collect::<Vec<_>>(),
            [
                (Need::Input, "b", "waiting"),
                (Need::Blocked, "a", "session exited 0")
            ]
        );
        assert_eq!(rail_state("pending", "needs_input"), RailState::Waiting);
        assert_eq!(badge_class("needs_input"), "badge warn");
    }

    #[test]
    fn decision_row_when_escalated_or_human() {
        let intent = |policy: &str, runner: Value| {
            serde_json::json!({
                "stage": "build", "runner": runner,
                "stages": [{"stage": "build", "status": "ready", "policy": policy}]
            })
        };
        assert!(decision_row(&intent("human", Value::Null)).is_some());
        assert!(decision_row(&intent("delegated", Value::Null)).is_none());
        let escalated = serde_json::json!({"state": "awaiting_approval", "reason": NO_DECISION});
        assert!(decision_row(&intent("delegated", escalated)).is_some());
        assert!(decision_row(&intent(
            "delegated",
            serde_json::json!({"state": "awaiting_approval"})
        ))
        .is_none());
        assert!(decision_row(&intent(
            "delegated",
            serde_json::json!({"state": "blocked"})
        ))
        .is_none());
    }

    #[test]
    fn pending_questions_and_answer_body() {
        let q = serde_json::json!({"questions": [], "answered_at": null});
        assert!(pending_questions(&serde_json::json!({"ask": {"questions": q}})).is_some());
        let done = serde_json::json!({"ask": {"questions": {"answered_at": "x"}}});
        assert!(pending_questions(&done).is_none());
        assert!(pending_questions(&serde_json::json!({"ask": {"questions": null}})).is_none());
        let picks = vec![
            ("env".to_owned(), vec!["Yes".to_owned()], String::new()),
            ("q2".to_owned(), vec![], " use CI ".to_owned()),
        ];
        assert_eq!(
            answer_body(&picks, " thanks ").unwrap(),
            serde_json::json!({"answers": {"env": {"choices": ["Yes"], "text": ""}, "q2": {"choices": [], "text": "use CI"}}, "note": "thanks"})
        );
        let missing = vec![("env".to_owned(), vec![], " ".to_owned())];
        assert_eq!(
            answer_body(&missing, "x"),
            Err("Answer every question first.")
        );
        assert_eq!(answer_body(&[], " "), Err("Write a reply first."));
        assert_eq!(
            answer_body(&[], "go on").unwrap(),
            serde_json::json!({"answers": {}, "note": "go on"})
        );
    }

    #[test]
    fn approve_body_requires_reason_only_with_risks() {
        assert!(approve_body("deploy", Some("r"), "", &[]).is_ok());
        assert_eq!(
            approve_body("deploy", Some("r"), "  ", &["CI failing"]),
            Err(REASON_REQUIRED_OVERRIDE)
        );
        let b = approve_body("deploy", Some("r"), "known flaky", &["CI failing"]).unwrap();
        assert_eq!(b["decision"], "approve");
        assert_eq!(b["reason"], "known flaky");
    }

    #[test]
    fn back_body_needs_reason_and_carries_to() {
        assert_eq!(
            back_body("deploy", Some("r"), "build", " "),
            Err(REASON_REQUIRED_BACK)
        );
        assert_eq!(
            back_body("deploy", Some("r"), "build", " fix CI ").unwrap(),
            serde_json::json!({"stage": "deploy", "decision": "back", "revision": "r", "to": "build", "reason": "fix CI"})
        );
    }

    #[test]
    fn earlier_stages_latest_first() {
        assert_eq!(
            earlier_stages("deploy"),
            ["test", "build", "design", "plan"]
        );
        assert!(earlier_stages("plan").is_empty());
    }

    #[test]
    fn ci_rollup_and_risks() {
        use serde_json::json;
        let repos = |cis: &[Value]| json!(cis.iter().map(|c| json!({"ci": c})).collect::<Vec<_>>());
        assert_eq!(ci_rollup(&repos(&[json!(null), json!("none")])), "none");
        assert_eq!(
            ci_rollup(&repos(&[json!("pass"), json!("pending")])),
            "pending"
        );
        assert_eq!(
            ci_rollup(&repos(&[json!("pending"), json!("fail")])),
            "fail"
        );
        let intent = json!({"repos": repos(&[json!("fail")]), "release_decision": "not-ready"});
        assert_eq!(
            deploy_risks(&intent),
            ["CI failing", "release decision not-ready"]
        );
        assert!(deploy_risks(
            &json!({"repos": repos(&[json!("pass")]), "release_decision": "ready"})
        )
        .is_empty());
    }

    #[test]
    fn ci_checks_and_merged_failing() {
        use serde_json::json;
        let repos = json!([
            {"name": "a", "ci": "fail", "pr": {"state": "merged"},
             "failed": [{"name": "rust", "url": "/a/actions/runs/1/job/2"}, {"name": "x", "url": null}]},
            {"name": "b", "ci": "fail", "pr": {"state": "open"}, "failed": []}
        ]);
        let c = ci_checks(&repos, "failed");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].2.as_deref(), Some("/a/actions/runs/1/job/2"));
        assert_eq!(c[1].2, None);
        let m = merged_failing(&repos);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0]["name"], "a");
    }

    /// The page knows every kind the server sends, and the limits and risks are the server's.
    #[cfg(feature = "ssr")]
    #[test]
    fn page_rules_mirror_the_server() {
        use dtech_aidlc_core::{pr_status, situation::Kind, task};
        use serde_json::json;
        let kinds: Vec<&str> = Kind::ALL.iter().map(|k| k.as_str()).collect();
        let known: Vec<&str> = SITUATIONS.iter().map(|s| s.kind).collect();
        assert_eq!(known, kinds);
        assert_eq!(DESCRIPTION_MAX, task::DESCRIPTION_MAX);
        let pr = json!({"state": "open"});
        for repo in [
            json!({"ahead": 0, "unpushed": 0}),
            json!({"ahead": 2, "unpushed": 1, "pr": pr, "ci": "fail"}),
            json!({"ahead": 2, "unpushed": 0, "pr": null}),
            json!({"ahead": 2, "unpushed": 0, "pr_error": "gh", "ci": "pending"}),
            json!({"ahead": null, "unpushed": null, "git_error": "no clone"}),
        ] {
            let d = json!({"repos": [repo], "release_decision": "not-ready"});
            assert_eq!(deploy_risks(&d), pr_status::deploy_risks(&d), "{d}");
        }
    }

    #[test]
    fn close_warning_names_what_is_left() {
        use serde_json::json;
        let repos = json!([
            {"name": "api", "ahead": 2, "unpushed": 2, "pr": null, "pr_error": null},
            {"name": "web", "ahead": 1, "unpushed": 1, "pr": null, "pr_error": null},
            {"name": "ops", "ahead": 1, "unpushed": 0, "pr": {"number": 3}, "pr_error": null},
        ]);
        assert_eq!(
            close_warning(&repos),
            "No pull request exists for api, web. 3 commits are not pushed."
        );
        let unknown =
            json!([{"name": "api", "ahead": 1, "unpushed": 0, "pr": null, "pr_error": "gh"}]);
        assert_eq!(
            close_warning(&unknown),
            "Pull request status unknown for api."
        );
        assert_eq!(
            close_warning(&json!([{"name": "a", "ahead": 0, "unpushed": 0}])),
            ""
        );
    }

    #[test]
    fn description_limit_is_named_before_sending() {
        let half = "\u{1ec7}".repeat(DESCRIPTION_MAX / 6);
        assert_eq!(
            (description_error(&half), description_count(&half)),
            (None, None)
        );
        let near = "x".repeat(DESCRIPTION_MAX * 3 / 4);
        assert_eq!(
            description_count(&near).as_deref(),
            Some("49,152 of 65,536 bytes")
        );
        assert_eq!(description_error(&"x".repeat(DESCRIPTION_MAX)), None);
        assert_eq!(
            description_error(&"x".repeat(DESCRIPTION_MAX + 1)).as_deref(),
            Some("the description is 65,537 bytes; the limit is 65,536 bytes (64 KiB)")
        );
    }
}

/// The rules of `press`, `submit`, `after_load` and the action table, on intents as the server
/// sends them.
#[cfg(all(test, feature = "ssr"))]
mod decision_tests {
    use super::*;
    use crate::app::intent_status::samples::*;
    use serde_json::json;

    const REV: &str = "fnv1a64:a1b2c3d4e5f6";
    const DECIDES: [Form; 5] = [
        Form::Note,
        Form::Override,
        Form::Reject,
        Form::Back,
        Form::BackCi,
    ];

    fn gate(stage: &str, r: Value) -> Value {
        placed(intent(stage, "ready", run("awaiting_approval"), r))
    }

    fn shipped(ci: &str) -> Value {
        repo(pr("open"), json!(ci))
    }

    /// Commits that are not pushed and no PR: normal before Deploy.
    fn unshipped() -> Value {
        let mut r = repo(Value::Null, Value::Null);
        r["unpushed"] = json!(2);
        r
    }

    fn draft(text: &str, to: &str) -> Draft {
        Draft {
            text: text.to_owned(),
            to: to.to_owned(),
            answers: Vec::new(),
        }
    }

    fn unbound(mut s: Value) -> Value {
        s["stages"][0]["revision"] = Value::Null;
        s
    }

    fn go(decision: Decision, s: &Value) -> Press {
        press(decision, s, Review::Current, false, None)
    }

    fn try_submit(form: Form, s: &Value, d: &Draft) -> Result<(&'static str, Value), &'static str> {
        submit(form, s, d, Review::Current, false)
    }

    type Row = (&'static str, Option<(Act, &'static str)>, IntentTab);

    /// AC5: the Kind table of the spec, written out.
    #[test]
    fn situations_have_the_primary_and_tab_of_the_spec() {
        use Act::{
            Approve, CopyCommand, FollowUp, Open, OpenExtensions, OpenPr, Post, SendAnswers,
        };
        use IntentTab::{Changes, Log, Report};
        let retry = Some((Post("retry"), "Retry"));
        let push = Some((Post("retry"), "Retry push"));
        let reload = Some((Post("ci"), "Reload CI"));
        #[rustfmt::skip]
        let table: [Row; 27] = [
            ("closed_no_pr", None, Changes),
            ("closed", None, Report),
            ("ci_failed_after_merge", Some((FollowUp, "Start follow-up intent")), Report),
            ("finished_no_pr", None, Changes),
            ("finished", None, Report),
            ("extensions_invalid", Some((OpenExtensions, "Open Extensions")), Report),
            ("running", None, Log),
            ("waiting_answers", Some((SendAnswers, "Send answers and continue")), Report),
            ("push_refused_workflow", push, Report),
            ("push_failed", push, Report),
            ("commit_failed", retry, Report),
            ("repos_change", Some((Open(Form::Back), "Go back to Design…")), Report),
            ("timed_out", retry, Log),
            ("interrupted", retry, Log),
            ("session_ended", retry, Log),
            ("blocked", retry, Log),
            ("paused", Some((Post("resume"), "Resume")), Log),
            ("sent_back", None, Report),
            ("queued", None, Log),
            ("ci_failed", Some((Open(Form::BackCi), "Back to Build with the CI failure…")), Report),
            ("ci_pending", reload, Report),
            ("ci_unknown", reload, Report),
            ("no_pr", Some((OpenPr, "Open draft PR")), Report),
            ("decide_in_terminal", Some((CopyCommand, "Copy command")), Report),
            ("waiting_approval", Some((Approve, "Approve")), Report),
            ("in_review", None, Report),
            ("not_started", Some((Post("run"), "Run")), Report),
        ];
        for (s, row) in SITUATIONS.iter().zip(table) {
            assert_eq!((s.kind, s.primary, s.tab), row);
        }
    }

    /// The Kind table of the spec: what is beside the primary button and what is in the menu.
    #[test]
    fn actions_every_kind_match_the_table() {
        let labels = |list: &[Action]| {
            let list: Vec<&str> = list.iter().map(|a| a.label.as_str()).collect();
            list.join(" | ")
        };
        let gate = "Approve anyway… | Go back… | Reject…";
        let wip = "Commit, PR or close…";
        #[rustfmt::skip]
        let table: [(&str, &str, String); 27] = [
            ("closed_no_pr", "", String::new()),
            ("closed", "", String::new()),
            ("ci_failed_after_merge", gate, format!("Pause | {wip}")),
            ("finished_no_pr", "", String::new()),
            ("finished", "", String::new()),
            ("extensions_invalid", "", format!("Go back… | Pause | {wip}")),
            ("running", "Pause", format!("Go back… | {wip}")),
            ("waiting_answers", "Add a note… | Go back instead…", format!("Pause | {wip}")),
            ("push_refused_workflow", "", format!("Reply… | Go back… | Pause | {wip}")),
            ("push_failed", "", format!("Reply… | Go back… | Pause | {wip}")),
            ("commit_failed", "", format!("Reply… | Go back… | Pause | {wip}")),
            ("repos_change", "Retry", format!("Reply… | Pause | {wip}")),
            ("timed_out", "Reply… | Go back…", format!("Pause | {wip}")),
            ("interrupted", "Reply… | Go back…", format!("Pause | {wip}")),
            ("session_ended", "Reply… | Go back…", format!("Pause | {wip}")),
            ("blocked", "Reply… | Go back…", format!("Pause | {wip}")),
            ("paused", "Go back…", wip.to_owned()),
            ("sent_back", "Pause", format!("Go back… | {wip}")),
            ("queued", "Pause", format!("Go back… | {wip}")),
            ("ci_failed", "Approve anyway… | Reject…", format!("Pause | {wip}")),
            ("ci_pending", gate, format!("Pause | {wip}")),
            ("ci_unknown", gate, format!("Pause | {wip}")),
            ("no_pr", gate, format!("Pause | {wip}")),
            ("decide_in_terminal", "Go back…", format!("Pause | {wip}")),
            ("waiting_approval", "Add a note… | Go back… | Reject…", format!("Pause | {wip}")),
            ("in_review", "", format!("Go back… | Run | {wip}")),
            ("not_started", "", wip.to_owned()),
        ];
        for ((kind, s, _), (named, visible, menu)) in every_kind().into_iter().zip(table) {
            let a = actions(&placed(s));
            assert_eq!(kind, named);
            assert_eq!(labels(&a.visible), visible, "{kind}");
            assert_eq!(labels(&a.menu), menu, "{kind}");
        }
    }

    /// AC9
    #[test]
    fn press_clean_approve_ignores_hidden_drafts() {
        // `press` gets no draft at all, so a hidden one cannot be in the body.
        let sent = go(Decision::Approve, &gate("deploy", shipped("pass")));
        let body =
            json!({"stage": "deploy", "decision": "approve", "revision": REV, "reason": null});
        assert_eq!(sent, Press::Send("gate", body));
    }

    #[test]
    fn sent_text_leaves_out_the_draft_of_a_closed_form() {
        for form in Form::ALL {
            let sent = |open| sent_text(form, open, "hidden".to_owned());
            assert_eq!(sent(Some(form)), "hidden", "{form:?}");
            assert_eq!(sent(None), "", "{form:?}");
            for other in Form::ALL.into_iter().filter(|f| *f != form) {
                assert_eq!(sent(Some(other)), "", "{form:?} while {other:?} is open");
            }
        }
    }

    /// AC10
    #[test]
    fn press_with_risk_opens_override() {
        let mut not_ready = gate("deploy", shipped("pass"));
        not_ready["release_decision"] = json!("not-ready");
        for s in [
            gate("deploy", shipped("fail")),
            gate("deploy", shipped("pending")),
            gate("deploy", unshipped()),
            not_ready,
        ] {
            assert_eq!(go(Decision::Approve, &s), Press::Open(Form::Override));
            assert_eq!(
                try_submit(Form::Override, &s, &draft("  ", "")),
                Err(REASON_REQUIRED_OVERRIDE)
            );
            let (route, body) =
                try_submit(Form::Override, &s, &draft(" known flake ", "")).unwrap();
            assert_eq!((route, &body["reason"]), ("gate", &json!("known flake")));
            assert_eq!(body["revision"], REV);
        }
    }

    /// AC11
    #[test]
    fn press_reject_opens_form() {
        for r in [shipped("pass"), shipped("fail")] {
            let s = gate("deploy", r);
            assert_eq!(go(Decision::Reject, &s), Press::Open(Form::Reject));
        }
        let s = gate("test", shipped("pass"));
        assert_eq!(
            try_submit(Form::Reject, &s, &draft("", "")),
            Err(REASON_REQUIRED)
        );
    }

    #[test]
    fn press_without_revision_locked_changed_or_busy_does_nothing() {
        let s = gate("deploy", shipped("pass"));
        for decision in [Decision::Approve, Decision::Reject] {
            for (s, review, busy) in [
                (unbound(s.clone()), Review::Current, false),
                (s.clone(), Review::Locked, false),
                (s.clone(), Review::Changed, false),
                (s.clone(), Review::Current, true),
                (
                    placed(intent("test", "pending", run("queued"), json!({}))),
                    Review::Current,
                    false,
                ),
            ] {
                let got = press(decision, &s, review, busy, None);
                assert_eq!(got, Press::Nothing, "{decision:?} {review:?} {busy}");
            }
        }
    }

    #[test]
    fn press_key_with_open_form_never_sends() {
        for s in [
            gate("deploy", shipped("pass")),
            gate("deploy", shipped("fail")),
            gate("build", unshipped()),
        ] {
            for form in Form::ALL {
                for decision in [Decision::Approve, Decision::Reject] {
                    let got = press(decision, &s, Review::Current, false, Some(form));
                    assert!(!matches!(got, Press::Send(..)), "{form:?} {got:?}");
                }
            }
        }
        let clean = gate("test", shipped("pass"));
        let a = press(
            Decision::Approve,
            &clean,
            Review::Current,
            false,
            Some(Form::Note),
        );
        assert_eq!(a, Press::Nothing);
    }

    /// AC9, AC10: only Deploy asks about pushes, PRs and CI.
    #[test]
    fn press_at_build_and_test_ignores_deploy_risks() {
        for r in [unshipped(), shipped("fail"), shipped("pending")] {
            for stage in ["build", "test"] {
                let s = gate(stage, r.clone());
                assert!(gate_risks(&s).is_empty(), "{stage}");
                let Press::Send("gate", body) = go(Decision::Approve, &s) else {
                    panic!("{stage}: not sent");
                };
                assert_eq!(body["reason"], Value::Null);
                assert!(
                    try_submit(Form::Note, &s, &draft("", "")).is_ok(),
                    "{stage}"
                );
            }
            let s = gate("deploy", r);
            assert_eq!(gate_risks(&s), deploy_risks(&s));
            assert_eq!(go(Decision::Approve, &s), Press::Open(Form::Override));
            assert!(try_submit(Form::Override, &s, &draft("", "")).is_err());
        }
    }

    #[test]
    fn submit_every_form_without_revision_locked_changed_or_busy_sends_nothing() {
        let s = gate("deploy", shipped("fail"));
        let full = draft("because", "build");
        for form in DECIDES {
            assert!(try_submit(form, &s, &full).is_ok(), "{form:?}");
            for (s, review, busy) in [
                (unbound(s.clone()), Review::Current, false),
                (s.clone(), Review::Locked, false),
                (s.clone(), Review::Changed, false),
                (s.clone(), Review::Current, true),
            ] {
                let got = submit(form, &s, &full, review, busy);
                assert!(got.is_err(), "{form:?} {review:?} {busy}: {got:?}");
                assert!(may_send(form, &s, review, busy).is_err());
            }
        }
        // An answer has no revision: only a request on its way stops it.
        let reply = submit(Form::Reply, &s, &full, Review::Locked, false);
        assert_eq!(reply.unwrap().0, "answer");
        assert!(submit(Form::Reply, &s, &full, Review::Current, true).is_err());
    }

    /// The form opened at a clean gate, then CI started to fail.
    #[test]
    fn submit_note_with_a_new_risk_requires_a_reason() {
        let clean = gate("deploy", shipped("pass"));
        assert!(try_submit(Form::Note, &clean, &draft("", "")).is_ok());
        let failing = gate("deploy", shipped("fail"));
        assert_eq!(
            try_submit(Form::Note, &failing, &draft("", "")),
            Err(REASON_REQUIRED_OVERRIDE)
        );
        assert!(try_submit(Form::Note, &failing, &draft("known", "")).is_ok());
    }

    fn load(asked: bool, stage_changed: bool, revision_changed: bool, work_open: bool) -> Load {
        Load {
            asked,
            stage_changed,
            revision_changed,
            work_open,
        }
    }

    const REVIEWS: [Review; 3] = [Review::Current, Review::Locked, Review::Changed];

    #[test]
    fn after_load_asked_releases_the_lock() {
        for review in REVIEWS {
            for (changed, work) in [(false, false), (true, false), (true, true)] {
                let l = load(true, false, changed, work);
                assert_eq!(after_load(review, l), Review::Current);
            }
        }
    }

    #[test]
    fn after_load_new_revision_with_work_open_is_changed() {
        let l = load(false, false, true, true);
        assert_eq!(after_load(Review::Current, l), Review::Changed);
    }

    #[test]
    fn after_load_new_revision_without_work_is_current() {
        let l = load(false, false, true, false);
        assert_eq!(after_load(Review::Current, l), Review::Current);
        let same = load(false, false, false, true);
        assert_eq!(after_load(Review::Current, same), Review::Current);
    }

    #[test]
    fn after_load_background_never_releases_locked_or_changed() {
        for work in [false, true] {
            let same = load(false, false, false, work);
            let new = load(false, false, true, work);
            assert_eq!(after_load(Review::Locked, same), Review::Locked);
            assert_eq!(after_load(Review::Locked, new), Review::Changed);
            assert_eq!(after_load(Review::Changed, same), Review::Changed);
            assert_eq!(after_load(Review::Changed, new), Review::Changed);
        }
    }

    #[test]
    fn after_load_stage_change_is_current() {
        for review in REVIEWS {
            let l = load(false, true, true, true);
            assert_eq!(after_load(review, l), Review::Current);
        }
    }

    /// AC12, over every kind: a waiting decision goes back through the gate with its revision.
    #[test]
    fn back_request_at_a_gate_uses_gate_with_revision() {
        let mut waiting = 0;
        for (kind, s, _) in every_kind() {
            let s = placed(s);
            let Some(stage) = decision_stage(&s) else {
                continue;
            };
            waiting += 1;
            let (route, body) = back_request(&s, "build", " fix it ").unwrap();
            assert_eq!(route, "gate", "{kind}");
            let expected = json!({"stage": stage, "decision": "back", "revision": REV,
                "to": "build", "reason": "fix it"});
            assert_eq!(body, expected, "{kind}");
        }
        assert!(waiting >= 6, "{waiting} kinds wait for a decision");
    }

    #[test]
    fn back_request_without_a_decision_uses_back() {
        for (kind, s, _) in every_kind() {
            let s = placed(s);
            if decision_row(&s).is_some() {
                continue;
            }
            let (route, body) = back_request(&s, "plan", "redo").unwrap();
            assert_eq!(route, "back", "{kind}");
            let expected = json!({"from": s["stage"], "to": "plan", "reason": "redo"});
            assert_eq!(body, expected, "{kind}");
            assert_eq!(back_request(&s, "plan", " "), Err(REASON_REQUIRED_BACK));
        }
    }

    #[test]
    fn back_request_waiting_decision_without_revision_is_refused() {
        for (kind, s, _) in every_kind() {
            let s = placed(s);
            if decision_row(&s).is_some() {
                let got = back_request(&unbound(s), "build", "fix");
                assert_eq!(got, Err(NO_REVISION), "{kind}");
            }
        }
    }

    #[test]
    fn back_default_is_build_at_deploy_design_for_repos_else_the_stage_before() {
        let of = |kind: &str| {
            let s = every_kind().into_iter().find(|c| c.0 == kind).unwrap().1;
            back_default(&placed(s))
        };
        assert_eq!(of("ci_failed"), "build");
        assert_eq!(of("no_pr"), "build");
        assert_eq!(of("repos_change"), "design");
        assert_eq!(of("waiting_approval"), "build");
        assert_eq!(of("push_failed"), "test");
        assert_eq!(of("not_started"), "");
    }

    /// AC14: each link of the page has a place that opens.
    #[test]
    fn holder_names_the_place_of_every_link() {
        let kind = |kind: &str| placed(every_kind().into_iter().find(|c| c.0 == kind).unwrap().1);
        let running = kind("running");
        for (id, place) in [
            ("status", Holder::Page),
            ("report", Holder::Tab(IntentTab::Report)),
            ("changes", Holder::Tab(IntentTab::Changes)),
            ("live-log", Holder::Tab(IntentTab::Log)),
            ("wip", Holder::Wip),
            ("go-back", Holder::Form(Form::Back)),
            ("answer", Holder::Tab(IntentTab::History)),
        ] {
            assert_eq!(holder(id, &running), Some(place), "{id}");
        }
        assert_eq!(
            holder("answer", &kind("waiting_answers")),
            Some(Holder::Page)
        );
        assert_eq!(
            holder("answer", &kind("blocked")),
            Some(Holder::Form(Form::Reply))
        );
        assert_eq!(
            holder("go-back", &kind("ci_failed")),
            Some(Holder::Form(Form::BackCi))
        );
        assert_eq!(holder("token", &running), None);
    }
}
