//! Decides what each keystroke does: most go straight to the shell, but at
//! the start of a line:
//! - `#` starts a plain-English request that padd edits and sends to the AI.
//! - `/` may be a padd command such as `/provider`. padd holds those keys only
//!   while they could still spell one of its commands, so `/usr/bin/...` and
//!   other paths reach the shell as usual.

pub const COMMANDS: &[(&str, &str)] = &[
    ("/fix", "ask the AI to fix the last command that went wrong"),
    ("/new", "start fresh: # forgets earlier requests"),
    (
        "/autocomplete",
        "turn AI autocomplete on or off (sends what you type to your provider)",
    ),
    (
        "/web",
        "let # search the web when it needs current facts (on or off)",
    ),
    ("/provider", "switch AI provider, model or key"),
    ("/help", "list padd commands"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Bytes to send to the shell.
    Forward(Vec<u8>),
    /// Bytes to draw on our own screen (echo of held keys, or erasing them).
    Echo(Vec<u8>),
    /// A complete padd command to run.
    Run(&'static str),
    /// A plain-English request typed after `#`.
    Ask(String),
    /// A line the user typed into the shell and pressed Enter on.
    Submitted(String),
    /// Enter reached the shell on a line that wasn't empty. Holds the line
    /// when padd could follow it (not after arrows or Tab).
    Entered(Option<String>),
}

pub struct Router {
    at_line_start: bool,
    held: Option<String>,
    /// Text typed after `#`, while padd owns the line.
    hash: Option<Vec<u8>>,
    /// Where we are inside an escape sequence.
    esc: Esc,
    /// What the user has typed on the current shell line, as far as we can
    /// tell. None once something we can't follow (Tab, arrows) happened.
    typed: Option<Vec<u8>>,
    /// An escape sequence that arrived on a fresh line, held back until we
    /// know whether it starts a paste.
    esc_buf: Vec<u8>,
    /// A bracketed-paste start marker is held: if the paste begins with `#`
    /// it becomes a request, otherwise the marker goes on to the shell.
    paste_pending: bool,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            at_line_start: true,
            held: None,
            hash: None,
            esc: Esc::None,
            typed: Some(Vec::new()),
            esc_buf: Vec::new(),
            paste_pending: false,
        }
    }
}

/// Escape sequences on the input side are either keys (arrows, Home,
/// paste markers) or the terminal answering a question the shell asked
/// (cursor position, colours, focus). Answers must not count as typing,
/// or padd would think the user had already started the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Esc {
    None,
    Start,
    Csi,
    Ss3,
    /// OSC / DCS / APC / PM string, ended by BEL or ESC \.
    Str,
    StrEnd,
}

#[derive(Debug, PartialEq, Eq)]
enum EscStep {
    NotEscape,
    Inside,
    EndKey,
    EndReply,
}

impl Esc {
    fn step(&mut self, b: u8) -> EscStep {
        use EscStep::*;
        let (next, result) = match (*self, b) {
            (Esc::None, 0x1b) => (Esc::Start, Inside),
            (Esc::None, _) => (Esc::None, NotEscape),
            (Esc::Start, b'[') => (Esc::Csi, Inside),
            (Esc::Start, b'O') => (Esc::Ss3, Inside),
            (Esc::Start, b']' | b'P' | b'_' | b'^') => (Esc::Str, Inside),
            (Esc::Start, _) => (Esc::None, EndKey), // Alt+key
            (Esc::Csi, 0x40..=0x7e) => {
                // R: cursor position, c: device attributes, n: status,
                // I/O: focus in/out, t: window report, y: mode report.
                let reply = matches!(b, b'R' | b'c' | b'n' | b'I' | b'O' | b't' | b'y');
                (Esc::None, if reply { EndReply } else { EndKey })
            }
            (Esc::Csi, _) => (Esc::Csi, Inside),
            (Esc::Ss3, _) => (Esc::None, EndKey),
            (Esc::Str, 0x07) => (Esc::None, EndReply),
            (Esc::Str, 0x1b) => (Esc::StrEnd, Inside),
            (Esc::Str, _) => (Esc::Str, Inside),
            (Esc::StrEnd, _) => (Esc::None, EndReply),
        };
        *self = next;
        result
    }
}

/// Bracketed paste markers, sent around pasted text when the shell asks.
const PASTE_START: &[u8] = b"\x1b[200~";

/// Save the cursor before drawing a `#` line, so we can wipe it, wrapped or not.
const SAVE: &[u8] = b"\x1b7";
const RESTORE_CLEAR: &[u8] = b"\x1b8\x1b[J";

fn erase(n: usize) -> Vec<u8> {
    b"\x08 \x08".repeat(n)
}

impl Router {
    /// Handles one byte. `passthrough` is true while a full-screen program
    /// (vim, less, ...) is running, where `/` must always reach it.
    pub fn feed(&mut self, b: u8, passthrough: bool, out: &mut Vec<Action>) {
        if self.hash.is_some() {
            self.feed_hash(b, out);
            return;
        }
        let Some(held) = self.held.as_mut() else {
            if self.paste_pending {
                self.paste_pending = false;
                if b == b'#' {
                    // A pasted "# ..." request: the paste never reaches the shell.
                    self.start_hash(out);
                    return;
                }
                out.push(Action::Forward(PASTE_START.to_vec()));
                self.at_line_start = false;
                self.typed = None;
            }
            let buffering = !self.esc_buf.is_empty()
                || (b == 0x1b && self.esc == Esc::None && self.at_line_start && !passthrough);
            match self.esc.step(b) {
                EscStep::NotEscape => {}
                EscStep::Inside => {
                    if buffering {
                        self.esc_buf.push(b);
                    } else {
                        out.push(Action::Forward(vec![b]));
                    }
                    return;
                }
                EscStep::EndReply => {
                    let mut seq = std::mem::take(&mut self.esc_buf);
                    seq.push(b);
                    out.push(Action::Forward(seq));
                    return;
                }
                EscStep::EndKey => {
                    let mut seq = std::mem::take(&mut self.esc_buf);
                    seq.push(b);
                    if buffering && seq == PASTE_START {
                        self.paste_pending = true;
                        return;
                    }
                    self.at_line_start = false;
                    self.typed = None;
                    out.push(Action::Forward(seq));
                    return;
                }
            }
            if b == b'#' && self.at_line_start && !passthrough {
                self.start_hash(out);
            } else if b == b'/' && self.at_line_start && !passthrough {
                self.held = Some("/".into());
                out.push(Action::Echo(b"/".to_vec()));
            } else {
                // Enter, Ctrl-C and Ctrl-U all leave the shell on a fresh line.
                self.at_line_start = matches!(b, b'\r' | b'\n' | 0x03 | 0x15);
                self.track(b, passthrough, out);
                out.push(Action::Forward(vec![b]));
            }
            return;
        };

        match b {
            b'\r' | b'\n' => {
                let typed = self.held.take().unwrap();
                out.push(Action::Echo(erase(typed.len())));
                self.at_line_start = true;
                self.typed = Some(Vec::new());
                match COMMANDS.iter().find(|(c, _)| *c == typed) {
                    Some((c, _)) => out.push(Action::Run(c)),
                    None => {
                        let mut bytes = typed.into_bytes();
                        bytes.push(b);
                        out.push(Action::Forward(bytes));
                    }
                }
            }
            0x7f | 0x08 => {
                if held.len() > 1 {
                    held.pop();
                    out.push(Action::Echo(erase(1)));
                } else {
                    self.held = None;
                    out.push(Action::Echo(erase(1)));
                }
            }
            0x03 => {
                let n = held.len();
                self.held = None;
                out.push(Action::Echo(erase(n)));
                out.push(Action::Forward(vec![0x03]));
                self.at_line_start = true;
            }
            _ => {
                let mut candidate = held.clone();
                candidate.push(b as char);
                let still_command =
                    b.is_ascii_graphic() && COMMANDS.iter().any(|(c, _)| c.starts_with(&candidate));
                if still_command {
                    *held = candidate;
                    out.push(Action::Echo(vec![b]));
                } else {
                    // Not ours after all: hand everything to the shell.
                    let held = self.held.take().unwrap();
                    self.at_line_start = false;
                    out.push(Action::Echo(erase(held.len())));
                    if b == 0x1b {
                        self.esc = Esc::Start;
                    }
                    // Held text is always ASCII, so its bytes are exact.
                    let mut bytes = held.as_bytes().to_vec();
                    bytes.push(b);
                    self.typed = (b >= 0x20 && b != 0x7f).then(|| bytes.clone());
                    out.push(Action::Forward(bytes));
                }
            }
        }
    }
}

impl Router {
    fn start_hash(&mut self, out: &mut Vec<Action>) {
        self.hash = Some(Vec::new());
        let mut e = SAVE.to_vec();
        e.extend_from_slice(b"\x1b[36m#");
        out.push(Action::Echo(e));
    }

    /// Call after each read: sends on anything held back that turned out to
    /// be incomplete (a lone Escape key, a paste marker with nothing after).
    pub fn flush(&mut self, out: &mut Vec<Action>) {
        if !self.esc_buf.is_empty() {
            out.push(Action::Forward(std::mem::take(&mut self.esc_buf)));
        }
        if self.paste_pending {
            self.paste_pending = false;
            self.at_line_start = false;
            out.push(Action::Forward(PASTE_START.to_vec()));
        }
    }

    /// Keeps `typed` in step with a byte going to the shell.
    fn track(&mut self, b: u8, passthrough: bool, out: &mut Vec<Action>) {
        match b {
            b'\r' | b'\n' => {
                let typed = self.typed.take();
                if !passthrough && typed.as_ref().is_none_or(|t| !t.is_empty()) {
                    let line = typed.map(|t| String::from_utf8_lossy(&t).into_owned());
                    out.push(Action::Entered(line.clone()));
                    if let Some(l) = line {
                        out.push(Action::Submitted(l));
                    }
                }
                self.typed = Some(Vec::new());
            }
            0x03 | 0x15 => self.typed = Some(Vec::new()),
            _ if passthrough => self.typed = None,
            0x7f | 0x08 => {
                if let Some(t) = self.typed.as_mut() {
                    while let Some(last) = t.pop() {
                        if last & 0xC0 != 0x80 {
                            break;
                        }
                    }
                    // Deleted back to an empty line: `#` works again.
                    self.at_line_start = t.is_empty();
                }
            }
            0x17 => {
                // Ctrl-W deletes the previous word.
                if let Some(t) = self.typed.as_mut() {
                    while t.last() == Some(&b' ') {
                        t.pop();
                    }
                    while t.last().is_some_and(|c| *c != b' ') {
                        t.pop();
                    }
                    self.at_line_start = t.is_empty();
                }
            }
            b if b >= 0x20 => {
                if let Some(t) = self.typed.as_mut() {
                    t.push(b);
                }
            }
            _ => self.typed = None, // Tab, Ctrl-R, ...: the shell changed the line.
        }
    }

    /// The current shell line, if padd is sure what it is.
    pub fn typed(&self) -> Option<String> {
        if self.hash.is_some() || self.held.is_some() || self.esc != Esc::None {
            return None;
        }
        let t = self.typed.as_ref()?;
        std::str::from_utf8(t).ok().map(String::from)
    }

    /// Records that a suggestion was accepted and sent to the shell.
    pub fn accept(&mut self, suffix: &str) {
        if let Some(t) = self.typed.as_mut() {
            t.extend_from_slice(suffix.as_bytes());
            self.at_line_start = false;
        }
    }

    fn feed_hash(&mut self, b: u8, out: &mut Vec<Action>) {
        // Arrow keys, paste markers and terminal replies are swallowed.
        if self.esc.step(b) != EscStep::NotEscape {
            return;
        }
        let text = self.hash.as_mut().unwrap();
        match b {
            b'\r' | b'\n' => {
                let request = String::from_utf8_lossy(text).trim().to_string();
                self.hash = None;
                self.at_line_start = true;
                let mut e = b"\x1b[0m".to_vec();
                e.extend_from_slice(RESTORE_CLEAR);
                out.push(Action::Echo(e));
                if !request.is_empty() {
                    out.push(Action::Ask(request));
                }
            }
            0x7f | 0x08 => {
                if text.is_empty() {
                    // Deleting the `#` itself hands the line back to the shell.
                    self.hash = None;
                    let mut e = b"\x1b[0m".to_vec();
                    e.extend_from_slice(RESTORE_CLEAR);
                    out.push(Action::Echo(e));
                } else {
                    // Remove one whole UTF-8 character.
                    while let Some(last) = text.pop() {
                        if last & 0xC0 != 0x80 {
                            break;
                        }
                    }
                    out.push(Action::Echo(b"\x08 \x08".to_vec()));
                }
            }
            0x03 => {
                self.hash = None;
                let mut e = b"\x1b[0m".to_vec();
                e.extend_from_slice(RESTORE_CLEAR);
                out.push(Action::Echo(e));
            }
            0x15 => {
                // Ctrl-U clears the request but stays in `#` mode.
                text.clear();
                let mut e = RESTORE_CLEAR.to_vec();
                e.extend_from_slice(SAVE);
                e.extend_from_slice(b"#");
                out.push(Action::Echo(e));
            }
            b if b >= 0x20 => {
                text.push(b);
                out.push(Action::Echo(vec![b]));
            }
            _ => {} // Tab and other control keys do nothing here.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(input: &[u8], passthrough: bool) -> (Vec<u8>, Vec<&'static str>) {
        let mut r = Router::default();
        let mut acts = vec![];
        for &b in input {
            r.feed(b, passthrough, &mut acts);
        }
        let mut fwd = vec![];
        let mut cmds = vec![];
        for a in acts {
            match a {
                Action::Forward(b) => fwd.extend(b),
                Action::Run(c) => cmds.push(c),
                Action::Echo(_) | Action::Ask(_) | Action::Submitted(_) | Action::Entered(_) => {}
            }
        }
        (fwd, cmds)
    }

    fn asks(input: &[u8]) -> (Vec<String>, Vec<u8>) {
        let mut r = Router::default();
        let mut acts = vec![];
        for &b in input {
            r.feed(b, false, &mut acts);
        }
        let mut asks = vec![];
        let mut fwd = vec![];
        for a in acts {
            match a {
                Action::Ask(s) => asks.push(s),
                Action::Forward(b) => fwd.extend(b),
                _ => {}
            }
        }
        (asks, fwd)
    }

    #[test]
    fn hash_request_is_captured() {
        let (a, fwd) = asks(b"# find big files\r");
        assert_eq!(a, vec!["find big files"]);
        assert!(fwd.is_empty());
    }

    #[test]
    fn hash_editing() {
        // Backspace, arrow keys ignored, Ctrl-U clears.
        let (a, _) = asks(b"#lsx\x7f\x1b[D -la\r");
        assert_eq!(a, vec!["ls -la"]);
        let (a, _) = asks(b"#junk\x15list files\r");
        assert_eq!(a, vec!["list files"]);
        // Multi-byte characters are removed whole.
        let (a, _) = asks("#caf\u{e9}\x7fe\r".as_bytes());
        assert_eq!(a, vec!["cafe"]);
    }

    #[test]
    fn hash_cancel_and_back_to_shell() {
        let (a, fwd) = asks(b"#oops\x03ls\r");
        assert!(a.is_empty());
        assert_eq!(fwd, b"ls\r");
        let (a, fwd) = asks(b"#\x7fls\r");
        assert!(a.is_empty());
        assert_eq!(fwd, b"ls\r");
        let (a, _) = asks(b"#   \r");
        assert!(a.is_empty());
    }

    #[test]
    fn terminal_replies_do_not_count_as_typing() {
        // Cursor position report, focus-in, and an OSC colour reply arrive
        // before the user types `#`.
        let (a, fwd) = asks(b"\x1b[12;5R\x1b[I\x1b]11;rgb:0000/0000/0000\x07\x1b]10;rgb:ffff/ffff/ffff\x1b\\# list files\r");
        assert_eq!(a, vec!["list files"]);
        assert!(fwd.starts_with(b"\x1b[12;5R"));
        // An arrow key is real editing, so `#` after it goes to the shell.
        let (a, _) = asks(b"\x1b[A#x\r");
        assert!(a.is_empty());
        // Replies arriving while typing a request are not added to it.
        let (a, _) = asks(b"# big\x1b[3;1R files\r");
        assert_eq!(a, vec!["big files"]);
    }

    #[test]
    fn tracks_the_typed_line() {
        let mut r = Router::default();
        let mut acts = vec![];
        for &b in b"git sx\x7ft" {
            r.feed(b, false, &mut acts);
        }
        assert_eq!(r.typed().as_deref(), Some("git st"));
        r.accept("atus");
        acts.clear();
        r.feed(b'\r', false, &mut acts);
        assert!(acts.contains(&Action::Submitted("git status".into())));
        assert!(acts.contains(&Action::Entered(Some("git status".into()))));
        assert_eq!(r.typed().as_deref(), Some(""));
        // An empty Enter is not a command.
        acts.clear();
        r.feed(b'\r', false, &mut acts);
        assert!(!acts.iter().any(|a| matches!(a, Action::Entered(_))));
        // Tab or arrows mean we no longer know the line.
        for &b in b"ca\t" {
            r.feed(b, false, &mut acts);
        }
        assert_eq!(r.typed(), None);
        acts.clear();
        r.feed(b'\r', false, &mut acts);
        // A line padd couldn't follow still counts, without its text.
        assert!(acts.contains(&Action::Entered(None)));
        for &b in b"ls\x1b[D" {
            r.feed(b, false, &mut acts);
        }
        assert_eq!(r.typed(), None);
        // Paths that start with / are tracked too.
        r.feed(b'\x03', false, &mut acts);
        for &b in b"/usr/b" {
            r.feed(b, false, &mut acts);
        }
        assert_eq!(r.typed().as_deref(), Some("/usr/b"));
        // Input to a program (passthrough) is not recorded as history.
        acts.clear();
        r.feed(b'\x03', true, &mut acts);
        for &b in b"secret\r" {
            r.feed(b, true, &mut acts);
        }
        assert!(
            !acts
                .iter()
                .any(|a| matches!(a, Action::Submitted(_) | Action::Entered(_)))
        );
    }

    fn asks_chunked(chunks: &[&[u8]]) -> (Vec<String>, Vec<u8>) {
        let mut r = Router::default();
        let mut acts = vec![];
        for chunk in chunks {
            for &b in *chunk {
                r.feed(b, false, &mut acts);
            }
            r.flush(&mut acts);
        }
        let mut asks = vec![];
        let mut fwd = vec![];
        for a in acts {
            match a {
                Action::Ask(s) => asks.push(s),
                Action::Forward(b) => fwd.extend(b),
                _ => {}
            }
        }
        (asks, fwd)
    }

    #[test]
    fn pasted_hash_request_is_caught() {
        let (a, fwd) = asks_chunked(&[b"\x1b[200~# 5 largest files\x1b[201~", b"\r"]);
        assert_eq!(a, vec!["5 largest files"]);
        assert!(fwd.is_empty(), "nothing should reach the shell: {fwd:?}");
    }

    #[test]
    fn other_pastes_reach_the_shell_unchanged() {
        let paste: &[u8] = b"\x1b[200~ls -la\x1b[201~";
        let (a, fwd) = asks_chunked(&[paste]);
        assert!(a.is_empty());
        assert_eq!(fwd, paste);
        // A lone Escape at a fresh prompt is passed on at the end of the read.
        let (_, fwd) = asks_chunked(&[b"\x1b"]);
        assert_eq!(fwd, b"\x1b");
        // Arrow keys still arrive intact.
        let (_, fwd) = asks_chunked(&[b"\x1b[A"]);
        assert_eq!(fwd, b"\x1b[A");
    }

    #[test]
    fn hash_works_after_deleting_back_to_empty() {
        let (a, _) = asks(b"x\x7f# list files\r");
        assert_eq!(a, vec!["list files"]);
        let (a, _) = asks(b"git sta\x17\x17# list files\r");
        assert_eq!(a, vec!["list files"]);
        // Not empty yet: # goes to the shell.
        let (a, _) = asks(b"ab\x7f#x\r");
        assert!(a.is_empty());
    }

    #[test]
    fn hash_mid_line_goes_to_shell() {
        let (a, fwd) = asks(b"echo #hi\r");
        assert!(a.is_empty());
        assert_eq!(fwd, b"echo #hi\r");
    }

    #[test]
    fn runs_provider_command() {
        let (fwd, cmds) = run(b"/provider\r", false);
        assert!(fwd.is_empty());
        assert_eq!(cmds, vec!["/provider"]);
    }

    #[test]
    fn paths_reach_the_shell_unchanged() {
        let (fwd, cmds) = run(b"/usr/bin/env\r", false);
        assert_eq!(fwd, b"/usr/bin/env\r");
        assert!(cmds.is_empty());
        // "/pr" is a prefix of /provider, but "/proc" is not.
        let (fwd, _) = run(b"/proc/cpuinfo\r", false);
        assert_eq!(fwd, b"/proc/cpuinfo\r");
    }

    #[test]
    fn slash_mid_line_is_not_captured() {
        let (fwd, cmds) = run(b"ls /provider\r", false);
        assert_eq!(fwd, b"ls /provider\r");
        assert!(cmds.is_empty());
    }

    #[test]
    fn full_screen_programs_get_every_key() {
        let (fwd, cmds) = run(b"/provider\r", true);
        assert_eq!(fwd, b"/provider\r");
        assert!(cmds.is_empty());
    }

    #[test]
    fn partial_command_then_enter_goes_to_shell() {
        let (fwd, cmds) = run(b"/pro\r", false);
        assert_eq!(fwd, b"/pro\r");
        assert!(cmds.is_empty());
    }

    #[test]
    fn backspace_and_ctrl_c() {
        let (fwd, cmds) = run(b"/x", false);
        assert_eq!(fwd, b"/x");
        assert!(cmds.is_empty());
        let (fwd, _) = run(b"/h\x7f\x7fls\r", false);
        assert_eq!(fwd, b"ls\r");
        let (fwd, _) = run(b"/he\x03/help\r", false);
        assert_eq!(fwd, b"\x03");
    }

    #[test]
    fn tab_hands_off_to_shell_completion() {
        let (fwd, _) = run(b"/pr\t", false);
        assert_eq!(fwd, b"/pr\t");
    }
}
