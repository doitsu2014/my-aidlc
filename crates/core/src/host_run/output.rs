//! What a command printed: the start and the end of it, without the secrets the hub knows. The
//! memory it takes does not grow with the output.

use crate::util;
use std::collections::VecDeque;

const START: usize = 64 * 1024;
const END: usize = 192 * 1024;
/// More output than this ends the command.
pub const LIMIT: u64 = 64 * 1024 * 1024;
/// While the command runs, this many last bytes are not shown: a secret may still be incomplete.
/// It is the most a stored secret can have (`keychain::valid_secret`).
const HELD_BACK: usize = 512;
/// How far from a cut a line end is looked for.
const LINE: usize = 4096;

/// The output of one command.
pub struct Output {
    secrets: Vec<String>,
    start: Vec<u8>,
    end: VecDeque<u8>,
    total: u64,
}

impl Output {
    pub fn new(secrets: Vec<String>) -> Output {
        Output {
            secrets: secrets.into_iter().filter(|s| !s.is_empty()).collect(),
            start: Vec::new(),
            end: VecDeque::new(),
            total: 0,
        }
    }

    /// Adds what the command printed. Returns whether it is still within the limit.
    pub fn push(&mut self, bytes: &[u8]) -> bool {
        self.total += bytes.len() as u64;
        let (first, rest) = bytes.split_at(bytes.len().min(START - self.start.len()));
        self.start.extend_from_slice(first);
        self.end.extend(&rest[rest.len().saturating_sub(END)..]);
        let too_many = self.end.len().saturating_sub(END);
        self.end.drain(..too_many);
        self.total <= LIMIT
    }

    /// The masked text of the finished command, and how many bytes of the output are not in it.
    pub fn finished(&self) -> (String, u64) {
        self.text(0)
    }

    /// The masked text while the command still runs.
    pub fn so_far(&self) -> (String, u64) {
        self.text(HELD_BACK)
    }

    fn text(&self, held_back: usize) -> (String, u64) {
        let end: Vec<u8> = self.end.iter().copied().collect();
        let kept = (self.start.len() + end.len()) as u64;
        if kept == self.total {
            let all = [self.start.as_slice(), &end].concat();
            return (self.masked(self.without_last(&all, held_back)), 0);
        }
        // The middle is gone, so each part ends at a line end: a secret has none, and half a
        // secret at the cut would not be found.
        let start = up_to_a_line_end(&self.start);
        let end = after_a_line_end(&end);
        let cut = self.total - (start.len() + end.len()) as u64;
        let text = format!(
            "{}\n[{cut} bytes are left out here]\n{}",
            self.masked(start),
            self.masked(self.without_last(end, held_back)),
        );
        (text, cut)
    }

    /// `bytes` without the last `held_back`, and without a secret that this would cut in two.
    fn without_last<'a>(&self, bytes: &'a [u8], held_back: usize) -> &'a [u8] {
        let mut to = bytes.len().saturating_sub(held_back);
        if held_back == 0 {
            return bytes;
        }
        while let Some(at) = self
            .secrets
            .iter()
            .find_map(|s| across(bytes, s.as_bytes(), to))
        {
            to = at;
        }
        &bytes[..to]
    }

    fn masked(&self, bytes: &[u8]) -> String {
        util::mask_secrets(&String::from_utf8_lossy(bytes), &self.secrets)
    }
}

/// Where `secret` starts, if it starts before `to` and ends after it.
fn across(bytes: &[u8], secret: &[u8], to: usize) -> Option<usize> {
    let from = to.saturating_sub(secret.len() - 1);
    (from..to).find(|at| bytes[*at..].starts_with(secret))
}

fn up_to_a_line_end(bytes: &[u8]) -> &[u8] {
    let near = bytes.len().saturating_sub(LINE);
    match bytes[near..].iter().rposition(|b| *b == b'\n') {
        Some(at) => &bytes[..near + at],
        None => &bytes[..bytes.len().saturating_sub(HELD_BACK)],
    }
}

fn after_a_line_end(bytes: &[u8]) -> &[u8] {
    let near = &bytes[..bytes.len().min(LINE)];
    match near.iter().position(|b| *b == b'\n') {
        Some(at) => &bytes[at + 1..],
        None => &bytes[bytes.len().min(HELD_BACK)..],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn output() -> Output {
        Output::new(vec![SECRET.into(), String::new()])
    }

    /// Any eight characters of the secret that are not in its mask.
    fn leaks(text: &str) -> bool {
        (0..=SECRET.len() - 12).any(|i| text.contains(&SECRET[i..i + 8]))
    }

    #[test]
    fn output_masks_a_secret_split_over_two_writes() {
        for at in 0..=SECRET.len() {
            let mut o = output();
            assert!(o.push(format!("a {}", &SECRET[..at]).as_bytes()));
            assert!(!leaks(&o.so_far().0), "{at}");
            o.push(format!("{} b\n", &SECRET[at..]).as_bytes());
            assert_eq!(o.finished(), ("a …cdef b\n".into(), 0), "{at}");
        }
    }

    /// The edge of what is held back moves over a secret byte by byte.
    #[test]
    fn output_never_shows_a_part_at_the_edge_of_what_is_held_back() {
        for after in HELD_BACK - 40..HELD_BACK + 40 {
            let mut o = output();
            let before = "start ".repeat(40);
            o.push(format!("{before}{SECRET}{}", "x".repeat(after)).as_bytes());
            let (text, _) = o.so_far();
            assert!(!leaks(&text), "{after}: {text}");
            assert!(text.starts_with(&before[..200]), "{after}");
        }
    }

    /// A secret on the cut between the kept start and the left out middle, with and without lines.
    #[test]
    fn output_never_shows_a_part_at_a_cut() {
        for line in ["", "\n"] {
            for shift in 0..40 {
                let mut o = output();
                o.push(format!("{}{line}", "x".repeat(START - 20 - shift)).as_bytes());
                o.push(SECRET.as_bytes());
                o.push("y".repeat(END).as_bytes());
                // Its end is now `shift` bytes away from the start of the kept end.
                o.push(SECRET.as_bytes());
                o.push(format!("{line}{}", "z".repeat(END - 1 - shift)).as_bytes());
                for (text, cut) in [o.finished(), o.so_far()] {
                    assert!(cut > 0);
                    assert!(!leaks(&text), "{line:?} {shift}");
                }
            }
        }
    }

    #[test]
    fn output_keeps_start_and_end_and_says_what_is_left_out() {
        let mut o = output();
        let line = |n: usize| format!("line {n:06}\n");
        let mut total = 0;
        for n in 0..100_000 {
            total += line(n).len();
            o.push(line(n).as_bytes());
        }

        let (text, cut) = o.finished();

        assert!(text.starts_with("line 000000\nline 000001\n"));
        assert!(text.ends_with("line 099998\nline 099999\n"));
        let note = format!("\n[{cut} bytes are left out here]\n");
        let (start, end) = text.split_once(&note).unwrap();
        assert_eq!(start.len() + end.len() + cut as usize, total);
        for part in [start, end] {
            assert!(part.lines().all(|l| l.len() == 11), "whole lines");
        }
        assert!(start.len() <= START && start.len() > START - LINE);
        assert!(end.len() <= END && end.len() > END - LINE);
    }

    #[test]
    fn output_memory_is_bounded_up_to_the_limit() {
        let mut o = output();
        let block = [b'y'; 64 * 1024];
        for _ in 0..1024 {
            assert!(o.push(&block));
        }
        assert!(!o.push(b"y"), "one byte more than the limit");
        assert!(o.start.capacity() + o.end.capacity() < 1024 * 1024);
    }

    #[test]
    fn output_that_is_not_text_is_shown_as_far_as_it_is() {
        let mut o = output();
        o.push(b"a \xff\xfe b");
        assert_eq!(o.finished().0, "a \u{fffd}\u{fffd} b");
    }
}
