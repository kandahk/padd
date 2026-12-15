//! Keeps the last stretch of what the shell printed, so `/fix` can show the
//! model what went wrong. Nothing here leaves the machine unless the user
//! types `/fix`.

const CAP: usize = 32 * 1024;
/// The most output `/fix` sends, counted from the end.
const MAX_CHARS: usize = 4000;
const MAX_LINES: usize = 60;

#[derive(Default)]
pub struct Tail {
    buf: Vec<u8>,
    /// Bytes ever pushed, so a mark taken earlier still finds its place.
    total: u64,
}

impl Tail {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        self.total += bytes.len() as u64;
        if self.buf.len() > CAP {
            let cut = self.buf.len() - CAP;
            self.buf.drain(..cut);
        }
    }

    /// A position to read from later with `since`.
    #[cfg(test)]
    pub fn mark(&self) -> u64 {
        self.total
    }

    /// A mark at the start of the line on screen now, so reading from it
    /// includes the prompt and the command typed on it.
    pub fn line_start(&self) -> u64 {
        let back = self
            .buf
            .iter()
            .rev()
            .position(|&b| b == b'\n')
            .unwrap_or(self.buf.len());
        self.total - back as u64
    }

    /// What the shell printed after `mark`, as plain text, trimmed to the
    /// last few dozen lines.
    pub fn since(&self, mark: u64) -> String {
        let wanted = (self.total.saturating_sub(mark) as usize).min(self.buf.len());
        let raw = &self.buf[self.buf.len() - wanted..];
        let text = plain(&String::from_utf8_lossy(raw));
        let lines: Vec<&str> = text.lines().collect();
        let start = lines.len().saturating_sub(MAX_LINES);
        let mut out = lines[start..].join("\n");
        if out.chars().count() > MAX_CHARS {
            let skip = out.chars().count() - MAX_CHARS;
            out = out.chars().skip(skip).collect();
        }
        out.trim().to_string()
    }
}

/// Removes colours, cursor moves and other terminal codes, and applies
/// backspaces and carriage returns the way a terminal would show them.
pub fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: parameters, then one final byte from @ to ~.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC, DCS and friends: up to BEL or ESC \.
                Some(']' | 'P' | '_' | '^') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // Two-byte sequences such as ESC ( B.
                Some('(' | ')' | '#') => {
                    chars.next();
                }
                _ => {}
            },
            '\r' => {
                // A carriage return before new text redraws the line; one
                // before a newline is just the end of the line.
                if chars.peek() != Some(&'\n') {
                    line.clear();
                }
            }
            '\x08' => {
                line.pop();
            }
            '\n' => {
                out.push_str(line.trim_end());
                out.push('\n');
                line.clear();
            }
            c if c.is_control() && c != '\t' => {}
            c => line.push(c),
        }
    }
    out.push_str(line.trim_end());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_terminal_codes() {
        assert_eq!(
            plain("\x1b[31merror\x1b[0m: no\r\n\x1b]0;title\x07ok"),
            "error: no\nok"
        );
        assert_eq!(plain("50%\r100%\n"), "100%\n");
        assert_eq!(plain("ab\x08c"), "ac");
    }

    #[test]
    fn reads_since_a_mark() {
        let mut t = Tail::default();
        t.push(b"old output\r\n");
        let m = t.mark();
        t.push(b"$ cat nope\r\ncat: nope: No such file or directory\r\n");
        assert_eq!(
            t.since(m),
            "$ cat nope\ncat: nope: No such file or directory"
        );
        assert_eq!(t.since(t.mark()), "");
        t.push(b"$ ls");
        assert_eq!(t.since(t.line_start()), "$ ls");
    }

    #[test]
    fn keeps_only_recent_output() {
        let mut t = Tail::default();
        for i in 0..5000 {
            t.push(format!("line {i}\n").as_bytes());
        }
        let s = t.since(0);
        assert!(s.ends_with("line 4999"));
        assert!(s.lines().count() <= MAX_LINES);
    }
}
