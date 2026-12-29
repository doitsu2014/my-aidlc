//! Checks for a newer release on one background thread, and the routes of the Updates page. A
//! check never holds a request up, and nothing but the install route changes a program.

use super::http::{bad, refused, shape, Ctx, Obj, Response};
use super::Event;
use dtech_aidlc_core::ask::Refused;
use dtech_aidlc_core::update::kind::{
    docker_command, ComposeValues, Facts, InstallKind, DOCKER_LOOKUP,
};
use dtech_aidlc_core::update::source::{notes_url, ReleaseSource, MANUAL_STEPS};
use dtech_aidlc_core::update::{self, News, Version};
use dtech_aidlc_core::util;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

#[cfg(unix)]
use dtech_aidlc_core::update::install::{Progress, Step, Updater};
#[cfg(unix)]
use dtech_aidlc_core::update::journal::{Journal, State};

/// How long the page shows how the last update ended.
#[cfg(unix)]
const SHOWN_MS: i64 = 24 * 60 * 60 * 1000;
/// How often the thread looks at the clock. It can jump, so one long wait would not do.
const LOOK: Duration = Duration::from_secs(60);

pub(crate) struct Updates {
    home: PathBuf,
    facts: Facts,
    /// Found once: finding it writes a file into the folder of the programs.
    kind: InstallKind,
    running: Version,
    source: Arc<dyn ReleaseSource>,
    compose: ComposeValues,
    checks: Mutex<Checks>,
    wake: Condvar,
    #[cfg(unix)]
    updater: Arc<Updater>,
    #[cfg(unix)]
    events: UnboundedSender<Event>,
}

#[derive(Default)]
struct Checks {
    is_wanted: bool,
    is_running: bool,
    /// When this process last checked.
    last_ms: Option<i64>,
}

impl Updates {
    pub(crate) fn new(
        home: PathBuf,
        facts: Facts,
        running: Version,
        source: Arc<dyn ReleaseSource>,
        compose: ComposeValues,
        events: UnboundedSender<Event>,
    ) -> Updates {
        #[cfg(not(unix))]
        drop(events);
        Updates {
            kind: facts.kind(),
            #[cfg(unix)]
            updater: Arc::new(Updater::new(
                home.clone(),
                facts.clone(),
                running,
                Arc::clone(&source),
            )),
            #[cfg(unix)]
            events,
            home,
            facts,
            running,
            source,
            compose,
            checks: Mutex::default(),
            wake: Condvar::new(),
        }
    }

    /// The path of this program, read when it started: after a replacement Linux gives another.
    #[cfg(unix)]
    pub(crate) fn program(&self) -> &std::path::Path {
        &self.facts.program
    }

    fn checks(&self) -> MutexGuard<'_, Checks> {
        self.checks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Checks at the start and once a day, until the process ends.
    pub(crate) fn watch(self: &Arc<Self>) {
        let updates = Arc::clone(self);
        std::thread::spawn(move || loop {
            updates.round(util::now_ms());
            let checks = updates.checks();
            if !checks.is_wanted {
                drop(updates.wake.wait_timeout(checks, LOOK));
            }
        });
    }

    /// Checks when it is time or when a person asked.
    fn round(&self, now_ms: i64) {
        {
            let mut checks = self.checks();
            if !checks.is_wanted && !update::is_due(checks.last_ms, now_ms) {
                return;
            }
            checks.is_wanted = false;
            checks.is_running = true;
            checks.last_ms = Some(now_ms);
        }
        if let Err(e) = update::check(&self.home, self.source.as_ref(), now_ms) {
            eprintln!("update: the check could not be stored: {e}");
        }
        self.checks().is_running = false;
    }

    fn check_now(&self) {
        self.checks().is_wanted = true;
        self.wake.notify_all();
    }

    /// What the page shows.
    fn view(&self) -> Result<Value, String> {
        let is_checking = {
            let checks = self.checks();
            checks.is_wanted || checks.is_running
        };
        let checked = update::checked(&self.home)?;
        let (news, latest) = match checked.news(self.running, |v| self.facts.archive(v)) {
            News::NotChecked => ("not_checked", None),
            News::UpToDate => ("up_to_date", None),
            News::NotReady(v) => ("not_ready", Some(v)),
            News::Available(v) => ("available", Some(v)),
        };
        let (kind, reason) = match &self.kind {
            InstallKind::Docker => ("docker", None),
            InstallKind::Direct { .. } => ("direct", None),
            InstallKind::Other { reason } => ("other", Some(reason)),
        };
        let docker = latest
            .filter(|_| self.kind == InstallKind::Docker)
            .map(|v| {
                let command = docker_command(v, self.facts.arch, &self.compose);
                json!({"command": command, "lookup": DOCKER_LOOKUP})
            });
        let mut view = json!({
            "running": self.running.to_string(),
            "kind": kind,
            "reason": reason,
            "news": news,
            "latest": latest.map(|v| v.to_string()),
            "notes": latest.map(notes_url),
            "docker": docker,
            "manual": MANUAL_STEPS,
            "checking": is_checking,
            "checked_at": checked.at_ms.map(util::iso),
            "good_at": checked.good_at_ms.map(util::iso),
            "error": checked.error,
        });
        view["update"] = self.last_update(util::now_ms());
        Ok(view)
    }

    /// The update that runs, or how the last one ended.
    #[cfg(unix)]
    fn last_update(&self, now_ms: i64) -> Value {
        let failed = |to: Version, why: &str| json!({"state": "failed", "to": to.to_string(), "reason": why});
        match self.updater.progress() {
            Some(Progress::At(to, step)) => {
                return json!({"state": "running", "to": to.to_string(), "step": step.number(),
                    "steps": Step::COUNT, "label": step.label()})
            }
            Some(Progress::Failed(to, why)) => return failed(to, &why),
            None => {}
        }
        let recent = Journal::read(&self.home)
            .filter(|j| now_ms.abs_diff(j.at_ms) < SHOWN_MS.unsigned_abs());
        match recent {
            Some(j) if j.state == State::Done && j.to == self.running => {
                json!({"state": "done", "to": j.to.to_string()})
            }
            Some(Journal {
                from,
                to,
                state: State::Failed(why),
                ..
            }) if from == self.running => failed(to, &why),
            _ => Value::Null,
        }
    }

    #[cfg(not(unix))]
    fn last_update(&self, _now_ms: i64) -> Value {
        Value::Null
    }

    /// Refuses, or lets the update to `version` run on a thread of its own.
    #[cfg(unix)]
    fn install(&self, version: &str) -> Result<(), Refused> {
        let update = self.updater.begin(version, util::now_ms())?;
        let events = self.events.clone();
        std::thread::spawn(move || {
            if let Some(hold) = update.run() {
                // Nobody listens when the server ends just now: the next start is the new one.
                drop(events.send(Event::Replaced(hold)));
            }
        });
        Ok(())
    }

    #[cfg(not(unix))]
    fn install(&self, _version: &str) -> Result<(), Refused> {
        Err(Refused {
            status: 409,
            code: "not_here",
            message: "This system has no update from the page.".into(),
        })
    }
}

pub(super) fn get(ctx: &Ctx) -> Response {
    match ctx.updates.view() {
        Ok(view) => Response::json(view),
        Err(_) => Response::err(503, "update_unavailable"),
    }
}

/// `{}` → a check begins; `GET /api/update` says when it has ended.
pub(super) fn post_check(ctx: &Ctx, o: &Obj) -> Response {
    if !o.is_empty() {
        return bad();
    }
    ctx.updates.check_now();
    Response::json(json!({"ok": true}))
}

/// `{"version": "<the one on the button>"}` → the update begins, or 409 with the reason.
pub(super) fn post_install(ctx: &Ctx, o: &Obj) -> Response {
    let version = o.get("version").and_then(Value::as_str);
    let Some(version) = version.filter(|_| shape(o, &["version"], &[])) else {
        return bad();
    };
    match ctx.updates.install(version) {
        Ok(()) => Response::json(json!({"ok": true})),
        Err(e) => refused(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::http::tests::{fixture, fixture_hub, get, json, post};
    use super::*;
    use dtech_aidlc_core::update::source::Release;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    /// A release source that says `answer` after `slow` was released.
    pub(crate) struct Fake {
        pub(crate) answer: Result<Release, String>,
        pub(crate) asked: AtomicUsize,
        /// Locked by a test to make the source slow.
        pub(crate) slow: Mutex<()>,
    }

    impl Fake {
        pub(crate) fn new(answer: Result<(&str, &[&str]), &str>) -> Fake {
            Fake {
                answer: answer
                    .map(|(version, files)| Release {
                        version: Version::parse(version).unwrap(),
                        files: files.iter().map(|f| (*f).to_owned()).collect(),
                    })
                    .map_err(str::to_owned),
                asked: AtomicUsize::new(0),
                slow: Mutex::new(()),
            }
        }
    }

    impl ReleaseSource for Fake {
        fn latest(&self) -> Result<Release, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            drop(self.slow.lock());
            self.answer.clone()
        }

        fn download(&self, _: Version, file: &str, _: &Path, _: u64) -> Result<(), String> {
            panic!("downloads {file}")
        }
    }

    /// The updates of a hub 2.43.0 whose programs are in `<home>/../bin`.
    pub(crate) fn updates(home: &Path, source: Arc<Fake>, install: Option<&str>) -> Arc<Updates> {
        let folder = home.with_file_name("bin");
        std::fs::create_dir_all(&folder).unwrap();
        for program in update::kind::PROGRAMS {
            std::fs::write(folder.join(program), program).unwrap();
        }
        let facts = Facts {
            install: install.map(str::to_owned),
            has_dockerenv: false,
            os: "linux",
            arch: "x86_64",
            program: folder.join("dtech-aidlc-web"),
        };
        let compose = ComposeValues {
            port: Some("7499".into()),
            ..ComposeValues::default()
        };
        let events = tokio::sync::mpsc::unbounded_channel().0;
        let running = Version::parse("2.43.0").unwrap();
        Arc::new(Updates::new(
            home.to_owned(),
            facts,
            running,
            source,
            compose,
            events,
        ))
    }

    pub(crate) const FILES: [&str; 2] = [
        "SHA256SUMS",
        "dtech-aidlc-2.44.0-x86_64-unknown-linux-musl.tar.gz",
    ];

    #[test]
    fn a_day_without_a_press_changes_no_program() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let home = std::env::temp_dir()
            .join(format!("dtech-aidlc-web-day-{}", std::process::id()))
            .join("home");
        std::fs::create_dir_all(&home).unwrap();
        let source = Arc::new(Fake::new(Ok(("2.44.0", &FILES))));
        let updates = updates(&home, Arc::clone(&source), None);
        let asked = |now_ms| {
            updates.round(now_ms);
            source.asked.load(Ordering::SeqCst)
        };

        assert_eq!(asked(1_000), 1, "at the start");
        assert_eq!(asked(1_000 + DAY - 1), 1);
        assert_eq!(asked(1_000 + DAY), 2, "after a day");
        updates.check_now();
        assert_eq!(asked(1_001 + DAY), 3, "a person asked");

        let view = updates.view().unwrap();
        assert_eq!(
            (&view["news"], &view["latest"]),
            (&json!("available"), &json!("2.44.0"))
        );
        assert_eq!(view["update"], Value::Null);
        let folder = home.with_file_name("bin");
        for program in update::kind::PROGRAMS {
            assert_eq!(
                std::fs::read_to_string(folder.join(program)).unwrap(),
                program
            );
        }
        std::fs::remove_dir_all(home.parent().unwrap()).unwrap();
    }

    /// A page without a hub whose source gives `answer`, after one check.
    fn checked(
        answer: Result<(&str, &[&str]), &str>,
        install: Option<&str>,
    ) -> (Ctx, String, Arc<Fake>) {
        let (mut ctx, _, token) = fixture(&[]);
        let source = Arc::new(Fake::new(answer));
        ctx.updates = updates(&ctx.home, Arc::clone(&source), install);
        ctx.updates.round(1_000);
        (ctx, token, source)
    }

    #[test]
    fn page_says_what_the_check_found() {
        for (answer, news, latest) in [
            (Ok(("2.44.0", &FILES[..])), "available", json!("2.44.0")),
            (Ok(("2.44.0", &FILES[..1])), "not_ready", json!("2.44.0")),
            (Ok(("2.43.0", &FILES[..])), "up_to_date", Value::Null),
            (Ok(("2.42.9", &FILES[..])), "up_to_date", Value::Null),
            (
                Err("GitHub could not be reached."),
                "not_checked",
                Value::Null,
            ),
        ] {
            let (ctx, token, _) = checked(answer, None);
            let r = get(&ctx, "/api/update", &token);
            let view = json(&r);
            assert_eq!(
                (r.status, &view["news"], &view["latest"]),
                (200, &json!(news), &latest)
            );
            assert_eq!(view["error"], json!(answer.err()));
            assert_eq!(view["good_at"].is_null(), answer.is_err());
            assert_eq!(
                (&view["kind"], &view["docker"]),
                (&json!("direct"), &Value::Null)
            );
        }
    }

    #[test]
    fn page_in_docker_shows_the_command_and_refuses_to_install() {
        let (ctx, token, _) = checked(Ok(("2.44.0", &FILES)), Some("docker"));
        let view = json(&get(&ctx, "/api/update", &token));
        assert_eq!(view["kind"], "docker");
        assert_eq!(
            view["docker"]["command"],
            "AIDLC_PORT=7499 AIDLC_VERSION=2.44.0 docker compose -f deploy/compose.yaml up -d --pull always"
        );
        assert_eq!(view["docker"]["lookup"], DOCKER_LOOKUP);

        let r = post(
            &ctx,
            "/api/update/install",
            r#"{"version":"2.44.0"}"#,
            &token,
        );

        assert_eq!((r.status, &json(&r)["error"]), (409, &json!("not_here")));
    }

    #[test]
    fn install_takes_only_the_offered_version_and_the_token() {
        let (ctx, token, _) = checked(Ok(("2.44.0", &FILES)), None);
        let press = |body: &str, token: &str| post(&ctx, "/api/update/install", body, token).status;
        assert_eq!(press(r#"{"version":"2.45.0"}"#, &token), 409);
        assert_eq!(press(r#"{"version":"2.44.0"}"#, "wrong"), 401);
        for body in [
            "{}",
            r#"{"version":1}"#,
            r#"{"version":"2.44.0","force":true}"#,
        ] {
            assert_eq!(press(body, &token), 400, "{body}");
        }
        assert_eq!(
            post(&ctx, "/api/update/check", r#"{"x":1}"#, &token).status,
            400
        );
        assert_eq!(
            json(&get(&ctx, "/api/update", &token))["update"],
            Value::Null
        );
    }

    /// A running session of a hub refuses the button; the fake source panics at a download.
    #[test]
    fn install_is_refused_while_a_reply_is_written() {
        let (ctx, token, _) = checked(Ok(("2.44.0", &FILES)), None);
        let c = dtech_aidlc_core::db::open(&ctx.home).unwrap();
        c.execute_batch(&format!(
            "INSERT INTO roots(path, name, hub) VALUES('/other-hub', 'other', 1);
             INSERT INTO assistant_messages(hub, chat, role, state, text, at_ms)
             VALUES('/other-hub', 'c', 'assistant', 'writing', '', {});",
            util::now_ms()
        ))
        .unwrap();
        let r = post(
            &ctx,
            "/api/update/install",
            r#"{"version":"2.44.0"}"#,
            &token,
        );
        assert_eq!(
            (r.status, &json(&r)["error"]),
            (409, &json!("assistant_busy"))
        );
    }

    #[test]
    fn other_routes_answer_while_a_check_is_slow() {
        let (mut ctx, _, token) = fixture_hub(&[]);
        let source = Arc::new(Fake::new(Ok(("2.44.0", &FILES))));
        ctx.updates = updates(&ctx.home, Arc::clone(&source), None);
        let slow = source.slow.lock().unwrap();
        ctx.updates.watch();
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let begin = Instant::now();
            while !done() {
                assert!(begin.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until("asked", &|| source.asked.load(Ordering::SeqCst) == 1);

        assert_eq!(get(&ctx, "/api/app", &token).status, 200);
        let view = || json(&get(&ctx, "/api/update", &token));
        assert_eq!(
            (&view()["checking"], &view()["news"]),
            (&json!(true), &json!("not_checked"))
        );
        assert_eq!(post(&ctx, "/api/update/check", "{}", &token).status, 200);

        drop(slow);
        until("both checks", &|| source.asked.load(Ordering::SeqCst) == 2);
        until("ended", &|| view()["checking"] == json!(false));
        assert_eq!(view()["news"], "available");
    }
}
