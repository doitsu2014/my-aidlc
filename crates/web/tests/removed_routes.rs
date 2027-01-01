//! Host control is gone: its routes, its tab and its words. The only test file that may name them.

use dtech_aidlc_core::{home, hub};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Each route with the methods it had.
const REMOVED: [(&str, &[&str]); 4] = [
    ("/api/settings/host-control", &["GET", "PUT"]),
    ("/api/settings/host-control/check", &["POST"]),
    ("/api/assistant/host-actions/1", &["GET"]),
    ("/api/assistant/host-actions/1/stop", &["POST"]),
];

/// A served hub with a home of its own.
struct Hub {
    root: PathBuf,
    server: Child,
    port: u16,
    token: String,
}

impl Hub {
    fn new(name: &str) -> Hub {
        let root = std::env::temp_dir().join(format!(
            "dtech-aidlc-{name}-{}-{}",
            std::process::id(),
            dtech_aidlc_core::util::now_ms()
        ));
        let home = root.join("home");
        hub::init(&home, &root.join("hub"), Some("Hub")).unwrap();
        let token = home::token_or_create(&home).unwrap();
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut server = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc-web"))
            .args(["--no-run", "--port", &port.to_string(), "--hub", "hub"])
            .current_dir(&home)
            .env("DTECH_AIDLC_HOME", &home)
            .env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
            .env("DTECH_AIDLC_GH", home.join("missing-gh"))
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stderr.take().unwrap()).lines();
        let started = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|l| l.contains("http://127.0.0.1:"));
        // The pipe must not fill up.
        std::thread::spawn(move || lines.for_each(drop));
        let hub = Hub {
            root,
            server,
            port,
            token,
        };
        assert!(started, "the hub did not start");
        hub
    }

    /// The status, the headers and the body.
    fn ask(&self, method: &str, path: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let (at, token) = (format!("127.0.0.1:{}", self.port), &self.token);
        let body = if method == "GET" { "" } else { "{}" };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_owned(), body.to_owned())
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// AC19. The hub takes only `GET` on a path that it does not know, so a write gets the same 405
/// there as on a path that never existed.
#[test]
fn removed_routes_with_a_valid_token_answer_404() {
    let hub = Hub::new("removed");

    for (path, methods) in REMOVED {
        let (status, _, body) = hub.ask("GET", path);
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (status, body),
            (404, json!({"error": "not_found"})),
            "{path}"
        );
        for method in methods.iter().filter(|m| **m != "GET") {
            let (status, head, body) = hub.ask(method, path);
            let (_, _, made_up) = hub.ask(method, "/api/made-up");
            assert_eq!((status, body), (405, made_up), "{method} {path}");
            assert!(head.to_lowercase().contains("allow: get\r\n"), "{head}");
        }
    }
}

#[test]
fn settings_page_has_no_removed_tab() {
    let hub = Hub::new("settings");

    let (status, _, page) = hub.ask("GET", "/settings");

    assert_eq!(status, 200);
    assert!(page.contains("id=\"tab-tools\""), "{page}");
    assert!(!page.to_lowercase().contains("host-control"), "{page}");
    assert!(!page.to_lowercase().contains("host control"), "{page}");
}

/// AC19: the whole list, with its descriptions, says nothing about a command for the machine.
#[test]
fn tool_list_has_no_removed_tool() {
    let list = dtech_aidlc_core::assistant_tools::tool_list();

    let text = list.to_string();

    assert_eq!(list.as_array().unwrap().len(), 9);
    for removed in ["host_command", "host_result_read", "shell command"] {
        assert!(!text.contains(removed), "{removed}: {text}");
    }
}
