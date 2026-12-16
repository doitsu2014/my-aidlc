//! `dtech-aidlc monitor`: a read-only telemetry dashboard on 127.0.0.1, guarded by a random
//! token printed on stderr.

pub mod http;

use std::net::TcpListener;
use std::path::Path;

pub fn parse_port(value: &str) -> Result<u16, String> {
    match value.parse::<u16>() {
        Ok(n) if n != 0 && value.bytes().all(|b| b.is_ascii_digit()) => Ok(n),
        _ => Err("--port needs a whole number from 1 to 65535".into()),
    }
}

/// Serves until the process is stopped.
pub fn run(root: &Path, port: Option<&str>) -> Result<u8, String> {
    let fixed = port.map(parse_port).transpose()?;
    let mut bytes = [0u8; 16];
    dtech_aidlc_core::util::os_random(&mut bytes).map_err(|_| "cannot create a monitor token".to_owned())?;
    let token = dtech_aidlc_core::util::hex(&bytes);
    let listener = TcpListener::bind(("127.0.0.1", fixed.unwrap_or(0))).map_err(|_| match fixed {
        Some(n) => format!("cannot bind 127.0.0.1:{n} (port in use or not permitted)"),
        None => "cannot bind a loopback port".to_owned(),
    })?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    eprintln!("monitor: http://127.0.0.1:{port}/#token={token}  (Ctrl+C to stop)");
    http::serve(listener, root.to_path_buf(), token)
}
