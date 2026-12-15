//! Runs the user's shell inside a pseudo-terminal and relays input and
//! output. Keystrokes pass through `input::Router`, which picks out padd's
//! own `/` commands.

use crate::input::{Action, COMMANDS, Router};
use anyhow::{Context, Result};
use crossterm::terminal;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn current_size() -> PtySize {
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Restores the terminal even if we exit through an error.
struct RawGuard;
impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
    }
}

/// Tracks whether a full-screen program (vim, less, htop...) has switched to
/// the alternate screen, by watching the shell's output.
fn update_alt_screen(chunk: &[u8], flag: &AtomicBool) {
    const ON: [&[u8]; 3] = [b"\x1b[?1049h", b"\x1b[?1047h", b"\x1b[?47h"];
    const OFF: [&[u8]; 3] = [b"\x1b[?1049l", b"\x1b[?1047l", b"\x1b[?47l"];
    let last = |pats: &[&[u8]]| {
        pats.iter()
            .filter_map(|p| chunk.windows(p.len()).rposition(|w| w == *p))
            .max()
    };
    match (last(&ON), last(&OFF)) {
        (Some(a), Some(b)) => flag.store(a > b, Ordering::Relaxed),
        (Some(_), None) => flag.store(true, Ordering::Relaxed),
        (None, Some(_)) => flag.store(false, Ordering::Relaxed),
        (None, None) => {}
    }
}

fn run_command(cmd: &str, writer: &mut dyn Write) {
    let mut stdout = std::io::stdout();
    let _ = terminal::disable_raw_mode();
    println!();
    match cmd {
        "/provider" => {
            if let Err(e) = crate::login::run() {
                println!("  {e:#}");
            }
        }
        _ => {
            println!("padd commands (type at the start of a line):");
            for (c, help) in COMMANDS {
                println!("  {c:<10} {help}");
            }
        }
    }
    let _ = stdout.flush();
    let _ = terminal::enable_raw_mode();
    // Ask the shell to draw a fresh prompt.
    let _ = writer.write_all(b"\r");
    let _ = writer.flush();
}

pub fn run() -> Result<i32> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let pty = native_pty_system();
    let pair = pty
        .openpty(current_size())
        .context("could not open a pseudo-terminal")?;

    let mut cmd = CommandBuilder::new(&shell);
    cmd.arg("-l");
    if let Ok(cwd) = std::env::current_dir() {
        cmd.cwd(cwd);
    }
    cmd.env("PADD", "1");
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("could not start {shell}"))?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let master = Arc::new(Mutex::new(pair.master));
    let alt_screen = Arc::new(AtomicBool::new(false));

    terminal::enable_raw_mode()?;
    let _guard = RawGuard;

    // Shell output -> our terminal.
    let out = {
        let alt_screen = Arc::clone(&alt_screen);
        std::thread::spawn(move || {
            let mut stdout = std::io::stdout();
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || stdout.write_all(&buf[..n]).is_err() {
                    break;
                }
                let _ = stdout.flush();
                update_alt_screen(&buf[..n], &alt_screen);
            }
        })
    };

    // Keyboard -> router -> shell (or a padd command).
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut stdout = std::io::stdout();
        let mut router = Router::default();
        let mut buf = [0u8; 1024];
        let mut actions = Vec::new();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 {
                break;
            }
            let passthrough = alt_screen.load(Ordering::Relaxed);
            for &b in &buf[..n] {
                router.feed(b, passthrough, &mut actions);
            }
            // Merge consecutive forwards so pastes reach the shell in one write.
            let mut pending = Vec::new();
            for a in actions.drain(..) {
                match a {
                    Action::Forward(b) => pending.extend(b),
                    other => {
                        if !pending.is_empty() {
                            let _ = writer.write_all(&pending);
                            let _ = writer.flush();
                            pending.clear();
                        }
                        match other {
                            Action::Echo(b) => {
                                let _ = stdout.write_all(&b);
                                let _ = stdout.flush();
                            }
                            Action::Run(c) => run_command(c, &mut writer),
                            Action::Forward(_) => unreachable!(),
                        }
                    }
                }
            }
            if !pending.is_empty() && writer.write_all(&pending).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    });

    // Keep the shell's window size in step with ours.
    {
        let master = Arc::clone(&master);
        let mut signals = signal_hook::iterator::Signals::new([signal_hook::consts::SIGWINCH])?;
        std::thread::spawn(move || {
            for _ in signals.forever() {
                if let Ok(m) = master.lock() {
                    let _ = m.resize(current_size());
                }
            }
        });
    }

    let status = child.wait()?;
    let _ = out.join();
    Ok(status.exit_code() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_alt_screen() {
        let f = AtomicBool::new(false);
        update_alt_screen(b"hello\x1b[?1049hvim", &f);
        assert!(f.load(Ordering::Relaxed));
        update_alt_screen(b"plain output", &f);
        assert!(f.load(Ordering::Relaxed));
        update_alt_screen(b"\x1b[?1049l$ ", &f);
        assert!(!f.load(Ordering::Relaxed));
    }
}
