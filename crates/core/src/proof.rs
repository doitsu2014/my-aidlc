//! The proof a stage leaves (spec D7): its screenshots in `<intent>/proof/<stage>/`, whether it
//! says it tested UI, and the criteria counts of a test report. The files are written by agent
//! sessions, so only real images are listed and served, by content and never by name.

use crate::{intent, stages, util};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

const SIZE_MAX: u64 = 5 * 1024 * 1024;
const PER_STAGE: usize = 20;

/// The folder a stage's screenshots go to.
pub fn dir(root: &Path, id: &str, stage: &str) -> PathBuf {
    intent::intent_dir(root, id).join("proof").join(stage)
}

/// Creates the stage's folder, with `proof/.gitignore` first: the hub folder may be a git
/// repository, and a screenshot can show personal data.
pub fn prepare(root: &Path, id: &str, stage: &str) -> Result<(), String> {
    let dir = dir(root, id, stage);
    let fail = |e: std::io::Error| format!("cannot create {}: {e}", util::rel(root, &dir));
    let ignore = dir.with_file_name(".gitignore");
    if !ignore.is_file() {
        util::write_atomic(&ignore, "*\n").map_err(fail)?;
    }
    std::fs::create_dir_all(&dir).map_err(fail)
}

/// ASCII letters, digits, `.`, `_` and `-`, not starting with a dot.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The image type of `bytes` by its first bytes. SVG is not one: it can carry script.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// When a person or the loop last returned `stage` (or a stage before it, which resets it).
fn reset_at(st: &Value, stage: &str) -> Option<String> {
    let at = stages::index(stage)?;
    st["history"]
        .as_array()?
        .iter()
        .filter(|e| e["action"] == "back" || e["action"] == "reject")
        .filter(|e| {
            e["stage"]
                .as_str()
                .and_then(stages::index)
                .is_some_and(|i| i <= at)
        })
        .filter_map(|e| e["at"].as_str())
        .max()
        .map(str::to_owned)
}

/// One screenshot: its type and bytes (at most `limit` read); `None` for anything the page must
/// not show.
fn open(
    st: &Value,
    folder: &Path,
    stage: &str,
    name: &str,
    limit: u64,
) -> Option<(&'static str, Vec<u8>)> {
    let real_dir = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if !valid_name(name) || !real_dir(folder) || !real_dir(folder.parent()?) {
        return None;
    }
    let path = folder.join(name);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > SIZE_MAX {
        return None;
    }
    let written = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    if reset_at(st, stage).is_some_and(|at| util::iso(written) < at) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some((image_type(&bytes)?, bytes))
}

/// The image type and bytes of one screenshot of the intent, to serve.
pub fn read(root: &Path, id: &str, stage: &str, name: &str) -> Option<(&'static str, Vec<u8>)> {
    let st = intent::state(root, id).ok()?;
    stages::get(stage)?;
    open(&st, &dir(root, id, stage), stage, name, SIZE_MAX)
}

/// `(shown names, count of the files not shown)`.
fn screenshots(root: &Path, id: &str, st: &Value, stage: &str) -> (Vec<String>, usize) {
    let folder = dir(root, id, stage);
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let all = names.len();
    names.retain(|n| open(st, &folder, stage, n, 16).is_some());
    names.truncate(PER_STAGE);
    let hidden = all - names.len();
    (names, hidden)
}

/// `UI tested: yes` or `UI tested: no` of a report; `None` without such a line.
fn ui_tested(text: &str) -> Option<bool> {
    text.lines().find_map(|l| {
        let l = l
            .trim_start_matches(['-', '*', ' ', '`'])
            .to_ascii_lowercase();
        let v = l
            .strip_prefix("ui tested")?
            .trim_start_matches(['*', '`', ':', ' ']);
        if v.starts_with("yes") {
            Some(true)
        } else if v.starts_with("no") {
            Some(false)
        } else {
            None
        }
    })
}

/// `{pass, fail, not_checked}` of the `Acceptance criteria check` list; `None` when any criterion
/// line has no plain verdict, so the page never shows a wrong total.
fn criteria(report: &str) -> Option<Value> {
    let (mut pass, mut fail, mut not_checked) = (0u32, 0u32, 0u32);
    let lines = report
        .lines()
        .skip_while(|l| {
            !l.trim()
                .eq_ignore_ascii_case("## Acceptance criteria check")
        })
        .skip(1)
        .take_while(|l| !l.starts_with("## "));
    for line in lines {
        let line = line.trim_start_matches(['-', '*', ' ', '|', '`']);
        if !line
            .strip_prefix("AC")
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        {
            continue;
        }
        let line = line.replace(" - ", "|");
        let verdict = line
            .split(['|', '—', '–', ':'])
            .nth(1)?
            .trim_matches([' ', '*', '`'])
            .to_ascii_lowercase();
        if verdict.starts_with("pass") {
            pass += 1;
        } else if verdict.starts_with("fail") {
            fail += 1;
        } else if verdict.starts_with("not checked") || verdict.starts_with("not-checked") {
            not_checked += 1;
        } else {
            return None;
        }
    }
    (pass + fail + not_checked > 0)
        .then(|| json!({"pass": pass, "fail": fail, "not_checked": not_checked}))
}

/// `{screenshots, hidden, ui_tested, criteria}` of one stage for its card.
pub fn of(root: &Path, id: &str, st: &Value, stage: &stages::Stage) -> Value {
    let (shots, hidden) = screenshots(root, id, st, stage.id);
    let text = matches!(stage.id, "build" | "test")
        .then(|| std::fs::read_to_string(intent::intent_dir(root, id).join(stage.artifact)).ok())
        .flatten()
        .unwrap_or_default();
    json!({"screenshots": shots, "hidden": hidden, "ui_tested": ui_tested(&text),
           "criteria": if stage.id == "test" { criteria(&text) } else { None }})
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn hub(name: &str) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-proof-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        crate::hub::init(&d.join("home"), &d.join("hub"), Some("Hub")).unwrap();
        let hub = d.join("hub");
        let id = intent::start(&hub, "cli", "Proof", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        (hub, id)
    }

    #[test]
    fn list_ignores_files_from_before_a_return() {
        let (hub, id) = hub("return");
        prepare(&hub, &id, "test").unwrap();
        std::fs::write(dir(&hub, &id, "test").join("a.png"), PNG).unwrap();
        let mut st = json!({"history": []});
        assert_eq!(
            screenshots(&hub, &id, &st, "test"),
            (vec!["a.png".into()], 0)
        );
        let later = util::iso(util::now_ms() + 60_000);
        // Going back to Build resets Test too; going back to Deploy does not.
        st["history"] = json!([{"action": "back", "stage": "deploy", "at": later}]);
        assert_eq!(screenshots(&hub, &id, &st, "test").0.len(), 1);
        st["history"] = json!([{"action": "back", "stage": "build", "at": later}]);
        assert_eq!(screenshots(&hub, &id, &st, "test"), (vec![], 1));
    }

    #[test]
    fn list_counts_what_it_does_not_show_and_stops_at_twenty() {
        let (hub, id) = hub("list");
        prepare(&hub, &id, "build").unwrap();
        let d = dir(&hub, &id, "build");
        for i in 0..21 {
            std::fs::write(d.join(format!("s{i:02}.png")), PNG).unwrap();
        }
        std::fs::write(d.join("x.svg"), "<svg/>").unwrap();
        std::fs::write(d.join("text.png"), "hello").unwrap();
        std::fs::write(d.join("a b.png"), PNG).unwrap();
        let (names, hidden) = screenshots(&hub, &id, &json!({}), "build");
        assert_eq!((names.len(), hidden), (20, 4));
        assert!(names.iter().all(|n| n.starts_with('s')), "{names:?}");
    }

    #[test]
    fn criteria_counts_plain_verdicts_or_nothing() {
        let r = |body: &str| {
            criteria(&format!(
                "## Acceptance criteria check\n{body}\n## Gaps\n- AC9 — fail\n"
            ))
        };
        assert_eq!(
            r("- AC1 — pass — ran\n- **AC2** — FAIL — x\n| AC3 | not checked | no tool |\nnote"),
            Some(json!({"pass": 1, "fail": 1, "not_checked": 1}))
        );
        assert_eq!(r("- AC1–AC3 — pass"), None);
        assert_eq!(r("- AC1 — see log"), None);
        assert_eq!(r("nothing listed"), None);
    }

    #[test]
    fn ui_tested_reads_only_a_filled_line() {
        assert_eq!(ui_tested("x\n- UI tested: yes\n"), Some(true));
        assert_eq!(ui_tested("UI tested: no"), Some(false));
        assert_eq!(ui_tested("<!-- UI tested: yes or no -->"), None);
    }
}
