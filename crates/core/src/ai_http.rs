//! Outbound HTTP for AI endpoints through the `curl` binary (no TLS stack in core). The URL,
//! headers and body go on curl's stdin as a config (`-K -`), so a key is never in argv or on
//! disk. Errors carry curl's own message, never a header value.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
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
}
