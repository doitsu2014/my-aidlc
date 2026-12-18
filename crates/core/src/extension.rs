//! Two-layer extensions (P2d D3): the shared resolver behind `next`, `report`, the runner and
//! the board. Layers come in order: Mode 1 `project`, else `hub` then one `repo` layer per frozen
//! repo. A hub or repo conflict is a validation error; no side wins automatically.

use crate::audit::Via;
use crate::stages::{Stage, AGENTS, STAGES};
use crate::{artifact, util};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The agent names an `agents/<name>.md` extension may use (= `stages::AGENTS`).
pub const AGENT_NAMES: [&str; 7] = {
    let mut a = [""; 7];
    let mut i = 0;
    while i < 7 {
        a[i] = AGENTS[i].0;
        i += 1;
    }
    a
};
/// The template names a `templates/<name>.md` extension may use (= the stage ids).
pub const TEMPLATE_NAMES: [&str; 6] = {
    let mut a = [""; 6];
    let mut i = 0;
    while i < 6 {
        a[i] = STAGES[i].id;
        i += 1;
    }
    a
};
/// A repo-layer blob larger than this is an error.
pub const REPO_MAX: usize = 64 * 1024;
/// A hub-layer PUT body `content` cap (UTF-8 bytes).
pub const CONTENT_MAX: usize = 32 * 1024;

#[derive(Clone)]
pub enum Source {
    /// Mode 1 project root or hub root: `<root>/.dtech-aidlc/{agents,templates}/…` from disk.
    Dir(PathBuf),
    /// A repo layer: blobs at `base` in the git dir `clone`. `base: None` = not prepared yet.
    Git {
        repo: String,
        clone: PathBuf,
        base: Option<String>,
    },
}

pub struct Layer {
    /// `"project"` | `"hub"` | `"repo"`.
    pub label: &'static str,
    pub source: Source,
}

pub struct Entry {
    pub layer: &'static str,
    pub repo: Option<String>,
    pub base: Option<String>,
    /// `agent` | `template`.
    pub kind: &'static str,
    pub path: String,
    pub revision: String,
    pub text: String,
}

impl Entry {
    /// The `extensions.layers` row; `text` only when asked (hub brief agent entries).
    pub fn to_json(&self, with_text: bool) -> Value {
        let mut v = json!({"layer": self.layer, "kind": self.kind, "path": self.path, "revision": self.revision});
        if let (Some(r), Some(b)) = (&self.repo, &self.base) {
            v["repo"] = json!(r);
            v["base"] = json!(b);
        }
        if with_text {
            v["text"] = json!(self.text);
        }
        v
    }
}

pub struct Resolved {
    /// Dir-layer agent paths (relative to that root), as the brief lists them.
    pub inputs: Vec<String>,
    /// The last Dir-layer agent path (Mode 1 / hub field).
    pub agent_extension: Option<String>,
    /// Template fragments joined with "\n", layer order.
    pub fragment: Option<String>,
    pub added_headings: Vec<String>,
    /// Every present file, layer order.
    pub entries: Vec<Entry>,
    /// Repos with base None.
    pub unprepared: Vec<String>,
    /// `{revision, hub, repo, layers:[...without text], unprepared}`.
    pub revisions: Value,
}

fn agent_rel(s: &Stage) -> String {
    format!(".dtech-aidlc/agents/{}.md", s.agent)
}

fn template_rel(s: &Stage) -> String {
    format!(".dtech-aidlc/templates/{}.md", s.id)
}

/// 2.17.0's `intent::extension()` read, returning bytes (UTF-8 is checked by the caller).
fn read_dir_file(root: &Path, rel: &str) -> Result<Option<Vec<u8>>, String> {
    let path = root.join(rel);
    if !path.exists() {
        return Ok(None);
    }
    let root_abs = root
        .canonicalize()
        .map_err(|e| format!("cannot resolve project root: {e}"))?;
    let actual = path
        .canonicalize()
        .map_err(|e| format!("cannot read {rel}: {e}"))?;
    if !actual.starts_with(&root_abs) {
        return Err(format!("extension escapes project root: {rel}"));
    }
    std::fs::read(&actual)
        .map(Some)
        .map_err(|e| format!("cannot read {rel}: {e}"))
}

fn utf8(bytes: Vec<u8>, rel: &str) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| format!("extension is not valid UTF-8: {rel}"))
}

/// `^[0-9a-f]{40}$`: state.json is agent-editable, so nothing else may reach git argv.
pub fn valid_base(base: &str) -> bool {
    base.len() == 40 && base.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid_base(repo: &str) -> String {
    format!("repo {repo}: invalid base commit in state.json")
}

/// `git -C <dir> <args>`: stdout bytes, or the first stderr line.
fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("git failed")
            .to_owned());
    }
    Ok(out.stdout)
}

/// One blob at `base` in `clone`: absent → `None`; a symlink or a blob over `REPO_MAX` is an
/// error; any git failure fails closed.
fn read_git(
    repo: &str,
    clone: &Path,
    base: &str,
    rel: &str,
    l: &str,
) -> Result<Option<Vec<u8>>, String> {
    if !valid_base(base) {
        return Err(invalid_base(repo));
    }
    let fail = |e: String| format!("repo {repo}: cannot read base commit {}: {e}", short(base));
    let ls = git(clone, &["ls-tree", base, "--", rel]).map_err(fail)?;
    if ls.is_empty() {
        return Ok(None);
    }
    if ls.starts_with(b"120000 ") {
        return Err(format!("{l}: is a symlink"));
    }
    let obj = format!("{base}:{rel}");
    let size = git(clone, &["cat-file", "-s", &obj]).map_err(fail)?;
    let size: usize = String::from_utf8_lossy(&size)
        .trim()
        .parse()
        .map_err(|_| fail("unexpected object size".into()))?;
    if size > REPO_MAX {
        return Err(format!("{l}: larger than 64 KiB"));
    }
    git(clone, &["cat-file", "blob", &obj])
        .map(Some)
        .map_err(fail)
}

/// The file label used in errors: none for `project` (Mode 1 messages stay 2.17.0's).
fn label(layer: &Layer, rel: &str) -> String {
    match (&layer.source, layer.label) {
        (_, "project") => String::new(),
        (Source::Git { repo, base, .. }, _) => {
            format!("repo {repo}:{rel}@{}", short(base.as_deref().unwrap_or("")))
        }
        _ => format!("{} {rel}", layer.label),
    }
}

fn short(base: &str) -> &str {
    &base[..base.len().min(7)]
}

fn prefixed(label: &str, msg: String) -> String {
    if label.is_empty() {
        msg
    } else {
        format!("{label}: {msg}")
    }
}

/// Reads one layer file: `Ok(None)` when absent. Errors carry the label.
fn read(layer: &Layer, rel: &str) -> Result<Option<(Vec<u8>, String)>, String> {
    let l = label(layer, rel);
    let bytes = match &layer.source {
        Source::Dir(root) => read_dir_file(root, rel).map_err(|e| prefixed(&l, e))?,
        Source::Git { repo, clone, base } => match base {
            None => None,
            Some(b) => read_git(repo, clone, b, rel, &l)?,
        },
    };
    match bytes {
        None => Ok(None),
        Some(b) => {
            let text = utf8(b.clone(), rel).map_err(|e| prefixed(&l, e))?;
            Ok(Some((b, text)))
        }
    }
}

/// One layer's template fragment and its added headings; the agent file is never read. Mode 1
/// `report` uses it, so its errors stay 2.17.0's.
pub fn template_fragment(
    stage: &Stage,
    layer: &Layer,
) -> Result<(Option<String>, Vec<String>), String> {
    let rel = template_rel(stage);
    match read(layer, &rel)? {
        None => Ok((None, Vec::new())),
        Some((_, text)) => {
            let h = artifact::extension_headings(&text, &stage.headings())
                .map_err(|e| prefixed(&label(layer, &rel), e))?;
            Ok((Some(text), h))
        }
    }
}

/// Composes the stage's extensions over `layers`. In the `project` layer the first error is
/// returned alone (agent before template); `hub`/`repo` layers collect every error.
pub fn resolve(stage: &Stage, layers: &[Layer]) -> Result<Resolved, Vec<String>> {
    resolve_with(stage, layers, None)
}

/// `resolve`, with the hub text of one kind replaced by `draft` (the board preview).
fn resolve_with(
    stage: &Stage,
    layers: &[Layer],
    draft: Option<(&str, &str)>,
) -> Result<Resolved, Vec<String>> {
    let standard = stage.headings();
    let mut errors = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    let mut inputs = Vec::new();
    let mut agent_extension = None;
    let mut fragments: Vec<String> = Vec::new();
    let mut added_headings = Vec::new();
    let mut unprepared: Vec<String> = Vec::new();
    let mut repo_lines = String::new();
    // lowercased heading → (file label, heading as first written)
    let mut seen: HashMap<String, (String, String)> = HashMap::new();
    for layer in layers {
        let project = layer.label == "project";
        let (repo, base) = match &layer.source {
            Source::Git { repo, base, .. } => {
                match base.as_deref() {
                    None => {
                        unprepared.push(repo.clone());
                        repo_lines += &format!("{repo} unprepared\n");
                        continue;
                    }
                    Some(b) if !valid_base(b) => {
                        errors.push(invalid_base(repo));
                        continue;
                    }
                    Some(_) => {}
                }
                (Some(repo.clone()), base.clone())
            }
            Source::Dir(_) => (None, None),
        };
        for (kind, rel) in [
            ("agent", agent_rel(stage)),
            ("template", template_rel(stage)),
        ] {
            let l = label(layer, &rel);
            let got = match draft {
                Some((k, text)) if k == kind && layer.label == "hub" => {
                    Ok(Some((text.as_bytes().to_vec(), text.to_owned())))
                }
                _ => read(layer, &rel),
            };
            let (bytes, text) = match got {
                Ok(Some(x)) => x,
                Ok(None) => continue,
                Err(e) if project => return Err(vec![e]),
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            let revision = util::fingerprint(&bytes);
            if let (Some(r), Some(b)) = (&repo, &base) {
                repo_lines += &format!("{r} {b} {kind} {rel} {revision}\n");
            }
            entries.push(Entry {
                layer: layer.label,
                repo: repo.clone(),
                base: base.clone(),
                kind,
                path: rel.clone(),
                revision,
                text: text.clone(),
            });
            if !project && text.trim().is_empty() {
                errors.push(format!("{l}: extension file is empty"));
                continue;
            }
            if kind == "agent" {
                if matches!(layer.source, Source::Dir(_)) {
                    inputs.push(rel.clone());
                    agent_extension = Some(rel.clone());
                }
                continue;
            }
            let heads = match artifact::extension_headings(&text, &standard) {
                Ok(h) => h,
                Err(e) if project => return Err(vec![e]),
                Err(e) => {
                    errors.push(format!("{l}: {e}"));
                    continue;
                }
            };
            for h in &heads {
                match seen.get(&h.to_lowercase()) {
                    Some((other, first)) => errors.push(format!(
                        "duplicate template heading: ## {first} in {other} and {l}"
                    )),
                    None => {
                        seen.insert(h.to_lowercase(), (l.clone(), h.clone()));
                    }
                }
            }
            added_headings.extend(heads);
            fragments.push(text);
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let hub_lines: String = entries
        .iter()
        .filter(|e| e.repo.is_none())
        .map(|e| format!("{} {} {}\n", e.kind, e.path, e.revision))
        .collect();
    let fp = |s: &str| (!s.is_empty()).then(|| util::fingerprint(s.as_bytes()));
    let (hub, repo) = (fp(&hub_lines), fp(&repo_lines));
    let revision = format!(
        "ext:{}",
        util::fingerprint(
            format!(
                "{}\n{}",
                hub.as_deref().unwrap_or("-"),
                repo.as_deref().unwrap_or("-")
            )
            .as_bytes()
        )
    );
    let revisions = json!({
        "revision": revision, "hub": hub, "repo": repo,
        "layers": entries.iter().map(|e| e.to_json(false)).collect::<Vec<_>>(),
        "unprepared": unprepared.clone(),
    });
    Ok(Resolved {
        inputs,
        agent_extension,
        fragment: (!fragments.is_empty()).then(|| fragments.join("\n")),
        added_headings,
        entries,
        unprepared,
        revisions,
    })
}

/// The embedded standard text: an agent body or a stage template.
pub fn standard_text(kind: &str, name: &str) -> Option<&'static str> {
    match kind {
        "agent" => AGENTS.iter().find(|a| a.0 == name).map(|a| a.1),
        "template" => crate::stages::get(name).map(|s| s.template),
        _ => None,
    }
}

/// The board's "Resolved brief" for the stage, per kind (agent, then template): the standard
/// text, then each layer's text under a `<!-- … layer · <rev> -->` line. `draft` replaces the hub
/// text of that kind and is validated like the file. Never used by `next`.
pub fn preview(
    stage: &Stage,
    layers: &[Layer],
    draft: Option<(&str, &str)>,
) -> Result<String, Vec<String>> {
    let r = resolve_with(stage, layers, draft)?;
    let mut out = String::new();
    for (kind, name) in [("agent", stage.agent), ("template", stage.id)] {
        out += standard_text(kind, name).unwrap_or_default();
        for e in r.entries.iter().filter(|e| e.kind == kind) {
            out += &layer_block(
                e.layer,
                e.repo.as_deref(),
                e.base.as_deref(),
                &e.revision,
                &e.text,
            );
        }
    }
    Ok(out)
}

/// One preview block: `\n<!-- <layer> layer · <rev> -->\n<text>` (a repo adds `<repo> @ <short>`).
fn layer_block(
    layer: &str,
    repo: Option<&str>,
    base: Option<&str>,
    revision: &str,
    text: &str,
) -> String {
    let head = match (repo, base) {
        (Some(r), Some(b)) => format!("<!-- repo layer · {r} @ {} · {revision} -->", short(b)),
        _ => format!("<!-- {layer} layer · {revision} -->"),
    };
    format!("\n{head}\n{text}")
}

/// A board source row: `(name, source label, Ok(layer source) | Err(row error))`.
pub type BoardSource = (String, String, Result<Source, String>);

/// `.dtech-aidlc/<agents|templates>/<name>.md` when `kind` and `name` are allow-listed.
pub fn item_rel(kind: &str, name: &str) -> Option<String> {
    match kind {
        "agent" if AGENT_NAMES.contains(&name) => Some(format!(".dtech-aidlc/agents/{name}.md")),
        "template" if TEMPLATE_NAMES.contains(&name) => {
            Some(format!(".dtech-aidlc/templates/{name}.md"))
        }
        _ => None,
    }
}

/// The stage `resolve` runs for one item: the template's stage, or a stage with that agent (the
/// loop manager has no stage of its own, so it borrows the first one; only its file is kept).
fn item_stage(kind: &str, name: &str) -> Option<Stage> {
    let (s, agent) = match kind {
        "template" => (crate::stages::get(name)?, None),
        _ => {
            let a = *AGENT_NAMES.iter().find(|a| **a == name)?;
            (
                STAGES.iter().find(|s| s.agent == a).unwrap_or(&STAGES[0]),
                Some(a),
            )
        }
    };
    Some(Stage {
        id: s.id,
        agent: agent.unwrap_or(s.agent),
        artifact: s.artifact,
        inputs: s.inputs,
        template: s.template,
    })
}

/// The hub's repo rows for the board: each base clone at `origin/<db>` (a local ref, no fetch).
pub fn hub_sources(hub: &Path) -> Vec<BoardSource> {
    let mut out = Vec::new();
    for r in crate::repos::load_hub(hub).unwrap_or_default() {
        let clone = crate::worktree::base(hub, &r);
        if !clone.is_dir() {
            out.push((
                r.name.clone(),
                "-".to_owned(),
                Err("no clone yet".to_owned()),
            ));
            continue;
        }
        let row = match crate::worktree::default_branch(&clone, &r) {
            Err(e) => ("-".to_owned(), Err(e)),
            Ok(db) => {
                let label = format!("origin/{db}");
                let sha = git(
                    &clone,
                    &[
                        "rev-parse",
                        "--verify",
                        "-q",
                        &format!("{label}^{{commit}}"),
                    ],
                )
                .map(|b| String::from_utf8_lossy(&b).trim().to_owned());
                match sha {
                    Ok(b) if valid_base(&b) => (
                        label,
                        Ok(Source::Git {
                            repo: r.name.clone(),
                            clone,
                            base: Some(b),
                        }),
                    ),
                    _ => (label.clone(), Err(format!("cannot read {label}"))),
                }
            }
        };
        out.push((r.name, row.0, row.1));
    }
    out
}

fn base_of(src: &Source) -> Option<&str> {
    match src {
        Source::Git { base, .. } => base.as_deref(),
        Source::Dir(_) => None,
    }
}

/// The resolve layers of the board: the hub (when any), then every readable repo source.
fn board_layers(hub: Option<&Path>, sources: &[BoardSource]) -> Vec<Layer> {
    let mut out: Vec<Layer> = hub
        .map(|h| Layer {
            label: "hub",
            source: Source::Dir(h.to_path_buf()),
        })
        .into_iter()
        .collect();
    out.extend(
        sources
            .iter()
            .filter_map(|(_, _, s)| s.as_ref().ok())
            .map(|s| Layer {
                label: "repo",
                source: s.clone(),
            }),
    );
    out
}

/// The hub-mode validation errors of one item over `layers` (`draft` replaces the hub text):
/// the errors that name its file, plus any that name no file (a base commit that cannot be read).
fn item_errors(
    kind: &'static str,
    name: &str,
    layers: &[Layer],
    draft: Option<&str>,
) -> Vec<String> {
    let (Some(rel), Some(stage)) = (item_rel(kind, name), item_stage(kind, name)) else {
        return Vec::new();
    };
    resolve_with(&stage, layers, draft.map(|t| (kind, t)))
        .err()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.contains(&rel) || !e.contains(".dtech-aidlc/"))
        .collect()
}

/// `{present, revision, error}` of one file in one layer.
fn presence(layer: &Layer, rel: &str) -> (Value, Option<(String, String)>) {
    match read(layer, rel) {
        Ok(None) => (
            json!({"present": false, "revision": null, "error": null}),
            None,
        ),
        Ok(Some((b, text))) => {
            let rev = util::fingerprint(&b);
            (
                json!({"present": true, "revision": rev, "error": null}),
                Some((rev, text)),
            )
        }
        Err(e) => (json!({"present": true, "revision": null, "error": e}), None),
    }
}

/// The last 50 lines of `extensions-audit.jsonl`, newest first.
fn audit_tail(hub: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(hub.join(".dtech-aidlc").join(AUDIT)).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str(l).ok())
        .take(50)
        .collect()
}

/// The audit file under `<hub>/.dtech-aidlc/`.
pub const AUDIT: &str = "extensions-audit.jsonl";

/// `GET /api/extensions`: the 7 agent and 6 template items with their hub and repo presence,
/// the `conflict` flag (a duplicate template heading over hub + all repos) and the audit tail.
/// `hub: None` is Mode 1: the sources are the registered project roots, no audit.
// ponytail: one resolve per template item (up to 3 git calls per repo) on every load; cache by
// base sha if the board gets slow with many repos.
pub fn listing(sources: &[BoardSource], hub: Option<&Path>) -> Value {
    let layers = board_layers(hub, sources);
    let mut items = Vec::new();
    for (kind, names) in [
        ("agent", &AGENT_NAMES[..]),
        ("template", &TEMPLATE_NAMES[..]),
    ] {
        for name in names {
            let rel = item_rel(kind, name).unwrap_or_default();
            let hub_row = hub.map(|h| {
                presence(
                    &Layer {
                        label: "hub",
                        source: Source::Dir(h.to_path_buf()),
                    },
                    &rel,
                )
                .0
            });
            let mut repos = serde_json::Map::new();
            for (n, _, s) in sources {
                let row = match s {
                    Ok(src) => {
                        presence(
                            &Layer {
                                label: "repo",
                                source: src.clone(),
                            },
                            &rel,
                        )
                        .0
                    }
                    Err(e) => json!({"present": false, "revision": null, "error": e}),
                };
                repos.insert(n.clone(), row);
            }
            let conflict = hub.is_some()
                && kind == "template"
                && item_errors(kind, name, &layers, None)
                    .iter()
                    .any(|e| e.starts_with("duplicate template heading"));
            items.push(json!({"kind": kind, "name": name, "path": rel, "hub": hub_row, "repos": repos, "conflict": conflict}));
        }
    }
    let repos: Vec<Value> = sources
        .iter()
        .map(|(n, label, s)| json!({"name": n, "source": label, "base": s.as_ref().ok().and_then(base_of), "error": s.as_ref().err()}))
        .collect();
    json!({
        "mode": if hub.is_some() { "hub" } else { "repo" },
        "hub": hub.map(|h| json!({"path": h.display().to_string()})),
        "repos": repos,
        "items": items,
        "audit": hub.map(audit_tail).unwrap_or_default(),
    })
}

/// `GET /api/extensions/<kind>/<name>`: the standard text, the hub and repo texts, the errors and
/// the resolved preview per repo (`"-"` = standard + hub). `None` when not allow-listed.
pub fn detail(
    kind: &str,
    name: &str,
    hub: Option<&Path>,
    sources: &[BoardSource],
) -> Option<Value> {
    detail_with(kind, name, hub, sources, None)
}

/// `detail`, with the hub text replaced by `draft` (trimmed-empty = absent).
fn detail_with(
    kind: &str,
    name: &str,
    hub: Option<&Path>,
    sources: &[BoardSource],
    draft: Option<&str>,
) -> Option<Value> {
    let rel = item_rel(kind, name)?;
    let kind: &'static str = if kind == "agent" { "agent" } else { "template" };
    let standard = standard_text(kind, name).unwrap_or_default();
    let mut errors = Vec::new();
    let mut base_preview = standard.to_owned();
    let hub_text = |h: &Path| match draft {
        Some(t) if t.trim().is_empty() => Ok(None),
        Some(t) => Ok(Some((t.as_bytes().to_vec(), t.to_owned()))),
        None => read(
            &Layer {
                label: "hub",
                source: Source::Dir(h.to_path_buf()),
            },
            &rel,
        ),
    };
    let hub_row = hub.map(|h| match hub_text(h) {
        Ok(Some((b, text))) => {
            let rev = util::fingerprint(&b);
            base_preview += &layer_block("hub", None, None, &rev, &text);
            json!({"text": text, "revision": rev})
        }
        Ok(None) => Value::Null,
        Err(e) => {
            errors.push(e);
            Value::Null
        }
    });
    let mut preview = serde_json::Map::new();
    preview.insert("-".into(), json!(base_preview));
    let mut rows = Vec::new();
    for (n, label, s) in sources {
        let mut row = json!({"name": n, "source": label, "base": null, "text": null, "revision": null, "error": null});
        match s {
            Err(e) => row["error"] = json!(e),
            Ok(src) => {
                row["base"] = json!(base_of(src));
                let layer = Layer {
                    label: if hub.is_some() { "repo" } else { "project" },
                    source: src.clone(),
                };
                match read(&layer, &rel) {
                    Ok(Some((b, text))) => {
                        let rev = util::fingerprint(&b);
                        if hub.is_none() && kind == "template" {
                            if let Err(e) = artifact::extension_headings(
                                &text,
                                &crate::stages::get(name)
                                    .map(|s| s.headings())
                                    .unwrap_or_default(),
                            ) {
                                errors.push(format!("{n}: {e}"));
                            }
                        }
                        let layer_name = if hub.is_some() { "repo" } else { "project" };
                        preview.insert(
                            n.clone(),
                            json!(
                                base_preview.clone()
                                    + &layer_block(
                                        layer_name,
                                        hub.is_some().then_some(n.as_str()),
                                        base_of(src),
                                        &rev,
                                        &text
                                    )
                            ),
                        );
                        row["text"] = json!(text);
                        row["revision"] = json!(rev);
                    }
                    Ok(None) => {
                        preview.insert(n.clone(), json!(base_preview));
                    }
                    Err(e) => {
                        if hub.is_none() {
                            errors.push(format!("{n}: {e}"));
                        }
                        row["error"] = json!(e);
                    }
                }
            }
        }
        rows.push(row);
    }
    if hub.is_some() {
        errors = item_errors(
            kind,
            name,
            &board_layers(hub, sources),
            draft.filter(|t| !t.trim().is_empty()),
        );
    }
    Some(
        json!({"kind": kind, "name": name, "path": rel, "standard": standard, "hub": hub_row, "repos": rows, "errors": errors, "preview": preview}),
    )
}

/// Serializes hub extension writes in this process.
static EXT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `(status, code, errors)` of a refused hub write.
pub type SaveError = (u16, &'static str, Vec<String>);

/// `PUT /api/extensions/hub/<kind>/<name>` (P2d D7): under `EXT_LOCK`, (1) `expected` must equal
/// the current file revision (null = absent) else 409 `stale_revision`; (2) trimmed-empty
/// `content` deletes; (3) the draft is validated against the standard headings and every hub
/// repo's `origin/<db>` layer, else 400 `extension_invalid`; (4) a dry run returns
/// `{errors, preview, revision}`; (5) a symlinked `.dtech-aidlc`, `agents` or `templates` dir is
/// 409 `extension_unsafe` before any dir or file is created; (6) the file is written atomically
/// inside the canonical `<hub>/.dtech-aidlc` (an escaping dir or a symlinked target is also 409
/// `extension_unsafe`) and audited.
// ponytail: per-process lock; a hand edit or a second process can still race, caught by the
// revision check and by stage stale marking.
pub fn save_hub(
    hub: &Path,
    kind: &str,
    name: &str,
    content: &str,
    expected: Option<&str>,
    dry_run: bool,
    via: Via,
) -> Result<Value, SaveError> {
    let rel = item_rel(kind, name).ok_or((404, "not_found", Vec::new()))?;
    let kind: &'static str = if kind == "agent" { "agent" } else { "template" };
    let _g = EXT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let unsafe_ = |e: String| (409, "extension_unsafe", vec![e]);
    let current = read_dir_file(hub, &rel)
        .map_err(unsafe_)?
        .map(|b| util::fingerprint(&b));
    if expected != current.as_deref() {
        return Err((409, "stale_revision", Vec::new()));
    }
    let delete = content.trim().is_empty();
    let sources = hub_sources(hub);
    let view = detail_with(kind, name, Some(hub), &sources, Some(content)).unwrap_or_default();
    let hub_label = format!("hub {rel}");
    let errors: Vec<String> = if delete {
        Vec::new()
    } else {
        view["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str())
            .filter(|e| e.contains(&hub_label))
            .map(str::to_owned)
            .collect()
    };
    if !errors.is_empty() && !dry_run {
        return Err((400, "extension_invalid", errors));
    }
    let revision = (!delete).then(|| util::fingerprint(content.as_bytes()));
    if dry_run {
        return Ok(json!({"errors": errors, "preview": view["preview"], "revision": revision}));
    }
    let failed = |e: std::io::Error| (500, "extension_write_failed", vec![e.to_string()]);
    let sub = if kind == "agent" {
        ".dtech-aidlc/agents"
    } else {
        ".dtech-aidlc/templates"
    };
    // Before anything is created: a symlinked dir (even a dangling one) is refused outright.
    for rel in [".dtech-aidlc", sub] {
        if std::fs::symlink_metadata(hub.join(rel)).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(unsafe_(format!("extension dir is a symlink: {rel}")));
        }
    }
    let dot = hub.join(".dtech-aidlc");
    let root = dot.canonicalize().map_err(failed)?;
    let dir = hub.join(sub);
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let cdir = dir.canonicalize().map_err(failed)?;
    if !cdir.starts_with(&root) {
        return Err(unsafe_(format!("extension escapes the hub: {rel}")));
    }
    let target = cdir.join(format!("{name}.md"));
    if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(unsafe_(format!("extension is a symlink: {rel}")));
    }
    if delete {
        match std::fs::remove_file(&target) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
    } else {
        util::write_atomic(&target, content).map_err(failed)?;
    }
    let line = json!({"layer": "hub", "kind": kind, "name": name, "revision": revision, "actor": "local", "via": via.as_str(), "at": util::now_iso()});
    let appended = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dot.join(AUDIT))
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes()));
    if appended.is_err() {
        eprintln!("monitor: extensions audit append failed for {kind} {name}");
    }
    Ok(
        json!({"layer": "hub", "kind": kind, "name": name, "path": rel, "revision": revision, "preview": view["preview"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-ext-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc/agents")).unwrap();
        std::fs::create_dir_all(d.join(".dtech-aidlc/templates")).unwrap();
        d.canonicalize().unwrap()
    }

    fn dir(label: &'static str, root: &Path) -> Vec<Layer> {
        vec![Layer {
            label,
            source: Source::Dir(root.to_path_buf()),
        }]
    }

    fn design() -> &'static Stage {
        crate::stages::get("design").unwrap()
    }

    #[test]
    fn names_match_stages() {
        assert_eq!(
            AGENT_NAMES.to_vec(),
            AGENTS.iter().map(|a| a.0).collect::<Vec<_>>()
        );
        assert_eq!(
            TEMPLATE_NAMES.to_vec(),
            STAGES.iter().map(|s| s.id).collect::<Vec<_>>()
        );
    }

    /// The literals are 2.17.0's `intent::extension()` messages.
    /// P3b AC12: a symlinked `agents`/`templates` dir (to a real or a missing place outside the
    /// hub), or a symlinked `.dtech-aidlc`, refuses a real write before anything is created.
    #[cfg(unix)]
    #[test]
    fn save_hub_refuses_symlinked_dirs() {
        for (kind, name, dir, content) in [
            ("agent", "dtech-aidlc-designer", "agents", "Agent note.\n"),
            ("template", "design", "templates", "## Extra\ny\n"),
        ] {
            for dangling in [false, true] {
                let hub = tmp(&format!("symdir-{kind}-{dangling}"));
                let outside = hub.parent().unwrap().join(format!(
                    "dtech-aidlc-ext-out-{kind}-{dangling}-{}",
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&outside);
                if !dangling {
                    std::fs::create_dir_all(&outside).unwrap();
                }
                let link = hub.join(".dtech-aidlc").join(dir);
                std::fs::remove_dir_all(&link).unwrap();
                std::os::unix::fs::symlink(&outside, &link).unwrap();
                let (status, code, errs) =
                    save_hub(&hub, kind, name, content, None, false, Via::Cli).unwrap_err();
                assert_eq!(
                    (status, code),
                    (409, "extension_unsafe"),
                    "{kind} dangling={dangling} {errs:?}"
                );
                assert!(
                    errs[0].starts_with("extension dir is a symlink:"),
                    "{errs:?}"
                );
                if dangling {
                    assert!(!outside.exists(), "{kind}: target created");
                } else {
                    assert_eq!(
                        std::fs::read_dir(&outside).unwrap().count(),
                        0,
                        "{kind}: file written outside"
                    );
                    std::fs::remove_dir_all(&outside).unwrap();
                }
                assert!(
                    !hub.join(".dtech-aidlc").join(AUDIT).exists(),
                    "{kind}: audited"
                );
            }
        }
        let hub = tmp("symdir-dot");
        let outside = hub
            .parent()
            .unwrap()
            .join(format!("dtech-aidlc-ext-out-dot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::rename(hub.join(".dtech-aidlc"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, hub.join(".dtech-aidlc")).unwrap();
        let (status, code, errs) = save_hub(
            &hub,
            "agent",
            "dtech-aidlc-designer",
            "Agent note.\n",
            None,
            false,
            Via::Cli,
        )
        .unwrap_err();
        assert_eq!(
            (status, code, errs),
            (
                409,
                "extension_unsafe",
                vec!["extension dir is a symlink: .dtech-aidlc".to_owned()]
            )
        );
        assert!(
            !outside.join("agents/dtech-aidlc-designer.md").exists()
                && !outside.join(AUDIT).exists()
        );
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dir_project_identical_messages() {
        let root = tmp("msgs");
        let rel = ".dtech-aidlc/agents/dtech-aidlc-designer.md";
        // missing: absent, no error
        let r = resolve(design(), &dir("project", &root)).ok().unwrap();
        assert!(r.entries.is_empty() && r.agent_extension.is_none() && r.fragment.is_none());
        std::fs::write(root.join(rel), [0xff, 0xfe]).unwrap();
        assert_eq!(
            resolve(design(), &dir("project", &root)).err().unwrap(),
            vec![format!("extension is not valid UTF-8: {rel}")]
        );
        std::fs::remove_file(root.join(rel)).unwrap();
        #[cfg(unix)]
        {
            let outside = root
                .parent()
                .unwrap()
                .join(format!("dtech-aidlc-ext-outside-{}", std::process::id()));
            std::fs::write(&outside, "x\n").unwrap();
            std::os::unix::fs::symlink(&outside, root.join(rel)).unwrap();
            assert_eq!(
                resolve(design(), &dir("project", &root)).err().unwrap(),
                vec![format!("extension escapes project root: {rel}")]
            );
            std::fs::remove_file(&outside).unwrap();
            std::fs::remove_file(root.join(rel)).unwrap();
        }
        std::fs::create_dir(root.join(rel)).unwrap();
        let e = resolve(design(), &dir("project", &root)).err().unwrap();
        assert!(
            e.len() == 1 && e[0].starts_with(&format!("cannot read {rel}: ")),
            "{e:?}"
        );
    }

    #[test]
    fn project_first_error_only() {
        let root = tmp("first");
        std::fs::write(
            root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
            [0xff],
        )
        .unwrap();
        std::fs::write(
            root.join(".dtech-aidlc/templates/design.md"),
            "preamble\n## X\nx\n",
        )
        .unwrap();
        let e = resolve(design(), &dir("project", &root)).err().unwrap();
        assert_eq!(
            e,
            vec![
                "extension is not valid UTF-8: .dtech-aidlc/agents/dtech-aidlc-designer.md"
                    .to_owned()
            ]
        );
        // An empty Mode 1 agent file is still accepted; the template error alone shows.
        std::fs::write(root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"), "").unwrap();
        let e = resolve(design(), &dir("project", &root)).err().unwrap();
        assert_eq!(
            e,
            vec!["template extension has content before its first ## heading".to_owned()]
        );
        // `report`'s template-only read: same message, agent never read.
        std::fs::write(
            root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
            [0xff],
        )
        .unwrap();
        assert_eq!(
            template_fragment(design(), &dir("project", &root)[0]).unwrap_err(),
            e[0]
        );
    }

    #[test]
    fn hub_heading_matches_standard() {
        let root = tmp("std");
        std::fs::write(
            root.join(".dtech-aidlc/templates/design.md"),
            "## risks\nx\n",
        )
        .unwrap();
        let e = resolve(design(), &dir("hub", &root)).err().unwrap();
        assert!(
            e.iter()
                .any(|m| m.contains("hub .dtech-aidlc/templates/design.md")
                    && m.contains("## risks")),
            "{e:?}"
        );
    }

    #[test]
    fn hub_preamble() {
        let root = tmp("pre");
        std::fs::write(
            root.join(".dtech-aidlc/templates/design.md"),
            "hello\n## Extra\nx\n",
        )
        .unwrap();
        let e = resolve(design(), &dir("hub", &root)).err().unwrap();
        assert_eq!(e, vec!["hub .dtech-aidlc/templates/design.md: template extension has content before its first ## heading".to_owned()]);
    }

    #[test]
    fn hub_empty_files() {
        let root = tmp("empty");
        std::fs::write(
            root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
            " \n",
        )
        .unwrap();
        std::fs::write(root.join(".dtech-aidlc/templates/design.md"), "").unwrap();
        let e = resolve(design(), &dir("hub", &root)).err().unwrap();
        assert_eq!(
            e,
            vec![
                "hub .dtech-aidlc/agents/dtech-aidlc-designer.md: extension file is empty"
                    .to_owned(),
                "hub .dtech-aidlc/templates/design.md: extension file is empty".to_owned(),
            ]
        );
    }

    #[test]
    fn hub_revisions() {
        let root = tmp("revs");
        std::fs::write(
            root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
            "Be brief.\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".dtech-aidlc/templates/design.md"),
            "## Extra\nx\n",
        )
        .unwrap();
        let r = resolve(design(), &dir("hub", &root)).ok().unwrap();
        assert_eq!(r.added_headings, vec!["Extra"]);
        assert_eq!(
            r.inputs,
            vec![".dtech-aidlc/agents/dtech-aidlc-designer.md"]
        );
        assert_eq!(r.entries[0].revision, util::fingerprint(b"Be brief.\n"));
        assert!(r.revisions["revision"]
            .as_str()
            .unwrap()
            .starts_with("ext:fnv1a64:"));
        assert!(r.revisions["hub"].is_string() && r.revisions["repo"].is_null());
        assert!(r.revisions["layers"][0].get("text").is_none());
    }

    // ---- repo layers (git) ----

    use crate::worktree::tests::{remote, sh};

    /// Commits `files` (path, bytes; `None` = a symlink to README.md) in the work repo of
    /// `acme/<name>`, pushes, clones into `<t>/clones/<name>`; the layer pins that commit.
    fn repo_layer(t: &Path, name: &str, files: &[(&str, Option<&[u8]>)]) -> Layer {
        let slug = format!("acme/{name}");
        remote(t, &slug);
        let work = t.join("work").join(&slug);
        for (rel, bytes) in files {
            let p = work.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            match bytes {
                Some(b) => std::fs::write(&p, b).unwrap(),
                #[cfg(unix)]
                None => std::os::unix::fs::symlink("../../README.md", &p).unwrap(),
                #[cfg(not(unix))]
                None => unreachable!("symlink fixtures are unix-only"),
            }
        }
        sh(&work, &["add", "-A"]);
        sh(&work, &["commit", "-q", "-m", "ext"]);
        sh(&work, &["push", "-q", "origin", "main"]);
        let clone = t.join("clones").join(name);
        std::fs::create_dir_all(t.join("clones")).unwrap();
        sh(
            t,
            &[
                "clone",
                "-q",
                t.join("remotes")
                    .join(format!("{slug}.git"))
                    .to_str()
                    .unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        let base = sh(&clone, &["rev-parse", "origin/main"]);
        Layer {
            label: "repo",
            source: Source::Git {
                repo: name.into(),
                clone,
                base: Some(base),
            },
        }
    }

    fn hub_layer(t: &Path, template: Option<&str>) -> Layer {
        let hub = t.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc/templates")).unwrap();
        if let Some(x) = template {
            std::fs::write(hub.join(".dtech-aidlc/templates/build.md"), x).unwrap();
        }
        Layer {
            label: "hub",
            source: Source::Dir(hub),
        }
    }

    fn build() -> &'static Stage {
        crate::stages::get("build").unwrap()
    }

    fn base_of(l: &Layer) -> String {
        match &l.source {
            Source::Git { base, .. } => base.clone().unwrap(),
            _ => unreachable!(),
        }
    }

    const TPL: &str = ".dtech-aidlc/templates/build.md";
    const AGT: &str = ".dtech-aidlc/agents/dtech-aidlc-builder.md";

    #[test]
    fn hub_repo_duplicate_case_insensitive() {
        let t = crate::worktree::tests::tmp("ext-hubrepo");
        let a = repo_layer(&t, "a", &[(TPL, Some(b"## extra\ny\n"))]);
        let short = base_of(&a)[..7].to_owned();
        let e = resolve(build(), &[hub_layer(&t, Some("## Extra\nx\n")), a])
            .err()
            .unwrap();
        assert_eq!(
            e,
            vec![format!(
                "duplicate template heading: ## Extra in hub {TPL} and repo a:{TPL}@{short}"
            )]
        );
    }

    #[test]
    fn repo_repo_duplicate() {
        let t = crate::worktree::tests::tmp("ext-reporepo");
        let a = repo_layer(&t, "a", &[(TPL, Some(b"## Notes\ny\n"))]);
        let b = repo_layer(&t, "b", &[(TPL, Some(b"## NOTES\nz\n"))]);
        let e = resolve(build(), &[hub_layer(&t, None), a, b])
            .err()
            .unwrap();
        assert!(
            e.len() == 1 && e[0].contains("## Notes in repo a:") && e[0].contains(" and repo b:"),
            "{e:?}"
        );
    }

    #[test]
    fn repo_empty_file() {
        let t = crate::worktree::tests::tmp("ext-repoempty");
        let a = repo_layer(&t, "a", &[(AGT, Some(b"\n"))]);
        let short = base_of(&a)[..7].to_owned();
        let e = resolve(build(), &[a]).err().unwrap();
        assert_eq!(
            e,
            vec![format!("repo a:{AGT}@{short}: extension file is empty")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn repo_symlink_and_oversize() {
        let t = crate::worktree::tests::tmp("ext-reposym");
        let big = format!("## Big\n{}\n", "x".repeat(REPO_MAX));
        let a = repo_layer(&t, "a", &[(AGT, None), (TPL, Some(big.as_bytes()))]);
        let short = base_of(&a)[..7].to_owned();
        let e = resolve(build(), &[a]).err().unwrap();
        assert_eq!(
            e,
            vec![
                format!("repo a:{AGT}@{short}: is a symlink"),
                format!("repo a:{TPL}@{short}: larger than 64 KiB")
            ]
        );
    }

    #[test]
    fn repo_layer_composes_and_git_failure_fails_closed() {
        let t = crate::worktree::tests::tmp("ext-repook");
        let a = repo_layer(
            &t,
            "a",
            &[
                (TPL, Some(b"## Repo part\ny\n")),
                (AGT, Some(b"Repo agent.\n")),
            ],
        );
        let base = base_of(&a);
        let r = resolve(build(), &[hub_layer(&t, Some("## Hub part\nx\n")), a])
            .ok()
            .unwrap();
        assert_eq!(r.added_headings, vec!["Hub part", "Repo part"]);
        assert_eq!(
            r.fragment.as_deref(),
            Some("## Hub part\nx\n\n## Repo part\ny\n")
        );
        assert!(r.inputs.is_empty(), "repo agent paths are not Dir inputs");
        let line = format!(
            "a {base} agent {AGT} {}\na {base} template {TPL} {}\n",
            util::fingerprint(b"Repo agent.\n"),
            util::fingerprint(b"## Repo part\ny\n")
        );
        assert_eq!(
            r.revisions["repo"],
            json!(util::fingerprint(line.as_bytes()))
        );
        assert_eq!(r.revisions["layers"][1]["base"], json!(base));
        // A base the clone does not have.
        let gone = "0".repeat(40);
        let l = Layer {
            label: "repo",
            source: Source::Git {
                repo: "a".into(),
                clone: t.join("clones/a"),
                base: Some(gone),
            },
        };
        let e = resolve(build(), &[l]).err().unwrap();
        assert!(
            e[0].starts_with("repo a: cannot read base commit 0000000: "),
            "{e:?}"
        );
    }

    #[test]
    fn invalid_base_runs_no_git() {
        let t = crate::worktree::tests::tmp("ext-badbase");
        let a = repo_layer(&t, "a", &[(TPL, Some(b"## A\ny\n"))]);
        let clone = match a.source {
            Source::Git { clone, .. } => clone,
            _ => unreachable!(),
        };
        let x = t.join("x");
        for bad in [
            format!("--output={}", x.display()),
            "HEAD".into(),
            "a".repeat(39),
            "A".repeat(40),
        ] {
            let l = Layer {
                label: "repo",
                source: Source::Git {
                    repo: "a".into(),
                    clone: clone.clone(),
                    base: Some(bad.clone()),
                },
            };
            let e = resolve(build(), &[l]).err().unwrap();
            assert_eq!(
                e,
                vec!["repo a: invalid base commit in state.json".to_owned()],
                "{bad}"
            );
            let l = Layer {
                label: "repo",
                source: Source::Git {
                    repo: "a".into(),
                    clone: clone.clone(),
                    base: Some(bad.clone()),
                },
            };
            assert!(template_fragment(build(), &l)
                .unwrap_err()
                .contains("invalid base commit in state.json"));
        }
        assert!(!x.exists());
    }

    #[test]
    fn unprepared_listed() {
        let t = crate::worktree::tests::tmp("ext-unprep");
        let l = Layer {
            label: "repo",
            source: Source::Git {
                repo: "a".into(),
                clone: t.join("nowhere"),
                base: None,
            },
        };
        let r = resolve(build(), &[hub_layer(&t, None), l]).ok().unwrap();
        assert_eq!(r.unprepared, vec!["a"]);
        assert_eq!(r.revisions["unprepared"], json!(["a"]));
        assert_eq!(
            r.revisions["repo"],
            json!(util::fingerprint(b"a unprepared\n"))
        );
        assert!(r.revisions["hub"].is_null() && r.entries.is_empty());
    }

    #[test]
    fn preview_order() {
        let t = crate::worktree::tests::tmp("ext-preview");
        let a = repo_layer(&t, "a", &[(TPL, Some(b"## Repo part\ny\n"))]);
        let short = base_of(&a)[..7].to_owned();
        let layers = [hub_layer(&t, Some("## Hub part\nx\n")), a];
        let p = preview(build(), &layers, None).unwrap();
        let std = standard_text("template", "build").unwrap();
        let (i_std, i_hub, i_repo) = (
            p.find(std).unwrap(),
            p.find("<!-- hub layer · fnv1a64:").unwrap(),
            p.find(&format!("<!-- repo layer · a @ {short} · fnv1a64:"))
                .unwrap(),
        );
        assert!(i_std < i_hub && i_hub < i_repo, "{p}");
        assert!(p.contains("## Hub part") && p.contains("## Repo part"));
        // A draft replaces the hub text of that kind, and is validated like the file.
        let p = preview(build(), &layers, Some(("template", "## Draft part\nz\n"))).unwrap();
        assert!(p.contains("## Draft part") && !p.contains("## Hub part"));
        let e = preview(build(), &layers, Some(("template", "## repo PART\nz\n"))).unwrap_err();
        assert!(
            e[0].starts_with("duplicate template heading: ## repo PART in hub"),
            "{e:?}"
        );
        assert!(
            standard_text("agent", "dtech-aidlc-builder").is_some()
                && standard_text("agent", "nope").is_none()
        );
    }
}
