//! How this program was installed, which decides what the Updates page can offer.

use super::Version;
use std::path::{Path, PathBuf};

/// The programs of one install, which are always replaced together.
pub const PROGRAMS: [&str; 3] = ["dtech-aidlc", "dtech-aidlc-mcp", "dtech-aidlc-web"];

#[derive(Clone, Debug, PartialEq)]
pub enum InstallKind {
    /// The image is replaced on the Docker host, not here.
    Docker,
    /// The three programs lie in `folder` and can be replaced.
    Direct { folder: PathBuf },
    /// Only a person can update it; `reason` is a sentence for the page.
    Other { reason: String },
}

/// What the machine says about this program.
#[derive(Clone, Debug)]
pub struct Facts {
    /// `DTECH_AIDLC_INSTALL`, which the Docker image sets.
    pub install: Option<String>,
    pub has_dockerenv: bool,
    pub os: &'static str,
    pub arch: &'static str,
    /// The path of the running `dtech-aidlc-web`, without links. Read at the start, because
    /// Linux changes it after the file was replaced.
    pub program: PathBuf,
}

impl Facts {
    pub fn of_this_machine(program: PathBuf) -> Facts {
        Facts {
            install: std::env::var("DTECH_AIDLC_INSTALL").ok(),
            has_dockerenv: Path::new("/.dockerenv").exists(),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            program,
        }
    }

    /// The build of a release that fits this machine.
    pub fn target(&self) -> Option<&'static str> {
        match (self.os, self.arch) {
            ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
            ("macos", "aarch64") => Some("aarch64-apple-darwin"),
            ("macos", "x86_64") => Some("x86_64-apple-darwin"),
            _ => None,
        }
    }

    /// The name of the release file for this machine.
    pub fn archive(&self, version: Version) -> Option<String> {
        let target = self.target()?;
        Some(format!("dtech-aidlc-{version}-{target}.tar.gz"))
    }

    pub fn kind(&self) -> InstallKind {
        if self.has_dockerenv || self.install.as_deref() == Some("docker") {
            return InstallKind::Docker;
        }
        match self.folder() {
            Ok(folder) => InstallKind::Direct { folder },
            Err(reason) => InstallKind::Other { reason },
        }
    }

    /// The folder of the three programs, when they can be replaced there.
    fn folder(&self) -> Result<PathBuf, String> {
        if self.target().is_none() {
            return Err(format!(
                "No install files are made for this system ({} {}).",
                self.os, self.arch
            ));
        }
        let folder = self
            .program
            .parent()
            .ok_or("The folder of the hub's program is not known.")?;
        let shown = folder.display();
        if folder.join(".cargo-lock").exists() {
            return Err(format!(
                "The hub runs from a build folder ({shown}). Update it by building again."
            ));
        }
        for program in PROGRAMS {
            // A link would be replaced, not the program it points to.
            let is_file =
                std::fs::symlink_metadata(folder.join(program)).is_ok_and(|m| m.is_file());
            if !is_file {
                return Err(format!(
                    "{program} is not a program file in {shown}, the folder of the hub's program."
                ));
            }
        }
        if !can_write(folder) {
            return Err(format!("The hub cannot write to {shown}."));
        }
        Ok(folder.to_owned())
    }
}

/// Whether a file can be made in `folder`: the mode alone does not tell, for example on a disk
/// that is mounted read-only.
fn can_write(folder: &Path) -> bool {
    let probe = folder.join(format!(".dtech-aidlc-probe-{}", std::process::id()));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe);
    if made.is_ok() {
        let _ = std::fs::remove_file(&probe);
    }
    made.is_ok()
}

/// The values that Compose read when it made this container.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposeValues {
    pub port: Option<String>,
    pub hub_dir: Option<String>,
    pub hub_name: Option<String>,
}

impl ComposeValues {
    pub fn from_env() -> ComposeValues {
        let var = |name| std::env::var(name).ok();
        ComposeValues {
            port: var("AIDLC_PORT"),
            hub_dir: var("AIDLC_HUB_DIR"),
            hub_name: var("AIDLC_HUB_NAME"),
        }
    }

    /// `NAME=value ` for each value that is not the default of `deploy/compose.yaml`.
    fn assignments(&self) -> String {
        [
            ("AIDLC_PORT", &self.port, "7420"),
            ("AIDLC_HUB_DIR", &self.hub_dir, "/repos/hub"),
            ("AIDLC_HUB_NAME", &self.hub_name, ""),
        ]
        .into_iter()
        .filter_map(|(name, value, default)| {
            let value = value.as_deref().filter(|v| *v != default)?;
            Some(format!("{name}={} ", quoted(value)))
        })
        .collect()
    }
}

/// The command that brings a Docker install to `version`. Images are published for `amd64`
/// only, so any other machine builds from source.
pub fn docker_command(version: Version, arch: &str, values: &ComposeValues) -> String {
    let values = values.assignments();
    let compose = "docker compose -f deploy/compose.yaml";
    if arch == "x86_64" {
        return format!("{values}AIDLC_VERSION={version} {compose} up -d --pull always");
    }
    format!("git fetch --tags && git checkout v{version} && {values}AIDLC_VERSION={version} {compose} -f deploy/compose.build.yaml up -d --build")
}

/// Shows which folder of the Docker host is `/repos` in the container.
pub const DOCKER_LOOKUP: &str = "docker inspect -f '{{range .Mounts}}{{.Source}} -> {{.Destination}}{{println}}{{end}}' $(docker compose -f deploy/compose.yaml ps -q aidlc)";

/// `value` as one word of a POSIX shell; an empty one stays empty after the `=`.
fn quoted(value: &str) -> String {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b"_./:-".contains(&b);
    if value.bytes().all(is_plain) {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::tests::{home, version};

    fn facts(folder: &Path) -> Facts {
        Facts {
            install: None,
            has_dockerenv: false,
            os: "linux",
            arch: "x86_64",
            program: folder.join("dtech-aidlc-web"),
        }
    }

    fn install(name: &str) -> PathBuf {
        let folder = home(name);
        for program in PROGRAMS {
            std::fs::write(folder.join(program), "x").unwrap();
        }
        folder
    }

    fn reason(facts: &Facts) -> String {
        match facts.kind() {
            InstallKind::Other { reason } => reason,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn kind_with_three_programs_in_a_writable_folder_is_direct() {
        let folder = install("direct");
        assert_eq!(
            facts(&folder).kind(),
            InstallKind::Direct {
                folder: folder.clone()
            }
        );
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);
    }

    #[test]
    fn kind_in_a_container_is_docker() {
        let folder = install("docker");
        let by_image = Facts {
            install: Some("docker".into()),
            ..facts(&folder)
        };
        let by_file = Facts {
            has_dockerenv: true,
            arch: "aarch64",
            ..facts(&folder)
        };
        assert_eq!(by_image.kind(), InstallKind::Docker);
        assert_eq!(by_file.kind(), InstallKind::Docker);
    }

    #[test]
    fn kind_that_cannot_be_replaced_says_why() {
        let folder = install("other");
        let on = |os, arch| Facts {
            os,
            arch,
            ..facts(&folder)
        };
        assert!(reason(&on("windows", "x86_64")).contains("windows x86_64"));
        assert!(reason(&on("linux", "aarch64")).contains("linux aarch64"));
        std::fs::write(folder.join(".cargo-lock"), "").unwrap();
        assert!(reason(&facts(&folder)).contains("build folder"));
        std::fs::remove_file(folder.join(".cargo-lock")).unwrap();
        std::fs::remove_file(folder.join("dtech-aidlc-mcp")).unwrap();
        assert!(reason(&facts(&folder)).contains("dtech-aidlc-mcp is not a program file"));
    }

    #[cfg(unix)]
    #[test]
    fn kind_with_a_linked_program_or_a_read_only_folder_is_other() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let folder = install("linked");
        std::fs::remove_file(folder.join("dtech-aidlc")).unwrap();
        symlink("/bin/true", folder.join("dtech-aidlc")).unwrap();
        assert!(reason(&facts(&folder)).contains("dtech-aidlc is not a program file"));

        let folder = install("read-only");
        let mode = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        mode(0o500);
        let reason = reason(&facts(&folder));
        mode(0o700);
        assert!(reason.contains("cannot write"), "{reason}");
    }

    #[test]
    fn docker_command_with_the_defaults_names_only_the_version() {
        let defaults = ComposeValues {
            port: Some("7420".into()),
            hub_dir: Some("/repos/hub".into()),
            hub_name: Some(String::new()),
        };
        for values in [defaults, ComposeValues::default()] {
            assert_eq!(
                docker_command(version("2.44.0"), "x86_64", &values),
                "AIDLC_VERSION=2.44.0 docker compose -f deploy/compose.yaml up -d --pull always"
            );
        }
    }

    #[test]
    fn docker_command_keeps_the_values_of_the_container() {
        let values = ComposeValues {
            port: Some("7499".into()),
            hub_dir: Some("/repos/my hub".into()),
            hub_name: Some("Ann's $(id) hub".into()),
        };
        assert_eq!(
            docker_command(version("2.44.0"), "x86_64", &values),
            "AIDLC_PORT=7499 AIDLC_HUB_DIR='/repos/my hub' AIDLC_HUB_NAME='Ann'\\''s $(id) hub' AIDLC_VERSION=2.44.0 docker compose -f deploy/compose.yaml up -d --pull always"
        );
        let no_hub = ComposeValues {
            hub_dir: Some(String::new()),
            ..ComposeValues::default()
        };
        assert!(docker_command(version("2.44.0"), "x86_64", &no_hub)
            .starts_with("AIDLC_HUB_DIR= AIDLC_VERSION=2.44.0 docker compose"));
    }

    #[test]
    fn docker_command_on_arm64_builds_from_source() {
        let values = ComposeValues {
            port: Some("7499".into()),
            ..ComposeValues::default()
        };
        assert_eq!(
            docker_command(version("2.44.0"), "aarch64", &values),
            "git fetch --tags && git checkout v2.44.0 && AIDLC_PORT=7499 AIDLC_VERSION=2.44.0 docker compose -f deploy/compose.yaml -f deploy/compose.build.yaml up -d --build"
        );
    }

    /// A real shell reads back what went in.
    #[cfg(unix)]
    #[test]
    fn quoted_value_survives_the_shell() {
        for value in [
            "/repos/my hub",
            "a'b",
            "$HOME `id` \"x\" \\",
            "two\nlines",
            "",
        ] {
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("V={}; printf %s \"$V\"", quoted(value))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), value);
        }
    }
}
