//! The proof a stage leaves (spec D7): its screenshots in `<intent>/proof/<stage>/`, whether it
//! says it tested UI, and the criteria counts of a test report. The files are written by agent
//! sessions, so only real images are listed and served, by content and never by name.

use crate::{images, intent, mockups, stages, util};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The largest file served by its name.
const SIZE_MAX: u64 = 5 * 1024 * 1024;
/// The largest image the gallery shows; a larger one is only listed.
const DISPLAY_MAX: u64 = 20 * 1024 * 1024;
/// How deep a stage's folder is walked: its own files are level 1.
const LEVELS_MAX: usize = 4;
/// The most files and folders one list looks at.
const ENTRIES_MAX: usize = 5_000;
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

/// When a person or the loop last returned `stage` (or a stage before it, which resets it), or a
/// person edited the text it works from: an earlier stage's file, and for Build its own plan.
fn reset_at(st: &Value, stage: &str) -> Option<String> {
    let at = stages::index(stage)?;
    st["history"]
        .as_array()?
        .iter()
        .filter(|e| {
            let Some(of) = e["stage"].as_str().and_then(stages::index) else {
                return false;
            };
            match e["action"].as_str() {
                Some("back" | "reject") => of <= at,
                Some("edit") => of < at || (of == at && stage == "build"),
                _ => false,
            }
        })
        .filter_map(|e| e["at"].as_str())
        .max()
        .map(str::to_owned)
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn written_ms(meta: &std::fs::Metadata) -> Option<i64> {
    let since = meta.modified().ok()?;
    let since = since.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_millis() as i64)
}

/// One image a stage left, as the gallery lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Names the file in a request, which never carries a path.
    pub key: String,
    /// Relative to the stage's folder, with `/`.
    pub path: String,
    pub size: u64,
    pub written_ms: i64,
}

impl Image {
    fn json(&self) -> Value {
        json!({"key": self.key, "path": self.path, "size": self.size, "at": util::iso(self.written_ms)})
    }
}

/// Every image of a stage, sorted by path, in the three groups of the gallery.
#[derive(Debug, Default)]
pub struct Images {
    /// Since the stage was last returned: these count as proof.
    pub current: Vec<Image>,
    /// From before the last return.
    pub older: Vec<Image>,
    /// Over the display limit, from any time.
    pub too_large: Vec<Image>,
    /// Files that are not images.
    pub others: usize,
    /// The walk ended at a limit, so there may be more.
    pub stopped: bool,
}

impl Images {
    /// The full list for the gallery.
    pub fn json(&self) -> Value {
        let group = |images: &[Image]| images.iter().map(Image::json).collect::<Vec<_>>();
        json!({"current": group(&self.current), "older": group(&self.older),
               "too_large": group(&self.too_large), "others": self.others,
               "stopped": self.stopped, "limit": DISPLAY_MAX})
    }

    /// The size of each group for the stage's card.
    fn counts(&self) -> Value {
        json!({"current": self.current.len(), "older": self.older.len(),
               "too_large": self.too_large.len(), "stopped": self.stopped})
    }
}

/// The regular files below `folder`, sorted by path, and whether a limit ended the walk. It
/// follows no symlink.
fn files_below(folder: &Path) -> (Vec<(String, PathBuf)>, bool) {
    let mut files = Vec::new();
    let mut stopped = false;
    let mut budget = ENTRIES_MAX;
    let mut level = vec![(String::new(), folder.to_path_buf())];
    for depth in 1..=LEVELS_MAX {
        let mut below = Vec::new();
        for (prefix, dir) in level {
            let entries = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            for entry in entries {
                if budget == 0 {
                    stopped = true;
                    break;
                }
                budget -= 1;
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let rel = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if kind.is_file() {
                    files.push((rel, entry.path()));
                } else if kind.is_dir() {
                    below.push((format!("{rel}/"), entry.path()));
                }
            }
        }
        stopped |= depth == LEVELS_MAX && !below.is_empty();
        level = below;
    }
    files.sort();
    (files, stopped)
}

fn key_of(path: &str) -> String {
    let print = util::fingerprint(path.as_bytes());
    print.split(':').nth(1).unwrap_or_default().to_owned()
}

fn image_type_of(path: &Path) -> Option<&'static str> {
    let mut head = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(16).read_to_end(&mut head).ok()?;
    images::image_type(&head)
}

/// Each listed image with its file.
fn walk(root: &Path, id: &str, st: &Value, stage: &str) -> (Images, Vec<(String, PathBuf)>) {
    let folder = dir(root, id, stage);
    let mut out = Images::default();
    let mut shown = Vec::new();
    if !is_real_dir(&folder) || !folder.parent().is_some_and(is_real_dir) {
        return (out, shown);
    }
    let reset = reset_at(st, stage);
    let (files, stopped) = files_below(&folder);
    out.stopped = stopped;
    for (path, file) in files {
        let meta = std::fs::symlink_metadata(&file).ok();
        let Some((size, written_ms)) = meta.and_then(|m| Some((m.len(), written_ms(&m)?))) else {
            continue;
        };
        if image_type_of(&file).is_none() {
            out.others += 1;
            continue;
        }
        let key = key_of(&path);
        let image = Image {
            key: key.clone(),
            path,
            size,
            written_ms,
        };
        if size > DISPLAY_MAX {
            out.too_large.push(image);
            continue;
        }
        shown.push((key, file));
        if reset.as_ref().is_some_and(|at| util::iso(written_ms) < *at) {
            out.older.push(image);
        } else {
            out.current.push(image);
        }
    }
    (out, shown)
}

/// Every image of the stage, also in subfolders.
pub fn list(root: &Path, id: &str, st: &Value, stage: &str) -> Images {
    walk(root, id, st, stage).0
}

/// The image with this key in the stage's list.
fn read_listed(
    root: &Path,
    id: &str,
    st: &Value,
    stage: &str,
    key: &str,
) -> Option<(&'static str, Vec<u8>)> {
    let (_, shown) = walk(root, id, st, stage);
    let (_, file) = shown.into_iter().find(|(k, _)| k == key)?;
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(DISPLAY_MAX).read_to_end(&mut bytes).ok()?;
    Some((images::image_type(&bytes)?, bytes))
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
    if !valid_name(name) || !is_real_dir(folder) || !is_real_dir(folder.parent()?) {
        return None;
    }
    let path = folder.join(name);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > SIZE_MAX {
        return None;
    }
    let written = written_ms(&meta)?;
    if reset_at(st, stage).is_some_and(|at| util::iso(written) < at) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some((images::image_type(&bytes)?, bytes))
}

/// The image type and bytes of one image of the intent, to serve: by its key in the list, or by
/// the name of a file directly in the stage's folder.
pub fn read(root: &Path, id: &str, stage: &str, name: &str) -> Option<(&'static str, Vec<u8>)> {
    let st = intent::state(root, id).ok()?;
    stages::get(stage)?;
    let is_key = name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some(found) = is_key
        .then(|| read_listed(root, id, &st, stage, name))
        .flatten()
    {
        return Some(found);
    }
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

/// `{screenshots, hidden, images, mockups, ui_tested, criteria}` of one stage for its card.
pub fn of(root: &Path, id: &str, st: &Value, stage: &stages::Stage) -> Value {
    let (shots, hidden) = screenshots(root, id, st, stage.id);
    let text = matches!(stage.id, "build" | "test")
        .then(|| std::fs::read_to_string(intent::intent_dir(root, id).join(stage.artifact)).ok())
        .flatten()
        .unwrap_or_default();
    let mockups = if stage.id == "design" {
        mockups::list(root, id).len()
    } else {
        0
    };
    json!({"screenshots": shots, "hidden": hidden,
           "images": list(root, id, st, stage.id).counts(), "mockups": mockups, "ui_tested": ui_tested(&text),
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

    fn paths(images: &[Image]) -> Vec<&str> {
        images.iter().map(|i| i.path.as_str()).collect()
    }

    /// AC27: 21 MiB as a sparse file.
    #[test]
    fn list_groups_old_large_and_nested() {
        let (hub, id) = hub("groups");
        prepare(&hub, &id, "build").unwrap();
        let d = dir(&hub, &id, "build");
        std::fs::create_dir_all(d.join("a/b/c")).unwrap();
        for f in ["old.png", "new.png", "a/b/c/deep.png", "large.png"] {
            std::fs::write(d.join(f), PNG).unwrap();
        }
        std::fs::write(d.join("notes.txt"), "text").unwrap();
        let file = |f: &str| {
            std::fs::File::options()
                .write(true)
                .open(d.join(f))
                .unwrap()
        };
        file("large.png").set_len(21 * 1024 * 1024).unwrap();
        let hour = std::time::Duration::from_secs(3600);
        let now = std::time::SystemTime::now();
        file("old.png").set_modified(now - 2 * hour).unwrap();
        let at = util::iso(util::now_ms() - 3_600_000);
        let st = |action: &str, stage: &str| json!({"history": [{"action": action, "stage": stage, "at": at}]});

        let got = list(&hub, &id, &st("reject", "build"), "build");

        assert_eq!(paths(&got.current), ["a/b/c/deep.png", "new.png"]);
        assert_eq!(paths(&got.older), ["old.png"]);
        assert_eq!(paths(&got.too_large), ["large.png"]);
        assert_eq!(got.too_large[0].size, 21 * 1024 * 1024);
        assert_eq!((got.others, got.stopped), (1, false));
        // An edit resets what works from the text: an earlier stage's file, and Build's own plan.
        for (stage, older) in [("design", 1), ("build", 1), ("test", 0)] {
            let got = list(&hub, &id, &st("edit", stage), "build");
            assert_eq!(got.older.len(), older, "{stage}");
        }
        prepare(&hub, &id, "test").unwrap();
        std::fs::copy(d.join("new.png"), dir(&hub, &id, "test").join("t.png")).unwrap();
        let later = util::iso(util::now_ms() + 60_000);
        let own = json!({"history": [{"action": "edit", "stage": "test", "at": later}]});
        assert_eq!(list(&hub, &id, &own, "test").current.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn list_follows_no_symlink() {
        let (hub, id) = hub("links");
        prepare(&hub, &id, "build").unwrap();
        let d = dir(&hub, &id, "build");
        std::fs::create_dir(hub.join("secret")).unwrap();
        std::fs::write(hub.join("secret/s.png"), PNG).unwrap();
        std::os::unix::fs::symlink(hub.join("secret/s.png"), d.join("file.png")).unwrap();
        std::os::unix::fs::symlink(hub.join("secret"), d.join("folder")).unwrap();
        std::os::unix::fs::symlink(hub.join("secret"), dir(&hub, &id, "test")).unwrap();

        for stage in ["build", "test"] {
            let got = list(&hub, &id, &json!({}), stage);
            assert_eq!(got.current.len() + got.others, 0, "{stage}: {got:?}");
        }
    }

    #[test]
    fn list_says_when_it_stops() {
        let (hub, id) = hub("stops");
        prepare(&hub, &id, "build").unwrap();
        prepare(&hub, &id, "test").unwrap();
        let deep = dir(&hub, &id, "build").join("1/2/3");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("shown.png"), PNG).unwrap();
        let build = |hub: &Path| list(hub, &id, &json!({}), "build");
        assert_eq!((build(&hub).current.len(), build(&hub).stopped), (1, false));
        std::fs::create_dir(deep.join("4")).unwrap();
        std::fs::write(deep.join("4/not-reached.png"), PNG).unwrap();
        assert_eq!((build(&hub).current.len(), build(&hub).stopped), (1, true));

        let d = dir(&hub, &id, "test");
        for i in 0..=ENTRIES_MAX {
            std::fs::write(d.join(format!("{i}.png")), PNG).unwrap();
        }
        let many = list(&hub, &id, &json!({}), "test");
        assert_eq!((many.current.len(), many.stopped), (ENTRIES_MAX, true));
    }

    #[test]
    fn card_data_has_counts_and_still_names() {
        let (hub, id) = hub("card");
        prepare(&hub, &id, "design").unwrap();
        let d = dir(&hub, &id, "design");
        std::fs::create_dir(d.join("phone")).unwrap();
        std::fs::write(d.join("a.png"), PNG).unwrap();
        std::fs::write(d.join("phone/b.png"), PNG).unwrap();
        let mockups = intent::intent_dir(&hub, &id).join("mockups");
        std::fs::create_dir(&mockups).unwrap();
        std::fs::write(mockups.join("page.html"), "<p>x").unwrap();

        let card = of(&hub, &id, &json!({}), stages::get("design").unwrap());

        assert_eq!(
            card["images"],
            json!({"current": 2, "older": 0, "too_large": 0, "stopped": false})
        );
        assert_eq!(card["mockups"], 1);
        assert_eq!(card["screenshots"], json!(["a.png"]));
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
