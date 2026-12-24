//! The Changes tab: repo, commit, file and diff as nested native `<details>`. A commit's patch
//! loads when one of its files is first opened. Names, messages and diffs are untrusted: text only.

use super::client::{local, spawn, use_session, ApiError};
use super::intent_state::IntentUi;
use super::settings::{rows_of, text};
use super::{or_error, ui, StageChip};
use leptos::prelude::*;
use serde_json::Value;

/// How the commits on screen relate to the page around them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Age {
    Fresh,
    Updating,
    Older,
}

/// The commits of an intent, read again after each load of the page: a Build revision covers the
/// code. The tree, with what is unfolded in it, stays until the answer is there. `count` gets the
/// number of commits.
#[component]
pub fn ChangesPanel(cx: IntentUi, count: RwSignal<usize>) -> impl IntoView {
    let session = use_session();
    let tree = RwSignal::new(None::<Value>);
    let error = RwSignal::new(None::<ApiError>);
    let age = RwSignal::new(Age::Fresh);
    let asked = StoredValue::new(0u32);
    Effect::new(move |_| {
        if cx.loads.get() == 0 {
            return;
        }
        if tree.with_untracked(Option::is_some) {
            age.set(Age::Updating);
        }
        let number = asked.try_update_value(|n| {
            *n += 1;
            *n
        });
        let path = cx.path("commits");
        spawn(async move {
            let got = session.get(&path).await;
            if number.is_none() || asked.try_get_value() != number {
                return;
            }
            match got {
                Ok(v) => {
                    count.set(rows_of(&v["repos"]).iter().map(commits_in).sum());
                    error.set(None);
                    age.set(Age::Fresh);
                    if tree.with_untracked(|t| t.as_ref() != Some(&v)) {
                        tree.set(Some(v));
                    }
                }
                Err(_) if tree.with_untracked(Option::is_some) => age.set(Age::Older),
                Err(e) => error.set(Some(e)),
            }
        });
    });
    let note = move || {
        match age.get() {
        Age::Fresh => None,
        Age::Updating => Some(ui! { <p class="m-0 text-xs text-muted">"Updating…"</p> }.into_any()),
        Age::Older => Some(
            ui! { <p class="m-0 text-sm err">"Could not refresh. These changes may be older than the revision above."</p> }
                .into_any(),
        ),
    }
    };
    let body = move || match (tree.get(), error.get()) {
        (Some(v), _) => ui! { <ChangesTree id=cx.id() v/> }.into_any(),
        (None, Some(e)) => or_error(Err(e), |_| ()),
        (None, None) => ui! { <p class="m-0 label">"Loading commits…"</p> }.into_any(),
    };
    ui! { <div role="status">{note}</div>{body} }.into_any()
}

fn commits_in(repo: &Value) -> usize {
    rows_of(&repo["commits"]).len()
}

fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

#[component]
fn ChangesTree(id: String, v: Value) -> impl IntoView {
    let repos = rows_of(&v["repos"]);
    let total: usize = repos.iter().map(commits_in).sum();
    let failed = repos.iter().any(|r| r["error"].is_string());
    let empty = if repos.is_empty() {
        Some("This intent has no repos.")
    } else if total == 0 && !failed {
        Some("No commits yet: Build starts them.")
    } else {
        None
    };
    let summary = (!repos.is_empty()).then(|| {
        format!(
            "{} · {}",
            counted(repos.len(), "repo"),
            counted(total, "commit")
        )
    });
    let rows = repos
        .iter()
        .map(|r| ui! { <RepoNode id=id.clone() r=r.clone()/> })
        .collect_view();
    ui! {
        {summary.map(|t| ui! { <p class="m-0 text-xs text-muted">{t}</p> })}
        {empty.map(|t| ui! { <p class="m-0 label">{t}</p> })}
        <div class="tree-c">{rows}</div>
    }
}

#[component]
fn RepoNode(id: String, r: Value) -> impl IntoView {
    let name = text(&r["name"]);
    let commits = rows_of(&r["commits"]);
    let warn = |t: String| ui! { <p class="m-0 text-xs text-warn">{t}</p> };
    let count = |key: &str| r[key].as_u64().filter(|n| *n > 0).map(|n| n as usize);
    let uncommitted = count("uncommitted").map(|n| warn(counted(n, "uncommitted file")));
    let unpushed = count("unpushed").map(|n| warn(format!("{} not pushed", counted(n, "commit"))));
    let error = r["error"].as_str().map(
        |e| ui! { <p class="m-0 text-xs err">{format!("Git could not read this repo: {e}")}</p> },
    );
    let cut = (r["truncated"] == true).then(
        || ui! { <p class="m-0 text-xs text-muted">"Only the newest 200 commits are shown."</p> },
    );
    let base = r["base"].as_str().map(|b| {
        let label = format!("base {}", &b[..b.len().min(7)]);
        ui! { <span class="font-mono text-xs text-muted" title=b.to_owned()>{label}</span> }
    });
    let rows = commits
        .iter()
        .map(|c| ui! { <CommitNode id=id.clone() repo=name.clone() c=c.clone()/> })
        .collect_view();
    ui! {
        <details open=true>
            <summary>
                <b>{name.clone()}</b>
                <span class="chip">{text(&r["branch"])}</span>
                {base}
                <span class="flex-1"></span>
                <span class="text-xs text-muted">{counted(commits.len(), "commit")}</span>
            </summary>
            <div class="node">{error}{uncommitted}{unpushed}{rows}{cut}</div>
        </details>
    }
}

#[component]
fn CommitNode(id: String, repo: String, c: Value) -> impl IntoView {
    let session = use_session();
    let sha = text(&c["sha"]);
    let files = rows_of(&c["files"]);
    let patch = RwSignal::new(None::<Result<Value, ApiError>>);
    let asked = StoredValue::new(false);
    let load = {
        let path = format!("/api/intents/{id}/commits/{repo}/{sha}");
        move || {
            if asked.get_value() {
                return;
            }
            asked.set_value(true);
            let path = path.clone();
            spawn(async move {
                let got = session.get(&path).await;
                // A failed read is asked for again when a file is opened next.
                asked.try_update_value(|a| *a = got.is_ok());
                patch.try_set(Some(got));
            });
        }
    };
    let rows = files
        .iter()
        .map(|f| {
            let path = text(&f["path"]);
            let size = match (f["added"].as_u64(), f["deleted"].as_u64()) {
                (Some(a), Some(d)) => format!("+{a} -{d}"),
                _ => "binary".to_owned(),
            };
            let load = load.clone();
            let shown = path.clone();
            ui! {
                <details on:toggle=move |_| load()>
                    <summary><span class="font-mono text-xs break-all">{path.clone()}</span><span class="flex-1"></span><span class="font-mono text-xs text-muted">{size}</span></summary>
                    {move || patch.get().map_or_else(
                        || ui! { <p class="m-0 text-xs text-muted">"Loading the diff…"</p> }.into_any(),
                        |r| or_error(r, |v| ui! { <Diff v path=shown.clone()/> }),
                    )}
                </details>
            }
        })
        .collect_view();
    let stage = c["stage"]
        .as_str()
        .map(|s| ui! { <StageChip stage=s.to_owned()/> });
    let merge = (c["merge"] == true).then(|| ui! { <span class="badge plain">"merge"</span> });
    let when = local(c["at"].as_str().unwrap_or(""));
    ui! {
        <details>
            <summary>
                <span class="font-mono text-xs text-accent" title=sha.clone()>{sha[..sha.len().min(7)].to_owned()}</span>
                <span class="break-words min-w-0" title=text(&c["author"])>{text(&c["subject"])}</span>
                {stage}{merge}
                <span class="flex-1"></span>
                <span class="text-xs text-muted">{format!("{when} · {}", counted(files.len(), "file"))}</span>
            </summary>
            <div class="node">{rows}</div>
        </details>
    }
}

/// One file of a patch, from its first hunk; a file without hunks shows git's header lines.
#[component]
fn Diff(v: Value, path: String) -> impl IntoView {
    let file = rows_of(&v["files"])
        .into_iter()
        .find(|f| f["path"] == path.as_str())
        .unwrap_or_default();
    if file["binary"] == true {
        return ui! { <p class="m-0 text-xs text-muted">"Binary file: no text diff."</p> }
            .into_any();
    }
    let all = text(&file["patch"]);
    let from = all.find("\n@@").map_or(0, |i| i + 1);
    let lines = all[from..]
        .split_inclusive('\n')
        .map(|l| {
            let class = match l.as_bytes().first() {
                Some(b'+') => "add",
                Some(b'-') => "del",
                Some(b'@') => "hunk",
                _ => "",
            };
            ui! { <span class=class>{l.to_owned()}</span> }
        })
        .collect_view();
    let cut = (file["truncated"] == true || file.is_null()).then(
        || ui! { <p class="m-0 text-xs text-muted">"This commit's diff is cut at 256 KiB."</p> },
    );
    ui! { <pre class="diff" tabindex="0">{lines}</pre>{cut} }.into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use serde_json::json;

    fn tree(repos: Value) -> String {
        render(
            Mode::Hub,
            move || ui! { <ChangesTree id="i".to_owned() v=json!({ "repos": repos })/> },
        )
    }

    #[test]
    fn changes_tree_shows_repo_commit_and_file() {
        let html = tree(json!([
            {"name": "api", "branch": "aidlc/i", "base": "1a2b3c4d5e6f", "uncommitted": 1, "unpushed": 2, "error": null,
             "truncated": false, "commits": [{"sha": "9f8e7d6c5b", "subject": "test: <b>Add</b> login", "author": "dev",
                "at": "2026-12-21T15:20:00Z", "stage": "test", "merge": false, "files": [
                    {"path": "src/login.rs", "added": 3, "deleted": 1}, {"path": "logo.png", "added": null, "deleted": null}]}]},
            {"name": "web", "branch": "aidlc/i", "base": null, "uncommitted": 0, "unpushed": 0, "error": "the clone is missing",
             "truncated": false, "commits": []}
        ]));
        for part in [
            "2 repos · 1 commit",
            ">base 1a2b3c4<",
            ">9f8e7d6<",
            "test: &lt;b&gt;Add&lt;/b&gt; login",
            "data-stage=\"test\"",
            "2 files",
            ">src/login.rs<",
            ">+3 -1<",
            ">binary<",
            "1 uncommitted file<",
            "2 commits not pushed",
            "Git could not read this repo: the clone is missing",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        // Repo, commit and two files; only the repos start open.
        assert_eq!(html.matches("<details").count(), 5, "{html}");
        assert_eq!(html.matches("<details open").count(), 2, "{html}");
    }

    #[test]
    fn changes_tree_empty_states() {
        assert!(tree(json!([])).contains("This intent has no repos."));
        let quiet = json!([{"name": "api", "branch": "b", "commits": [], "error": null}]);
        assert!(tree(quiet).contains("No commits yet: Build starts them."));
    }

    #[test]
    fn diff_marks_lines_and_escapes_them() {
        let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-<old>\n+new\n";
        let v = json!({"files": [{"path": "x", "patch": patch, "binary": false, "truncated": false},
            {"path": "b", "patch": "", "binary": true, "truncated": false}]});
        let b = v.clone();
        let html = render(Mode::Hub, move || ui! { <Diff v path="x".to_owned()/> });
        assert!(html.contains("class=\"del ui\">-&lt;old&gt;"), "{html}");
        assert!(html.contains("class=\"add ui\">+new"), "{html}");
        assert!(!html.contains("diff --git"), "{html}");
        let html = render(Mode::Hub, move || ui! { <Diff v=b path="b".to_owned()/> });
        assert!(html.contains("Binary file"), "{html}");
    }
}
