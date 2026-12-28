//! The mockups a Design leaves in `<intent>/mockups/`: HTML pages written by an agent session. The
//! page previews them in a closed frame; here they are only listed and read.

use crate::{intent, proof};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The largest mockup that is previewed; a larger one is only listed.
const SIZE_MAX: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Mockup {
    pub name: String,
    pub size: u64,
}

impl Mockup {
    pub fn json(&self) -> Value {
        json!({"name": self.name, "size": self.size, "too_large": self.size > SIZE_MAX})
    }
}

/// The real folder of the mockups; `None` without one, or for a symlink.
fn folder(root: &Path, id: &str) -> Option<PathBuf> {
    let folder = intent::intent_dir(root, id).join("mockups");
    let meta = std::fs::symlink_metadata(&folder).ok()?;
    meta.is_dir().then_some(folder)
}

/// The plain `.html` files directly in the folder, sorted by name.
pub fn list(root: &Path, id: &str) -> Vec<Mockup> {
    let Some(folder) = folder(root, id) else {
        return Vec::new();
    };
    let mut found: Vec<Mockup> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            // The metadata of an entry does not follow a symlink.
            let meta = entry.metadata().ok().filter(|m| m.is_file())?;
            let name = entry.file_name().into_string().ok()?;
            (name.ends_with(".html") && proof::valid_name(&name)).then_some(Mockup {
                name,
                size: meta.len(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The HTML of one listed mockup; `None` for any other name and for one that is too large.
pub fn read(root: &Path, id: &str, name: &str) -> Option<String> {
    let mockup = list(root, id).into_iter().find(|m| m.name == name)?;
    if mockup.size > SIZE_MAX {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(folder(root, id)?.join(&mockup.name)).ok()?;
    file.take(SIZE_MAX).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

    #[test]
    fn lists_only_plain_html_files() {
        let root = std::env::temp_dir().join(format!("dtech-aidlc-mockups-{}", util::uniq()));
        let dir = intent::intent_dir(&root, "i").join("mockups");
        std::fs::create_dir_all(dir.join("sub.html")).unwrap();
        std::fs::write(dir.join("b.html"), "<p>b").unwrap();
        std::fs::write(dir.join("a.html"), "<p>a").unwrap();
        std::fs::write(dir.join("notes.md"), "x").unwrap();
        std::fs::write(dir.join(".hidden.html"), "x").unwrap();
        std::fs::write(dir.join("sub.html/deep.html"), "x").unwrap();
        let large = std::fs::File::create(dir.join("large.html")).unwrap();
        large.set_len(SIZE_MAX + 1).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("notes.md"), dir.join("link.html")).unwrap();

        let names: Vec<String> = list(&root, "i").into_iter().map(|m| m.name).collect();

        assert_eq!(names, ["a.html", "b.html", "large.html"]);
        assert_eq!(read(&root, "i", "a.html").as_deref(), Some("<p>a"));
        for name in ["large.html", "link.html", "notes.md", "../state.json"] {
            assert_eq!(read(&root, "i", name), None, "{name}");
        }
        assert!(list(&root, "none").is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
