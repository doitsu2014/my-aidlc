//! The six stage cards (result, time and proof) and the report of the selected one.

use super::artifact_editor::ArtifactEditor;
use super::board::{file_name, has_brief, repos_text, Brief};
use super::client::{copy_text, focus, local, spawn, use_session, ApiError};
use super::format::{
    badge_class, ci_rollup, decision_stage, next_tab, short, situation, stage_cards, IntentTab,
    STAGES,
};
use super::gallery::{self, Gallery};
use super::intent_state::IntentUi;
use super::markdown::{is_markdown, DocBody, ViewToggle};
use super::mockup::Mockups;
use super::settings::{rows_of, text};
use super::{ui, Menu, MenuItem};
use leptos::prelude::*;
use serde_json::Value;

const NO_SCREENSHOT: &str = "UI was tested, but no screenshot was saved";
const REPORT_AVAILABLE: &str = "Report available";

/// The stage whose report is open: the chosen card, else the one the intent is at. `None` without
/// any report.
fn open_stage(cx: IntentUi) -> Memo<Option<usize>> {
    Memo::new(move |_| {
        let (cards, at) = cx.intent.with(stage_cards);
        let chosen = cx
            .stage
            .get()
            .filter(|i| cards.get(*i).is_some_and(|c| c.1));
        chosen.or(at)
    })
}

/// One row of cards, a tablist: choosing one opens its report below.
#[component]
pub fn StageCards(cx: IntentUi) -> impl IntoView {
    let shown = open_stage(cx);
    let on = move |i: usize| cx.tab.get() == IntentTab::Report && shown.get() == Some(i);
    let choose = move |i: usize| {
        cx.stage.set(Some(i));
        cx.tab.set(IntentTab::Report);
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        // The cards that open a report: the arrow keys skip the others.
        let (cards, _) = cx.intent.with_untracked(stage_cards);
        let open: Vec<usize> = (0..cards.len()).filter(|i| cards[*i].1).collect();
        let Some(at) = open.iter().position(|i| Some(*i) == shown.get_untracked()) else {
            return;
        };
        let next = next_tab(at, &ev.key(), open.len());
        if next != at {
            ev.prevent_default();
            choose(open[next]);
            focus(&format!("stage-tab-{}", STAGES[open[next]]));
        }
    };
    let cards = move || {
        cx.intent.with(|s| {
            stage_cards(s)
                .0
                .into_iter()
                .enumerate()
                .map(|(i, (row, open))| {
                    let (label, class) = result_of(s, STAGES[i], &row);
                    let at = row["at"].as_str().map(local);
                    let proof = proof_lines(s, STAGES[i], &row).join(" · ");
                    let all = [at.clone().unwrap_or_default(), proof.clone()];
                    let title = all.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                    ui! {
                        <button type="button" role="tab" class="scard" data-stage=STAGES[i] id=format!("stage-tab-{}", STAGES[i]) aria-controls="report"
                            title=(!title.is_empty()).then_some(title) disabled=!open aria-selected=move || on(i).to_string()
                            tabindex=move || if shown.get() == Some(i) { "0" } else { "-1" } on:click=move |_| choose(i)>
                            <span class="hd"><b>{STAGES[i]}</b><span class=class>{label}</span></span>
                            <span class="line">{proof}</span>
                        </button>
                    }
                })
                .collect_view()
        })
    };
    ui! { <div role="tablist" aria-label="Stage reports" class="scards" on:keydown=on_key>{cards}</div> }
        .into_any()
}

/// A report that is only read: another stage than the one whose decision waits.
#[derive(Clone, Debug, Default, PartialEq)]
struct Read {
    stage: usize,
    text: Option<Value>,
    error: Option<String>,
}

/// Whether a stage has a file, so there is a report to read.
fn has_report(row: &Value) -> bool {
    !matches!(row["artifact"].as_str().unwrap_or_default(), "" | "-")
}

/// The report of the chosen stage: its header with the decision note, the text, the mockups and
/// the images. The report a decision is about always comes with the page's intent.
#[component]
pub fn ReportPane(cx: IntentUi) -> impl IntoView {
    let session = use_session();
    let stage = open_stage(cx);
    let decides = Memo::new(move |_| {
        let waits = cx.intent.with(decision_stage);
        waits.is_some() && stage.get().map(|i| STAGES[i]) == waits.as_deref()
    });
    let row = Memo::new(move |_| {
        let i = stage.get()?;
        cx.intent
            .with(|s| Some((stage_cards(s).0.swap_remove(i).0, proof_time(s, i))))
    });
    let reported = Memo::new(move |_| row.with(|r| r.as_ref().is_some_and(|r| has_report(&r.0))));
    let other = RwSignal::new(Read::default());
    let asked = StoredValue::new(0u32);
    Effect::new(move |_| {
        cx.loads.track();
        let Some(i) = stage.get().filter(|_| !decides.get() && reported.get()) else {
            return;
        };
        // The old text stays until the new one is there, but never under another stage's name.
        if other.with_untracked(|o| o.stage != i) {
            other.set(Read {
                stage: i,
                ..Read::default()
            });
        }
        let number = asked.try_update_value(|n| {
            *n += 1;
            *n
        });
        let path = cx.path(&format!("artifacts/{}", STAGES[i]));
        spawn(async move {
            let got = session.get(&path).await;
            if number.is_none() || asked.try_get_value() != number {
                return;
            }
            other.update(|o| match got {
                Ok(text) => (o.text, o.error) = (Some(text), None),
                Err(e) => o.error = Some(e.to_string()),
            });
        });
    });
    let answer = Memo::new(move |_| -> (Option<Value>, Option<String>) {
        if !decides.get() {
            return other.with(|o| (o.text.clone(), o.error.clone()));
        }
        let split = |r: &Result<Value, ApiError>| match r {
            Ok(v) => (Some(v.clone()), None),
            Err(e) => (None, Some(e.to_string())),
        };
        cx.page
            .with(|p| p.as_ref().and_then(|p| p.report.as_ref()).map(split))
            .unwrap_or_default()
    });
    let copy = Callback::new(move |()| {
        answer.with_untracked(|(a, _)| {
            copy_text(a.as_ref().and_then(|a| a["text"].as_str()).unwrap_or(""));
        });
    });
    let header = move || {
        row.get()
            .filter(|(r, _)| has_report(r))
            .map(|(r, when)| ui! { <ReportHeader id=cx.id() r when copy/> })
    };
    let body = move || {
        if cx.editing.shows(stage.get()) {
            return None;
        }
        if !reported.get() {
            return stage
                .get()
                .map(|_| ui! { <p class="m-0 label">"No report yet."</p> }.into_any());
        }
        let (a, error) = answer.get();
        let path = row.with(|r| r.as_ref().map(|r| text(&r.0["artifact"])))?;
        let error = error.map(|e| ui! { <p class="m-0 text-sm err" role="alert">{e}</p> });
        let text = a.map(|a| {
            let text = a["text"].as_str().unwrap_or("(no artifact yet)").to_owned();
            ui! { <DocBody text markdown=is_markdown(&path)/> }
        });
        let waiting = (text.is_none() && error.is_none())
            .then(|| ui! { <p class="m-0 label">"Loading the report…"</p> });
        Some(ui! { {error}{text}{waiting} }.into_any())
    };
    // Only another stage makes these anew: an open dialog stays when the counts change.
    let proof = Memo::new(move |_| {
        row.with(|r| r.as_ref().map(|r| r.0["proof"].clone()))
            .unwrap_or_default()
    });
    let left = move || {
        stage
            .get()
            .map(|i| ui! { <Left id=cx.id() stage=STAGES[i].to_owned() proof loads=cx.loads/> })
    };
    let none = move || {
        stage
            .get()
            .is_none()
            .then(|| ui! { <p class="m-0 label">"No reports yet."</p> })
    };
    ui! { {none}{header}<ArtifactEditor cx stage answer/>{body}{left} }.into_any()
}

/// When a stage reported and what it left, for the report's header.
fn proof_time(s: &Value, stage: usize) -> String {
    let row = rows_of(&s["stages"])
        .into_iter()
        .find(|r| r["stage"] == STAGES[stage])
        .unwrap_or_default();
    let mut parts: Vec<String> = row["at"].as_str().map(local).into_iter().collect();
    parts.extend(
        proof_lines(s, STAGES[stage], &row)
            .into_iter()
            .filter(|l| l != NO_SCREENSHOT && l != REPORT_AVAILABLE),
    );
    parts.join(" · ")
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

pub(super) fn counted(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The images of this run, for the card; `None` without one.
fn image_line(proof: &Value) -> Option<String> {
    let n = proof["images"]["current"].as_u64().filter(|n| *n > 0)?;
    Some(counted(n, "screenshot"))
}

/// What a stage left as proof, one line each; for a stage without a result only its images.
fn proof_lines(s: &Value, stage: &str, row: &Value) -> Vec<String> {
    let proof = &row["proof"];
    if row["status"].as_str().unwrap_or("pending") == "pending" {
        return image_line(proof).into_iter().collect();
    }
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
        out.push(REPORT_AVAILABLE.to_owned());
    }
    let untested = (proof["ui_tested"] == true).then(|| NO_SCREENSHOT.to_owned());
    out.extend(image_line(proof).or(untested));
    out
}

/// The open report's file, revision and time, with Preview / Source and a menu that holds the brief
/// and Copy; the note of its decision below.
#[component]
fn ReportHeader(
    id: String,
    r: Value,
    #[prop(optional)] when: String,
    copy: Callback<()>,
) -> impl IntoView {
    let rev = r["revision"].as_str().filter(|v| !v.is_empty()).map(|v| {
        let label = format!("rev {}", short(Some(v)));
        ui! { <span class="chip" title=v.to_owned()>{label}</span> }
    });
    let note = ["note", "reason"]
        .iter()
        .find_map(|k| r[*k].as_str().filter(|n| !n.is_empty()))
        .map(|n| ui! { <p id="decision-note" class="m-0 text-xs text-muted whitespace-pre-wrap break-words">{n.to_owned()}</p> });
    let path = text(&r["artifact"]);
    let brief_open = RwSignal::new(false);
    let mut more = vec![MenuItem::new("Copy", move || copy.run(()))];
    if has_brief(&r) {
        more.insert(
            0,
            MenuItem::new("Brief", move || brief_open.set(true)).id("brief-open"),
        );
    }
    ui! {
        <div class="flex flex-wrap items-center gap-2 text-xs text-muted">
            <span class="font-mono break-all" title=path.clone()>{file_name(&path).to_owned()}</span>
            {rev}
            <span>{when}</span>
            <Brief id r=r.clone() open=brief_open/>
            <span class="flex-1"></span>
            <ViewToggle/>
            <Menu id="report-more" label=format!("More for {}", file_name(&path)) items=Signal::stored(more)/>
        </div>
        {note}
    }
}

/// What a stage left besides its report: the mockups, the images, or that a tested UI has none.
#[component]
fn Left(
    id: String,
    stage: String,
    #[prop(into)] proof: Signal<Value>,
    loads: RwSignal<u32>,
) -> impl IntoView {
    let mockups = Signal::derive(move || proof.with(|p| p["mockups"].as_u64().unwrap_or(0)));
    let counts = Signal::derive(move || proof.with(|p| p["images"].clone()));
    let missing = move || {
        proof
            .with(|p| p["ui_tested"] == true && gallery::total(&p["images"]) == 0)
            .then(|| ui! { <p class="m-0 text-sm text-warn">{NO_SCREENSHOT}</p> })
    };
    ui! { <Mockups id=id.clone() count=mockups loads/><Gallery id stage counts/>{missing} }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use serde_json::json;

    fn proof(images: u64, ui: Value) -> Value {
        json!({"images": {"current": images, "older": 0, "too_large": 0, "stopped": false},
            "mockups": 0, "ui_tested": ui, "criteria": null})
    }

    fn intent() -> Value {
        let row = |stage: &str, status: &str, artifact: &str, proof: Value| {
            json!({"stage": stage, "status": status, "artifact": artifact, "at": "2026-12-21T14:02:00Z",
                "revision": "fnv1a64:3f2a91c0aa", "proof": proof})
        };
        let mut build = proof(0, json!(true));
        build["work"] = json!({"commits": 4, "files": 1});
        let mut test = proof(2, json!(true));
        test["criteria"] = json!({"pass": 18, "fail": 0, "not_checked": 2});
        json!({"id": "i-1", "stage": "deploy", "release_decision": "ready",
            "runner": {"state": "queued"}, "situation": {"kind": "queued", "stage": "maintain"},
            "repos": [{"name": "api", "ci": "pass", "pr": {"number": 12, "state": "open"}}, {"name": "web"}],
            "stages": [
                row("plan", "approved", "x/intent.md", proof(0, json!(null))),
                row("design", "skipped", "-", proof(0, json!(null))),
                row("build", "approved", "x/plan.md", build),
                row("test", "approved", "x/test-report.md", test),
                row("deploy", "ready", "x/review.md", proof(0, json!(null))),
                {"stage": "maintain", "status": "pending", "artifact": "-", "at": null, "proof": proof(0, json!(null))}]})
    }

    fn cards(s: Value) -> Vec<String> {
        let html = render(Mode::Hub, move || {
            let cx = IntentUi::of(s);
            cx.tab.set(IntentTab::Report);
            ui! { <StageCards cx/> }
        });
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
            vec![">4 commits · 1 file", NO_SCREENSHOT],
            vec![">18 pass · 0 fail · 2 not checked · 2 screenshots<"],
            vec![">ready<", "PR #12 · CI pass<"],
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

    /// No gallery without images, and a tested UI without one says so.
    #[test]
    fn stage_without_images_shows_no_gallery() {
        let left = |images: u64, ui: Value| {
            render(Mode::Hub, move || {
                let proof = Signal::stored(proof(images, ui));
                ui! { <Left id="i".to_owned() stage="test".to_owned() proof loads=RwSignal::new(0)/> }
            })
        };
        let none = left(0, json!(null));
        assert!(
            !none.contains("<button") && !none.contains(NO_SCREENSHOT),
            "{none}"
        );
        assert!(left(0, json!(true)).contains(NO_SCREENSHOT));
        let two = left(2, json!(true));
        assert!(
            two.contains("View all 2 images") && !two.contains(NO_SCREENSHOT),
            "{two}"
        );
    }

    /// AC26: images of a first run, before there is a report.
    #[test]
    fn running_stage_with_images_opens_without_a_report() {
        let html = render(Mode::Hub, || {
            let mut s = intent();
            s["stage"] = json!("maintain");
            s["stages"][5]["proof"] = proof(3, json!(null));
            let cx = IntentUi::of(s);
            cx.tab.set(IntentTab::Report);
            ui! { <StageCards cx/><ReportPane cx/> }
        });
        for part in ["3 screenshots", "No report yet.", "View all 3 images"] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(!html.contains(">Copy<"), "{html}");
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
        let html = render(Mode::Hub, || {
            let cx = IntentUi::of(json!({"id": "i", "stage": "plan", "stages": []}));
            ui! { <StageCards cx/><ReportPane cx/> }
        });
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
        assert!(html.contains(">Brief<"), "{html}");
        assert!(html.contains(">Copy<"), "{html}");
    }

    /// AC30: the note of a decision is right under the header of its report.
    #[test]
    fn decision_note_is_under_the_report_header() {
        let html = render(Mode::Hub, || {
            let mut s = intent();
            s["stages"][4]["policy"] = json!("human");
            s["stages"][4]["note"] = json!("Looks <good>");
            let cx = IntentUi::of(s);
            ui! { <ReportPane cx/> }
        });
        let order = ["review.md", ">Copy<", "Looks &lt;good&gt;", "The report."]
            .map(|n| html.find(n).unwrap_or_else(|| panic!("{n}: {html}")));
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{html}");
    }
}
