//! Newer releases of these programs. A check asks the [`ReleaseSource`] and keeps the last good
//! answer and the last error in table `app` of the machine database. It changes no program file:
//! that happens only when a person presses Update.

#[cfg(unix)]
pub mod fetch;
pub mod hold;
#[cfg(unix)]
pub mod install;
#[cfg(unix)]
pub mod journal;
pub mod kind;
pub mod source;

use crate::db;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use source::{Release, ReleaseSource};
use std::fmt;
use std::path::Path;

/// The file with the SHA-256 sums. It is uploaded last, so it marks a complete release.
pub const SUMS: &str = "SHA256SUMS";
/// The time between two checks that nobody asked for.
const CHECK_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
/// The row of table `app` with the last check.
const CHECK_KEY: &str = "update_check";

/// A released version, `<major>.<minor>.<patch>`. A pre-release has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let number = |part: &str| {
            let is_number = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            part.parse().ok().filter(|_| is_number)
        };
        let mut parts = text.split('.');
        let version = Version {
            major: number(parts.next()?)?,
            minor: number(parts.next()?)?,
            patch: number(parts.next()?)?,
        };
        parts.next().is_none().then_some(version)
    }

    /// The version of the program that asks.
    pub fn running() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// What the checks said so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    /// The last check, whatever it said.
    pub at_ms: Option<i64>,
    /// The last check that got an answer, and that answer.
    pub good_at_ms: Option<i64>,
    pub latest: Option<Release>,
    /// Why the last check failed.
    pub error: Option<String>,
}

/// What the last good answer means for this program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    NotChecked,
    UpToDate,
    /// The version is there, its files are not.
    NotReady(Version),
    Available(Version),
}

impl Checked {
    /// `archive`: the name of the file for this platform in a release, when one is built for it.
    pub fn news(&self, running: Version, archive: impl Fn(Version) -> Option<String>) -> News {
        let Some(latest) = &self.latest else {
            return News::NotChecked;
        };
        if latest.version <= running {
            return News::UpToDate;
        }
        let has = |name: &str| latest.files.iter().any(|f| f == name);
        if has(SUMS) && archive(latest.version).is_none_or(|name| has(&name)) {
            News::Available(latest.version)
        } else {
            News::NotReady(latest.version)
        }
    }

    pub fn is_due(&self, now_ms: i64) -> bool {
        // A clock that was set back must not stop the checks.
        self.at_ms
            .is_none_or(|at| now_ms < at || now_ms - at >= CHECK_EVERY_MS)
    }

    fn to_json(&self) -> Value {
        json!({
            "at_ms": self.at_ms,
            "good_at_ms": self.good_at_ms,
            "latest": self.latest.as_ref().map(|r| json!({"version": r.version.to_string(), "files": r.files})),
            "error": self.error,
        })
    }

    fn from_json(v: &Value) -> Checked {
        let latest = Version::parse(v["latest"]["version"].as_str().unwrap_or_default());
        Checked {
            at_ms: v["at_ms"].as_i64(),
            good_at_ms: v["good_at_ms"].as_i64(),
            latest: latest.map(|version| Release {
                version,
                files: strings(&v["latest"]["files"]),
            }),
            error: v["error"].as_str().map(str::to_owned),
        }
    }
}

fn strings(list: &Value) -> Vec<String> {
    let items = list.as_array().into_iter().flatten();
    items
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

/// What the checks said so far; an unreadable row counts as never checked.
pub fn checked(home: &Path) -> Result<Checked, String> {
    let stored = app_value(&db::open(home)?, CHECK_KEY)?;
    Ok(stored.map_or_else(Checked::default, |v| Checked::from_json(&v)))
}

/// Asks `source` once and stores what it said. The database is not held while it waits.
pub fn check(home: &Path, source: &dyn ReleaseSource, now_ms: i64) -> Result<Checked, String> {
    let answer = source.latest();
    let mut c = db::open(home)?;
    let tx = db::immediate(&mut c).map_err(db::s)?;
    let mut now =
        app_value(&tx, CHECK_KEY)?.map_or_else(Checked::default, |v| Checked::from_json(&v));
    now.at_ms = Some(now_ms);
    match answer {
        Ok(latest) => {
            now.good_at_ms = Some(now_ms);
            now.latest = Some(latest);
            now.error = None;
        }
        Err(e) => now.error = Some(e),
    }
    set_app_value(&tx, CHECK_KEY, &now.to_json())?;
    tx.commit().map_err(db::s)?;
    Ok(now)
}

/// A row of table `app` that holds JSON. Text that is not JSON counts as no row.
fn app_value(c: &Connection, key: &str) -> Result<Option<Value>, String> {
    let text: Option<String> = c
        .query_row("SELECT value FROM app WHERE key = ?1", [key], |r| r.get(0))
        .optional()
        .map_err(db::s)?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

fn set_app_value(c: &Connection, key: &str, value: &Value) -> Result<(), String> {
    c.execute(
        "INSERT OR REPLACE INTO app(key, value) VALUES(?1, ?2)",
        [key, &value.to_string()],
    )
    .map(drop)
    .map_err(db::s)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::util;
    use std::path::PathBuf;
    use std::sync::Mutex;

    pub(crate) fn home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("dtech-aidlc-update-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    pub(crate) fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// Answers what the test sets.
    struct Fake(Mutex<Result<Release, String>>);

    impl Fake {
        fn new(answer: Result<Release, String>) -> Fake {
            Fake(Mutex::new(answer))
        }
    }

    impl ReleaseSource for Fake {
        fn latest(&self) -> Result<Release, String> {
            self.0.lock().unwrap().clone()
        }

        fn download(&self, _: Version, file: &str, _: &Path, _: u64) -> Result<(), String> {
            panic!("a check downloads {file}")
        }
    }

    fn release(v: &str, files: &[&str]) -> Release {
        Release {
            version: version(v),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    fn archive(v: Version) -> Option<String> {
        Some(format!("dtech-aidlc-{v}-here.tar.gz"))
    }

    fn news_of(answer: Release) -> News {
        let home = home("news");
        check(&home, &Fake::new(Ok(answer)), 1_000).unwrap();
        checked(&home).unwrap().news(version("2.43.0"), archive)
    }

    #[test]
    fn version_parse_takes_three_numbers_only() {
        assert!(version("2.9.10") < version("2.10.0"));
        assert_eq!(version("2.43.0").to_string(), "2.43.0");
        for text in [
            "",
            "2",
            "2.43",
            "2.43.0.1",
            "2.43.0-rc1",
            "v2.43.0",
            "2.+4.0",
            "2..0",
        ] {
            assert_eq!(Version::parse(text), None, "{text:?}");
        }
        assert_eq!(Version::running().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn news_compares_versions_and_wants_the_files() {
        let both = [SUMS, "dtech-aidlc-2.44.0-here.tar.gz"];
        assert_eq!(
            news_of(release("2.44.0", &both)),
            News::Available(version("2.44.0"))
        );
        assert_eq!(news_of(release("2.43.0", &both)), News::UpToDate);
        assert_eq!(news_of(release("2.42.9", &both)), News::UpToDate);
        for files in [&[][..], &both[..1], &both[1..], &[SUMS, "other.tar.gz"]] {
            assert_eq!(
                news_of(release("2.44.0", files)),
                News::NotReady(version("2.44.0")),
                "{files:?}"
            );
        }
        assert_eq!(
            Checked::default().news(version("2.43.0"), archive),
            News::NotChecked
        );
    }

    /// A platform without a file, such as Docker on arm64, still learns of a complete release.
    #[test]
    fn news_without_a_file_for_the_platform_wants_the_sums() {
        let checked = |files: &[&str]| Checked {
            latest: Some(release("2.44.0", files)),
            ..Checked::default()
        };
        let running = version("2.43.0");
        assert_eq!(
            checked(&[SUMS]).news(running, |_| None),
            News::Available(version("2.44.0"))
        );
        assert_eq!(
            checked(&[]).news(running, |_| None),
            News::NotReady(version("2.44.0"))
        );
    }

    #[test]
    fn check_that_fails_keeps_the_last_good_answer() {
        let home = home("fails");
        let source = Fake::new(Ok(release("2.44.0", &[SUMS])));
        check(&home, &source, 1_000).unwrap();
        *source.0.lock().unwrap() = Err("GitHub could not be reached.".into());

        check(&home, &source, 5_000).unwrap();

        assert_eq!(
            checked(&home).unwrap(),
            Checked {
                at_ms: Some(5_000),
                good_at_ms: Some(1_000),
                latest: Some(release("2.44.0", &[SUMS])),
                error: Some("GitHub could not be reached.".into()),
            }
        );
    }

    #[test]
    fn check_is_due_once_a_day() {
        let at = |at_ms| Checked {
            at_ms,
            ..Checked::default()
        };
        assert!(at(None).is_due(0));
        assert!(!at(Some(1_000)).is_due(1_000 + CHECK_EVERY_MS - 1));
        assert!(at(Some(1_000)).is_due(1_000 + CHECK_EVERY_MS));
        assert!(at(Some(1_000)).is_due(999), "the clock was set back");
    }
}
