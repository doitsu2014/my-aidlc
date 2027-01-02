//! Small shared helpers: time, ids, who acted and from where, OS randomness.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC).
pub fn iso(ms: i64) -> String {
    let (secs, milli) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let (days, sod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{milli:03}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

pub fn now_iso() -> String {
    iso(now_ms())
}

/// The time that [`iso`] writes.
pub fn ms_of_iso(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, between: &[char]| -> Option<Vec<i64>> {
        text.split(between).map(|n| n.parse().ok()).collect()
    };
    let (date, time) = (numbers(date, &['-'])?, numbers(time, &[':', '.'])?);
    let (&[y, m, d], &[hour, minute, second, milli]) = (&date[..], &time[..]) else {
        return None;
    };
    if !(1..=12).contains(&m) {
        return None;
    }
    // The number of days since 1970, with years that start in March.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days =
        365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + d
            - 1
            - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + milli)
}

/// `<pid>-<ms>-<n>`, unique per call: test temp folders key rows in the shared test database
/// (`target/test-home`), which outlives the run, so a reused pid must not see old rows.
#[cfg(test)]
pub(crate) fn uniq() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    format!("{}-{}-{n}", std::process::id(), now_ms())
}

/// Writes an executable script for a test. Another process writes it: a child that a parallel test
/// starts meanwhile would inherit an open file of this one, and Linux does not run a file that is
/// open for writing ("Text file busy").
#[cfg(all(test, unix))]
pub(crate) fn write_script(path: &std::path::Path, text: &str) {
    let written = std::process::Command::new("sh")
        .args(["-c", r#"printf %s "$1" > "$0" && chmod 755 "$0""#])
        .args([path.as_os_str(), text.as_ref()])
        .status()
        .unwrap();
    assert!(written.success(), "{}", path.display());
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Latin letters with diacritics (Vietnamese first) folded to ASCII.
fn fold(c: char) -> Option<char> {
    const GROUPS: [(&str, char); 6] = [
        ("àáạảãâầấậẩẫăằắặẳẵäå", 'a'),
        ("èéẹẻẽêềếệểễë", 'e'),
        ("ìíịỉĩïî", 'i'),
        ("òóọỏõôồốộổỗơờớợởỡöø", 'o'),
        ("ùúụủũưừứựửữüû", 'u'),
        ("ỳýỵỷỹÿ", 'y'),
    ];
    let lc = c.to_lowercase().next()?;
    if lc == 'đ' {
        return Some('d');
    }
    GROUPS
        .iter()
        .find(|(set, _)| set.contains(lc))
        .map(|(_, base)| *base)
}

/// Intent id from a title: lowercase ASCII words joined by `-`, at most 40 bytes.
pub fn slug(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars() {
        let c = if c.is_ascii() {
            Some(c.to_ascii_lowercase())
        } else {
            fold(c)
        };
        match c {
            Some(c) if c.is_ascii_alphanumeric() => s.push(c),
            _ if !s.is_empty() && !s.ends_with('-') => s.push('-'),
            _ => {}
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_end_matches('-');
    if s.is_empty() {
        "intent".into()
    } else {
        s.into()
    }
}

/// Ids that may become a directory name: `[a-z0-9-]`, 1..=64, no leading `-`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Who acts: `DTECH_AIDLC_ACTOR`, else the OS user.
pub fn who() -> String {
    ["DTECH_AIDLC_ACTOR", "USER", "USERNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "unknown".into())
}

/// Where a command ran: inside a Claude Code session (`CLAUDECODE` set) or a plain terminal.
pub fn origin() -> &'static str {
    match std::env::var_os("CLAUDECODE") {
        Some(v) if !v.is_empty() => "claude-session",
        _ => "terminal",
    }
}

/// Path Git for Windows accepts. `canonicalize` yields `\\?\C:\…`, which `git clone` rejects
/// as a work-tree dest (`Invalid argument`).
pub fn git_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s.as_ref()))
}

/// `file://` URL for a local directory. Windows needs `file:///C:/…`, not `file://\\?\C:\…`.
pub fn file_url(path: &Path) -> String {
    let s = git_path(path).to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// Path relative to `root`, with `/` separators, for messages and briefs.
pub fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Write via a temp file and rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Fills `buf` from the OS random source. No fallback generator (fail closed).
#[cfg(unix)]
pub fn os_random(buf: &mut [u8]) -> io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(buf)
}

#[cfg(windows)]
pub fn os_random(buf: &mut [u8]) -> io::Result<()> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 0x2;
    let len = u32::try_from(buf.len()).map_err(|_| io::Error::other("buffer too large"))?;
    // SAFETY: `buf` is valid for `len` writable bytes; a null algorithm handle is allowed
    // with BCRYPT_USE_SYSTEM_PREFERRED_RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        Err(io::Error::other("BCryptGenRandom failed"))
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
pub fn os_random(_buf: &mut [u8]) -> io::Result<()> {
    Err(io::Error::other("no OS random source"))
}

/// Stable content fingerprint used to bind review evidence to the exact artifact bytes.
/// This is a revision identifier, not a cryptographic integrity or identity guarantee.
pub fn fingerprint(bytes: &[u8]) -> String {
    let mut f = Fingerprint::default();
    f.update(bytes);
    f.finish()
}

/// [`fingerprint`] of content that comes in pieces, so that a large file need not be in memory.
pub(crate) struct Fingerprint {
    hash: u64,
    len: u64,
}

impl Default for Fingerprint {
    fn default() -> Self {
        Fingerprint {
            hash: 0xcbf29ce484222325,
            len: 0,
        }
    }
}

impl Fingerprint {
    pub fn update(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.hash ^= u64::from(*byte);
            self.hash = self.hash.wrapping_mul(0x100000001b3);
        }
        self.len += bytes.len() as u64;
    }

    /// Adds `bytes` with their length first, so that `ab`, `c` and `a`, `bc` differ.
    pub fn part(&mut self, bytes: &[u8]) {
        self.update(&(bytes.len() as u64).to_le_bytes());
        self.update(bytes);
    }

    pub fn finish(&self) -> String {
        format!("fnv1a64:{:016x}:{}", self.hash, self.len)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let byte = |i: usize| u32::from(group.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            if i > group.len() {
                out.push('=');
            } else {
                out.push(char::from(DIGITS[(bits >> (18 - 6 * i)) as usize & 63]));
            }
        }
    }
    out
}

/// SIGTERM and SIGKILL (the same numbers on Linux and macOS).
#[cfg(unix)]
pub const SIGTERM: i32 = 15;
#[cfg(unix)]
pub const SIGKILL: i32 = 9;

/// Sends `sig` to process group `pgid` with kill(2); true when it was delivered. The `kill`
/// command is not used: procps-ng 4's `kill -s TERM -<pgid>` (Debian bookworm, the Docker
/// image) answers 0 and signals nothing, and util-linux refuses `kill -TERM -- -<pgid>`.
#[cfg(unix)]
pub fn signal_group(pgid: u32, sig: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    match i32::try_from(pgid) {
        // 0 and 1 would signal our own group or every process.
        Ok(p) if p > 1 => unsafe { kill(-p, sig) == 0 },
        _ => false,
    }
}

/// A random RFC 4122 version 4 UUID (`8-4-4-4-12` lowercase hex), as `claude --session-id` takes.
pub fn uuid_v4() -> io::Result<String> {
    let mut b = [0u8; 16];
    os_random(&mut b)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// Replaces each non-empty secret in `text`: `…` + last 4 chars when the secret has at least
/// 12 chars, else `****`. Longest secret first, so a secret that contains another is masked whole.
pub fn mask_secrets(text: &str, secrets: &[String]) -> String {
    let mut s: Vec<&String> = secrets.iter().filter(|s| !s.is_empty()).collect();
    s.sort_by_key(|s| std::cmp::Reverse(s.len()));
    s.into_iter().fold(text.to_owned(), |acc, x| {
        let n = x.chars().count();
        let m = if n >= 12 {
            format!("…{}", x.chars().skip(n - 4).collect::<String>())
        } else {
            "****".to_owned()
        };
        acc.replace(x.as_str(), &m)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
    }

    #[test]
    fn mask_secrets_policy() {
        assert_eq!(mask_secrets("a-b", &["".into()]), "a-b");
        assert_eq!(mask_secrets("x short1 y", &["short1".into()]), "x **** y");
        let (inner, outer) = (
            "abcdefghijkl0001".to_owned(),
            "abcdefghijkl0001XYZW".to_owned(),
        );
        let out = mask_secrets(&format!("{inner} {outer}"), &[inner.clone(), outer.clone()]);
        assert_eq!(out, "…0001 …XYZW");
        assert!(!out.contains("abcdefgh"));
    }

    #[test]
    fn iso_formats_known_instants() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_123), "2000-02-29T00:00:00.123Z");
    }

    #[test]
    fn slug_folds_vietnamese_and_caps_length() {
        assert_eq!(
            slug("Thêm phân trang cho API khách hàng"),
            "them-phan-trang-cho-api-khach-hang"
        );
        assert_eq!(slug("Đổi tên  --  ổn định!"), "doi-ten-on-dinh");
        assert_eq!(slug("!!!"), "intent");
        assert!(slug(&"a".repeat(100)).len() <= 40);
    }

    #[test]
    fn git_path_strips_verbatim_prefix() {
        let p = PathBuf::from(r"\\?\C:\Users\runner\tmp\hub");
        assert_eq!(git_path(&p), PathBuf::from(r"C:\Users\runner\tmp\hub"));
        let unix = PathBuf::from("/tmp/hub");
        assert_eq!(git_path(&unix), unix);
    }

    #[test]
    fn file_url_is_git_clone_safe() {
        assert_eq!(file_url(Path::new("/tmp/hub")), "file:///tmp/hub");
        assert_eq!(
            file_url(Path::new(r"\\?\C:\Users\runner\tmp\hub")),
            "file:///C:/Users/runner/tmp/hub"
        );
        assert_eq!(file_url(Path::new(r"C:\tmp\hub")), "file:///C:/tmp/hub");
    }

    #[test]
    fn valid_id_rejects_paths() {
        assert!(valid_id("add-port-2"));
        for bad in ["", "../x", "a/b", "-a", "A", "a b", &"a".repeat(65)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn fingerprint_in_pieces_is_the_same_text() {
        let mut f = Fingerprint::default();
        for piece in [&b"one "[..], b"", b"two"] {
            f.update(piece);
        }
        assert_eq!(f.finish(), fingerprint(b"one two"));
        assert_eq!(fingerprint(b""), "fnv1a64:cbf29ce484222325:0");
        let parts = |parts: [&[u8]; 2]| {
            let mut f = Fingerprint::default();
            parts.iter().for_each(|p| f.part(p));
            f.finish()
        };
        assert_ne!(parts([b"ab", b"c"]), parts([b"a", b"bc"]));
    }
}
