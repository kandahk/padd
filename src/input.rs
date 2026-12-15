//! Decides what each keystroke does: most go straight to the shell, but at
//! the start of a line:
//! - `#` starts a plain-English request that padd edits and sends to the AI.
//! - `/` may be a padd command such as `/provider`. padd holds those keys only
//!   while they could still spell one of its commands, so `/usr/bin/...` and
//!   other paths reach the shell as usual.

pub const COMMANDS: &[(&str, &str)] = &[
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
}

pub struct Router {
    at_line_start: bool,
    held: Option<String>,
    /// Text typed after `#`, while padd owns the line.
    hash: Option<Vec<u8>>,
    /// Inside an escape sequence (arrow keys, paste markers) in `#` mode.
    in_escape: bool,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            at_line_start: true,
            held: None,
            hash: None,
            in_escape: false,
        }
    }
}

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
            if b == b'#' && self.at_line_start && !passthrough {
                self.hash = Some(Vec::new());
                let mut e = SAVE.to_vec();
                e.extend_from_slice(b"\x1b[36m#");
                out.push(Action::Echo(e));
            } else if b == b'/' && self.at_line_start && !passthrough {
                self.held = Some("/".into());
                out.push(Action::Echo(b"/".to_vec()));
            } else {
                // Enter, Ctrl-C and Ctrl-U all leave the shell on a fresh line.
                self.at_line_start = matches!(b, b'\r' | b'\n' | 0x03 | 0x15);
                out.push(Action::Forward(vec![b]));
            }
            return;
        };

        match b {
            b'\r' | b'\n' => {
                let typed = self.held.take().unwrap();
                out.push(Action::Echo(erase(typed.len())));
                self.at_line_start = true;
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
                    // Held text is always ASCII, so its bytes are exact.
                    let mut bytes = held.as_bytes().to_vec();
                    bytes.push(b);
                    out.push(Action::Forward(bytes));
                }
            }
        }
    }
}

impl Router {
    fn feed_hash(&mut self, b: u8, out: &mut Vec<Action>) {
        let text = self.hash.as_mut().unwrap();
        if self.in_escape {
            // CSI sequences end with a byte in @..~; skip the whole thing.
            if (0x40..=0x7e).contains(&b) && b != b'[' {
                self.in_escape = false;
            }
            return;
        }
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
            0x1b => self.in_escape = true,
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
                Action::Echo(_) | Action::Ask(_) => {}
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
