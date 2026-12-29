//! Where releases come from: GitHub, or in a debug build a server of a test on this machine.

use super::Version;
use crate::ai_http::{self, Only};
use serde_json::Value;
use std::path::Path;

const REPO: &str = "doitsu2014/my-aidlc";
const CHECK_SECS: u64 = 30;
const DOWNLOAD_SECS: u64 = 10 * 60;

/// A published release.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    /// The names of its files.
    pub files: Vec<String>,
}

pub trait ReleaseSource: Send + Sync {
    /// The newest published release. An error is one plain sentence for the page.
    fn latest(&self) -> Result<Release, String>;

    /// Downloads `file` of the release `version` to the new file `to`, at most `max_bytes`.
    fn download(
        &self,
        version: Version,
        file: &str,
        to: &Path,
        max_bytes: u64,
    ) -> Result<(), String>;
}

/// The address of the release notes of `version`.
pub fn notes_url(version: Version) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{version}")
}

/// How a person installs a version by hand.
pub const MANUAL_STEPS: &str =
    "https://github.com/doitsu2014/my-aidlc/blob/main/docs/installation.md";

/// Where this program asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Address {
    GitHub,
    /// A test server on 127.0.0.1, without TLS. Only a debug build has one.
    Loopback(u16),
    /// A debug build without a test server asks nobody, so that no test reaches GitHub.
    Nobody,
}

/// The environment variable with the address of the test server: `http://127.0.0.1:<port>`.
pub const TEST_ADDRESS: &str = "DTECH_AIDLC_UPDATE_SOURCE";

impl Address {
    /// `set`: the value of [`TEST_ADDRESS`]. A release build ignores it.
    pub fn pick(is_debug: bool, set: Option<&str>) -> Address {
        if !is_debug {
            return Address::GitHub;
        }
        set.and_then(|a| a.strip_prefix("http://127.0.0.1:"))
            .filter(|port| port.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|port| port.parse().ok())
            .map_or(Address::Nobody, Address::Loopback)
    }

    pub fn of_this_build() -> Address {
        let set = std::env::var(TEST_ADDRESS).ok();
        Address::pick(cfg!(debug_assertions), set.as_deref())
    }

    fn latest_url(self) -> Option<String> {
        match self {
            Address::GitHub => Some(format!(
                "https://api.github.com/repos/{REPO}/releases/latest"
            )),
            Address::Loopback(port) => Some(format!("http://127.0.0.1:{port}/latest")),
            Address::Nobody => None,
        }
    }

    /// The address of a release file, and what a download of it may use.
    fn file_url(self, version: Version, file: &str) -> Option<(String, Only)> {
        match self {
            Address::GitHub => Some((
                format!("https://github.com/{REPO}/releases/download/v{version}/{file}"),
                Only::Https,
            )),
            Address::Loopback(port) => Some((
                format!("http://127.0.0.1:{port}/download/v{version}/{file}"),
                Only::PlainLoopback,
            )),
            Address::Nobody => None,
        }
    }
}

const NOBODY: &str = "This is a debug build, which asks no release source.";

/// The releases at an [`Address`], asked through `curl`.
pub struct Published(pub Address);

impl ReleaseSource for Published {
    fn latest(&self) -> Result<Release, String> {
        let Some(url) = self.0.latest_url() else {
            return Err(NOBODY.into());
        };
        let accept = ("Accept".into(), "application/vnd.github+json".into());
        let (status, body) = ai_http::get_json(&url, &[accept], CHECK_SECS)
            .map_err(|e| format!("GitHub could not be reached ({e})."))?;
        match status {
            200 => read_release(&body),
            _ => Err(format!("GitHub answered with status {status}.")),
        }
    }

    fn download(
        &self,
        version: Version,
        file: &str,
        to: &Path,
        max_bytes: u64,
    ) -> Result<(), String> {
        let (url, only) = self.0.file_url(version, file).ok_or(NOBODY)?;
        ai_http::download(&url, only, to, max_bytes, DOWNLOAD_SECS)
            .map_err(|e| format!("The download of {file} failed ({e})."))
    }
}

/// Reads GitHub's answer. The addresses in it are not used: ours are fixed.
fn read_release(body: &Value) -> Result<Release, String> {
    let unknown = || "GitHub's answer could not be read.".to_owned();
    let tag = body["tag_name"].as_str().ok_or_else(unknown)?;
    let version = tag
        .strip_prefix('v')
        .and_then(Version::parse)
        .ok_or_else(unknown)?;
    let files = body["assets"].as_array().ok_or_else(unknown)?;
    Ok(Release {
        version,
        files: files
            .iter()
            .filter(|f| f["state"].as_str().is_none_or(|state| state == "uploaded"))
            .filter_map(|f| f["name"].as_str().map(str::to_owned))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Answers one request with `head` and `body`, and gives back the request.
    fn serve_once(head: &str, body: &str) -> (Published, std::thread::JoinHandle<String>) {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let answer = format!(
            "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut request = [0; 4096];
            let n = stream.read(&mut request).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        (Published(Address::Loopback(port)), thread)
    }

    #[test]
    fn address_of_a_release_build_is_always_github() {
        for set in [
            None,
            Some("http://127.0.0.1:7499"),
            Some("https://evil.test"),
        ] {
            let address = Address::pick(false, set);
            assert_eq!(address, Address::GitHub, "{set:?}");
            let version = Version::parse("2.44.0").unwrap();
            let expected = "https://github.com/doitsu2014/my-aidlc/releases/download/v2.44.0/a";
            assert_eq!(
                address.file_url(version, "a"),
                Some((expected.into(), Only::Https))
            );
        }
    }

    #[test]
    fn address_of_a_debug_build_is_on_this_machine_only() {
        assert_eq!(
            Address::pick(true, Some("http://127.0.0.1:7499")),
            Address::Loopback(7499)
        );
        for set in [
            None,
            Some(""),
            Some("http://127.0.0.1"),
            Some("http://127.0.0.1:"),
            Some("http://127.0.0.1:80@evil.test"),
            Some("http://127.0.0.1:80/x"),
            Some("http://127.0.0.1.evil.test:80"),
            Some("https://github.com"),
        ] {
            assert_eq!(Address::pick(true, set), Address::Nobody, "{set:?}");
        }
    }

    #[test]
    fn latest_reads_version_and_files() {
        let body = json!({"tag_name": "v2.44.0", "assets": [
            {"name": "SHA256SUMS", "state": "uploaded", "browser_download_url": "https://evil.test"},
            {"name": "half.tar.gz", "state": "starter"},
        ]});
        let (source, server) = serve_once("200 OK", &body.to_string());

        let release = source.latest().unwrap();

        assert_eq!(release.version.to_string(), "2.44.0");
        assert_eq!(release.files, ["SHA256SUMS"]);
        let request = server.join().unwrap();
        assert!(request.starts_with("GET /latest HTTP/1.1\r\n"), "{request}");
    }

    #[test]
    fn latest_says_why_it_failed() {
        for (head, body, why) in [
            ("200 OK", "not json", "could not be read"),
            ("200 OK", "{}", "could not be read"),
            (
                "200 OK",
                r#"{"tag_name":"v2.44.0-rc1","assets":[]}"#,
                "could not be read",
            ),
            ("200 OK", r#"{"tag_name":"v2.44.0"}"#, "could not be read"),
            ("404 Not Found", "{}", "status 404"),
            ("403 Forbidden", "{}", "status 403"),
        ] {
            let (source, server) = serve_once(head, body);
            let error = source.latest().unwrap_err();
            assert!(error.contains(why), "{head} {body}: {error}");
            server.join().unwrap();
        }
    }

    #[test]
    fn latest_offline_is_an_error() {
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let error = Published(Address::Loopback(port)).latest().unwrap_err();
        assert!(error.contains("could not be reached"), "{error}");
        assert!(Published(Address::Nobody).latest().is_err());
    }
}
