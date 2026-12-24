//! Monitor, over `/api/events` and `/api/usage`: one repo filter and range in the page bar, and a
//! tab per question. Overview has the tiles, the activity chart and the agents; Intents the table
//! and the removal; Events the filters and the timeline of one intent; Sessions the token usage.
//! Data loads on the client, then every 5 s while Live is on.

use super::client::{focus, local, spawn, tz_offset_min, use_session, ApiError, NavLink, Session};
use super::format::RailState;
use super::format::{
    self, bucket_label, buckets, change, compact, dur, event_columns, full, intent_columns,
    intents_of, page_window, parse_ts, progress, removed_note, slot, token_deltas, PageWindow,
    Pick, STAGES,
};
use super::settings::{rows_of, text};
use super::sidebar::{HubInfo, RepoFilter};
use super::{
    dialog_keys, quoted, ui, use_mode, Badge, Keys, Modal, Mode, PageBar, Pager, StageChip,
    StageRail, Tab, TabPanel, Tabs,
};
use leptos::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

const LIMIT: usize = 5000;
const DAY: f64 = 86_400_000.0;
/// The intents on one page of their table.
const INTENTS_PAGE_SIZE: usize = 10;
const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_input_tokens",
    "cache_creation_input_tokens",
];
const TEXT_FIELDS: [&str; 10] = [
    "event",
    "trace_id",
    "span_id",
    "stage",
    "agent",
    "model",
    "via",
    "origin",
    "outcome",
    "session_id",
];

/// The four questions the page answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Overview,
    Intents,
    Events,
    Sessions,
}

/// The filter row; the picked intent has its own signal, `trace`.
#[derive(Clone, Default, PartialEq)]
struct Filters {
    outcome: String,
    event: String,
    agent: String,
    text: String,
}

/// One intents-table row.
#[derive(Clone, PartialEq)]
struct IntentRow {
    key: String,
    repo: String,
    id: String,
    /// The last event in the range, the count and the errors in the range.
    last: String,
    count: usize,
    errors: usize,
    usage: Option<Value>,
    /// The all-time rail and label from `format::progress`.
    stage: &'static str,
    state: RailState,
    label: String,
}

/// One timeline group: its head and its rows, each with its error flag.
type Group = (Vec<String>, Vec<(bool, Vec<String>)>);

/// What the page shows, computed from the loaded events (client) or empty (server render).
#[derive(Clone, Default, PartialEq)]
struct Model {
    /// Sessions, agent time, tokens, errors: value, full-value title, change text and class.
    tiles: Vec<(String, String, String, &'static str)>,
    labels: Vec<String>,
    sparks: Vec<Vec<f64>>,
    /// `(series index, name, data)`; index `top` is "Other".
    main: Vec<(usize, String, Vec<f64>)>,
    top: usize,
    /// The series are stages (Agent time by Stage), so they take the stage hues.
    by_stage: bool,
    hourly: bool,
    chart_empty: bool,
    agents: Vec<[String; 6]>,
    sessions: Vec<Value>,
    /// The newest last event first.
    intents: Vec<IntentRow>,
    owner_rows: Vec<Value>,
    /// The picked intent's runs of one span: the head `[span or "(no stage)", "hh:mm · length d"]`
    /// and the rows `[time, gap, event, agent, model, via, outcome, ms]` with their error flag.
    timeline: Vec<Group>,
    events: Vec<Value>,
    in_range: usize,
    trace_options: Vec<String>,
    event_options: Vec<String>,
    agent_options: Vec<String>,
}

fn ts_of(e: &Value) -> f64 {
    e["ts"].as_str().and_then(parse_ts).unwrap_or(f64::NAN)
}

fn is_err(e: &Value) -> bool {
    e["outcome"] == "error"
}

/// The intent key: `repo/id` under All repos, so the same id in two repos stays apart.
fn key(e: &Value, all: bool) -> String {
    if all {
        format!("{}/{}", text(&e["repo"]), text(&e["trace_id"]))
    } else {
        text(&e["trace_id"])
    }
}

fn pick<'a>(list: impl IntoIterator<Item = &'a Value>, p: Option<(f64, f64)>) -> Vec<&'a Value> {
    list.into_iter()
        .filter(|e| p.is_none_or(|(lo, hi)| (lo..hi).contains(&ts_of(e))))
        .collect()
}

fn agent_order(events: &[Value]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for e in events {
        let Some(a) = e["agent"].as_str().filter(|a| !a.is_empty()) else {
            continue;
        };
        if !seen.iter().any(|(x, _)| x == a) {
            seen.push((
                a.to_owned(),
                STAGES
                    .iter()
                    .position(|s| e["stage"] == *s)
                    .unwrap_or(STAGES.len()),
            ));
        }
    }
    seen.sort_by_key(|(_, i)| *i);
    seen.into_iter().map(|(a, _)| a).collect()
}

struct Inputs<'a> {
    events: &'a [Value],
    /// `repo/id` of the intents a person removed. They leave the list, never the totals.
    removed: &'a HashSet<String>,
    usage: &'a HashMap<String, Value>,
    repo: &'a str,
    f: &'a Filters,
    /// The picked intent key, `""` for none.
    trace: &'a str,
    range: u32,
    metric: &'a str,
    group: &'a str,
    sessions_q: &'a str,
    now: f64,
    offset: i32,
}

fn compute(i: Inputs) -> Model {
    let Inputs {
        events,
        removed,
        usage,
        repo,
        f,
        trace,
        range,
        metric,
        group,
        sessions_q,
        now,
        offset,
    } = i;
    let all = repo.is_empty();
    let span = f64::from(range) * DAY;
    let cur_p = (range > 0).then_some((now - span, now + 1.0));
    let prev_p = (range > 0).then_some((now - 2.0 * span, now - span));
    let ops: Vec<&Value> = events
        .iter()
        .filter(|e| e["event"] != "session.usage")
        .collect();
    let usage_ev: Vec<&Value> = events
        .iter()
        .filter(|e| e["event"] == "session.usage")
        .collect();
    let deltas = token_deltas(events);
    let pick_d = |p: Option<(f64, f64)>| {
        deltas
            .iter()
            .filter(|d| p.is_none_or(|(lo, hi)| (lo..hi).contains(&d.ts)))
            .collect::<Vec<_>>()
    };
    let (cur_ops, cur_usage, cur_deltas) = (
        pick(ops.iter().copied(), cur_p),
        pick(usage_ev.iter().copied(), cur_p),
        pick_d(cur_p),
    );
    let totals = |p| {
        let o = pick(ops.iter().copied(), p);
        let sessions: HashSet<&str> = pick(usage_ev.iter().copied(), p)
            .iter()
            .filter_map(|e| e["session_id"].as_str())
            .collect();
        (
            sessions.len() as f64,
            o.iter()
                .map(|e| e["ms"].as_f64().unwrap_or(0.0))
                .sum::<f64>(),
            pick_d(p).iter().map(|d| d.v).sum::<f64>(),
            o.iter().filter(|e| is_err(e)).count() as f64,
        )
    };
    let (s, ms, tok, errs) = totals(cur_p);
    let prev = prev_p.map(|p| totals(Some(p)));
    let chg = |c: f64, p: Option<f64>, inv: bool| change(c, p, inv);
    let tiles = vec![
        (
            format!("{s}"),
            String::new(),
            chg(s, prev.map(|p| p.0), false),
        ),
        (
            if ms == 0.0 { "0 ms".into() } else { dur(ms) },
            format!("{} ms", full(ms)),
            chg(ms, prev.map(|p| p.1), false),
        ),
        (compact(tok), full(tok), chg(tok, prev.map(|p| p.2), false)),
        (
            format!("{errs}"),
            String::new(),
            chg(errs, prev.map(|p| p.3), true),
        ),
    ]
    .into_iter()
    .map(|(v, t, (c, class))| (v, t, c, class))
    .collect();

    // Buckets: hourly within 2 days of data, else days over the range (or the data under All).
    let stamped: Vec<f64> = cur_ops
        .iter()
        .chain(cur_usage.iter())
        .map(|e| ts_of(e))
        .filter(|t| !t.is_nan())
        .collect();
    let (mut starts, mut hourly) = (Vec::new(), false);
    if let (Some(min), Some(max)) = (
        stamped.iter().copied().reduce(f64::min),
        stamped.iter().copied().reduce(f64::max),
    ) {
        hourly = max - min <= 2.0 * DAY;
        starts = if hourly || range == 0 {
            buckets(min, max, hourly, offset)
        } else {
            buckets(now - span, now, false, offset)
        };
    }
    let zeros = || vec![0.0; starts.len()];
    let (mut per_ms, mut per_err, mut per_tok) = (zeros(), zeros(), zeros());
    let mut seen: Vec<HashSet<String>> = vec![HashSet::new(); starts.len()];
    for e in &cur_ops {
        if let Some(i) = slot(&starts, ts_of(e)) {
            per_ms[i] += e["ms"].as_f64().unwrap_or(0.0);
            per_err[i] += f64::from(u8::from(is_err(e)));
        }
    }
    for e in &cur_usage {
        if let (Some(i), Some(sid)) = (slot(&starts, ts_of(e)), e["session_id"].as_str()) {
            seen[i].insert(sid.to_owned());
        }
    }
    for d in &cur_deltas {
        if let Some(i) = slot(&starts, d.ts) {
            per_tok[i] += d.v;
        }
    }
    let sparks = vec![
        seen.iter().map(|s| s.len() as f64).collect(),
        per_ms,
        per_tok.clone(),
        per_err,
    ];

    // Main chart: one stacked series per agent or stage (time) or session (tokens); the rest is Other.
    let top = if metric == "tokens" { 7 } else { 8 };
    let mut sets: BTreeMap<usize, (String, Vec<f64>)> = BTreeMap::new();
    let mut add = |si: usize, name: String, i: Option<usize>, v: f64| {
        if let Some(i) = i {
            sets.entry(si)
                .or_insert_with(|| (name, vec![0.0; starts.len()]))
                .1[i] += v;
        }
    };
    if metric == "ms" {
        let names: Vec<String> = if group == "stage" {
            STAGES.iter().map(|s| (*s).to_owned()).collect()
        } else {
            agent_order(events)
        };
        for e in &cur_ops {
            let k = names
                .iter()
                .position(|n| e[if group == "stage" { "stage" } else { "agent" }] == n.as_str());
            let si = k.filter(|k| *k < top).unwrap_or(top);
            add(
                si,
                if si < top {
                    names[si].clone()
                } else {
                    "Other".into()
                },
                slot(&starts, ts_of(e)),
                e["ms"].as_f64().unwrap_or(0.0),
            );
        }
    } else {
        let mut tot: Vec<(String, f64)> = Vec::new();
        for d in &cur_deltas {
            match tot.iter_mut().find(|(s, _)| *s == d.session) {
                Some((_, v)) => *v += d.v,
                None => tot.push((d.session.clone(), d.v)),
            }
        }
        tot.sort_by(|a, b| b.1.total_cmp(&a.1));
        for d in &cur_deltas {
            let k = tot.iter().position(|(s, _)| *s == d.session).unwrap_or(top);
            let si = k.min(top);
            add(
                si,
                if si < top {
                    d.session.chars().take(8).collect()
                } else {
                    "Other".into()
                },
                slot(&starts, d.ts),
                d.v,
            );
        }
    }
    let main = sets
        .into_iter()
        .map(|(si, (name, data))| (si, name, data))
        .collect();

    // Agents and models.
    let mut by_agent: Vec<(String, [String; 6], f64, f64, f64)> = Vec::new();
    for e in &cur_ops {
        let k = format!("{}\n{}", text(&e["agent"]), text(&e["model"]));
        let pos = match by_agent.iter().position(|a| a.0 == k) {
            Some(p) => p,
            None => {
                let agent = e["agent"].as_str().filter(|a| !a.is_empty());
                let stage = if agent.is_some() {
                    text(&e["stage"])
                } else {
                    String::new()
                };
                by_agent.push((
                    k,
                    [
                        stage,
                        agent.unwrap_or("(no agent)").to_owned(),
                        text(&e["model"]),
                        String::new(),
                        String::new(),
                        String::new(),
                    ],
                    0.0,
                    0.0,
                    0.0,
                ));
                by_agent.len() - 1
            }
        };
        let a = &mut by_agent[pos];
        a.2 += 1.0;
        a.3 += f64::from(u8::from(is_err(e)));
        a.4 += e["ms"].as_f64().unwrap_or(0.0);
    }
    let order = |a: &[String; 6]| {
        STAGES
            .iter()
            .position(|s| a[0] == *s)
            .unwrap_or(STAGES.len())
    };
    by_agent.sort_by(|a, b| {
        order(&a.1)
            .cmp(&order(&b.1))
            .then_with(|| a.1[2].cmp(&b.1[2]))
    });
    let agents = by_agent
        .into_iter()
        .map(|(_, mut r, n, err, ms)| {
            r[3] = format!("{n}");
            r[4] = format!("{err}");
            r[5] = format!("{ms}");
            r
        })
        .collect();

    // Sessions: the newest snapshot per session in the range.
    let mut by_session: Vec<&Value> = Vec::new();
    for e in &cur_usage {
        let Some(sid) = e["session_id"].as_str() else {
            continue;
        };
        match by_session.iter_mut().find(|s| s["session_id"] == sid) {
            // A bad ts never pins a stale row: the later file row wins unless it is older.
            Some(old) if ts_of(e).partial_cmp(&ts_of(old)) != Some(std::cmp::Ordering::Less) => {
                *old = e
            }
            Some(_) => {}
            None => by_session.push(e),
        }
    }
    by_session.sort_by(|a, b| ts_of(b).total_cmp(&ts_of(a)));
    let q = sessions_q.to_lowercase();
    let sessions = by_session
        .into_iter()
        .filter(|s| {
            q.is_empty()
                || [
                    text(&s["session_id"]),
                    text(&s["checkpoint"]),
                    outcome_of(s),
                    text(&s["usage_status"]),
                ]
                .join(" ")
                .to_lowercase()
                .contains(&q)
        })
        .cloned()
        .collect();

    // Intents.
    let mut by_trace: Vec<(String, Vec<&Value>)> = Vec::new();
    for e in events
        .iter()
        .filter(|e| e["trace_id"].as_str().is_some_and(|t| !t.is_empty()))
    {
        let k = key(e, all);
        match by_trace.iter_mut().find(|(x, _)| *x == k) {
            Some((_, list)) => list.push(e),
            None => by_trace.push((k, vec![e])),
        }
    }
    let mut intents: Vec<IntentRow> = by_trace
        .iter()
        .filter(|(_, list)| !removed.contains(&key(list[0], true)))
        .filter_map(|(k, list)| {
            let r = pick(list.iter().copied(), cur_p);
            let last = r.last()?;
            let n = r.iter().filter(|e| is_err(e)).count();
            let (stage, state, label) = progress(list);
            Some(IntentRow {
                key: k.clone(),
                repo: text(&list[0]["repo"]),
                id: text(&list[0]["trace_id"]),
                last: text(&last["ts"]),
                count: r.len(),
                errors: n,
                usage: usage.get(k).cloned(),
                stage,
                state,
                label,
            })
        })
        .collect();
    let last = |r: &IntentRow| parse_ts(&r.last).unwrap_or(f64::NEG_INFINITY);
    intents.sort_by(|a, b| last(b).total_cmp(&last(a)).then_with(|| a.key.cmp(&b.key)));
    let owner_rows = ["(unattributed)", "(shared)"]
        .iter()
        .flat_map(|o| usage.values().filter(move |u| u["owner"] == *o).cloned())
        .collect();

    // Timeline of the picked intent: runs of the same span.
    let mut timeline = Vec::new();
    if !trace.is_empty() {
        let mut steps: Vec<&Value> = by_trace
            .iter()
            .find(|(k, _)| *k == trace)
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        steps.sort_by(|a, b| ts_of(a).total_cmp(&ts_of(b)));
        let mut prev: Option<f64> = None;
        let mut i = 0;
        while i < steps.len() {
            let span = steps[i]["span_id"].clone();
            let run: Vec<&Value> = steps[i..]
                .iter()
                .take_while(|e| e["span_id"] == span)
                .copied()
                .collect();
            let t0 = ts_of(run[0]);
            let name = span
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("(no stage)")
                .to_owned();
            let head = vec![
                name,
                format!(
                    "{} · length {}",
                    &format::fmt_ms(t0, offset)[11..16],
                    dur(ts_of(run[run.len() - 1]) - t0)
                ),
            ];
            let mut rows = Vec::new();
            for e in &run {
                let t = ts_of(e);
                let gap = prev.map(|p| format!("+{}", dur(t - p))).unwrap_or_default();
                let outcome = text(&e["outcome"]);
                let ms = e["ms"].as_f64().map(dur).unwrap_or_default();
                rows.push((
                    is_err(e),
                    vec![
                        format::fmt_ms(t, offset),
                        gap,
                        text(&e["event"]),
                        text(&e["agent"]),
                        text(&e["model"]),
                        text(&e["via"]),
                        outcome,
                        ms,
                    ],
                ));
                prev = Some(t);
            }
            timeline.push((head, rows));
            i += run.len();
        }
    }

    // Events: newest 1000 that match the filters.
    let in_range = pick(events.iter(), cur_p);
    let needle = f.text.to_lowercase();
    let matches = |e: &Value| {
        (trace.is_empty()
            || (e["trace_id"].as_str().is_some_and(|t| !t.is_empty()) && key(e, all) == trace))
            && (f.outcome.is_empty() || e["outcome"] == f.outcome.as_str())
            && (f.event.is_empty() || e["event"] == f.event.as_str())
            && (f.agent.is_empty() || e["agent"] == f.agent.as_str())
            && (needle.is_empty()
                || TEXT_FIELDS
                    .iter()
                    .map(|k| text(&e[*k]))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
                    .contains(&needle))
    };
    let shown = in_range
        .iter()
        .rev()
        .filter(|e| matches(e))
        .take(1000)
        .map(|e| (*e).clone())
        .collect();

    let mut trace_options: Vec<String> = Vec::new();
    for (k, _) in &by_trace {
        trace_options.push(k.clone());
    }
    let mut event_options: Vec<String> = events
        .iter()
        .filter_map(|e| {
            e["event"]
                .as_str()
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    event_options.sort();
    Model {
        tiles,
        labels: starts
            .iter()
            .map(|t| bucket_label(*t, hourly, offset))
            .collect(),
        sparks,
        main,
        top,
        by_stage: metric == "ms" && group == "stage",
        hourly,
        chart_empty: stamped.is_empty()
            && cur_ops.is_empty()
            && cur_usage.is_empty()
            && !events.is_empty(),
        agents,
        sessions,
        intents,
        owner_rows,
        timeline,
        events: shown,
        in_range: in_range.len(),
        trace_options,
        event_options,
        agent_options: agent_order(events),
    }
}

/// One page of the intents table. The rows without an intent, "(unattributed)" and "(shared)", close
/// the last page.
fn intents_page(m: &Model, page: usize) -> (&[IntentRow], &[Value]) {
    let w = page_window(m.intents.len(), page, INTENTS_PAGE_SIZE);
    let last = w.page + 1 == w.pages;
    let owners = if last { m.owner_rows.as_slice() } else { &[] };
    (&m.intents[w.start..w.end], owners)
}

/// `Showing 11–14 of 14 · Page 2 of 2`.
fn showing(w: PageWindow, total: usize) -> String {
    if total == 0 {
        return "No intents in this range".to_owned();
    }
    format!(
        "Showing {}–{} of {total} · Page {} of {}",
        w.start + 1,
        w.end,
        w.page + 1,
        w.pages
    )
}

fn outcome_of(s: &Value) -> String {
    match s["outcome"].as_str() {
        Some(o) if !o.is_empty() => o.to_owned(),
        _ if s["usage_status"] == "available" => "ok".into(),
        _ => "error".into(),
    }
}

/// A token cell: unknown when null, ` *` on a partial usage row.
fn tok_cell(u: Option<&Value>, k: &str) -> AnyView {
    let v = u.map(|u| &u[k]).filter(|v| !v.is_null());
    let partial = u.is_some_and(|u| u["status"] == "partial") && v.is_some();
    let label = v
        .map(|v| full(v.as_f64().unwrap_or(0.0)) + if partial { " *" } else { "" })
        .unwrap_or_else(|| "unknown".into());
    let title = if partial {
        "some turns unknown; sum of known turns"
    } else {
        ""
    };
    let unknown = v.is_none();
    ui! { <td class="num" class:label=unknown title=title>{label}</td> }.into_any()
}

fn errors_cell(n: usize) -> impl IntoView {
    let label = if n == 0 {
        "0".to_owned()
    } else {
        format!("! {n} {}", if n == 1 { "error" } else { "errors" })
    };
    ui! { <td class="num" class:err={n > 0}>{label}</td> }
}

/// A row of toggle buttons (`aria-pressed`).
fn toggles(
    label: &'static str,
    sig: RwSignal<String>,
    options: &'static [(&'static str, &'static str)],
    disabled: Signal<bool>,
) -> impl IntoView {
    let buttons = options
        .iter()
        .map(|(v, text)| ui! { <button type="button" aria-pressed=move || (sig.get() == *v).to_string() disabled=disabled on:click=move |_| sig.set((*v).to_owned())>{*text}</button> })
        .collect_view();
    ui! { <div class="seg" role="group" aria-label=label>{buttons}</div> }
}

#[component]
pub fn MonitorView() -> impl IntoView {
    let session = use_session();
    let RepoFilter(repo) = expect_context::<RepoFilter>();
    let hub = use_context::<HubInfo>().map(|HubInfo(h)| h);
    let hub_mode = use_mode() == Mode::Hub;
    let events = RwSignal::new(Vec::<Value>::new());
    let usage = RwSignal::new(HashMap::<String, Value>::new());
    let msg = RwSignal::new(String::new());
    let range = RwSignal::new("30".to_owned());
    let metric = RwSignal::new("ms".to_owned());
    let group = RwSignal::new("agent".to_owned());
    let auto = RwSignal::new(true);
    let updated = RwSignal::new(String::new());
    let no_repos = RwSignal::new(false);
    let filters = RwSignal::new(Filters::default());
    // The intent whose events and timeline are shown, `""` for all.
    let trace = RwSignal::new(String::new());
    let view = RwSignal::new(View::Overview);
    let roots = RwSignal::new(Vec::<Value>::new());
    let sessions_q = RwSignal::new(String::new());
    let removed = RwSignal::new(HashSet::<String>::new());
    // The status of each intent of the open hub, by id.
    let statuses = RwSignal::new(HashMap::<String, String>::new());
    let hub_root = Memo::new(move |_| {
        hub.and_then(|h| h.get())
            .filter(|_| hub_mode)
            .map(|h| text(&h["root"]))
    });
    // Whether the rows of the open hub, the only ones a person can remove, are in view.
    let hub_in_view =
        Memo::new(move |_| hub_root.with(|h| h.as_ref().is_some_and(|h| in_view(&repo.get(), h))));

    let load = move || {
        let repo = repo.get_untracked();
        spawn(async move {
            let registry = match session.get("/api/settings/registry").await {
                Ok(v) => rows_of(&v["roots"]),
                Err(ApiError::Unauthorized) => return,
                Err(e) => return msg.set(e.to_string()),
            };
            let root = if repo.is_empty() {
                String::new()
            } else {
                format!("&root={repo}")
            };
            let data = match session
                .get(&format!("/api/events?limit={LIMIT}{root}"))
                .await
            {
                Ok(v) => v,
                Err(ApiError::Unauthorized) => return,
                Err(ApiError::Status(status, _)) => return msg.set(format!("Error {status}")),
                Err(e) => return msg.set(e.to_string()),
            };
            let list = rows_of(&data["events"]);
            // A failed usage fetch leaves the events working; the token cells then say unknown.
            let query = if repo.is_empty() {
                String::new()
            } else {
                format!("?root={repo}")
            };
            let mut map = HashMap::new();
            if let Ok(u) = session.get(&format!("/api/usage{query}")).await {
                for row in rows_of(&u["usage"]) {
                    let k = if repo.is_empty() {
                        format!("{}/{}", text(&row["repo"]), text(&row["owner"]))
                    } else {
                        text(&row["owner"])
                    };
                    map.insert(k, row);
                }
            }
            // Before the hub's name is known the rows may be in view, so ask then too.
            let ask = hub_mode
                && hub_root.with_untracked(|h| h.as_ref().is_none_or(|h| in_view(&repo, h)));
            if ask {
                if let Ok(v) = session.get("/api/intents").await {
                    let rows = rows_of(&v["intents"]);
                    let by_id = rows.iter().map(|i| (text(&i["id"]), text(&i["status"])));
                    statuses.set(by_id.collect());
                }
            }
            msg.set(String::new());
            no_repos.set(registry.is_empty());
            // An open list of options stays as it is.
            if roots.with_untracked(|r| *r != registry) {
                roots.set(registry);
            }
            updated.set(format::updated_label(
                super::client::now_ms(),
                tz_offset_min(),
            ));
            usage.set(map);
            let gone = rows_of(&data["removed"]);
            removed.set(
                gone.iter()
                    .map(|r| format!("{}/{}", text(&r["repo"]), text(&r["id"])))
                    .collect(),
            );
            events.set(list);
        });
    };
    // First load, a load on each Repo change, then every 5 s while Live is on (client only).
    Effect::new(move |_| {
        repo.track();
        load();
    });
    Effect::new(move |_| {
        if let Ok(h) = set_interval_with_handle(
            move || {
                if auto.get_untracked() {
                    load()
                }
            },
            std::time::Duration::from_secs(5),
        ) {
            on_cleanup(move || h.clear());
        }
    });

    let capped = Memo::new(move |_| events.with(|e| e.len() == LIMIT));
    let model = Memo::new(move |_| {
        let (repo, f, picked, range, metric, group, q) = (
            repo.get(),
            filters.get(),
            trace.get(),
            range.get(),
            metric.get(),
            group.get(),
            sessions_q.get(),
        );
        events.with(|ev| {
            usage.with(|u| {
                compute(Inputs {
                    events: ev,
                    removed: &removed.read(),
                    usage: u,
                    repo: &repo,
                    f: &f,
                    trace: &picked,
                    range: range.parse().unwrap_or(30),
                    metric: &metric,
                    group: &group,
                    sessions_q: &q,
                    now: super::client::now_ms(),
                    offset: tz_offset_min(),
                })
            })
        })
    });

    // A picked intent, event or agent that the new data no longer has goes back to "all".
    Effect::new(move |_| {
        let (traces, names, agents) = model.with(|m| {
            (
                m.trace_options.clone(),
                m.event_options.clone(),
                m.agent_options.clone(),
            )
        });
        let stale = |v: &String, list: &[String]| !v.is_empty() && !list.contains(v);
        if trace.with_untracked(|t| stale(t, &traces)) {
            trace.set(String::new());
        }
        if filters.with_untracked(|f| stale(&f.event, &names) || stale(&f.agent, &agents)) {
            filters.update(|f| {
                for (v, list) in [(&mut f.event, &names), (&mut f.agent, &agents)] {
                    if stale(v, list) {
                        v.clear();
                    }
                }
            });
        }
    });

    #[cfg(feature = "hydrate")]
    draw_charts(model, expect_context(), metric);

    let tiles = ["Sessions", "Agent time", "Tokens", "Errors"]
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let tile = move || model.with(|m| m.tiles.get(i).cloned());
            let canvas_id = ["spark-sessions", "spark-ms", "spark-tokens", "spark-errors"][i];
            let errors = move || tile().is_some_and(|t| t.0 != "0" && !t.0.is_empty());
            let show_errors = move |_| {
                filters.set(Filters {
                    outcome: "error".to_owned(),
                    ..Filters::default()
                });
                trace.set(String::new());
                view.set(View::Events);
                super::palette::next_tick(|| focus("tab-events"));
            };
            let show = (*label == "Errors").then(|| {
                ui! { <button id="errors-show" type="button" class="btn btn-ghost btn-sm" aria-label="Show the errors" hidden=move || !errors() on:click=show_errors>"Show"</button> }
            });
            ui! {
                <div class="card p-3 tile" title=move || tile().map(|t| t.1).unwrap_or_default()>
                    <span class="tile-label">{*label}</span>
                    <div class="flex items-baseline gap-2">
                        <strong class="tile-num">{move || tile().map(|t| t.0).unwrap_or_default()}</strong>
                        <span class=move || format!("chg {}", tile().map(|t| t.3).unwrap_or(""))>{move || tile().map(|t| t.2).unwrap_or_default()}</span>
                        {show}
                    </div>
                    <div class="relative h-7 min-w-0"><canvas id=canvas_id aria-hidden="true"></canvas></div>
                </div>
            }
        })
        .collect_view();

    let set_filter = move |f: fn(&mut Filters, String)| {
        move |ev| filters.update(|x| f(x, event_target_value(&ev)))
    };
    let options = move |list: fn(&Model) -> &Vec<String>, current: Signal<String>| {
        move || {
            let cur = current.get();
            model
                .with(|m| list(m).clone())
                .into_iter()
                .map(|v| {
                    let selected = v == cur;
                    ui! { <option value=v.clone() selected=selected>{v.clone()}</option> }
                })
                .collect_view()
        }
    };

    let picked = RwSignal::new(HashSet::<String>::new());
    // The intents that can be removed, in table order.
    let finished = Memo::new(move |_| {
        if !hub_in_view.get() {
            return Vec::new();
        }
        let (repo, root) = (repo.get(), hub_root.get());
        let can = |r: &&IntentRow| {
            let row_repo = if repo.is_empty() { &r.repo } else { &repo };
            let status = statuses.with(|s| s.get(&r.id).cloned());
            format::pick(root.as_deref(), row_repo, status.as_deref()) == Pick::Finished
        };
        model.with(|m| {
            let rows = m.intents.iter().filter(can);
            rows.map(|r| r.id.clone()).collect::<Vec<_>>()
        })
    });
    let removal = Removal::new(session, picked, finished, StoredValue::new(Box::new(load)));
    // The checkboxes are there only while a person picks intents to remove.
    let wants = RwSignal::new(false);
    let picking = Memo::new(move |_| wants.get() && hub_in_view.get());
    let pick_start = move |_| {
        wants.set(true);
        super::palette::next_tick(|| focus("pick-all"));
    };
    let pick_stop = move |_| {
        wants.set(false);
        picked.set(HashSet::new());
        super::palette::next_tick(|| focus("pick-start"));
    };
    let page = RwSignal::new(0usize);
    // Another repo or range is another list.
    Effect::new(move |_| {
        repo.track();
        range.track();
        page.set(0);
    });
    let total = Memo::new(move |_| model.with(|m| m.intents.len()));
    let window = Memo::new(move |_| page_window(total.get(), page.get(), INTENTS_PAGE_SIZE));
    let open_events = move |key: String| {
        trace.set(key);
        view.set(View::Events);
    };

    let intents_rows = move || {
        let all = repo.get().is_empty();
        let hub_root = hub_root.get();
        let pick_column = picking.get();
        model.with(|m| {
            let (shown, owners) = intents_page(m, window.get().page);
            let mut rows: Vec<AnyView> = shown.iter().map(|IntentRow { key: k, repo: r, id, last, count, errors: n, usage: u, stage, state, label }| {
                let k2 = k.clone();
                let row_repo = if all { r.clone() } else { repo.get_untracked() };
                let pick_cell = pick_column.then(|| {
                    let status = statuses.with(|s| s.get(id).cloned());
                    let pick = format::pick(hub_root.as_deref(), &row_repo, status.as_deref());
                    ui! { <PickCell id=id.clone() pick picked/> }
                });
                let id_cell = if hub_mode && hub_root.as_deref() == Some(row_repo.as_str()) {
                    let text = id.clone();
                    ui! { <td><NavLink href=format!("/board/intent/{id}")>{text}</NavLink></td> }.into_any()
                } else {
                    ui! { <td>{id.clone()}</td> }.into_any()
                };
                ui! {
                    <tr class:has-error={*n > 0} on:click=move |_| open_events(k2.clone())>
                        {pick_cell}
                        {all.then(|| ui! { <td>{r.clone()}</td> })}
                        {id_cell}
                        <td><div class="flex items-center gap-2"><StageRail stage=*stage state=*state/><span class="label">{label.clone()}</span></div></td>
                        <td>{local(last)}</td>
                        <td class="num">{*count}</td>
                        {errors_cell(*n)}
                        {TOKENS.map(|t| tok_cell(u.as_ref(), t))}
                    </tr>
                }.into_any()
            }).collect();
            rows.extend(owners.iter().map(|u| ui! {
                <tr>
                    {pick_column.then(|| ui! { <td></td> })}
                    {all.then(|| ui! { <td>{text(&u["repo"])}</td> })}
                    <td>{text(&u["owner"])}</td><td></td><td></td><td></td><td></td>
                    {TOKENS.map(|t| tok_cell(Some(u), t))}
                </tr>
            }.into_any()));
            rows
        })
    };

    // Built apart from the page tree so its view type stays within the compiler's depth limit.
    let charts = ui! {
        <div class="grid xl:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)] gap-4">
            <section class="card p-0 min-w-0">
                <div class="card-hd flex-wrap">
                    <h2 class="card-title m-0">"Activity"</h2>
                    <span class="flex-1"></span>
                    <span class="text-xs text-muted" hidden=move || metric.get() != "tokens">"Tokens are per session"</span>
                    {toggles("Group by", group, &[("agent", "Agent"), ("stage", "Stage")], Signal::derive(move || metric.get() == "tokens"))}
                    {toggles("Metric", metric, &[("ms", "Agent time"), ("tokens", "Tokens")], Signal::stored(false))}
                </div>
                <div class="p-4">
                <div id="range-empty" class="flex flex-col items-center gap-2 py-10 text-center" hidden=move || !model.with(|m| m.chart_empty)>
                    <h2 class="m-0 text-base font-semibold">"No events in this range"</h2>
                    <p class="m-0 text-sm text-muted">{move || format!("Nothing ran in the last {} days.", range.get())}</p>
                    <button id="show-all" type="button" class="btn" on:click=move |_| range.set("0".into())>"Show All"</button>
                </div>
                <div class="relative h-56" hidden=move || model.with(|m| m.chart_empty)><canvas id="chart" role="img" aria-label="Chart"></canvas></div>
                </div>
            </section>
            <section class="card p-0 min-w-0">
                <div class="card-hd"><h2 class="card-title m-0">"Agents and models"</h2></div>
                <div class="p-4 overflow-x-auto"><table id="agents" class="w-full border-collapse dense">
                    <thead><tr><th>"Stage"</th><th>"Agent"</th><th>"Model"</th><th class="num">"Events"</th><th class="num">"Errors"</th><th class="num">"Time (ms)"</th></tr></thead>
                    <tbody>{move || model.with(|m| m.agents.iter().map(|a| ui! {
                        <tr>
                            <td><StageChip stage=a[0].clone()/></td>
                            <td class:text-muted={a[1] == "(no agent)"}>{a[1].clone()}</td>
                            <td class="font-mono text-muted">{a[2].clone()}</td>
                            <td class="num">{a[3].clone()}</td>
                            <td class="num" class:err={a[4] != "0"}>{a[4].clone()}</td>
                            <td class="num">{a[5].clone()}</td>
                        </tr>
                    }).collect_view())}</tbody>
                </table></div>
            </section>
        </div>
    }
    .into_any();

    let timeline = ui! {
        <section id="timeline" class="card p-0 min-w-0" hidden=move || trace.with(String::is_empty)>
            <div class="card-hd">
                <h2 class="card-title m-0">"Timeline"</h2>
                <b class="text-sm">{move || trace.get()}</b>
                <span class="text-xs text-muted">{move || model.with(|m| {
                    let rows = m.timeline.iter().flat_map(|(_, rows)| rows);
                    let (n, k) = rows.fold((0, 0), |(n, k), (err, _)| (n + 1, k + usize::from(*err)));
                    format!("{n} events · {k} errors")
                })}</span>
                <span class="flex-1"></span>
                <button id="timeline-clear" type="button" class="btn btn-ghost btn-sm" on:click=move |_| trace.set(String::new())>"✕ clear"</button>
            </div>
            <div class="p-4 flex flex-col gap-4">{move || model.with(|m| m.timeline.iter().map(|(head, rows)| {
                ui! {
                    <div class="flex flex-col gap-1">
                        <div class="flex items-center gap-2">
                            <StageChip stage=head[0].clone()/>
                            <span class="text-xs text-muted">{head[1].clone()}</span>
                        </div>
                        <div class="overflow-x-auto"><table class="w-full border-collapse">
                            <tbody>{rows.iter().map(|(err, r)| ui! {
                                <tr class:has-error=*err>
                                    <td class="font-mono text-muted">{r[0].clone()}</td><td class="text-muted">{r[1].clone()}</td><td>{r[2].clone()}</td><td>{r[3].clone()}</td>
                                    <td class="font-mono text-muted">{r[4].clone()}</td><td>{r[5].clone()}</td>
                                    <td>{(!r[6].is_empty()).then(|| ui! { <Badge state=r[6].clone()/> })}</td><td class="num">{r[7].clone()}</td>
                                </tr>
                            }).collect_view()}</tbody>
                        </table></div>
                    </div>
                }
            }).collect_view())}</div>
        </section>
    }
    .into_any();
    let intents_actions = move || {
        if !hub_in_view.get() {
            return ().into_any();
        }
        if picking.get() {
            ui! {
                <button id="pick-cancel" type="button" class="btn btn-ghost" on:click=pick_stop>"Cancel"</button>
                <RemoveButton removal/>
            }
            .into_any()
        } else {
            ui! { <button id="pick-start" type="button" class="btn" on:click=pick_start>"Select to remove"</button> }.into_any()
        }
    };
    let pager_ids = ["intents-status", "intents-prev", "intents-next"];
    let intents_card = ui! {
        <section class="card p-0 min-w-0">
            <div class="card-hd flex-wrap">
                <h2 class="card-title m-0">"Intents"</h2>
                <span class="text-xs text-muted">"Click a row for its events · progress and tokens are all-time"</span>
                <span class="flex-1"></span>
                {intents_actions}
            </div>
            <div class="p-4 overflow-x-auto"><table id="intents" class="w-full border-collapse">
                <thead><tr><Show when=move || picking.get()><PickAll removal/></Show>{move || intent_columns(&repo.get()).into_iter().map(|h| header("intents", h)).collect_view()}</tr></thead>
                <tbody>{intents_rows}</tbody>
            </table></div>
            <div class="px-4 pb-4 flex flex-wrap items-center gap-3 text-sm">
                <Pager label="Intents pages" window page status=Signal::derive(move || showing(window.get(), total.get())) ids=pager_ids/>
                <span class="flex-1"></span>
                {move || removed.with(|r| removed_note(r.len())).map(|t| ui! { <p id="removed-note" class="m-0 text-xs text-muted">{t}</p> })}
            </div>
        </section>
    }
    .into_any();
    let remove_dialog = ui! { <RemoveDialog removal/> }.into_any();
    let events_card = ui! {
        <section id="events" class="card p-0 min-w-0">
            <div class="card-hd flex-wrap">
                <h2 class="card-title m-0">"Events"</h2>
                <select id="trace" aria-label="Intent" on:change=move |ev| open_events(event_target_value(&ev))><option value="">"Intent: all"</option>{options(|m| &m.trace_options, trace.into())}</select>
                <select id="f-outcome" aria-label="Outcome" on:change=set_filter(|f, v| f.outcome = v)>
                    <option value="" selected=move || filters.with(|f| f.outcome.is_empty())>"Outcome: all"</option>
                    <option value="ok" selected=move || filters.with(|f| f.outcome == "ok")>"ok"</option>
                    <option value="error" selected=move || filters.with(|f| f.outcome == "error")>"error"</option>
                </select>
                <select id="f-event" aria-label="Event" on:change=set_filter(|f, v| f.event = v)><option value="">"Event: all"</option>{options(|m| &m.event_options, Signal::derive(move || filters.with(|f| f.event.clone())))}</select>
                <select id="f-agent" aria-label="Agent" on:change=set_filter(|f, v| f.agent = v)><option value="">"Agent: all"</option>{options(|m| &m.agent_options, Signal::derive(move || filters.with(|f| f.agent.clone())))}</select>
                <input id="f-text" type="search" placeholder="Filter events…" aria-label="Search events" prop:value=move || filters.with(|f| f.text.clone()) on:input=set_filter(|f, v| f.text = v)/>
                <button id="f-clear" type="button" class="btn btn-ghost btn-sm" on:click=move |_| { filters.set(Filters::default()); trace.set(String::new()); }>"Clear"</button>
                <span class="flex-1"></span>
                <span id="count" class="text-xs text-muted">{move || model.with(|m| format!("Showing {} of {} events", m.events.len(), m.in_range))}</span>
            </div>
            <div class="p-4 max-h-[60vh] overflow-auto" role="region" aria-label="Events list" tabindex="0"><table class="w-full border-collapse">
                <thead><tr>{move || event_columns(&repo.get()).into_iter().map(|h| header("events", h)).collect_view()}</tr></thead>
                <tbody>{move || {
                    let all = repo.get().is_empty();
                    model.with(|m| m.events.iter().map(|e| {
                        let outcome = text(&e["outcome"]);
                        ui! {
                            <tr class:has-error=is_err(e)>
                                {all.then(|| ui! { <td>{text(&e["repo"])}</td> })}
                                <td class="font-mono text-muted">{local(e["ts"].as_str().unwrap_or(""))}</td><td>{text(&e["event"])}</td><td>{text(&e["trace_id"])}</td><td><StageChip stage=text(&e["stage"])/></td>
                                <td>{text(&e["agent"])}</td><td class="font-mono text-muted">{text(&e["model"])}</td><td>{text(&e["via"])}</td>
                                <td>{(!outcome.is_empty()).then(|| ui! { <Badge state=outcome.clone()/> })}</td><td class="num">{e["ms"].as_f64().map(dur).unwrap_or_default()}</td>
                            </tr>
                        }
                    }).collect_view())
                }}</tbody>
            </table></div>
        </section>
    }
    .into_any();
    let no_sessions = Memo::new(move |_| model.with(|m| m.sessions.is_empty()));
    let sessions_card = ui! {
        <section id="sessions" class="card p-0 min-w-0">
            <div class="card-hd flex-wrap">
                <h2 class="card-title m-0">"Sessions"</h2>
                <span class="text-xs text-muted">"latest snapshot per session, main transcript"</span>
                <span class="flex-1"></span>
                <input id="sessions-q" type="search" placeholder="Search sessions…" aria-label="Search sessions" bind:value=sessions_q/>
            </div>
            <p id="no-sessions" class="m-0 px-4 py-10 text-sm text-muted text-center" hidden=move || !no_sessions.get()>
                {move || if sessions_q.with(|q| q.is_empty()) { "No sessions in this range" } else { "No session matches the search" }}
            </p>
            <div class="p-4 max-h-[60vh] overflow-auto" role="region" aria-label="Sessions list" tabindex="0" hidden=move || no_sessions.get()><table class="w-full border-collapse">
                <thead><tr><th>"Session"</th><th>"Updated"</th><th>"Checkpoint"</th><th>"Outcome"</th><th class="num">"Responses"</th><th class="num">"Input"</th><th class="num">"Output"</th><th class="num">"Cache read"</th><th class="num">"Cache write"</th></tr></thead>
                <tbody>{move || model.with(|m| m.sessions.iter().map(|s| {
                    let oc = outcome_of(s);
                    let sid = text(&s["session_id"]);
                    let status = (s["usage_status"] != "available").then(|| format!(" {} ({})", text(&s["usage_status"]), text(&s["usage_reason"])));
                    ui! {
                        <tr class:has-error={oc == "error"}>
                            <td title=sid.clone()>{sid.chars().take(8).collect::<String>()}</td><td>{local(s["ts"].as_str().unwrap_or(""))}</td><td>{text(&s["checkpoint"])}</td>
                            <td><Badge state=oc.clone()/>{status.map(|t| ui! { <span class="label">{t}</span> })}</td>
                            <td class="num">{text(&s["usage_record_count"])}</td>
                            {["input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].map(|k| tok_cell(Some(s).filter(|s| !s[k].is_null()), k))}
                        </tr>
                    }
                }).collect_view())}</tbody>
            </table></div>
        </section>
    }
    .into_any();

    let tab = |value, id, panel, label, count| Tab {
        value,
        id,
        panel,
        label,
        count,
    };
    let count = |f: fn(&Model) -> usize| Some(Signal::derive(move || model.with(f)));
    let [overview, intents, events_tab, sessions] = [
        tab(
            View::Overview,
            "tab-overview",
            "panel-overview",
            "Overview",
            None,
        ),
        tab(
            View::Intents,
            "tab-intents",
            "panel-intents",
            "Intents",
            count(|m| m.intents.len()),
        ),
        tab(
            View::Events,
            "tab-events",
            "panel-events",
            "Events",
            count(|m| m.in_range),
        ),
        tab(
            View::Sessions,
            "tab-sessions",
            "panel-sessions",
            "Sessions",
            count(|m| m.sessions.len()),
        ),
    ];
    let views = ui! {
        <Tabs label="Monitor views" tabs=vec![overview, intents, events_tab, sessions] selected=view/>
        <TabPanel tab=overview selected=view><section id="tiles" class="tiles" aria-label="Totals">{tiles}</section>{charts}</TabPanel>
        <TabPanel tab=intents selected=view>{intents_card}</TabPanel>
        <TabPanel tab=events_tab selected=view>{timeline}{events_card}</TabPanel>
        <TabPanel tab=sessions selected=view>{sessions_card}</TabPanel>
    }
    .into_any();

    ui! {
        <main id="view-monitor">
            <PageBar title="Monitor" msg=msg>
                <RepoSelect roots repo/>
                {toggles("Range", range, &[("7", "7d"), ("30", "30d"), ("90", "90d"), ("0", "All")], Signal::stored(false))}
                <button id="auto" type="button" role="switch" class="switch" class:on=move || auto.get() aria-checked=move || auto.get().to_string()
                    aria-label="Live (refresh every 5 s)" on:click=move |_| auto.update(|a| *a = !*a)></button>
                <span class="text-xs text-muted">"Live"</span>
                <span id="updated" class="text-xs text-muted" role="status">{move || updated.get()}</span>
                <button id="refresh" type="button" class="btn" on:click=move |_| load()>"↻ Refresh"</button>
            </PageBar>
            <div class="page">
                <p id="cap" class="callout warn m-0" hidden=move || !capped.get()>"Latest 5000 events only, older data may be missing."</p>
                <div class="views" hidden=move || no_repos.get()>{views}</div>
                <section id="no-repos" class="card p-8 flex flex-col items-center gap-2 text-center" hidden=move || !no_repos.get()>
                    <h2 class="m-0 text-base font-semibold">"No repos registered"</h2>
                    <p class="m-0 text-sm text-muted">"Run this in a repo to start collecting telemetry:"</p>
                    <code class="chip">"dtech-aidlc install"</code>
                </section>
            </div>
            {remove_dialog}
        </main>
    }
}

/// The one repo filter of the app: all four tabs follow it. "All repos", then the registry (missing
/// repos disabled, hubs by name).
#[component]
fn RepoSelect(roots: RwSignal<Vec<Value>>, repo: RwSignal<String>) -> impl IntoView {
    let options = move || {
        roots.get().iter().map(|r| {
            let name = text(&r["name"]);
            let missing = r["status"] == "missing";
            let label = r["hub_name"].as_str().unwrap_or(&name).to_owned() + if missing { " (missing)" } else { "" };
            ui! { <option value=name.clone() disabled=missing title=text(&r["description"]) selected=move || repo.get() == name>{label}</option> }
        }).collect_view()
    };
    ui! {
        <select id="repo" aria-label="Repo" on:change=move |ev| repo.set(event_target_value(&ev))>
            <option value="" selected=move || repo.with(String::is_empty)>"All repos"</option>
            {options}
        </select>
    }
}

/// Whether the Repo filter (`""` for all repos) shows the rows of `root`.
fn in_view(filter: &str, root: &str) -> bool {
    filter.is_empty() || filter == root
}

// ---- Removing finished intents ----

/// How the removal of one intent ended.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    Removed,
    /// Something could not be deleted: one message per repo.
    Partial(Vec<String>),
    /// Nothing was deleted.
    Refused(String),
    /// The browser got no answer. A large deletion goes on in the hub, so this is no failure.
    NoAnswer,
}

fn outcome_of_removal(answer: Result<Value, ApiError>) -> Outcome {
    match answer {
        Ok(v) if v["removed"] == true => Outcome::Removed,
        Ok(v) => {
            let repos = rows_of(&v["repos"]);
            let errors = repos.iter().chain([&v]).filter_map(|r| r["error"].as_str());
            Outcome::Partial(errors.map(str::to_owned).collect())
        }
        Err(ApiError::Network) => Outcome::NoAnswer,
        Err(e) => Outcome::Refused(e.to_string()),
    }
}

/// What the remove dialog shows.
#[derive(Clone, PartialEq)]
enum Step {
    /// The plans of the picked intents are being read.
    Checking,
    /// The plan of each picked intent; one that cannot be removed has `refused`.
    Confirm(Vec<Value>),
    Removing {
        at: usize,
        of: usize,
        id: String,
    },
    /// How many were removed, and every intent that was not.
    Result(usize, Vec<(String, Outcome)>),
}

/// The removal of the picked intents: what is picked, and the dialog.
#[derive(Clone, Copy)]
struct Removal {
    session: Session,
    picked: RwSignal<HashSet<String>>,
    /// The intents that can be removed, in table order.
    finished: Memo<Vec<String>>,
    /// The picked intents that can be removed, in table order.
    chosen: Memo<Vec<String>>,
    /// The open dialog's step.
    step: RwSignal<Option<Step>>,
    /// Counts the opened and closed dialogs, so a late answer never reaches another one.
    run: StoredValue<u32>,
    /// "Removed 2 intents", beside the button.
    status: RwSignal<String>,
    reload: StoredValue<Box<dyn Fn() + Send + Sync>>,
}

impl Removal {
    fn new(
        session: Session,
        picked: RwSignal<HashSet<String>>,
        finished: Memo<Vec<String>>,
        reload: StoredValue<Box<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let chosen = Memo::new(move |_| {
            let mut ids = finished.get();
            picked.with(|p| ids.retain(|id| p.contains(id)));
            ids
        });
        Removal {
            session,
            picked,
            finished,
            chosen,
            step: RwSignal::new(None),
            run: StoredValue::new(0),
            status: RwSignal::new(String::new()),
            reload,
        }
    }

    fn next_run(self) -> u32 {
        self.run.update_value(|r| *r += 1);
        self.run.get_value()
    }

    /// Whether `run` still is the open dialog: false once it closed or the page is gone.
    fn is_current(self, run: u32) -> bool {
        self.run.try_get_value() == Some(run)
    }

    /// Opens the dialog and reads the plan of each picked intent. Deletes nothing.
    fn open(self) {
        let ids = self.chosen.get_untracked();
        if ids.is_empty() {
            return;
        }
        let run = self.next_run();
        self.status.set(String::new());
        self.step.set(Some(Step::Checking));
        let session = self.session;
        spawn(async move {
            let mut plans = Vec::new();
            for id in ids {
                let answer = session.get(&format!("/api/intents/{id}/removal")).await;
                if !self.is_current(run) {
                    return;
                }
                plans.push(
                    answer.unwrap_or_else(
                        |e| json!({"id": id, "refused": {"message": e.to_string()}}),
                    ),
                );
            }
            self.step.set(Some(Step::Confirm(plans)));
        });
    }

    /// Removes the intents one after another. One failure does not stop the next, and leaving the
    /// page stops after the current one.
    fn confirm(self, ids: Vec<String>) {
        let run = self.run.get_value();
        let session = self.session;
        spawn(async move {
            let (mut removed, mut rest) = (0, Vec::new());
            for (i, id) in ids.iter().enumerate() {
                if !self.is_current(run) {
                    return;
                }
                self.step.set(Some(Step::Removing {
                    at: i + 1,
                    of: ids.len(),
                    id: id.clone(),
                }));
                let path = format!("/api/intents/{id}/remove");
                match outcome_of_removal(session.send("POST", &path, &json!({})).await) {
                    Outcome::Removed => {
                        removed += 1;
                        self.picked.try_update(|p| p.remove(id));
                    }
                    other => rest.push((id.clone(), other)),
                }
            }
            if !self.is_current(run) {
                return;
            }
            if removed > 0 {
                self.status.set(format!("Removed {}", intents_of(removed)));
            }
            self.reload.with_value(|load| load());
            if rest.is_empty() {
                self.close();
            } else {
                self.step.set(Some(Step::Result(removed, rest)));
            }
        });
    }

    /// Closes the dialog; the focus goes back to the table's controls.
    fn close(self) {
        self.next_run();
        self.step.set(None);
        let back = if self.chosen.with_untracked(Vec::is_empty) {
            "pick-all"
        } else {
            "remove-intents"
        };
        super::palette::next_tick(move || focus(back));
    }
}

/// The checkbox cell of one row; empty for a row of another repo. Its clicks do not pick the row.
#[component]
fn PickCell(id: String, pick: Pick, picked: RwSignal<HashSet<String>>) -> impl IntoView {
    const OPEN: &str = "still open; close it first";
    let input = match pick {
        Pick::None => return ui! { <td class="pick"></td> }.into_any(),
        Pick::Open => {
            let name = format!("{id}: {OPEN}");
            ui! { <label title=OPEN><input type="checkbox" disabled aria-label=name/></label> }
                .into_any()
        }
        Pick::Finished => {
            let (name, shown) = (format!("Select {id}"), id.clone());
            let toggle = move |ev| {
                let on = event_target_checked(&ev);
                picked.update(|p| {
                    if on {
                        p.insert(id.clone());
                    } else {
                        p.remove(&id);
                    }
                });
            };
            ui! { <label><input type="checkbox" aria-label=name prop:checked=move || picked.with(|p| p.contains(&shown)) on:change=toggle/></label> }
                .into_any()
        }
    };
    ui! { <td class="pick" on:click=|ev| ev.stop_propagation()>{input}</td> }.into_any()
}

/// The checkbox over the column: every intent that can be removed.
#[component]
fn PickAll(removal: Removal) -> impl IntoView {
    let Removal {
        picked,
        finished,
        chosen,
        ..
    } = removal;
    let none = move || finished.with(Vec::is_empty);
    let all = move || !none() && chosen.with(Vec::len) == finished.with(Vec::len);
    let some = move || !all() && !chosen.with(Vec::is_empty);
    let toggle = move |ev| {
        let on = event_target_checked(&ev);
        let ids = if on { finished.get_untracked() } else { vec![] };
        picked.set(ids.into_iter().collect());
    };
    ui! {
        <th class="pick"><label>
            <input id="pick-all" type="checkbox" aria-label="Select all finished intents" disabled=none prop:checked=all prop:indeterminate=some on:change=toggle/>
        </label></th>
    }
}

/// The button of the Intents card, with what the last removal did.
#[component]
fn RemoveButton(removal: Removal) -> impl IntoView {
    let label = move || match removal.chosen.with(Vec::len) {
        0 => "Remove…".to_owned(),
        n => format!("Remove {}…", intents_of(n)),
    };
    ui! {
        <span id="remove-status" class="text-xs text-ok" role="status">{move || removal.status.get()}</span>
        <button id="remove-intents" type="button" class="btn btn-danger" title="Select done or closed intents to remove them"
            disabled=move || removal.chosen.with(Vec::is_empty) on:click=move |_| removal.open()>{label}</button>
    }
}

/// The dialog of a removal: the plans, the confirmation, the progress and what went wrong. The
/// focus stays inside, Escape is Cancel, and neither works while intents are being removed.
#[component]
fn RemoveDialog(removal: Removal) -> impl IntoView {
    let step = removal.step;
    Effect::new(move |_| {
        let target = step.with(|s| match s {
            None => None,
            Some(Step::Removing { .. }) => Some("remove-progress"),
            Some(_) => Some("remove-cancel"),
        });
        if let Some(id) = target {
            super::palette::next_tick(move || focus(id));
        }
    });
    dialog_keys(
        &["remove-cancel", "remove-confirm"],
        move || {
            step.with_untracked(|s| match s {
                None => Keys::Off,
                Some(Step::Removing { .. }) => Keys::Busy,
                Some(_) => Keys::On,
            })
        },
        move || removal.close(),
    );
    let title = Signal::derive(move || {
        let rows = step.with(|s| match s {
            Some(Step::Result(_, rows)) => rows.clone(),
            _ => Vec::new(),
        });
        let any = |f: fn(&Outcome) -> bool| rows.iter().any(|(_, o)| f(o));
        if any(|o| matches!(o, Outcome::Partial(_))) {
            "Some worktrees could not be deleted".to_owned()
        } else if any(|o| matches!(o, Outcome::Refused(_))) {
            "Some intents were not removed".to_owned()
        } else {
            "Remove finished intents".to_owned()
        }
    });
    let body = move || {
        match step.get() {
        None => ().into_any(),
        Some(Step::Checking) => ui! {
            <div class="modal-bd"><p class="m-0 text-sm" role="status">"Checking worktrees…"</p></div>
            <div class="modal-ft"><CancelButton removal label="Cancel"/></div>
        }
        .into_any(),
        Some(Step::Confirm(plans)) => ui! { <ConfirmStep removal plans/> }.into_any(),
        Some(Step::Removing { at, of, id }) => ui! {
            <div class="modal-bd">
            <p id="remove-progress" tabindex="-1" class="m-0 text-sm" role="status">{format!("Removing {at} of {of}: {id}")}</p>
            <p class="m-0 text-xs text-muted">"Large build folders can take a minute. Leaving the page stops after the current intent."</p>
            </div>
        }
        .into_any(),
        Some(Step::Result(removed, rows)) => ui! { <ResultStep removal removed rows/> }.into_any(),
    }
    };
    ui! { <Modal title open=Signal::derive(move || step.with(Option::is_some))>{body}</Modal> }
}

#[component]
fn CancelButton(removal: Removal, label: &'static str) -> impl IntoView {
    ui! { <button id="remove-cancel" type="button" class="btn" on:click=move |_| removal.close()>{label}</button> }
}

/// What will be deleted and what is kept, per intent. An intent that cannot be removed is named
/// with its reason and left out.
#[component]
fn ConfirmStep(removal: Removal, plans: Vec<Value>) -> impl IntoView {
    let (refused, plans): (Vec<Value>, Vec<Value>) =
        plans.into_iter().partition(|p| p["refused"].is_object());
    let refused = (!refused.is_empty()).then(|| {
        let rows = refused.iter().map(|p| {
            let id = text(&p["id"]);
            ui! { <p class="m-0"><strong>{id}</strong>": "{quoted(&text(&p["refused"]["message"]))}</p> }
        });
        ui! {
            <div id="remove-refused" class="callout err"><div class="rm-text flex flex-col gap-1">
                <strong>"Cannot be removed, nothing of it will be deleted:"</strong>
                {rows.collect_view()}
            </div></div>
        }
    });
    let n = plans.len();
    let will = (n > 0).then(|| {
        let these = if n == 1 { "this intent" } else { "these intents" };
        ui! {
            <p class="m-0 text-sm">{format!("This hides {these} from Monitor and deletes the worktrees below. It cannot be undone.")}</p>
            <ul id="remove-will" class="rm-list text-sm">{plans.iter().map(planned).collect_view()}</ul>
        }
    });
    let kept = (n > 0).then(|| ui! {
        <div class="callout info"><div><strong>"Kept: "</strong>"the intent record and its page, local and remote branches (also commits never pushed), pull requests and telemetry."</div></div>
    });
    let ids: Vec<String> = plans.iter().map(|p| text(&p["id"])).collect();
    let cancel = if n > 0 { "Cancel" } else { "Close" };
    let confirm = (n > 0).then(|| {
        ui! { <button id="remove-confirm" type="button" class="btn btn-danger" on:click=move |_| removal.confirm(ids.clone())>{format!("Remove {}", intents_of(n))}</button> }
    });
    ui! {
        <div class="modal-bd">
        {will}
        {refused}
        {kept}
        </div>
        <div class="modal-ft">
            <CancelButton removal label=cancel/>
            {confirm}
        </div>
    }
    .into_any()
}

/// One intent of the confirmation, with its worktrees and their git-ignored files.
fn planned(p: &Value) -> impl IntoView {
    let trees = rows_of(&p["worktrees"]);
    let unfinished = p["unfinished"] == true;
    let nothing = trees.is_empty() && !unfinished;
    let trees = trees.iter().map(worktree_line);
    ui! {
        <li>
            <div><strong>{text(&p["id"])}</strong>" · "{text(&p["title"])}</div>
            {trees.collect_view()}
            {unfinished.then(|| ui! { <div class="callout warn">"An earlier removal did not finish. What is left of its worktrees will be deleted."</div> })}
            {nothing.then(|| ui! { <div class="text-muted">"No worktree on disk: only hides the row"</div> })}
        </li>
    }
}

/// A worktree that will be deleted, with its git-ignored files.
pub(super) fn worktree_line(t: &Value) -> impl IntoView {
    let ignored: Vec<String> = rows_of(&t["ignored"]).iter().map(text).collect();
    let more = t["ignored_more"].as_u64().unwrap_or(0);
    let files = (!ignored.is_empty()).then(|| {
        ui! { ", with git-ignored files: "<code>{ignored.join(", ")}</code> }
    });
    let more = (more > 0).then(|| {
        format!(
            " and {more} more {}",
            if more == 1 { "folder" } else { "folders" }
        )
    });
    let unknown = t["ignored"]
        .is_null()
        .then_some(". Its git-ignored files cannot be listed.");
    ui! { <div class="text-muted">"Deletes "<code>{text(&t["path"])}</code>{files}{more}{unknown}</div> }
}

/// The intents that are not removed, with the reason. No answer is not a failure.
#[component]
fn ResultStep(removal: Removal, removed: usize, rows: Vec<(String, Outcome)>) -> impl IntoView {
    const NO_ANSWER: &str = "No answer from the hub. It may still be deleting. The row leaves the list when it is done; if it stays, remove the intent again.";
    let rows = rows
        .into_iter()
        .map(|(id, outcome)| {
            let (class, lines) = match outcome {
                Outcome::Partial(errors) => ("callout err", errors),
                Outcome::Refused(message) => ("callout err", vec![message]),
                Outcome::NoAnswer => ("callout info", vec![NO_ANSWER.to_owned()]),
                Outcome::Removed => return ().into_any(),
            };
            let role = if class == "callout err" { "alert" } else { "status" };
            let lines = lines.iter().map(|l| ui! { <p class="m-0">{quoted(l)}</p> });
            ui! {
                <div class=class role=role><div class="rm-text flex flex-col gap-1"><strong>{id}</strong>{lines.collect_view()}</div></div>
            }
            .into_any()
        })
        .collect_view();
    let done = (removed > 0)
        .then(|| ui! { <p class="m-0 text-sm">{format!("Removed {}.", intents_of(removed))}</p> });
    ui! {
        <div class="modal-bd">
        <div id="remove-result" class="flex flex-col gap-2">{rows}</div>
        {done}
        </div>
        <div class="modal-ft"><CancelButton removal label="Close"/></div>
    }
    .into_any()
}

/// A table header; the Repo column carries its old id (`intents-repo`, `events-repo`).
fn header(table: &'static str, h: &'static str) -> impl IntoView {
    let id = (h == "Repo").then(|| format!("{table}-repo"));
    let num = matches!(
        h,
        "Events" | "Errors" | "Input" | "Output" | "Cache read" | "Cache write" | "ms"
    );
    ui! { <th id=id class:num=num>{h}</th> }
}

/// Redraws the sparklines and the activity chart whenever the model or the theme changes.
#[cfg(feature = "hydrate")]
fn draw_charts(model: Memo<Model>, theme: super::theme::ThemeSignal, metric: RwSignal<String>) {
    use super::chart::{css_var, draw, rgba, Drawn};
    use serde_json::json;
    use wasm_bindgen::JsCast;
    let drawn = StoredValue::new_local(Vec::<Drawn>::new());
    let canvas = |id: &str| {
        web_sys::window()?
            .document()?
            .get_element_by_id(id)?
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .ok()
    };
    Effect::new(move |_| {
        theme.0.track();
        let m = model.get();
        let ms = metric.get_untracked() == "ms";
        drawn.update_value(|d| d.clear());
        let mut out = Vec::new();
        let colors = [
            "--color-accent",
            "--color-info",
            "--color-st-plan",
            "--color-err",
        ];
        for (i, id) in ["spark-sessions", "spark-ms", "spark-tokens", "spark-errors"]
            .iter()
            .enumerate()
        {
            let col = css_var(colors[i]);
            let config = json!({"type": "line", "data": {"labels": m.labels, "datasets": [{"data": m.sparks.get(i).cloned().unwrap_or_default(), "fill": true, "tension": 0.35,
                "borderWidth": 2, "pointRadius": 0, "borderColor": col, "backgroundColor": rgba(&col, 0.25)}]},
                "options": {"responsive": true, "maintainAspectRatio": false, "animation": false, "events": [], "plugins": {"legend": {"display": false}, "tooltip": {"enabled": false}},
                "scales": {"x": {"display": false}, "y": {"display": false, "beginAtZero": true}}}});
            if let Some(c) = canvas(id).and_then(|c| draw(&c, &config, None)) {
                out.push(c);
            }
        }
        let (fg, muted, line, surface) = (
            css_var("--color-text"),
            css_var("--color-muted"),
            css_var("--color-border"),
            css_var("--color-surface-2"),
        );
        let datasets: Vec<Value> = m.main.iter().map(|(si, name, data)| {
            let col = css_var(&format::series_var(m.by_stage, *si, m.top, name));
            json!({"label": name, "data": data, "borderColor": col, "backgroundColor": rgba(&col, 0.35), "fill": "stack", "tension": 0.35, "borderWidth": 2,
                "pointRadius": 0, "pointHoverRadius": 4, "pointHoverBackgroundColor": col, "pointHoverBorderColor": surface, "pointHoverBorderWidth": 2})
        }).collect();
        let config = json!({"type": "line", "data": {"labels": m.labels, "datasets": datasets},
            "options": {"responsive": true, "maintainAspectRatio": false, "animation": false, "interaction": {"mode": "index", "intersect": false},
                "plugins": {"legend": {"display": m.main.len() >= 2, "position": "top", "labels": {"usePointStyle": true, "boxWidth": 8, "color": fg}},
                    "tooltip": {"mode": "index", "intersect": false, "borderWidth": 1, "backgroundColor": surface, "titleColor": fg, "bodyColor": fg, "borderColor": line, "callbacks": {}}},
                "scales": {"x": {"grid": {"display": false}, "ticks": {"maxTicksLimit": 10, "maxRotation": 0, "color": muted}},
                    "y": {"stacked": true, "beginAtZero": true, "grid": {"color": line}, "ticks": {"color": muted}}}}});
        let format: fn(f64) -> String = if ms { dur } else { compact };
        if let Some(c) = canvas("chart").and_then(|c| draw(&c, &config, Some(format))) {
            out.push(c);
        }
        drawn.set_value(out);
    });
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::format::RailState;
    use crate::app::render;

    const NOW: f64 = 1_767_225_600_000.0; // 2026-01-01T00:00:00Z

    fn ev(v: Value) -> Value {
        let mut v = v;
        if v["ts"].is_null() {
            v["ts"] = json!("2025-12-31T12:00:00Z");
        }
        v
    }

    /// `compute` under All repos and the All range, with no usage rows.
    fn run(events: &[Value], metric: &str, group: &str, trace: &str) -> Model {
        run_without(&[], events, metric, group, trace)
    }

    /// `run` after the intents `removed` (`repo/id`) were removed.
    fn run_without(
        removed: &[&str],
        events: &[Value],
        metric: &str,
        group: &str,
        trace: &str,
    ) -> Model {
        let usage = HashMap::new();
        let f = Filters::default();
        compute(Inputs {
            events,
            removed: &removed.iter().map(|k| (*k).to_owned()).collect(),
            usage: &usage,
            repo: "",
            f: &f,
            trace,
            range: 0,
            metric,
            group,
            sessions_q: "",
            now: NOW,
            offset: 0,
        })
    }

    fn row(key: &str) -> IntentRow {
        IntentRow {
            key: key.into(),
            repo: "r".into(),
            id: key.into(),
            last: "2026-01-01T00:00:00Z".into(),
            count: 1,
            errors: 0,
            usage: None,
            stage: "build",
            state: RailState::Current,
            label: "build 3/6".into(),
        }
    }

    #[test]
    fn compute_agent_without_name_has_empty_stage_and_sorts_last() {
        let events = [
            ev(json!({"event": "agent.run", "agent": "builder", "stage": "build", "model": "m"})),
            ev(json!({"event": "agent.run", "stage": "build"})),
        ];
        let m = run(&events, "ms", "agent", "");
        assert_eq!(m.agents.len(), 2);
        assert_eq!(m.agents[0][..2], ["build", "builder"]);
        assert_eq!(m.agents[1][..2], ["", "(no agent)"]);
    }

    #[test]
    fn compute_by_stage_only_for_agent_time() {
        let events: Vec<Value> = STAGES
            .iter()
            .chain(["review"].iter())
            .map(|st| ev(json!({"event": "agent.run", "agent": "a", "stage": st, "ms": 5})))
            .collect();
        let m = run(&events, "ms", "stage", "");
        assert!(m.by_stage);
        assert!(!m.main.is_empty());
        for (_, name, _) in &m.main {
            assert!(STAGES.contains(&name.as_str()) || name == "Other", "{name}");
        }
        assert!(!run(&events, "tokens", "stage", "").by_stage);
        assert!(!run(&events, "ms", "agent", "").by_stage);
    }

    #[test]
    fn compute_intent_rows_carry_progress_rail() {
        let events = [ev(
            json!({"event": "stage.started", "repo": "r", "trace_id": "a", "stage": "design"}),
        )];
        let m = run(&events, "ms", "agent", "");
        let r = &m.intents[0];
        assert_eq!(r.key, "r/a");
        assert_eq!((r.stage, r.state), ("design", RailState::Current));
        assert_eq!(r.label, "design 2/6");
    }

    #[test]
    fn compute_trace_input_filters_events_and_builds_timeline() {
        let events = [
            ev(json!({"event": "x", "repo": "r", "trace_id": "a", "span_id": "plan"})),
            ev(json!({"event": "y", "repo": "r", "trace_id": "b", "span_id": "plan"})),
        ];
        let m = run(&events, "ms", "agent", "r/a");
        assert_eq!(m.events.len(), 1);
        assert_eq!(m.events[0]["trace_id"], "a");
        assert!(!m.timeline.is_empty());
        let m = run(&events, "ms", "agent", "");
        assert_eq!(m.events.len(), 2);
        assert!(m.timeline.is_empty());
    }

    #[test]
    fn compute_timeline_groups_runs_of_one_span() {
        let at = |h: u32, extra: Value| {
            let mut e = json!({"event": "x", "repo": "r", "trace_id": "a",
                "ts": format!("2025-12-31T{h:02}:00:00Z")});
            for (k, v) in extra.as_object().unwrap() {
                e[k] = v.clone();
            }
            e
        };
        let events = [
            at(1, json!({"span_id": "plan"})),
            at(2, json!({"span_id": "plan", "outcome": "error"})),
            at(3, json!({"span_id": "build", "outcome": "ok"})),
            at(4, json!({})),
        ];
        let m = run(&events, "ms", "agent", "r/a");
        let heads: Vec<&str> = m.timeline.iter().map(|(h, _)| h[0].as_str()).collect();
        assert_eq!(heads, ["plan", "build", "(no stage)"]);
        assert_eq!(m.timeline[0].0[1], "01:00 · length 1 h 0 m");
        let sizes: Vec<usize> = m.timeline.iter().map(|(_, rows)| rows.len()).collect();
        assert_eq!(sizes, [2, 1, 1]);
        let (err, row) = &m.timeline[0].1[1];
        assert!(*err);
        assert_eq!(row[6], "error");
        assert_eq!(m.timeline[1].1[0].1[6], "ok");
    }

    #[test]
    fn compute_intents_newest_last_event_first_ties_by_key() {
        let at = |id: &str, day: u32| json!({"event": "s", "repo": "r", "trace_id": id, "stage": "plan", "ts": format!("2025-12-{day:02}T00:00:00Z")});
        let m = run(
            &[at("old", 1), at("b", 3), at("a", 3), at("mid", 2)],
            "ms",
            "agent",
            "",
        );
        let ids: Vec<&str> = m.intents.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "mid", "old"]);
    }

    /// AC32: usage without an owner is on the last page, after the intents.
    #[test]
    fn intents_page_puts_owner_rows_last() {
        let owners = ["(unattributed)", "(shared)"].map(|o| json!({ "owner": o }));
        let model = |n: usize| Model {
            intents: (0..n).map(|i| row(&format!("i{i:02}"))).collect(),
            owner_rows: owners.to_vec(),
            ..Model::default()
        };
        for (n, page, rows, owned) in [
            (14, 0, 10, 0),
            (14, 1, 4, 2),
            (14, 9, 4, 2),
            (10, 0, 10, 2),
            (0, 0, 0, 2),
        ] {
            let m = model(n);
            let (shown, last) = intents_page(&m, page);
            assert_eq!(
                (shown.len(), last.len()),
                (rows, owned),
                "{n} intents, page {page}"
            );
        }
        assert_eq!(
            showing(page_window(14, 1, INTENTS_PAGE_SIZE), 14),
            "Showing 11–14 of 14 · Page 2 of 2"
        );
        assert_eq!(
            showing(page_window(0, 0, INTENTS_PAGE_SIZE), 0),
            "No intents in this range"
        );
    }

    /// The page as the server renders it, for the hub `r`.
    fn page_html(mode: Mode) -> String {
        render(mode, || {
            provide_context(RepoFilter(RwSignal::new(String::new())));
            provide_context(HubInfo(RwSignal::new(Some(json!({"root": "r"})))));
            ui! { <MonitorView/> }
        })
    }

    #[test]
    fn intents_checkboxes_only_while_picking() {
        let html = page_html(Mode::Hub);
        assert!(html.contains("Select to remove"), "{html}");
        assert!(
            !html.contains("pick-all") && !html.contains("remove-intents"),
            "{html}"
        );
        let source = include_str!("monitor.rs");
        assert!(source.contains("<Show when=move || picking.get()><PickAll removal/></Show>"));
        assert!(source.contains("let pick_column = picking.get();"));
    }

    /// AC7: the four tabs, and the one repo filter above them.
    #[test]
    fn monitor_has_four_tabs_and_one_repo_filter() {
        let html = page_html(Mode::Hub);
        for (tab, panel) in [
            ("overview", "tiles"),
            ("intents", "intents"),
            ("events", "timeline"),
            ("sessions", "sessions-q"),
        ] {
            let at = html
                .find(&format!("id=\"panel-{tab}\""))
                .unwrap_or_else(|| panic!("{tab}: {html}"));
            assert!(html[at..].contains(&format!("id=\"{panel}\"")), "{tab}");
        }
        assert_eq!(html.matches("id=\"repo\"").count(), 1);
        assert!(html.find("id=\"repo\"") < html.find("role=\"tablist\""));
        assert!(html.find("id=\"cap\"") < html.find("role=\"tablist\""));
    }

    // ---- Removing finished intents ----

    /// AC1: only finished rows of the open hub get a usable checkbox; an open one says why not.
    #[test]
    fn removable_only_finished_rows_of_the_open_hub() {
        for (hub, repo, status, want) in [
            (Some("pay"), "pay", Some("done"), Pick::Finished),
            (Some("pay"), "pay", Some("closed"), Pick::Finished),
            (Some("pay"), "pay", Some("ready"), Pick::Open),
            (Some("pay"), "pay", None, Pick::None),
            (Some("pay"), "other", Some("done"), Pick::None),
            (None, "pay", Some("done"), Pick::None),
        ] {
            let got = format::pick(hub, repo, status);
            assert_eq!(got, want, "{hub:?} {repo} {status:?}");
        }
        let cell = |pick| {
            render(Mode::Hub, move || {
                ui! { <PickCell id="fix-login".to_owned() pick picked=RwSignal::new(HashSet::new())/> }
            })
        };
        let finished = cell(Pick::Finished);
        assert!(
            finished.contains("aria-label=\"Select fix-login\"") && !finished.contains("disabled"),
            "{finished}"
        );
        let open = cell(Pick::Open);
        for want in [
            "disabled",
            "aria-label=\"fix-login: still open; close it first\"",
            "title=\"still open; close it first\"",
        ] {
            assert!(open.contains(want), "{want}: {open}");
        }
        assert!(!cell(Pick::None).contains("<input"));
        // No open hub: no column and no button.
        let mode1 = page_html(Mode::Repo);
        assert!(mode1.contains("id=\"intents\""), "{mode1}");
        assert!(
            !mode1.contains("Select to remove") && !mode1.contains("remove-intents"),
            "{mode1}"
        );
    }

    fn two_intents() -> [Value; 3] {
        [
            ev(
                json!({"event": "agent.run", "repo": "r", "trace_id": "gone", "stage": "build", "agent": "a", "ms": 5, "outcome": "error"}),
            ),
            ev(json!({"event": "s", "repo": "r", "trace_id": "kept", "stage": "plan"})),
            // The same id in another repo is another intent.
            ev(json!({"event": "s", "repo": "q", "trace_id": "gone", "stage": "plan"})),
        ]
    }

    /// AC2: a removed intent has no row in the table.
    #[test]
    fn compute_hides_removed_rows_from_the_table() {
        let m = run_without(&["r/gone"], &two_intents(), "ms", "agent", "");
        let keys: Vec<&str> = m.intents.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["q/gone", "r/kept"]);
        assert_eq!(
            removed_note(1).unwrap(),
            "1 removed intent is not listed. Tiles, charts and events still count it."
        );
        assert_eq!(
            removed_note(3).unwrap(),
            "3 removed intents are not listed. Tiles, charts and events still count them."
        );
        assert_eq!(removed_note(0), None);
    }

    /// AC27: everything but the rows is the same with and without the removal.
    #[test]
    fn tiles_and_events_still_count_removed_intents() {
        let events = two_intents();
        let before = run(&events, "ms", "agent", "r/gone");
        let after = run_without(&["r/gone"], &events, "ms", "agent", "r/gone");
        assert_eq!(after.tiles[3].0, "1", "its error still counts");
        assert_eq!(after.events.len(), 1);
        assert!(after.trace_options.contains(&"r/gone".to_owned()));
        let but_rows = |m: Model| Model {
            intents: Vec::new(),
            ..m
        };
        assert!(but_rows(before) == but_rows(after));
    }

    /// The remove dialog at `step`, as text without tags.
    fn dialog(step: Step) -> (String, String) {
        let html = render(Mode::Hub, move || {
            let none = Memo::new(|_| Vec::new());
            let reload: Box<dyn Fn() + Send + Sync> = Box::new(|| {});
            let picked = RwSignal::new(HashSet::new());
            let removal = Removal::new(use_session(), picked, none, StoredValue::new(reload));
            removal.step.set(Some(step));
            ui! { <RemoveDialog removal/> }
        });
        let parts = html
            .split('<')
            .map(|p| p.split_once('>').map_or(p, |x| x.1));
        let text = parts.collect::<String>();
        (html, text)
    }

    /// AC3: the confirmation names each intent, worktree and ignored file, and what stays.
    #[test]
    fn remove_dialog_names_deleted_and_kept() {
        let plans = vec![
            json!({"id": "fix-login", "title": "Fix the login", "unfinished": false, "refused": null,
                "worktrees": [
                    {"repo": "api", "path": "/h/worktrees/fix-login/api", "ignored": ["target/"], "ignored_more": 0},
                    {"repo": "web", "path": "/h/worktrees/fix-login/web", "ignored": [".env", "conf/.env", "a/"], "ignored_more": 5}]}),
            json!({"id": "readme", "title": "Update", "unfinished": false, "refused": null, "worktrees": []}),
            json!({"id": "busy", "title": "Busy", "unfinished": false, "worktrees": [],
                "refused": {"code": "uncommitted_files", "message": "`api` has 1 uncommitted file: a.txt."}}),
        ];
        let (html, text) = dialog(Step::Confirm(plans));
        for want in [
            "This hides these intents from Monitor",
            "It cannot be undone.",
            "fix-login · Fix the login",
            "Deletes /h/worktrees/fix-login/api, with git-ignored files: target/",
            "/h/worktrees/fix-login/web, with git-ignored files: .env, conf/.env, a/ and 5 more folders",
            "No worktree on disk: only hides the row",
            "Cannot be removed, nothing of it will be deleted:busy: api has 1 uncommitted file: a.txt.",
            "Kept: the intent record and its page, local and remote branches",
            "Remove 2 intents",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        assert!(html.contains("aria-labelledby=\"dialog-remove-finished-intents\""));
        assert!(html.contains("id=\"dialog-remove-finished-intents\""));

        // Nothing left to remove: no Remove button.
        let refused = json!({"id": "busy", "refused": {"message": "no"}});
        let (html, text) = dialog(Step::Confirm(vec![refused]));
        assert!(!html.contains("remove-confirm") && !text.contains("Kept"));
        assert!(text.contains("Close"), "{text}");
    }

    /// AC16: what an interrupted removal left is named as such.
    #[test]
    fn remove_dialog_says_an_earlier_removal_did_not_finish() {
        let plan =
            json!({"id": "a", "title": "A", "worktrees": [], "unfinished": true, "refused": null});
        let (_, text) = dialog(Step::Confirm(vec![plan]));
        assert!(
            text.contains(
                "An earlier removal did not finish. What is left of its worktrees will be deleted."
            ),
            "{text}"
        );
        assert!(!text.contains("only hides the row"), "{text}");
        assert!(text.contains("Remove 1 intent"), "{text}");
    }

    /// P3: a browser that gave up waiting says nothing about the deletion, so it is no failure.
    /// A partial removal and a refusal are.
    #[test]
    fn remove_without_an_answer_is_not_a_failure() {
        assert_eq!(
            outcome_of_removal(Err(ApiError::Network)),
            Outcome::NoAnswer
        );
        let (html, text) = dialog(Step::Result(1, vec![("a".into(), Outcome::NoAnswer)]));
        assert!(
            text.contains("No answer from the hub. It may still be deleting."),
            "{text}"
        );
        assert!(!html.contains("callout err") && !html.contains("role=\"alert\""));
        assert!(!text.contains("could not be deleted"), "{text}");

        let partial = outcome_of_removal(Ok(json!({"id": "a", "removed": false, "repos": [
            {"name": "api", "removed": true},
            {"name": "web", "removed": false, "error": "`web`: could not delete `/t/web`: denied"}]})));
        let (html, text) = dialog(Step::Result(0, vec![("a".into(), partial)]));
        assert!(html.contains("callout err"), "{html}");
        assert!(
            text.contains("Some worktrees could not be deleted")
                && text.contains("web: could not delete /t/web: denied"),
            "{text}"
        );
        let refusal = json!({"error": "busy", "message": "Another removal is running."});
        assert_eq!(
            outcome_of_removal(Err(ApiError::Status(409, refusal))),
            Outcome::Refused("Another removal is running.".into())
        );
    }
}
