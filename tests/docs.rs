//! What the documents promise about the login in front, the install and the images.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// For a hub that others can reach: the token alone guards it.
const LOGIN_FIRST: &str = "If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it.";

fn assert_says(path: &str, sentences: &[&str]) {
    let text = read(path);
    for sentence in sentences {
        assert!(text.contains(sentence), "{path} does not say: {sentence}");
    }
}

/// A person reads them before an upgrade (AC43).
#[test]
fn upgrade_steps_are_in_the_changelog() {
    let text = read("CHANGELOG.md");
    let (_, release) = text.split_once("\n## 2.43.0\n").expect("the release");
    let (release, _) = release.split_once("\n## ").expect("the release before it");
    for sentence in [
        "set `AIDLC_VERSION=2.43.0` in `deploy/.env`",
        "Coming from 2.41.0?",
    ] {
        assert!(release.contains(sentence), "it does not say: {sentence}");
    }
}

#[test]
fn documents_ask_for_a_login_in_front_of_a_hub_that_others_can_reach() {
    for path in ["docs/architecture/06-security.md", "docs/installation.md"] {
        assert_says(path, &[LOGIN_FIRST]);
    }
}

fn files_below(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).unwrap();
    let paths = entries.map(|e| e.unwrap().path());
    paths
        .flat_map(|p| if p.is_dir() { files_below(&p) } else { vec![p] })
        .collect()
}

/// AC40: the app looks for no other version and installs none, so no document says that it does.
#[test]
fn documents_name_no_update_from_the_app() {
    let words = [
        "releases/latest",
        "/api/update",
        "update_check",
        "update_hold",
        "UPDATE_SOURCE",
        "DTECH_AIDLC_INSTALL",
        "settings_update",
        "tab-updates",
        "self-check",
        "Settings → Updates",
        "Update from the app",
        "update.lock",
        "updater",
        "Updater",
        "Update button",
        "#updates",
        "broken update",
        "updates from the app",
        "before an update",
        "test-update",
        "lets it update itself",
        "update of a real hub",
        "Update to a real next",
        "Update under systemd",
        "Update by the shown command",
        "updates.mjs",
        "Install and update",
        "once a day",
        "newest release",
    ];
    let mut files = vec![root().join("README.md"), root().join("CHANGELOG.md")];
    files.extend(files_below(&root().join("docs")));
    // A person's own values and repos may lie there.
    let deploy = files_below(&root().join("deploy")).into_iter();
    files.extend(deploy.filter(|p| {
        let own = [root().join("deploy/.env"), root().join("deploy/repos")];
        !own.iter().any(|o| p.starts_with(o))
    }));
    let mut found = Vec::new();
    for file in files {
        // Pictures are not text.
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            let named = words.iter().filter(|w| line.contains(*w));
            found.extend(named.map(|w| format!("{}:{}: {w}", file.display(), n + 1)));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The command that shows whether the reviewed guards changed names every part of them.
#[test]
fn review_command_names_the_reviewed_files() {
    let text = read("docs/architecture/06-security.md");
    let (_, command) = text
        .split_once("git diff <reviewed commit>..<PR head> -- ")
        .expect("the command");
    let (command, _) = command.split_once("```").expect("the end of the command");
    let named: Vec<&str> = command.split_whitespace().filter(|w| *w != "\\").collect();
    for path in [
        "crates/core/src/assistant.rs",
        "crates/core/src/assistant_tools.rs",
        "crates/core/src/db.rs",
        "crates/core/Cargo.toml",
        "crates/web/src/main.rs",
        "crates/web/src/monitor/assistant.rs",
        "crates/web/src/monitor/http.rs",
        "crates/web/src/monitor/mod.rs",
        "Cargo.lock",
    ] {
        assert!(named.contains(&path), "{path} is not in the command");
    }
    // git says nothing about a path that does not exist, which would look like "no change".
    for path in named {
        assert!(root().join(path).exists(), "{path} does not exist");
    }
}

/// The release workflow installs with the commands that a person is told to use.
#[test]
fn installation_has_the_commands_of_the_release_workflow() {
    let workflow = read(".github/workflows/release-assets.yml");
    let (_, block) = workflow.split_once("INSTALL: |").expect("the block");
    let (block, _) = block.split_once("steps:").expect("the end of the block");
    let starts = [
        "archive=",
        "if command -v sha256sum",
        "grep ",
        "mkdir ",
        "tar ",
    ];
    let commands: Vec<&str> = block
        .lines()
        .map(str::trim)
        .filter(|l| starts.iter().any(|s| l.starts_with(s)))
        .collect();
    assert_eq!(commands.len(), starts.len(), "{commands:?}");
    assert_says("docs/installation.md", &commands);
    assert_says(
        "docs/installation.md",
        &[
            "\n## 2. Install\n",
            "\n### First upgrade to 2.43.0\n",
            "\n## 6. Upgrade\n",
            "`dtech-aidlc.db*`",
            "cp ~/.dtech-aidlc/dtech-aidlc.db* ",
        ],
    );
}

/// AC17: a tag that differs from Cargo.toml stops both workflows before anything is built or sent.
#[test]
fn both_release_workflows_check_the_tag_first() {
    for path in [
        ".github/workflows/release-assets.yml",
        ".github/workflows/docker-release.yml",
    ] {
        let text = read(path);
        let mut steps = text.split("\n      - ");
        steps
            .find(|step| step.contains("uses: actions/checkout@"))
            .expect("a checkout");
        let next = steps.next().expect("a step after the checkout");
        assert!(
            next.contains("deploy/release/check-version.sh \"$TAG\"")
                && next.contains("TAG: ${{ github.event.release.tag_name }}"),
            "{path}: the first step after the checkout is: {next}"
        );
    }
    let assets = read(".github/workflows/release-assets.yml");
    let (_, upload) = assets.split_once("\n  upload:\n").expect("the upload");
    assert!(upload.contains("needs: [guard, install]"));
}

/// AC27.
#[test]
fn deploy_readme_names_the_version_and_promises_no_arm64_image() {
    let text = read("deploy/README.md");
    assert!(text.contains("Published images are `linux/amd64` only."));
    // Until 2.43.0 is published, `latest` is older than the last version of this repository.
    assert!(text.contains("AIDLC_VERSION=2.43.0"));
    assert!(!text.contains("--pull always"));
    assert!(text.contains(
        "docker compose -f deploy/compose.yaml -f deploy/compose.build.yaml up -d --build"
    ));
    for line in text.lines().filter(|l| l.contains("arm64")) {
        assert!(line.contains("build from source"), "{line}");
    }
}
