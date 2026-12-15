//! Runs the user's shell inside a pseudo-terminal and relays input and
//! output. Later steps hook into the input stream here to catch `#` prompts
//! and to draw autocomplete suggestions.

use anyhow::{Context, Result};
use crossterm::terminal;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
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

    terminal::enable_raw_mode()?;
    let _guard = RawGuard;

    // Shell output -> our terminal.
    let out = std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || stdout.write_all(&buf[..n]).is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    });

    // Keyboard -> shell. This is where `#` handling will go in step 3.
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 1024];
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || writer.write_all(&buf[..n]).is_err() {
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
