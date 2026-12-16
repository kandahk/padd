//! Runs one step of a multi-step `#` task: a command in a fresh,
//! non-interactive shell, with its output shown live and kept for the model.

use anyhow::{Context, Result};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How much of a step's output goes back to the model (the end of it).
const KEEP_CHARS: usize = 6000;

pub struct Outcome {
    /// The end of what the step printed, without terminal codes.
    pub output: String,
    /// Exit code, or None if it was stopped.
    pub code: Option<i32>,
    /// The output didn't end with a newline, so the caller should add one.
    pub needs_newline: bool,
}

/// Runs `cmd` with `shell -c` in `cwd`. `show` gets output as it arrives.
/// `stop` is polled while it runs; when it returns true the step is killed.
pub fn run_step(
    shell: &str,
    cwd: Option<&Path>,
    cmd: &str,
    show: &mut dyn FnMut(&[u8]),
    stop: &mut dyn FnMut() -> bool,
) -> Result<Outcome> {
    let (mut reader, writer) = std::io::pipe().context("could not make a pipe")?;
    let mut command = Command::new(shell);
    command
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .env("PADD_STEP", "1")
        // Its own process group, so stopping it stops what it started too.
        .process_group(0);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("could not start {shell}"))?;
    // The pipe's write ends now live only in the child.
    drop(command);

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut all = Vec::new();
    let mut stopped = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(chunk) => {
                show(&chunk);
                all.extend_from_slice(&chunk);
                // Keep memory bounded on chatty commands.
                if all.len() > 4 * KEEP_CHARS * 4 {
                    all.drain(..all.len() - KEEP_CHARS * 4);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !stopped && stop() {
            stopped = true;
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGTERM);
            }
            let _ = child.kill();
        }
    }
    let status = child.wait()?;
    let needs_newline = all.last().is_some_and(|b| *b != b'\n');
    let text = crate::tail::plain(&String::from_utf8_lossy(&all));
    Ok(Outcome {
        output: keep_end(&text),
        code: if stopped { None } else { status.code() },
        needs_newline,
    })
}

/// The last `KEEP_CHARS` characters, marked when cut.
fn keep_end(text: &str) -> String {
    let text = text.trim_end();
    let count = text.chars().count();
    if count <= KEEP_CHARS {
        return text.to_string();
    }
    let rest: String = text.chars().skip(count - KEEP_CHARS).collect();
    format!("[… {} earlier characters cut]\n{rest}", count - KEEP_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_and_captures_both_streams() {
        let mut shown = Vec::new();
        let out = run_step(
            "/bin/sh",
            None,
            "echo out; echo err >&2; exit 3",
            &mut |b| shown.extend_from_slice(b),
            &mut || false,
        )
        .unwrap();
        assert_eq!(out.code, Some(3));
        assert!(out.output.contains("out") && out.output.contains("err"));
        assert!(!shown.is_empty());
    }

    #[test]
    fn stop_kills_the_step() {
        let start = std::time::Instant::now();
        let out = run_step("/bin/sh", None, "sleep 20", &mut |_| {}, &mut || {
            start.elapsed() > Duration::from_millis(200)
        })
        .unwrap();
        assert_eq!(out.code, None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn long_output_keeps_the_end() {
        let s = "x".repeat(KEEP_CHARS + 10) + "END";
        let k = keep_end(&s);
        assert!(k.ends_with("END") && k.starts_with("[… 13 earlier"));
    }
}
