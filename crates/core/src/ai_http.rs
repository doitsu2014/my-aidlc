//! Outbound HTTP for AI endpoints through the `curl` binary (no TLS stack in core). The URL,
//! headers and body go on curl's stdin as a config (`-K -`), so a key is never in argv or on
//! disk. Errors carry curl's own message, never a header value.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// A response: status and headers read, the body still streaming.
pub struct Upstream {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    body: Box<dyn BufRead + Send>,
    child: Option<Child>,
}

impl Upstream {
    pub fn body(&mut self) -> &mut dyn BufRead {
        &mut self.body
    }

    pub fn read_all(mut self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        self.body
            .read_to_end(&mut out)
            .map_err(|e| format!("cannot read the response: {e}"))?;
        Ok(out)
    }

    /// A response from fixed bytes (test seams).
    #[cfg(test)]
    pub(crate) fn fixed(status: u16, body: &[u8]) -> Upstream {
        Upstream {
            status,
            headers: Vec::new(),
            body: Box::new(std::io::Cursor::new(body.to_vec())),
            child: None,
        }
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn curl_bin() -> String {
    std::env::var("DTECH_AIDLC_CURL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "curl".into())
}

/// A curl config string value: quoted, with `\`, `"` and control characters escaped.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `-K -` config of one request.
fn config(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    max_secs: u64,
) -> String {
    let mut c = format!(
        "url = {}\nrequest = {}\nmax-time = \"{max_secs}\"\nheader = \"Expect:\"\n",
        quote(url),
        quote(method)
    );
    for (k, v) in headers {
        c.push_str(&format!("header = {}\n", quote(&format!("{k}: {v}"))));
    }
    if let Some(b) = body {
        // `data-raw`, not `data-binary`: a body starting with `@` is never read as a file name.
        c.push_str(&format!("data-raw = {}\n", quote(b)));
    }
    c
}

/// A response head: status and lower-cased headers.
type Head = (u16, Vec<(String, String)>);

/// Reads header blocks until the final (non-1xx) one, or `None` at EOF.
fn read_head(r: &mut dyn BufRead) -> std::io::Result<Option<Head>> {
    loop {
        let mut status = None;
        let mut headers = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            let l = line.trim_end_matches(['\r', '\n']);
            if l.is_empty() {
                if status.is_some() {
                    break;
                }
                continue;
            }
            match status {
                None => {
                    status = l
                        .strip_prefix("HTTP/")
                        .and_then(|rest| rest.split_whitespace().nth(1))
                        .and_then(|c| c.parse::<u16>().ok());
                    if status.is_none() {
                        return Ok(None);
                    }
                }
                Some(_) => {
                    if let Some((k, v)) = l.split_once(':') {
                        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
                    }
                }
            }
        }
        match status {
            Some(s) if (100..200).contains(&s) => continue,
            Some(s) => return Ok(Some((s, headers))),
            None => return Ok(None),
        }
    }
}

/// One request; returns once the response head is read.
pub fn send(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    max_secs: u64,
) -> Result<Upstream, String> {
    let body = body
        .map(std::str::from_utf8)
        .transpose()
        .map_err(|_| "the request body is not UTF-8".to_owned())?;
    let bin = curl_bin();
    let mut child = Command::new(&bin)
        .args(["-sS", "-N", "-i", "--suppress-connect-headers", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {bin}: {e}"))?;
    let cfg = config(method, url, headers, body, max_secs);
    if let Some(mut w) = child.stdin.take() {
        w.write_all(cfg.as_bytes())
            .map_err(|e| format!("{bin}: cannot write its config: {e}"))?;
    }
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    match read_head(&mut out) {
        Ok(Some((status, headers))) => Ok(Upstream {
            status,
            headers,
            body: Box::new(out),
            child: Some(child),
        }),
        other => {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            let _ = child.kill();
            let _ = child.wait();
            let first = err
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("no response");
            Err(match other {
                Err(e) => format!("curl: {e}"),
                _ => format!("curl: {first}"),
            })
        }
    }
}

/// GET and parse JSON; a non-JSON body becomes a string of its first 300 characters.
pub fn get_json(
    url: &str,
    headers: &[(String, String)],
    max_secs: u64,
) -> Result<(u16, Value), String> {
    let up = send("GET", url, headers, None, max_secs)?;
    let status = up.status;
    let bytes = up.read_all()?;
    let v = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        Value::String(String::from_utf8_lossy(&bytes).chars().take(300).collect())
    });
    Ok((status, v))
}

/// Which addresses a download may use, also after a redirect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Only {
    /// `https`, with up to 5 redirects: GitHub sends release files from another address.
    Https,
    /// `http` without redirects, for a test server on this machine.
    PlainLoopback,
}

/// Downloads `url` to the new file `to`: at most `max_bytes` and `max_secs`. The user's curl
/// settings are not read, so the request holds nothing but the address.
pub fn download(
    url: &str,
    only: Only,
    to: &Path,
    max_bytes: u64,
    max_secs: u64,
) -> Result<(), String> {
    download_with(&curl_bin(), url, only, to, max_bytes, max_secs)
}

fn download_with(
    bin: &str,
    url: &str,
    only: Only,
    to: &Path,
    max_bytes: u64,
    max_secs: u64,
) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    let rules = match only {
        Only::Https => [
            "--location",
            "--max-redirs",
            "5",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
        ],
        Only::PlainLoopback => [
            "--no-location",
            "--max-redirs",
            "0",
            "--proto",
            "=http",
            "--proto-redir",
            "=http",
        ],
    };
    let mut child = Command::new(bin)
        // `-q` works only as the first option.
        .args(["-q", "-sS", "--fail"])
        .args(rules)
        .args(["--connect-timeout", "30"])
        .args(["--max-time", &max_secs.to_string()])
        .args(["--url", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {bin}: {e}"))?;
    let copied = match child.stdout.take() {
        // One byte more than allowed tells a file that is too large from one that just fits.
        Some(out) => std::io::copy(&mut out.take(max_bytes + 1), &mut file),
        None => Ok(0),
    };
    let is_stored = matches!(copied, Ok(n) if n <= max_bytes);
    if !is_stored {
        let _ = child.kill();
    }
    let ended = child
        .wait_with_output()
        .map_err(|e| format!("{bin}: {e}"))?;
    match copied {
        Err(e) => Err(format!("cannot write {}: {e}", to.display())),
        Ok(n) if n > max_bytes => Err(format!("{url} is larger than {max_bytes} bytes")),
        Ok(_) if ended.status.success() => file
            .sync_all()
            .map_err(|e| format!("cannot write {}: {e}", to.display())),
        Ok(_) => Err(first_line(&ended.stderr)),
    }
}

/// What curl says about its end.
fn first_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or("curl ended without a reason").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_escapes_and_lists_headers() {
        let c = config(
            "POST",
            "https://x.test/v1",
            &[("Authorization".into(), "Bearer k\"1".into())],
            Some("{\"a\":\"b\\n\"}\n"),
            30,
        );
        assert_eq!(
            c,
            "url = \"https://x.test/v1\"\nrequest = \"POST\"\nmax-time = \"30\"\nheader = \"Expect:\"\n\
             header = \"Authorization: Bearer k\\\"1\"\ndata-raw = \"{\\\"a\\\":\\\"b\\\\n\\\"}\\n\"\n"
        );
    }

    #[test]
    fn head_skips_1xx_and_parses_status() {
        let raw = "HTTP/1.1 100 Continue\r\n\r\nHTTP/2 201\r\nContent-Type: application/json\r\nX-A: b:c\r\n\r\n{\"ok\":1}";
        let mut r = std::io::Cursor::new(raw.as_bytes().to_vec());
        let (s, h) = read_head(&mut r).unwrap().unwrap();
        assert_eq!(s, 201);
        assert_eq!(
            h,
            vec![
                ("content-type".into(), "application/json".into()),
                ("x-a".into(), "b:c".into())
            ]
        );
        let mut rest = String::new();
        r.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "{\"ok\":1}");
    }

    #[test]
    fn head_none_on_garbage_or_eof() {
        let mut r = std::io::Cursor::new(b"".to_vec());
        assert!(read_head(&mut r).unwrap().is_none());
        let mut r = std::io::Cursor::new(b"nope\r\n\r\n".to_vec());
        assert!(read_head(&mut r).unwrap().is_none());
    }

    #[cfg(unix)]
    mod downloads {
        use super::super::*;
        use crate::util;
        use std::io::BufRead;
        use std::path::PathBuf;

        fn folder(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("dtech-aidlc-download-{name}-{}", util::uniq()));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// A server with TLS and a certificate of its own, and one without TLS.
        const SERVERS: &str = r#"
import http.server, ssl, sys, threading
class Plain(http.server.BaseHTTPRequestHandler):
    # Python ends TLS without a closing message, so only the length says that an answer is whole.
    def answer(self, status, body, to=None):
        self.send_response(status)
        if to: self.send_header("Location", to)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        with open("plain-asked", "a") as f: f.write(self.path + "\n")
        self.answer(200, b"plain")
    def log_message(self, *a): pass
class Tls(Plain):
    def do_GET(self):
        to = {"/to-https": "https://127.0.0.1:%d/file" % tls.server_port,
              "/to-http": "http://127.0.0.1:%d/file" % plain.server_port}.get(self.path)
        if self.path == "/loop": to = "/loop"
        self.answer(302, b"", to) if to else self.answer(200, b"x" * 1000)
plain = http.server.HTTPServer(("127.0.0.1", 0), Plain)
tls = http.server.HTTPServer(("127.0.0.1", 0), Tls)
c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain("cert.pem", "key.pem")
tls.socket = c.wrap_socket(tls.socket, server_side=True)
threading.Thread(target=plain.serve_forever, daemon=True).start()
print(tls.server_port, plain.server_port, flush=True)
tls.serve_forever()
"#;

        struct Servers {
            dir: PathBuf,
            child: Child,
            tls: String,
            plain: String,
            curl: String,
        }

        impl Servers {
            fn start() -> Servers {
                let dir = folder("tls");
                let made = Command::new("openssl")
                    .args([
                        "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                    ])
                    .args(["-subj", "/CN=127.0.0.1"])
                    .args(["-addext", "subjectAltName=IP:127.0.0.1"])
                    .args(["-keyout", "key.pem", "-out", "cert.pem"])
                    .current_dir(&dir)
                    .stderr(Stdio::null())
                    .status()
                    .unwrap();
                assert!(made.success());
                let mut child = Command::new("python3")
                    .args(["-c", SERVERS])
                    .current_dir(&dir)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                let mut ports = String::new();
                BufReader::new(child.stdout.take().unwrap())
                    .read_line(&mut ports)
                    .unwrap();
                let (tls, plain) = ports.trim().split_once(' ').unwrap();
                let curl = dir.join("curl");
                let trusts = format!(
                    "#!/bin/sh\nexec curl \"$@\" --cacert '{}'\n",
                    dir.join("cert.pem").display()
                );
                util::write_script(&curl, &trusts);
                Servers {
                    tls: format!("https://127.0.0.1:{tls}"),
                    plain: format!("http://127.0.0.1:{plain}"),
                    curl: curl.display().to_string(),
                    child,
                    dir,
                }
            }

            fn get(&self, url: &str, only: Only, max_bytes: u64) -> Result<Vec<u8>, String> {
                let to = self.dir.join(format!("file-{}", util::uniq()));
                download_with(&self.curl, url, only, &to, max_bytes, 10)?;
                Ok(std::fs::read(to).unwrap())
            }

            fn plain_was_asked(&self) -> bool {
                self.dir.join("plain-asked").exists()
            }
        }

        impl Drop for Servers {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        #[test]
        fn redirects_stay_on_https() {
            let s = Servers::start();
            let get = |path: &str| s.get(&format!("{}{path}", s.tls), Only::Https, 1000);
            assert_eq!(get("/file").unwrap().len(), 1000);
            assert_eq!(get("/to-https").unwrap().len(), 1000);

            let refused = get("/to-http").unwrap_err();

            // Its exit code for a protocol that is not allowed; the words differ by version.
            assert!(refused.contains("curl: (1)"), "{refused}");
            assert!(get("/loop").unwrap_err().contains("redirects"));
            s.get(&format!("{}/file", s.plain), Only::Https, 1000)
                .unwrap_err();
            assert!(!s.plain_was_asked());
        }

        #[test]
        fn plain_download_follows_no_redirect() {
            let s = Servers::start();
            let plain = format!("{}/file", s.plain);
            assert_eq!(
                s.get(&plain, Only::PlainLoopback, 5).unwrap(),
                b"plain".to_vec()
            );
            s.get(&format!("{}/file", s.tls), Only::PlainLoopback, 1000)
                .unwrap_err();
        }

        #[test]
        fn download_over_the_limit_is_refused() {
            let s = Servers::start();
            let url = format!("{}/file", s.tls);
            assert!(s
                .get(&url, Only::Https, 999)
                .unwrap_err()
                .contains("larger"));
            assert_eq!(s.get(&url, Only::Https, 1000).unwrap().len(), 1000);
        }

        #[test]
        fn download_sends_only_the_address() {
            let dir = folder("options");
            let curl = dir.join("curl");
            let seen = dir.join("seen");
            util::write_script(
                &curl,
                &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", seen.display()),
            );
            let url = "https://github.com/a/b";
            let to = dir.join("file");
            download_with(&curl.display().to_string(), url, Only::Https, &to, 9, 600).unwrap();
            assert_eq!(
                std::fs::read_to_string(seen)
                    .unwrap()
                    .lines()
                    .collect::<Vec<_>>(),
                [
                    "-q",
                    "-sS",
                    "--fail",
                    "--location",
                    "--max-redirs",
                    "5",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--connect-timeout",
                    "30",
                    "--max-time",
                    "600",
                    "--url",
                    url,
                ]
            );
        }

        #[test]
        fn download_never_writes_to_a_file_that_is_there() {
            let dir = folder("there");
            let to = dir.join("file");
            std::fs::write(&to, "old").unwrap();
            download("https://127.0.0.1:1/", Only::Https, &to, 9, 5).unwrap_err();
            assert_eq!(std::fs::read_to_string(to).unwrap(), "old");
        }
    }
}
