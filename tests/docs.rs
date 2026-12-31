//! What the documents promise about host control, the install and the images.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn assert_says(path: &str, sentences: &[&str]) {
    let text = read(path);
    for sentence in sentences {
        assert!(text.contains(sentence), "{path} does not say: {sentence}");
    }
}

/// On a page a person decides by: what the sandbox does not stop, and what fails in it.
#[test]
fn docs_state_the_sandbox_limits() {
    let both = [
        "Host control is off on every Mac in this version.",
        "`timeout` does not work inside a command",
        "A file built there and later run by a person has the person's full rights.",
    ];
    for path in [
        "docs/architecture/06-security.md",
        "docs/brd/app-hubs/12-assistant.md",
    ] {
        assert_says(path, &both);
    }
    assert_says(
        "docs/architecture/06-security.md",
        &[
            "Listed folders have no execute right, so `./program` is refused there, also after the file was marked executable through `fchmod`. This is not a barrier: the system loader (`ld-linux`) or a program held in memory can still run what a command built. Such a program has the same rules as the command.",
            "A command can change the mode, the times and, to another group of the user, the group of the user's own files in a \"Read\" folder. It cannot change their content or owner. Another person in that group may then be able to read them.",
            "Signals stay refused on every kernel",
            "one system call more than a command, `fchmodat`",
            "`crash_limit`",
        ],
    );
    assert_says(
        "docs/brd/app-hubs/12-assistant.md",
        &[
            "listed folders have no execute right",
            "This is not a barrier",
            "a command can change the mode, the times and the group of the user's own files in a \"Read\" folder, but not their content or owner",
        ],
    );
}

/// A person reads them before turning host control on or going back to an older version.
#[test]
fn known_defects_are_in_the_changelog() {
    let text = read("CHANGELOG.md");
    let (_, release) = text.split_once("\n## 2.43.0\n").expect("the release");
    let (release, _) = release.split_once("\n## ").expect("the release before it");
    for sentence in [
        "Known defects with more than one hub on a machine:",
        "Processes of a host command can survive a restart of their hub",
        "A new host command that nobody confirmed can show \"Done, exit code 0\"",
        "Host control is off on every Mac in this version.",
    ] {
        assert!(release.contains(sentence), "it does not say: {sentence}");
    }
}

/// The command that shows whether the reviewed sandbox changed names every part of it.
#[test]
fn review_command_names_the_files_of_the_sandbox() {
    let text = read("docs/architecture/06-security.md");
    let (_, command) = text
        .split_once("git diff <reviewed commit>..<PR head> -- ")
        .expect("the command");
    let (command, _) = command.split_once("```").expect("the end of the command");
    let named: Vec<&str> = command.split_whitespace().filter(|w| *w != "\\").collect();
    for path in [
        "crates/core/src/host_sandbox",
        "crates/core/src/host_run",
        "crates/core/src/host_run.rs",
        "crates/core/src/host_control.rs",
        "crates/core/src/assistant.rs",
        "crates/core/src/assistant_tools.rs",
        "crates/core/src/db.rs",
        "crates/core/Cargo.toml",
        "crates/web/src/main.rs",
        "crates/web/src/monitor/assistant.rs",
        "crates/web/src/monitor/host.rs",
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
            "\n### Update from the app\n",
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
fn deploy_readme_promises_no_arm64_image() {
    let text = read("deploy/README.md");
    assert!(text.contains("Published images are `linux/amd64` only."));
    for line in text.lines().filter(|l| l.contains("arm64")) {
        assert!(line.contains("build from source"), "{line}");
    }
}
