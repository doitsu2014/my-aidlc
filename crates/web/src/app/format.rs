//! Pure presentation helpers ported from the old app.js. They compile under both features and are
//! tested natively. Times are shown in the browser's local time: the client passes its UTC offset.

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

/// The rows one page shows: `start..end` of the list, and where the page sits.
#[derive(Debug, PartialEq)]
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

/// A revision for display: the hash part, 10 characters, or `-`.
pub fn short(rev: Option<&str>) -> String {
    match rev {
        Some(r) if !r.is_empty() => r.trim_start_matches("fnv1a64:").chars().take(10).collect(),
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
pub fn token_deltas(events: &[serde_json::Value]) -> Vec<Delta> {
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
pub fn progress(list: &[&serde_json::Value]) -> (&'static str, RailState, String) {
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
        RailState::Blocked => (format!("{stage} · blocked"), "text-err"),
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
pub fn type_chip(task: &serde_json::Value) -> Option<(&'static str, &'static str)> {
    TASK_TYPES
        .iter()
        .find(|(value, ..)| task["type"] == *value)
        .map(|&(_, label, class)| (label, class))
}

/// Whether the Board's type filter shows `task`: `""` (All) shows every task, untyped ones
/// included; a type shows only the tasks of that type.
pub fn type_matches(task: &serde_json::Value, filter: &str) -> bool {
    filter.is_empty() || task["type"] == filter
}

/// The Needs-you inbox of a `/api/tasks` list: intents with questions, then intents awaiting
/// approval, then blocked intents, then tasks ready to close; each group in list order (task, then the task's intent order).
pub fn needs_you(tasks: &serde_json::Value) -> Vec<NeedItem> {
    let tasks = tasks.as_array().map(Vec::as_slice).unwrap_or_default();
    let text = |v: &serde_json::Value| v.as_str().unwrap_or("").to_owned();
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
fn capitalised(word: &str) -> String {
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
pub fn block_notice(block: &serde_json::Value, reason: &str) -> Option<BlockNotice> {
    let kind = block["kind"].as_str()?;
    let stage = block["stage"].as_str().unwrap_or("");
    let stage_name = capitalised(stage);
    let num = |k: &str| block[k].as_u64().unwrap_or(0);
    let log = block["log"].as_str().filter(|l| !l.is_empty());
    let read_log = |what: &str| log.map(|l| step(format!("{what} ({l})"), None));
    let retry = || step("Retry runs the stage again", None);
    let mut facts = Vec::new();
    let mut next_steps = Vec::new();
    let headline = match kind {
        "stage_timeout" => {
            let timeout = block["timeout"].as_str().unwrap_or("");
            facts.push(match (num("count"), block["last_at"].as_str()) {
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
            });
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
            format!(
                "The {stage_name} session ran past the {timeout} stage timeout and was stopped."
            )
        }
        "session_exit" => {
            next_steps.push(step(
                "Read its last message below, then reply or retry",
                None,
            ));
            next_steps.extend(read_log("The session log"));
            format!(
                "The {stage_name} session ended without reporting its stage or asking a question."
            )
        }
        "repos_change" => {
            next_steps.push(step(
                "Copy the back command in the Runner panel and run it in a terminal",
                None,
            ));
            "Build needs a different repo set than Design chose.".to_owned()
        }
        "stopped" => {
            next_steps.push(step("Retry to run it again", None));
            format!("The {stage_name} session was stopped because the app exited.")
        }
        "restarted" => {
            next_steps.push(step("Retry to run it again", None));
            format!(
                "The app restarted while the {stage_name} session was running, so it was stopped."
            )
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

/// The current stage row of an intent (`/api/intents/<id>`) when it waits on a human gate
/// decision: the runner is not running it, its status is `ready`, and its policy is `human` or
/// the runner handed it to a person because the loop's review made no decision.
pub fn decision_row(intent: &serde_json::Value) -> Option<serde_json::Value> {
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
pub fn pending_questions(intent: &serde_json::Value) -> Option<serde_json::Value> {
    let q = &intent["ask"]["questions"];
    (q.is_object() && q["answered_at"].is_null()).then(|| q.clone())
}

/// The `/answer` body from each question's `(id, choices, text)` and a note. Every question needs
/// a choice or text.
pub fn answer_body(
    picks: &[(String, Vec<String>, String)],
    note: &str,
) -> Result<serde_json::Value, &'static str> {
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

/// The stage rows that have an artifact (a path, not empty and not `-`), in stage order, and the
/// index of the tab to open: the `current` stage's, else the last, else 0.
pub fn artifact_tabs(rows: &[serde_json::Value], current: &str) -> (Vec<serde_json::Value>, usize) {
    let tabs: Vec<serde_json::Value> = rows
        .iter()
        .filter(|r| {
            r["artifact"]
                .as_str()
                .is_some_and(|a| !a.is_empty() && a != "-")
        })
        .cloned()
        .collect();
    let at = tabs
        .iter()
        .position(|r| r["stage"] == current)
        .unwrap_or(tabs.len().saturating_sub(1));
    (tabs, at)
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
) -> Result<serde_json::Value, &'static str> {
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
) -> Result<serde_json::Value, &'static str> {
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
) -> Result<serde_json::Value, &'static str> {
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
pub fn ci_rollup(repos: &serde_json::Value) -> &'static str {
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
pub fn deploy_risks(intent: &serde_json::Value) -> Vec<&'static str> {
    let mut risks = Vec::new();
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

/// `(repo, check name, url)` of each check listed under `key` (`failed` or `pending`). The server
/// (`pr_status`) passes only https URLs.
pub fn ci_checks(repos: &serde_json::Value, key: &str) -> Vec<(String, String, Option<String>)> {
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
pub fn merged_failing(repos: &serde_json::Value) -> Vec<serde_json::Value> {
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
    pub fn merge(&self, answer: &serde_json::Value) -> LiveLog {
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

    fn intent(runner: &str, status: &str, policy: &str) -> serde_json::Value {
        serde_json::json!({
            "stage": "deploy",
            "runner": if runner.is_empty() { serde_json::Value::Null } else { serde_json::json!({"state": runner}) },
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

    fn rows(artifacts: [&str; 4]) -> Vec<serde_json::Value> {
        ["plan", "design", "build", "test"]
            .iter()
            .zip(artifacts)
            .map(|(s, a)| serde_json::json!({"stage": s, "artifact": a}))
            .collect()
    }

    #[test]
    fn artifact_tabs_current_with_artifact_selects_it() {
        let (tabs, at) = artifact_tabs(&rows(["intent.md", "spec.md", "plan.md", "-"]), "build");
        let stages: Vec<_> = tabs.iter().map(|r| r["stage"].clone()).collect();
        assert_eq!(stages, ["plan", "design", "build"]);
        assert_eq!(at, 2);
    }

    #[test]
    fn artifact_tabs_current_without_artifact_selects_last() {
        let (tabs, at) = artifact_tabs(&rows(["intent.md", "spec.md", "plan.md", "-"]), "test");
        assert_eq!((tabs.len(), at), (3, 2));
    }

    #[test]
    fn artifact_tabs_none_is_empty_and_zero() {
        let (tabs, at) = artifact_tabs(&rows(["", "-", "-", "-"]), "plan");
        assert_eq!((tabs.len(), at), (0, 0));
    }

    #[test]
    fn compact_negative_zero_prints_zero() {
        assert_eq!(compact(-0.0), "0");
        assert_eq!(compact(0.0), "0");
        assert_eq!(compact(-0.4), "0");
        assert_eq!(compact(-1500.0), "-1.5K");
    }

    fn row(id: &str, runner: &str) -> serde_json::Value {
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
            }
        );
        assert_eq!((items[3].title.as_str(), items[3].intents), ("Two", 2));
    }

    #[test]
    fn needs_you_nothing_waiting_is_empty() {
        let quiet = serde_json::json!([{"id": "t-0001", "title": "One", "intents": [], "suggest_done": false}]);
        assert_eq!(needs_you(&quiet), []);
        assert_eq!(needs_you(&serde_json::Value::Null), []);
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
            ("test · blocked".to_owned(), "text-err")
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
    fn stage_timeout_block() -> serde_json::Value {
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
        assert_eq!(block_notice(&serde_json::Value::Null, "x"), None);
    }

    /// AC-B2 (R6): a legacy stage timeout states retries, spawns and the repeated plan
    /// acceptance; with recorded blocks it states their count and the last time.
    #[test]
    fn block_notice_stage_timeout_legacy_and_counted_facts() {
        let n = block_notice(&stage_timeout_block(), "stage_timeout 30m exceeded").unwrap();
        assert_eq!(
            n.headline,
            "The Build session ran past the 30m stage timeout and was stopped."
        );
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
        assert!(
            notice.headline.starts_with("The Build session ran past"),
            "{notice:?}"
        );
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
        let intent = |policy: &str, runner: serde_json::Value| {
            serde_json::json!({
                "stage": "build", "runner": runner,
                "stages": [{"stage": "build", "status": "ready", "policy": policy}]
            })
        };
        assert!(decision_row(&intent("human", serde_json::Value::Null)).is_some());
        assert!(decision_row(&intent("delegated", serde_json::Value::Null)).is_none());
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
        let repos = |cis: &[serde_json::Value]| {
            json!(cis.iter().map(|c| json!({"ci": c})).collect::<Vec<_>>())
        };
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
}
