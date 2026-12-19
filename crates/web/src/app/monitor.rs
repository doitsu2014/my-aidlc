//! Monitor: tiles with sparklines, the activity chart, the agents, sessions, intents and events
//! tables, filters and the intent timeline, over `/api/events` and `/api/usage`. Data loads on the
//! client, then every 5 s while Live is on.

use super::client::{local, spawn, tz_offset_min, use_session, NavLink};
use super::format::RailState;
use super::format::{
    self, bucket_label, buckets, change, compact, dur, event_columns, full, intent_columns,
    parse_ts, progress, slot, token_deltas, STAGES,
};
use super::settings::{rows_of, text};
use super::sidebar::{HubInfo, MonitorIntents, RepoFilter, SideIntent};
use super::{ui, use_mode, Badge, Mode, PageBar, StageChip, StageRail};
use leptos::prelude::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const LIMIT: usize = 5000;
const DAY: f64 = 86_400_000.0;
/// The most intents the sidebar lists (the table lists all of them).
const SIDE_MAX: usize = 8;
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

/// The filter row; the picked intent lives in `MonitorIntents.trace`.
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
    /// The all-time rail and label from `format::progress`, shared by the table and the sidebar.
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
    let intents = by_trace
        .iter()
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

/// The sidebar rows: the newest last event in the range first, ties by key, at most `SIDE_MAX`.
fn side_intents(intents: &[IntentRow]) -> Vec<SideIntent> {
    let mut rows: Vec<&IntentRow> = intents.iter().collect();
    let last = |r: &IntentRow| parse_ts(&r.last).unwrap_or(f64::NEG_INFINITY);
    rows.sort_by(|a, b| last(b).total_cmp(&last(a)).then_with(|| a.key.cmp(&b.key)));
    rows.into_iter()
        .take(SIDE_MAX)
        .map(|r| SideIntent {
            key: r.key.clone(),
            id: r.id.clone(),
            repo: r.repo.clone(),
            count: r.count,
            stage: r.stage,
            state: r.state,
        })
        .collect()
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
    let MonitorIntents {
        rows: side_rows,
        trace,
    } = expect_context::<MonitorIntents>();
    // The sidebar list and the picked intent belong to this page only.
    on_cleanup(move || {
        side_rows.set(Vec::new());
        trace.set(String::new());
    });
    let sessions_q = RwSignal::new(String::new());

    let load = move || {
        let repo = repo.get_untracked();
        spawn(async move {
            let registry = match session.get("/api/settings/registry").await {
                Ok(v) => rows_of(&v["roots"]),
                Err(super::client::ApiError::Unauthorized) => return,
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
                Err(super::client::ApiError::Unauthorized) => return,
                Err(super::client::ApiError::Status(status, _)) => {
                    return msg.set(format!("Error {status}"))
                }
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
            msg.set(String::new());
            no_repos.set(registry.is_empty());
            updated.set(format::updated_label(
                super::client::now_ms(),
                tz_offset_min(),
            ));
            usage.set(map);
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

    Effect::new(move |_| side_rows.set(model.with(|m| side_intents(&m.intents))));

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
            ui! {
                <div class="card p-4 tile" title=move || tile().map(|t| t.1).unwrap_or_default()>
                    <span class="tile-label">{*label}</span>
                    <div class="flex items-baseline gap-2">
                        <strong class="tile-num">{move || tile().map(|t| t.0).unwrap_or_default()}</strong>
                        <span class=move || format!("chg {}", tile().map(|t| t.3).unwrap_or(""))>{move || tile().map(|t| t.2).unwrap_or_default()}</span>
                    </div>
                    <div class="relative h-10 mt-1"><canvas id=canvas_id aria-hidden="true"></canvas></div>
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

    let intents_rows = move || {
        let all = repo.get().is_empty();
        let hub_root = hub.and_then(|h| h.get()).map(|h| text(&h["root"]));
        model.with(|m| {
            let mut rows: Vec<AnyView> = m.intents.iter().map(|IntentRow { key: k, repo: r, id, last, count, errors: n, usage: u, stage, state, label }| {
                let k2 = k.clone();
                let row_repo = if all { r.clone() } else { repo.get_untracked() };
                let id_cell = if hub_mode && hub_root.as_deref() == Some(row_repo.as_str()) {
                    let text = id.clone();
                    ui! { <td><NavLink href=format!("/board/intent/{id}")>{text}</NavLink></td> }.into_any()
                } else {
                    ui! { <td>{id.clone()}</td> }.into_any()
                };
                ui! {
                    <tr class:has-error={*n > 0} on:click=move |_| trace.set(k2.clone())>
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
            rows.extend(m.owner_rows.iter().map(|u| ui! {
                <tr>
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
        <div class="grid xl:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)] gap-6">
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
                <div class="relative h-72" hidden=move || model.with(|m| m.chart_empty)><canvas id="chart" role="img" aria-label="Chart"></canvas></div>
                </div>
            </section>
            <section class="card p-0 min-w-0">
                <div class="card-hd"><h2 class="card-title m-0">"Agents and models"</h2></div>
                <div class="p-4 overflow-x-auto"><table id="agents" class="w-full border-collapse">
                    <thead><tr><th>"Stage"</th><th>"Agent"</th><th>"Model"</th><th class="num">"Events"</th><th class="num">"Errors"</th><th class="num">"Time (ms)"</th></tr></thead>
                    <tbody>{move || model.with(|m| m.agents.iter().map(|a| ui! {
                        <tr>
                            <td><StageChip stage=a[0].clone()/></td>
                            <td class:text-subtle={a[1] == "(no agent)"}>{a[1].clone()}</td>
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
    let intents_card = ui! {
        <section class="card p-0 min-w-0">
            <div class="card-hd">
                <h2 class="card-title m-0">"Intents"</h2>
                <span class="flex-1"></span>
                <span class="text-xs text-subtle">"Click a row to filter events · progress and tokens are all-time"</span>
            </div>
            <div class="p-4 overflow-x-auto"><table id="intents" class="w-full border-collapse">
                <thead><tr>{move || intent_columns(&repo.get()).into_iter().map(|h| header("intents", h)).collect_view()}</tr></thead>
                <tbody>{intents_rows}</tbody>
            </table></div>
        </section>
    }
    .into_any();
    let events_card = ui! {
        <section id="events" class="card p-0 min-w-0">
            <div class="card-hd flex-wrap">
                <h2 class="card-title m-0">"Events"</h2>
                <select id="trace" aria-label="Intent" on:change=move |ev| trace.set(event_target_value(&ev))><option value="">"Intent: all"</option>{options(|m| &m.trace_options, trace.into())}</select>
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
            <div class="p-4 max-h-[70vh] overflow-auto"><table class="w-full border-collapse">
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
    let sessions_card = ui! {
        <section id="sessions" class="card p-0 min-w-0" hidden=move || model.with(|m| m.sessions.is_empty()) && sessions_q.get().is_empty()>
            <div class="card-hd flex-wrap">
                <h2 class="card-title m-0">"Sessions"</h2>
                <span class="text-xs text-subtle">"latest snapshot per session, main transcript"</span>
                <span class="flex-1"></span>
                <input id="sessions-q" type="search" placeholder="Search sessions…" aria-label="Search sessions" bind:value=sessions_q/>
            </div>
            <div class="p-4 overflow-x-auto"><table class="w-full border-collapse">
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

    ui! {
        <main id="view-monitor">
            <PageBar title="Monitor" msg=msg>
                {toggles("Range", range, &[("7", "7d"), ("30", "30d"), ("90", "90d"), ("0", "All")], Signal::stored(false))}
                <span id="updated" class="text-xs text-subtle" role="status">{move || updated.get()}</span>
                <button id="auto" type="button" role="switch" class="switch" class:on=move || auto.get() aria-checked=move || auto.get().to_string()
                    aria-label="Live (refresh every 5 s)" on:click=move |_| auto.update(|a| *a = !*a)></button>
                <span class="text-xs text-muted">"Live"</span>
                <button id="refresh" type="button" class="btn" on:click=move |_| load()>"↻ Refresh"</button>
            </PageBar>
            <div class="px-4 py-6 flex flex-col gap-6">
                <p id="cap" class="callout warn m-0" hidden=move || !capped.get()>"Latest 5000 events only, older data may be missing."</p>
                <div class="flex flex-col gap-6" hidden=move || no_repos.get()>
                {timeline}
                <section id="tiles" class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">{tiles}</section>
                {charts}
                {intents_card}
                {events_card}
                {sessions_card}
                </div>
                <section id="no-repos" class="card p-8 flex flex-col items-center gap-2 text-center" hidden=move || !no_repos.get()>
                    <h2 class="m-0 text-base font-semibold">"No repos registered"</h2>
                    <p class="m-0 text-sm text-muted">"Run this in a repo to start collecting telemetry:"</p>
                    <code class="chip">"dtech-aidlc install"</code>
                </section>
            </div>
        </main>
    }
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
    use serde_json::json;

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
        let usage = HashMap::new();
        let f = Filters::default();
        compute(Inputs {
            events,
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

    fn row(key: &str, last: &str) -> IntentRow {
        IntentRow {
            key: key.into(),
            repo: "r".into(),
            id: key.into(),
            last: last.into(),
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
    fn side_intents_newest_first_capped_at_eight() {
        let rows: Vec<IntentRow> = (1..=10)
            .map(|d| row(&format!("i{d:02}"), &format!("2026-01-{d:02}T00:00:00Z")))
            .collect();
        let side = side_intents(&rows);
        let keys: Vec<&str> = side.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(
            keys,
            ["i10", "i09", "i08", "i07", "i06", "i05", "i04", "i03"]
        );
        let tie = [
            row("b", "2026-01-01T00:00:00Z"),
            row("a", "2026-01-01T00:00:00Z"),
        ];
        let keys: Vec<String> = side_intents(&tie).into_iter().map(|s| s.key).collect();
        assert_eq!(keys, ["a", "b"]);
    }

    #[test]
    fn side_intents_rail_matches_intents_row() {
        let events = [
            ev(json!({"event": "s", "repo": "r", "trace_id": "a", "stage": "design"})),
            ev(json!({"event": "s", "repo": "r", "trace_id": "b", "stage": "maintain"})),
            ev(
                json!({"event": "gate.approved", "outcome": "ok", "repo": "r", "trace_id": "b", "stage": "maintain"}),
            ),
            ev(json!({"event": "s", "repo": "q", "trace_id": "c", "stage": "build"})),
        ];
        let m = run(&events, "ms", "agent", "");
        let side = side_intents(&m.intents);
        assert_eq!(side.len(), 3);
        for s in &side {
            let r = m.intents.iter().find(|r| r.key == s.key).unwrap();
            assert_eq!((s.stage, s.state), (r.stage, r.state), "{}", s.key);
            assert_eq!((&s.id, &s.repo, s.count), (&r.id, &r.repo, r.count));
        }
    }
}
