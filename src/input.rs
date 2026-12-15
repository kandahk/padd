//! Decides what each keystroke does: most go straight to the shell, but a
//! `/` typed at the start of a line may be a padd command such as
//! `/provider`. padd holds those keys only while they could still spell one
//! of its commands, so `/usr/bin/...` and other paths reach the shell as usual.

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
}

pub struct Router {
    at_line_start: bool,
    held: Option<String>,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            at_line_start: true,
            held: None,
        }
    }
}

fn erase(n: usize) -> Vec<u8> {
    b"\x08 \x08".repeat(n)
}

impl Router {
    /// Handles one byte. `passthrough` is true while a full-screen program
    /// (vim, less, ...) is running, where `/` must always reach it.
    pub fn feed(&mut self, b: u8, passthrough: bool, out: &mut Vec<Action>) {
        let Some(held) = self.held.as_mut() else {
            if b == b'/' && self.at_line_start && !passthrough {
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
                Action::Echo(_) => {}
            }
        }
        (fwd, cmds)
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
