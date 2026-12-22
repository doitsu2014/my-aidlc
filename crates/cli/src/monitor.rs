//! `dtech-aidlc monitor`: the web Monitor's data (`core::telemetry`) as plain text, for every
//! registered repo. No server and no UI; the charts live in `dtech-aidlc-web` only.

use dtech_aidlc_core::{home, removal, stages::STAGES, telemetry};
use serde_json::Value;

/// Events read per call, as the web Monitor reads them.
const MAX_EVENTS: usize = 5000;

/// `{events, removed, usage, skipped}` over the registered repos, or one with `repo`; only intent `id`
/// when given.
pub fn data(id: Option<&str>, repo: Option<&str>) -> Result<Value, String> {
    let roots = home::roots(&home::dir()?)?;
    let mut q: Vec<String> = repo
        .map(|r| format!("root={r}"))
        .into_iter()
        .chain(id.map(|i| format!("trace={i}")))
        .collect();
    let fail = |(_, code): (u16, &str)| match code {
        "bad_query" => {
            "unknown --repo (see dtech-aidlc-web Settings, or the registry) or invalid intent id"
                .to_owned()
        }
        c => format!("telemetry: {c}"),
    };
    let mut usage = telemetry::usage(&roots, &q.join("&")).map_err(fail)?;
    q.push(format!("limit={MAX_EVENTS}"));
    let mut v = removal::events(&roots, &q.join("&")).map_err(fail)?;
    v["usage"] = usage["usage"].take();
    Ok(v)
}

/// The text report: intents and the newest `last` events, or with `id` that intent's timeline.
pub fn render(v: &Value, id: Option<&str>, last: usize) -> String {
    let events: &[Value] = v["events"].as_array().map_or(&[], Vec::as_slice);
    let usage: &[Value] = v["usage"].as_array().map_or(&[], Vec::as_slice);
    let mut out = String::new();
    match id {
        None => {
            let removed: &[Value] = v["removed"].as_array().map_or(&[], Vec::as_slice);
            out += "Intents\n";
            out += &intents(events, usage, removed);
            if let Some(line) = not_listed(removed.len()) {
                out += &format!("{line}\n");
            }
            let n = events.len().min(last);
            out += &format!("\nEvents (newest {n} of {}; times UTC)\n", events.len());
            let mut rows = vec![head(&[
                "TIME", "REPO", "EVENT", "INTENT", "STAGE", "AGENT", "VIA", "OUTCOME", "DURATION",
            ])];
            for e in events.iter().rev().take(last) {
                rows.push(vec![
                    time(e),
                    s(&e["repo"]),
                    s(&e["event"]),
                    s(&e["trace_id"]),
                    s(&e["stage"]),
                    s(&e["agent"]),
                    s(&e["via"]),
                    outcome(e),
                    dur(&e["ms"]),
                ]);
            }
            out += &table(&rows);
        }
        Some(id) => {
            out += &intents(events, usage, &[]);
            out += "\nTimeline (times UTC)\n";
            let mut span = None;
            for e in events {
                if span != Some(&e["span_id"]) {
                    span = Some(&e["span_id"]);
                    out += &format!("{}\n", e["span_id"].as_str().unwrap_or("(no stage)"));
                }
                let cells = [
                    time(e),
                    s(&e["event"]),
                    s(&e["agent"]),
                    s(&e["model"]),
                    s(&e["via"]),
                    outcome(e),
                    dur(&e["ms"]),
                ];
                out += &format!(
                    "  {}\n",
                    cells
                        .iter()
                        .filter(|c| !c.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("  ")
                );
            }
            if events.is_empty() {
                out += &format!("  no events for {id}\n");
            }
        }
    }
    if let Some(sk) = v["skipped"].as_array().filter(|a| !a.is_empty()) {
        out += &format!(
            "\nskipped (missing or unreadable): {}\n",
            sk.iter().map(s).collect::<Vec<_>>().join(", ")
        );
    }
    out.trim_end().to_owned()
}

/// How many intents a person removed; the web Monitor says the same under its table.
fn not_listed(removed: usize) -> Option<String> {
    match removed {
        0 => None,
        1 => Some("1 removed intent is not listed. The events still count it.".into()),
        n => Some(format!(
            "{n} removed intents are not listed. The events still count them."
        )),
    }
}

/// One row per (repo, intent) in first-seen order without the `removed` ones, then the turns that
/// name no single intent.
fn intents(events: &[Value], usage: &[Value], removed: &[Value]) -> String {
    let is_removed =
        |repo: &str, id: &str| removed.iter().any(|r| r["repo"] == repo && r["id"] == id);
    let mut order: Vec<(String, String)> = vec![];
    for e in events {
        let k = (s(&e["repo"]), s(&e["trace_id"]));
        if !k.1.is_empty() && !order.contains(&k) && !is_removed(&k.0, &k.1) {
            order.push(k);
        }
    }
    let tok = |repo: &str, owner: &str| {
        let u = usage
            .iter()
            .find(|u| u["repo"] == repo && u["owner"] == owner);
        let n = |k: &str| {
            u.and_then(|u| u[k].as_i64())
                .map_or("unknown".into(), |x| x.to_string())
        };
        let star = if u.is_some_and(|u| u["status"] == "partial") {
            " *"
        } else {
            ""
        };
        (n("input_tokens") + star, n("output_tokens") + star)
    };
    let mut rows = vec![head(&[
        "REPO",
        "INTENT",
        "STAGE",
        "LAST",
        "EVENTS",
        "ERRORS",
        "TOKENS IN",
        "TOKENS OUT",
    ])];
    for (repo, id) in &order {
        let list: Vec<&Value> = events
            .iter()
            .filter(|e| e["repo"] == repo.as_str() && e["trace_id"] == id.as_str())
            .collect();
        let errors = list.iter().filter(|e| e["outcome"] == "error").count();
        let (i, o) = tok(repo, id);
        rows.push(vec![
            repo.clone(),
            id.clone(),
            progress(&list),
            list.last().map_or(String::new(), |e| time(e)),
            list.len().to_string(),
            errors.to_string(),
            i,
            o,
        ]);
    }
    for owner in ["(unattributed)", "(shared)"] {
        for u in usage.iter().filter(|u| u["owner"] == owner) {
            let (i, o) = tok(&s(&u["repo"]), owner);
            rows.push(vec![
                s(&u["repo"]),
                owner.into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                i,
                o,
            ]);
        }
    }
    if rows.len() == 1 {
        return "  no intents with events yet\n".into();
    }
    table(&rows) + "\n"
}

/// Stage position from events only, as the web Monitor shows it: `build 3/6`, `done 6/6`, `, closed`.
fn progress(list: &[&Value]) -> String {
    let idx = |e: &&Value| STAGES.iter().position(|st| e["stage"] == st.id);
    let Some(cur) = list.iter().filter_map(idx).max() else {
        return String::new();
    };
    let ok_at = |name: &str| {
        list.iter()
            .any(|e| e["event"] == name && e["outcome"] == "ok" && e["stage"] == STAGES[cur].id)
    };
    let done = ok_at("gate.approved") || ok_at("stage.skipped");
    let mut label = if done && cur == STAGES.len() - 1 {
        "done 6/6".to_owned()
    } else {
        format!("{} {}/6", STAGES[cur].id, cur + 1)
    };
    if list
        .iter()
        .any(|e| e["event"] == "intent.closed" && e["outcome"] == "ok")
    {
        label += ", closed";
    }
    label
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        x => x.to_string(),
    }
}

fn head(cols: &[&str]) -> Vec<String> {
    cols.iter().map(|c| c.to_string()).collect()
}

/// `2026-12-17T10:00:00.123Z` → `2026-12-17 10:00:00`.
fn time(e: &Value) -> String {
    e["ts"].as_str().map_or(String::new(), |t| {
        t.get(..19).unwrap_or(t).replace('T', " ")
    })
}

fn outcome(e: &Value) -> String {
    if e["outcome"] == "error" {
        "! error".into()
    } else {
        s(&e["outcome"])
    }
}

/// As the web Monitor: `850 ms`, `12 s`, `3 m 5 s`, `2 h 10 m`.
fn dur(ms: &Value) -> String {
    let Some(ms) = ms.as_i64() else {
        return String::new();
    };
    let x = ms / 1000;
    match ms {
        ..1000 => format!("{ms} ms"),
        _ if x < 60 => format!("{x} s"),
        _ if x < 3600 => format!("{} m {} s", x / 60, x % 60),
        _ => format!("{} h {} m", x / 3600, x % 3600 / 60),
    }
}

/// Left-aligned columns, two spaces apart; trailing blanks trimmed.
fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let w: Vec<usize> = (0..cols)
        .map(|c| {
            rows.iter()
                .map(|r| r.get(c).map_or(0, |x| x.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |r: &Vec<String>| {
        r.iter()
            .enumerate()
            .map(|(i, x)| format!("{x:<0$}", w[i]))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_owned()
    };
    rows.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn report_shapes() {
        let ev = |stage: &str, event: &str, outcome: &str, ms: i64| {
            json!({"repo": "pay", "trace_id": "x1", "stage": stage, "event": event, "outcome": outcome, "ms": ms,
                "ts": "2026-12-17T10:00:00.123Z", "span_id": stage, "via": "cli"})
        };
        let v = json!({"events": [ev("plan", "intent.started", "ok", 5), ev("plan", "gate.approved", "ok", 1200),
            ev("design", "stage.reported", "error", 61_000)],
            "usage": [{"repo": "pay", "owner": "x1", "input_tokens": 10, "output_tokens": null, "status": "partial"}],
            "skipped": ["gone"]});
        let all = render(&v, None, 2);
        assert!(all.contains("pay   x1      design 2/6  2026-12-17 10:00:00  3       1       10 *       unknown *"), "{all}");
        assert!(
            all.contains("Events (newest 2 of 3; times UTC)") && all.contains("! error  1 m 1 s"),
            "{all}"
        );
        assert!(
            all.ends_with("skipped (missing or unreadable): gone"),
            "{all}"
        );
        let one = render(&v, Some("x1"), 20);
        assert!(
            one.contains("plan\n  2026-12-17 10:00:00  intent.started  cli  ok  5 ms\n"),
            "{one}"
        );
        assert!(
            one.contains("design\n  2026-12-17 10:00:00  stage.reported  cli  ! error  1 m 1 s"),
            "{one}"
        );
        assert_eq!(
            render(
                &json!({"events": [], "usage": [], "skipped": []}),
                Some("x9"),
                20
            ),
            "  no intents with events yet\n\nTimeline (times UTC)\n  no events for x9".trim_end()
        );
    }
}
