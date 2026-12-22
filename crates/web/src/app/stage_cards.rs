//! The six stage cards (result, time and proof) and the report of the selected one.

use super::board::{file_name, repos_text, ExtBadges};
use super::client::{copy_text, focus, local, revoke_blob, spawn, use_session};
use super::format::{badge_class, ci_rollup, next_tab, short, situation, stage_cards, STAGES};
use super::markdown::{is_markdown, DocBody, ViewToggle};
use super::settings::{rows_of, text};
use super::{or_error, ui};
use leptos::prelude::*;
use serde_json::Value;

const NO_SCREENSHOT: &str = "UI was tested, but no screenshot was saved";

/// The cards are a tablist; the selected one opens its report below.
#[component]
pub fn StageCards(s: Value) -> impl IntoView {
    let session = use_session();
    let id = text(&s["id"]);
    let (cards, initial) = stage_cards(&s);
    // The cards that open a report: the arrow keys skip the others.
    let open: Vec<usize> = (0..cards.len()).filter(|i| cards[*i].1).collect();
    let selected = RwSignal::new(initial.unwrap_or(0));
    let has_report = initial.is_some();
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let at = open
            .iter()
            .position(|i| *i == selected.get_untracked())
            .unwrap_or(0);
        let next = next_tab(at, &ev.key(), open.len());
        if next != at {
            ev.prevent_default();
            selected.set(open[next]);
            focus(&format!("stage-tab-{}", STAGES[open[next]]));
        }
    };
    let tabs = cards
        .iter()
        .enumerate()
        .map(|(i, (row, open))| {
            let open = *open;
            let on = move || has_report && selected.get() == i;
            let (label, class) = result_of(&s, STAGES[i], row);
            let at = row["at"].as_str().map(|t| ui! { <span class="when">{local(t)}</span> });
            let proof = proof_lines(&s, STAGES[i], row)
                .into_iter()
                .map(|l| ui! { <span class="line">{l}</span> })
                .collect_view();
            ui! {
                <button type="button" role="tab" class="scard" data-stage=STAGES[i] id=format!("stage-tab-{}", STAGES[i]) aria-controls="report"
                    disabled=!open aria-selected=move || on().to_string() tabindex=move || if on() { "0" } else { "-1" }
                    on:click=move |_| selected.set(i)>
                    <span class="hd"><b>{STAGES[i]}</b><span class=class>{label}</span></span>
                    {at}{proof}
                </button>
            }
        })
        .collect_view();
    let rows = StoredValue::new(cards.into_iter().map(|c| c.0).collect::<Vec<Value>>());
    let artifact = {
        let id = id.clone();
        LocalResource::new(move || {
            let path = format!("/api/intents/{id}/artifacts/{}", STAGES[selected.get()]);
            async move {
                if has_report {
                    session.get(&path).await
                } else {
                    Ok(Value::Null)
                }
            }
        })
    };
    // ponytail: refetched on every card switch; cache per stage if switching feels slow.
    let copy = Callback::new(move |()| {
        let text = artifact.get_untracked().and_then(Result::ok);
        copy_text(text.as_ref().and_then(|a| a["text"].as_str()).unwrap_or(""));
    });
    let report = move || {
        let i = selected.get();
        let row = rows.with_value(|r| r[i].clone());
        let path = text(&row["artifact"]);
        ui! {
            <ReportHeader id=id.clone() r=row.clone() copy/>
            <Suspense>{move || artifact.get().map(|r| or_error(r, |a| {
                let body = a["text"].as_str().unwrap_or("(no artifact yet)").to_owned();
                ui! { <DocBody text=body markdown=is_markdown(&path)/> }
            }))}</Suspense>
            <Screenshots id=id.clone() r=row/>
        }
    };
    let panel = if has_report {
        ui! {
            <div role="tabpanel" id="report" tabindex="-1" class="card p-4 flex flex-col gap-3 min-w-0 max-h-[70vh] overflow-auto"
                aria-labelledby=move || format!("stage-tab-{}", STAGES[selected.get()])>
                {report}
            </div>
        }
        .into_any()
    } else {
        ui! { <p id="report" class="card p-4 m-0 label">"No reports yet."</p> }.into_any()
    };
    ui! {
        <section class="flex flex-col gap-3 min-w-0" aria-label="Stages">
            <div role="tablist" aria-label="Stage reports" class="scards" on:keydown=on_key>{tabs}</div>
            {panel}
        </section>
    }
}

/// A card's result and its badge class. The current stage has no result yet, so it shows where the
/// intent stands.
fn result_of(s: &Value, stage: &str, row: &Value) -> (String, String) {
    let status = row["status"].as_str().unwrap_or("pending");
    if status != "pending" {
        return (status.to_owned(), badge_class(status).to_owned());
    }
    match situation(s).filter(|_| s["stage"] == stage && s["runner"].is_object()) {
        Some(k) => (k.board.to_owned(), format!("badge {}", k.tone)),
        None if row["stale"] == true => ("to run again".to_owned(), "badge warn".to_owned()),
        None => ("Not started".to_owned(), "badge".to_owned()),
    }
}

fn counted(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// What a stage left as proof, one line each; nothing for a stage without a result.
fn proof_lines(s: &Value, stage: &str, row: &Value) -> Vec<String> {
    if row["status"].as_str().unwrap_or("pending") == "pending" {
        return Vec::new();
    }
    let proof = &row["proof"];
    let mut out = Vec::new();
    let count = |v: &Value| v.as_u64().unwrap_or(0);
    let report = row["artifact"].as_str().filter(|a| !matches!(*a, "" | "-"));
    match stage {
        "design" if !rows_of(&s["repos"]).is_empty() => out.push(repos_text(&s["repos"])),
        "build" if proof["work"].is_object() => out.push(format!(
            "{} · {}",
            counted(count(&proof["work"]["commits"]), "commit"),
            counted(count(&proof["work"]["files"]), "file")
        )),
        "test" if proof["criteria"].is_object() => {
            let c = &proof["criteria"];
            out.push(format!(
                "{} pass · {} fail · {} not checked",
                count(&c["pass"]),
                count(&c["fail"]),
                count(&c["not_checked"])
            ));
        }
        "deploy" => {
            out.extend(s["release_decision"].as_str().map(str::to_owned));
            let prs: Vec<String> = rows_of(&s["repos"])
                .iter()
                .filter_map(|r| r["pr"]["number"].as_u64())
                .map(|n| format!("#{n}"))
                .collect();
            let ci = ci_rollup(&s["repos"]);
            if !prs.is_empty() {
                out.push(format!("PR {} · CI {ci}", prs.join(", ")));
            }
        }
        _ => {}
    }
    if out.is_empty() && report.is_some() {
        out.push("Report available".to_owned());
    }
    match rows_of(&proof["screenshots"]).len() as u64 {
        0 if proof["ui_tested"] == true => out.push(NO_SCREENSHOT.to_owned()),
        0 => {}
        n => out.push(counted(n, "screenshot")),
    }
    out
}

/// The open report's path, revision, extension badges and note, with Preview / Source and Copy.
#[component]
fn ReportHeader(id: String, r: Value, copy: Callback<()>) -> impl IntoView {
    let rev = r["revision"].as_str().filter(|v| !v.is_empty()).map(|v| {
        let label = format!("rev {}", short(Some(v)));
        ui! { <span class="chip" title=v.to_owned()>{label}</span> }
    });
    let note = ["note", "reason"]
        .iter()
        .find_map(|k| r[*k].as_str().filter(|n| !n.is_empty()))
        .map(|n| ui! { <p class="m-0 text-xs text-muted whitespace-pre-wrap break-words">{n.to_owned()}</p> });
    let path = text(&r["artifact"]);
    ui! {
        <div class="flex flex-wrap items-center gap-2 text-xs text-muted">
            <span class="font-mono break-all" title=path.clone()>{file_name(&path).to_owned()}</span>
            {rev}
            <ExtBadges id r=r.clone()/>
            <span class="flex-1"></span>
            <ViewToggle/>
            <button type="button" class="btn btn-ghost" on:click=move |_| copy.run(())>"Copy"</button>
        </div>
        {note}
    }
}

/// The stage's screenshots, or that a tested UI has none; nothing for a stage without UI.
#[component]
fn Screenshots(id: String, r: Value) -> impl IntoView {
    let proof = &r["proof"];
    let stage = text(&r["stage"]);
    let shots = rows_of(&proof["screenshots"]);
    let missing = (shots.is_empty() && proof["ui_tested"] == true)
        .then(|| ui! { <p class="m-0 text-sm text-warn">{NO_SCREENSHOT}</p> });
    let hidden = proof["hidden"].as_u64().filter(|n| *n > 0).map(|n| {
        ui! { <p class="m-0 text-xs text-muted">{format!("{} not shown: too old, too large, too many or not an image", counted(n, "file"))}</p> }
    });
    let figures = shots
        .iter()
        .map(|n| {
            let name = text(n);
            let path = format!("/api/intents/{id}/proof/{stage}/{name}");
            ui! { <Shot path name/> }
        })
        .collect_view();
    let title = (!shots.is_empty()).then(|| ui! { <h3 class="card-title m-0">"Screenshots"</h3> });
    ui! { {title}<div class="shots">{figures}</div>{missing}{hidden} }
}

/// One screenshot through a Blob URL: an `<img>` cannot send the token.
#[component]
fn Shot(path: String, name: String) -> impl IntoView {
    let session = use_session();
    let url = RwSignal::new(None::<Result<String, String>>);
    Effect::new(move |_| {
        let path = path.clone();
        spawn(async move {
            let got = session.blob(&path).await.map_err(|e| e.to_string());
            // The card was closed meanwhile: nothing shows the picture, so free it.
            if let Some(Some(Ok(unused))) = url.try_set(Some(got)) {
                revoke_blob(&unused);
            }
        });
    });
    on_cleanup(move || {
        if let Some(Some(Ok(u))) = url.try_get_untracked() {
            revoke_blob(&u);
        }
    });
    let alt = name.clone();
    let body = move || match url.get() {
        None => ui! { <p class="m-0 text-xs text-muted">"Loading…"</p> }.into_any(),
        Some(Ok(src)) => ui! { <img src=src alt=alt.clone()/> }.into_any(),
        Some(Err(e)) => {
            ui! { <p class="m-0 text-xs err">{format!("Could not load: {e}")}</p> }.into_any()
        }
    };
    ui! { <figure>{body}<figcaption class="font-mono text-xs text-muted">{name.clone()}</figcaption></figure> }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use serde_json::json;

    fn proof(shots: Value, ui: Value) -> Value {
        json!({"screenshots": shots, "hidden": 0, "ui_tested": ui, "criteria": null})
    }

    fn intent() -> Value {
        let row = |stage: &str, status: &str, artifact: &str, proof: Value| {
            json!({"stage": stage, "status": status, "artifact": artifact, "at": "2026-12-21T14:02:00Z",
                "revision": "fnv1a64:3f2a91c0aa", "proof": proof})
        };
        let mut build = proof(json!([]), json!(true));
        build["work"] = json!({"commits": 4, "files": 1});
        let mut test = proof(json!(["a.png", "b.png"]), json!(true));
        test["criteria"] = json!({"pass": 18, "fail": 0, "not_checked": 2});
        json!({"id": "i-1", "stage": "deploy", "release_decision": "ready",
            "runner": {"state": "queued"}, "situation": {"kind": "queued", "stage": "maintain"},
            "repos": [{"name": "api", "ci": "pass", "pr": {"number": 12, "state": "open"}}, {"name": "web"}],
            "stages": [
                row("plan", "approved", "x/intent.md", proof(json!([]), json!(null))),
                row("design", "skipped", "-", proof(json!([]), json!(null))),
                row("build", "approved", "x/plan.md", build),
                row("test", "approved", "x/test-report.md", test),
                row("deploy", "ready", "x/review.md", proof(json!([]), json!(null))),
                {"stage": "maintain", "status": "pending", "artifact": "-", "at": null, "proof": proof(json!([]), json!(null))}]})
    }

    fn cards(s: Value) -> Vec<String> {
        let html = render(Mode::Hub, move || ui! { <StageCards s/> });
        html.split("role=\"tab\"")
            .skip(1)
            .map(|c| c[..c.find("</button>").unwrap()].to_owned())
            .collect()
    }

    /// AC24: six cards with result, time and proof; a pending one is disabled.
    #[test]
    fn stage_cards_show_result_time_and_proof() {
        let cards = cards(intent());
        assert_eq!(cards.len(), 6);
        let time = local("2026-12-21T14:02:00Z");
        for (i, parts) in [
            vec![">approved<", ">Report available<"],
            vec![">skipped<", ">api +1<"],
            vec![">4 commits · 1 file<", NO_SCREENSHOT],
            vec![">18 pass · 0 fail · 2 not checked<", ">2 screenshots<"],
            vec![">ready<", ">PR #12 · CI pass<"],
        ]
        .into_iter()
        .enumerate()
        {
            for part in parts {
                assert!(cards[i].contains(part), "{i} {part}: {}", cards[i]);
            }
            assert!(cards[i].contains(&time), "{i}: {}", cards[i]);
            assert!(!cards[i].contains("disabled"), "{i}: {}", cards[i]);
        }
        assert!(cards[4].contains("aria-selected=\"true\""), "{}", cards[4]);
        assert!(
            cards[5].contains(">Not started<") && cards[5].contains("disabled"),
            "{}",
            cards[5]
        );
    }

    /// The current stage without a result shows where the intent stands.
    #[test]
    fn stage_card_of_the_running_stage_shows_the_situation() {
        let mut s = intent();
        s["stage"] = json!("maintain");
        s["runner"] = json!({"state": "running"});
        s["situation"] = json!({"kind": "running"});
        let last = cards(s).pop().unwrap();
        assert!(
            last.contains(">running<") && last.contains("disabled"),
            "{last}"
        );
    }

    /// AC28: no picture without screenshots, and a tested UI without one says so.
    #[test]
    fn screenshots_without_files_render_no_image() {
        let shots = |shots: Value, ui: Value| {
            let r = json!({"stage": "test", "proof": proof(shots, ui)});
            render(
                Mode::Hub,
                move || ui! { <Screenshots id="i".to_owned() r/> },
            )
        };
        let none = shots(json!([]), json!(null));
        assert!(
            !none.contains("<img") && !none.contains("<figure") && !none.contains(NO_SCREENSHOT),
            "{none}"
        );
        assert!(shots(json!([]), json!(true)).contains(NO_SCREENSHOT));
        let two = shots(json!(["a.png", "b.png"]), json!(true));
        assert_eq!(two.matches("<figure").count(), 2, "{two}");
        assert!(
            two.contains(">a.png</figcaption>") && !two.contains(NO_SCREENSHOT),
            "{two}"
        );
    }

    /// AC29: every stage's report is Markdown, opens in Preview and has the switch.
    #[test]
    fn every_stage_report_has_the_markdown_switch() {
        for stage in &dtech_aidlc_core::stages::STAGES {
            let path = format!(".dtech-aidlc/intents/i/{}", stage.artifact);
            assert!(is_markdown(&path), "{path}");
            let r = json!({"stage": stage.id, "artifact": path});
            let html = render(Mode::Hub, move || {
                ui! { <ReportHeader id="i".to_owned() r copy=Callback::new(|()| ())/><DocBody text="## Goal" markdown=true/> }
            });
            assert!(html.contains("aria-label=\"Markdown view\""), "{html}");
            assert!(html.contains("<h3") && !html.contains("## Goal"), "{html}");
        }
    }

    #[test]
    fn stage_cards_without_reports_say_so() {
        let html = render(
            Mode::Hub,
            || ui! { <StageCards s=json!({"id": "i", "stage": "plan", "stages": []})/> },
        );
        assert!(html.contains("No reports yet."), "{html}");
        assert_eq!(html.matches("disabled").count(), 6, "{html}");
    }

    #[test]
    fn report_header_offers_the_extension_brief_and_copy() {
        let r = json!({"stage": "build", "artifact": "x/plan.md",
            "extensions": {"hub": "fnv1a64:1111111111111111", "repo": "fnv1a64:2222222222222222"}});
        let html = render(Mode::Hub, move || {
            ui! { <ReportHeader id="i".to_owned() r copy=Callback::new(|()| ())/> }
        });
        assert!(html.contains("ext: hub"), "{html}");
        assert!(html.contains("ext: repo"), "{html}");
        assert!(html.contains(">Copy</button>"), "{html}");
    }
}
