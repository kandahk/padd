//! Runs the user's shell inside a pseudo-terminal and relays input and
//! output. Keystrokes pass through `input::Router`, which picks out padd's
//! own `/` commands.

use crate::ai::{self, Reply};
use crate::input::{Action, COMMANDS, Router};
use crate::llm::Client;
use crate::risk;
use crate::suggest::History;
use crate::tail::Tail;
use anyhow::{Context, Result};
use crossterm::terminal;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
            // Turn off bracketed paste while we prompt, so pasted keys arrive
            // clean; the shell turns it back on at its next prompt.
            print!("\x1b[?2004l");
            match crate::login::run() {
                Ok(Some(_)) => {}
                Ok(None) => crate::login::print_cancelled(),
                Err(e) => println!("  {e:#}"),
            }
        }
        "/web" => {
            print!("\x1b[?2004l");
            if let Err(e) = crate::login::toggle_web() {
                println!("  {e:#}");
            }
        }
        _ => {
            println!("At the start of a line:");
            println!(
                "  {:<14} turn plain English into a command, e.g. # largest files here",
                "# <request>"
            );
            println!(
                "  {:<14} the same, but explain the command and ask before running it",
                "#? <request>"
            );
            for (c, help) in COMMANDS {
                println!("  {c:<14} {help}");
            }
        }
    }
    let _ = stdout.flush();
    let _ = terminal::enable_raw_mode();
    // Ask the shell to draw a fresh prompt.
    let _ = writer.write_all(b"\r");
    let _ = writer.flush();
}

/// Reads from the terminal without std's buffering, so bytes read while
/// waiting for the AI and in the main loop never get mixed up.
fn read_stdin(buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// True if a key is waiting, checking for at most `ms` milliseconds.
fn stdin_ready(ms: i32) -> bool {
    let mut fds = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut fds, 1, ms) > 0 }
}

fn say(text: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(text.replace('\n', "\r\n").as_bytes());
    let _ = out.flush();
}

/// Restores the cursor saved when `#` was typed and clears what we drew.
const WIPE: &str = "\x1b8\x1b[J";

/// Earlier requests are forgotten after this long without a new one.
const FORGET_AFTER: Duration = Duration::from_secs(30 * 60);

/// What padd remembers between requests in one session.
#[derive(Default)]
struct Session {
    /// Earlier `#` requests and replies, for follow-ups.
    turns: Vec<ai::Turn>,
    last_ask: Option<Instant>,
    /// The last command sent to the shell (None if padd couldn't follow
    /// what was typed) and where its output starts, for `/fix`.
    last_run: Option<(Option<String>, u64)>,
}

impl Session {
    fn history(&mut self) -> &[ai::Turn] {
        if self.last_ask.is_some_and(|t| t.elapsed() > FORGET_AFTER) {
            self.turns.clear();
        }
        &self.turns
    }

    fn remember(&mut self, request: &str, reply: &str) {
        self.turns.push(ai::Turn {
            request: request.to_string(),
            reply: reply.to_string(),
        });
        let extra = self.turns.len().saturating_sub(ai::MAX_TURNS);
        self.turns.drain(..extra);
        self.last_ask = Some(Instant::now());
    }
}

/// Shared state the `#` and `/fix` handlers need.
struct Ctx<'a> {
    shell: &'a str,
    shell_pid: Option<u32>,
    session: &'a mut Session,
    tail: &'a Mutex<Tail>,
}

impl Ctx<'_> {
    fn mark_line(&mut self, cmd: &str) {
        let mark = self.tail.lock().map(|t| t.line_start()).unwrap_or(0);
        self.session.last_run = Some((Some(cmd.to_string()), mark));
    }
}

/// `/fix`: sends the last command and what it printed to the model.
fn handle_fix(writer: &mut dyn Write, cx: &mut Ctx) {
    let Some((cmd, mark)) = cx.session.last_run.clone() else {
        say("\n\x1b[33mpadd: nothing to fix yet. Run a command first.\x1b[0m\n");
        send(writer, b"\r");
        return;
    };
    let output = cx.tail.lock().map(|t| t.since(mark)).unwrap_or_default();
    let label = match &cmd {
        Some(c) => format!("fix: {c}"),
        None => "fix the last command".to_string(),
    };
    let prompt = ai::fix_request(cmd.as_deref(), &output);
    say("\x1b7");
    handle_ask(&label, &prompt, false, writer, cx);
}

/// With PADD_DEBUG=1, appends what the model said and what padd sent to
/// ~/.config/padd/debug.log, to help diagnose shell-specific problems.
pub(crate) fn debug_log(msg: &str) {
    if std::env::var_os("PADD_DEBUG").is_none() {
        return;
    }
    if let Ok(dir) = crate::config::dir() {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("debug.log"))
        {
            let _ = writeln!(f, "{msg}");
        }
    }
}

fn send(writer: &mut dyn Write, bytes: &[u8]) {
    let _ = writer.write_all(bytes);
    let _ = writer.flush();
}

/// Asks the model for the next reply while showing that it's thinking.
/// Returns None if the user pressed Ctrl-C.
fn wait_for_model(cx: &mut Ctx, prompt: &str, steps: &[ai::StepRun]) -> Option<Result<Reply>> {
    let ctx = ai::Context {
        shell: cx.shell.to_string(),
        cwd: ai::process_cwd(cx.shell_pid),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let history = cx.session.history().to_vec();
    let request = prompt.to_string();
    let steps = steps.to_vec();
    crate::llm::SEARCHED.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        let result =
            Client::load().and_then(|c| ai::to_command(&c, &ctx, &history, &request, &steps));
        let _ = tx.send(result);
    });
    loop {
        if let Ok(r) = rx.recv_timeout(std::time::Duration::from_millis(30)) {
            return Some(r);
        }
        if crate::llm::SEARCHED.swap(false, Ordering::Relaxed) {
            say("\x1b[2m · searching the web…\x1b[0m");
        }
        if ctrl_c_pressed() {
            return None;
        }
    }
}

/// Whether Ctrl-C is waiting on stdin (other keys are dropped).
fn ctrl_c_pressed() -> bool {
    if stdin_ready(0) {
        let mut buf = [0u8; 64];
        return read_stdin(&mut buf).is_ok_and(|n| buf[..n].contains(&0x03));
    }
    false
}

/// Handles a `#` request: asks the model, then runs or confirms. `label`
/// is what the session remembers; `prompt` is what the model is sent.
/// A multi-step task loops: run a step, send back its output, ask again.
fn handle_ask(label: &str, prompt: &str, explain: bool, writer: &mut dyn Write, cx: &mut Ctx) {
    let follow_up = !cx.session.history().is_empty();
    say(if follow_up {
        "\x1b[2m thinking, with your earlier requests… (Ctrl-C to cancel, /new to start fresh)\x1b[0m"
    } else {
        "\x1b[2m thinking… (Ctrl-C to cancel)\x1b[0m"
    });
    let mut steps: Vec<ai::StepRun> = Vec::new();
    loop {
        let Some(result) = wait_for_model(cx, prompt, &steps) else {
            if steps.is_empty() {
                say(WIPE);
            } else {
                say("\r\x1b[2K\x1b[33mpadd: stopped.\x1b[0m\n");
                send(writer, b"\r");
            }
            return;
        };
        // Clear the "thinking" line.
        say(if steps.is_empty() { WIPE } else { "\r\x1b[2K" });
        debug_log(&format!(
            "request: {label:?} step {}\nresult: {:?}",
            steps.len(),
            result.as_ref().map(|r| match r {
                Reply::Command(c) => format!("command {c:?}"),
                Reply::Step(c) => format!("step {c:?}"),
                Reply::Note(n) => format!("note {n:?}"),
            })
        ));
        let lead = if steps.is_empty() { "\n" } else { "" };
        match result {
            Err(e) => {
                say(&format!("{lead}\x1b[31mpadd: {e:#}\x1b[0m\n"));
                send(writer, b"\r");
                return;
            }
            Ok(Reply::Note(note)) => {
                cx.session.remember(label, &format!("# {note}"));
                say(&format!(
                    "{lead}\x1b[33mpadd: {}\x1b[0m\n",
                    note.replace('\n', "\n      ")
                ));
                send(writer, b"\r");
                return;
            }
            Ok(Reply::Command(cmd)) if cmd.is_empty() => {
                say(&format!(
                    "{lead}\x1b[33mpadd: the model returned nothing. Try rewording.\x1b[0m\n"
                ));
                send(writer, b"\r");
                return;
            }
            Ok(Reply::Command(cmd)) => {
                cx.session.remember(label, &cmd);
                if !steps.is_empty() {
                    // Back to the shell's prompt line for the final command.
                    send(writer, b"\r");
                    std::thread::sleep(Duration::from_millis(150));
                    say("\x1b7");
                }
                confirm_and_run(&cmd, explain, writer, cx);
                return;
            }
            Ok(Reply::Step(cmd)) => {
                if steps.len() >= ai::MAX_STEPS {
                    say(&format!(
                        "\x1b[33mpadd: stopped after {} steps. Ask again to keep going.\x1b[0m\n",
                        ai::MAX_STEPS
                    ));
                    cx.session.remember(label, &format!(">> {cmd}"));
                    send(writer, b"\r");
                    return;
                }
                if steps.is_empty() {
                    say("\n");
                }
                if !approve_step(&cmd, steps.len() + 1, cx) {
                    say("\x1b[2mpadd: stopped. Nothing else was run.\x1b[0m\n");
                    cx.session.remember(label, &format!(">> {cmd}"));
                    send(writer, b"\r");
                    return;
                }
                let cwd = ai::process_cwd(cx.shell_pid);
                let outcome = crate::agent::run_step(
                    cx.shell,
                    cwd.as_deref(),
                    &cmd,
                    &mut |b| say(&String::from_utf8_lossy(b)),
                    &mut ctrl_c_pressed,
                );
                if outcome.as_ref().is_ok_and(|o| o.needs_newline) {
                    say("\n");
                }
                let run = match outcome {
                    Ok(o) => ai::StepRun {
                        command: cmd,
                        output: o.output,
                        code: o.code,
                    },
                    Err(e) => ai::StepRun {
                        command: cmd,
                        output: format!("padd could not run it: {e:#}"),
                        code: Some(127),
                    },
                };
                if run.code.is_none() {
                    say("\n\x1b[33mpadd: step stopped. Nothing else was run.\x1b[0m\n");
                    cx.session.remember(label, &format!(">> {}", run.command));
                    send(writer, b"\r");
                    return;
                }
                steps.push(run);
                say("\x1b[2m thinking about the next step… (Ctrl-C to stop)\x1b[0m");
            }
        }
    }
}

/// Shows a step and, if it's risky, asks first. Returns false to stop.
fn approve_step(cmd: &str, n: usize, cx: &Ctx) -> bool {
    let shown = cmd.replace('\n', "\n    ");
    let Some(reason) = risk::check(cmd) else {
        say(&format!("\x1b[36mstep {n}:\x1b[0m \x1b[1m{shown}\x1b[0m\n"));
        return true;
    };
    say(&format!(
        "\x1b[33m⚠ step {n} needs a yes because {reason}:\x1b[0m\n  \x1b[1m{shown}\x1b[0m"
    ));
    let mut explained = false;
    loop {
        if explained {
            say("  Run it? [y]es, [N]o (stop): ");
        } else {
            say("\n  Run it? [y]es, [?] explain, [N]o (stop): ");
        }
        let mut key = [0u8; 1];
        let answer = read_stdin(&mut key)
            .map(|_| key[0].to_ascii_lowercase())
            .unwrap_or(b'n');
        match answer {
            b'?' if !explained => {
                say("explain");
                show_explanation(cmd, cx);
                explained = true;
            }
            b'y' => {
                say("yes\n");
                return true;
            }
            _ => {
                say("no\n");
                return false;
            }
        }
    }
}

/// Streams an explanation of `cmd` under the prompt. Ctrl-C stops it.
fn show_explanation(cmd: &str, cx: &Ctx) {
    enum Event {
        Text(String),
        Done(Result<String>),
    }
    say("\n\x1b[2m  explaining… (Ctrl-C to stop)\x1b[0m");
    let ctx = ai::Context {
        shell: cx.shell.to_string(),
        cwd: ai::process_cwd(cx.shell_pid),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let cmd = cmd.to_string();
    std::thread::spawn(move || {
        let text_tx = tx.clone();
        let result = Client::load().and_then(|c| {
            ai::explain(&c, &ctx, &cmd, &mut |t| {
                let _ = text_tx.send(Event::Text(t.to_string()));
            })
        });
        let _ = tx.send(Event::Done(result));
    });
    let mut started = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Event::Text(t)) => {
                if !started {
                    // Replace the "explaining…" line with the text.
                    say("\r\x1b[2K  \x1b[2m");
                    started = true;
                }
                say(&t.replace('\n', "\n  "));
            }
            Ok(Event::Done(Err(e))) => {
                say(&format!(
                    "\r\x1b[2K  \x1b[31mcould not explain: {e:#}\x1b[0m"
                ));
                break;
            }
            Ok(Event::Done(Ok(_))) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stdin_ready(0) {
                    let mut buf = [0u8; 64];
                    if read_stdin(&mut buf).is_ok_and(|n| buf[..n].contains(&0x03)) {
                        say(" …");
                        break;
                    }
                }
            }
        }
    }
    say("\x1b[0m\n");
}

/// Types a command into the shell. Asks first if it looks risky, or if the
/// user asked with `#?`, which also explains it up front.
fn confirm_and_run(cmd: &str, explain_first: bool, writer: &mut dyn Write, cx: &mut Ctx) {
    let cmd = cmd.to_string();
    let reason = risk::check(&cmd);
    if reason.is_none() && !explain_first {
        cx.mark_line(&cmd);
        // Typed into the shell as if by the user, so it lands in history.
        let mut line = cmd.clone().into_bytes();
        line.push(b'\r');
        debug_log(&format!("sending to shell: {line:?}"));
        send(writer, &line);
        return;
    }
    match reason {
        Some(reason) => say(&format!(
            "\n\x1b[33m⚠ This command needs a yes because {reason}:\x1b[0m\n  \x1b[1m{cmd}\x1b[0m"
        )),
        None => say(&format!(
            "\n\x1b[36mpadd suggests:\x1b[0m\n  \x1b[1m{cmd}\x1b[0m"
        )),
    }
    let mut explained = false;
    if explain_first {
        show_explanation(&cmd, cx);
        explained = true;
    }
    loop {
        if explained {
            say("  Run it? [y]es, [e]dit, [N]o: ");
        } else {
            say("\n  Run it? [y]es, [e]dit, [?] explain, [N]o: ");
        }
        let mut key = [0u8; 1];
        let answer = read_stdin(&mut key)
            .map(|_| key[0].to_ascii_lowercase())
            .unwrap_or(b'n');
        match answer {
            b'?' if !explained => {
                say("explain");
                show_explanation(&cmd, cx);
                explained = true;
            }
            b'y' => {
                say("yes\n");
                cx.mark_line(&cmd);
                send(writer, b"\r");
                std::thread::sleep(std::time::Duration::from_millis(100));
                send(writer, cmd.as_bytes());
                send(writer, b"\r");
                return;
            }
            b'e' => {
                say("edit\n");
                send(writer, b"\r");
                std::thread::sleep(std::time::Duration::from_millis(100));
                send(writer, cmd.as_bytes());
                return;
            }
            _ => {
                say("no\n");
                send(writer, b"\r");
                return;
            }
        }
    }
}

/// Whether the shell, rather than a program it started, owns the terminal.
/// The shell's process group can differ from its pid (login shells on
/// macOS), so compare against both. If we can't tell, assume the shell.
fn shell_is_foreground(fg: Option<libc::pid_t>, shell_pid: Option<u32>) -> bool {
    let (Some(fg), Some(sh)) = (fg, shell_pid) else {
        return true;
    };
    let sh = sh as libc::pid_t;
    let sh_group = unsafe { libc::getpgid(sh) };
    let result = fg == sh || (sh_group > 0 && fg == sh_group) || !is_descendant_group(fg, sh);
    debug_log(&format!(
        "foreground check: fg pgid={fg} shell pid={sh} shell pgid={sh_group} -> shell in front: {result}"
    ));
    result
}

/// True if the process `pid` was started (directly or not) by `ancestor`.
/// Used so that only real jobs of the shell count as "a program in front".
fn is_descendant_group(pid: libc::pid_t, ancestor: libc::pid_t) -> bool {
    let mut p = pid;
    for _ in 0..16 {
        let Some(parent) = parent_pid(p) else {
            return false;
        };
        if parent == ancestor {
            return true;
        }
        if parent <= 1 {
            return false;
        }
        p = parent;
    }
    false
}

fn parent_pid(pid: libc::pid_t) -> Option<libc::pid_t> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // Field 4, after the ")" that ends the command name.
        stat.rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let out = std::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
}

/// The grey suggestion drawn after the cursor.
struct Ghost {
    /// The shell line as typed, when padd can follow it.
    line: Option<String>,
    suffix: Option<String>,
    /// When the suggestion was computed (after a keystroke).
    since: Instant,
    shown: bool,
    last_output: Instant,
}

const ACCEPT_KEYS: [&[u8]; 4] = [b"\x1b[C", b"\x1bOC", b"\x1b[F", b"\x1bOF"];
const MAX_GHOST_CHARS: usize = 60;

/// How long typing has to pause before padd asks the AI for a completion.
const AI_PAUSE: Duration = Duration::from_millis(400);

/// Waits for pauses in typing and asks the AI how to finish the line. The
/// answer is shown only if the line hasn't changed meanwhile.
fn ai_completer(
    rx: std::sync::mpsc::Receiver<String>,
    ghost: Arc<Mutex<Ghost>>,
    shell: String,
    shell_pid: Option<u32>,
) {
    use std::sync::mpsc::RecvTimeoutError;
    let mut cache: std::collections::HashMap<String, Option<String>> = Default::default();
    let still_wanted =
        |g: &Ghost, typed: &str| g.line.as_deref() == Some(typed) && g.suffix.is_none();
    while let Ok(mut typed) = rx.recv() {
        // Keep only the newest line until typing pauses.
        loop {
            match rx.recv_timeout(AI_PAUSE) {
                Ok(t) => typed = t,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if !ghost.lock().is_ok_and(|g| still_wanted(&g, &typed)) {
            continue;
        }
        let suffix = match cache.get(&typed) {
            Some(s) => s.clone(),
            None => {
                let ctx = ai::Context {
                    shell: shell.clone(),
                    cwd: ai::process_cwd(shell_pid),
                };
                let s = match Client::load().and_then(|c| ai::complete(&c, &ctx, &typed)) {
                    Ok(s) => s,
                    Err(e) => {
                        debug_log(&format!("autocomplete failed: {e:#}"));
                        continue;
                    }
                };
                if cache.len() > 500 {
                    cache.clear();
                }
                cache.insert(typed.clone(), s.clone());
                s
            }
        };
        let Some(suffix) = suffix else { continue };
        if let Ok(mut g) = ghost.lock()
            && still_wanted(&g, &typed)
        {
            g.suffix = Some(suffix.chars().take(MAX_GHOST_CHARS).collect());
            // The line was echoed long ago: let the painter draw right away.
            g.since = Instant::now()
                .checked_sub(Duration::from_millis(400))
                .unwrap_or_else(Instant::now);
            g.shown = false;
        }
    }
}

/// `/autocomplete`: turns AI autocomplete on or off and saves the choice.
fn toggle_ai_autocomplete(flag: &AtomicBool) {
    let on = !flag.load(Ordering::Relaxed);
    let saved = crate::config::load().and_then(|c| {
        let mut c = c.context("not logged in. Run /provider first.")?;
        c.ai_autocomplete = on;
        crate::config::save(&c)?;
        Ok(c)
    });
    match saved {
        Ok(c) if on => {
            flag.store(true, Ordering::Relaxed);
            say(&format!(
                "\r\n\x1b[2mpadd: AI autocomplete is on. When you pause while typing, padd sends the line, \
                 your folder and its file names to {} and shows a grey suggestion. \
                 Right arrow accepts it. Type /autocomplete again to turn it off.\x1b[0m\r\n",
                c.provider.label()
            ));
        }
        Ok(_) => {
            flag.store(false, Ordering::Relaxed);
            say("\r\n\x1b[2mpadd: AI autocomplete is off.\x1b[0m\r\n");
        }
        Err(e) => say(&format!("\r\n\x1b[31mpadd: {e:#}\x1b[0m\r\n")),
    }
}

/// Draws the suggestion once the shell has echoed the last key and gone quiet,
/// so the grey text lands after what the shell drew.
fn ghost_painter(ghost: Arc<Mutex<Ghost>>) {
    loop {
        std::thread::sleep(Duration::from_millis(15));
        let Ok(mut g) = ghost.lock() else { return };
        let Some(sfx) = g.suffix.clone() else {
            continue;
        };
        let echoed =
            g.last_output > g.since && g.last_output.elapsed() >= Duration::from_millis(20);
        if g.shown || !(echoed || g.since.elapsed() >= Duration::from_millis(300)) {
            continue;
        }
        say(&format!("\x1b7\x1b[2m{sfx}\x1b[0m\x1b8"));
        g.shown = true;
    }
}

/// A bug in padd should never take the user's shell down with it: report
/// it and keep going.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("{info}");
        debug_log(&format!("panic: {msg}"));
        say(&format!(
            "\r\n\x1b[31mpadd hit a bug ({msg}). Your shell is still running. \
             Please report it at https://github.com/kandahk/padd/issues\x1b[0m\r\n"
        ));
    }));
}

/// Runs a padd action, turning a panic into a message instead of a crash.
fn guarded(what: &str, writer: &mut dyn Write, f: impl FnOnce(&mut dyn Write)) {
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *writer))).is_ok();
    if !ok {
        debug_log(&format!("{what} panicked"));
        let _ = terminal::enable_raw_mode();
        send(writer, b"\r");
    }
}

/// How the padd session ended.
pub enum Exit {
    /// The shell exited with this code.
    Code(i32),
    /// `padd` was typed inside padd: start a fresh padd in this folder.
    Restart(Option<std::path::PathBuf>),
}

pub fn run() -> Result<Exit> {
    install_panic_hook();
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
    // Lets `padd` typed inside this shell ask us to restart.
    cmd.env("PADD_PID", std::process::id().to_string());
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("could not start {shell}"))?;
    drop(pair.slave);
    let shell_pid = child.process_id();

    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let master = Arc::new(Mutex::new(pair.master));
    let alt_screen = Arc::new(AtomicBool::new(false));
    let cfg = crate::config::load().ok().flatten();
    let suggestions = cfg.as_ref().is_none_or(|c| c.suggestions);
    let ai_on = Arc::new(AtomicBool::new(
        cfg.as_ref().is_some_and(|c| c.ai_autocomplete),
    ));
    let ghost = Arc::new(Mutex::new(Ghost {
        line: None,
        suffix: None,
        since: Instant::now(),
        shown: false,
        last_output: Instant::now(),
    }));
    {
        let ghost = Arc::clone(&ghost);
        std::thread::spawn(move || ghost_painter(ghost));
    }
    let (complete_tx, complete_rx) = std::sync::mpsc::channel::<String>();
    {
        let ghost = Arc::clone(&ghost);
        let shell = shell.clone();
        std::thread::spawn(move || ai_completer(complete_rx, ghost, shell, shell_pid));
    }

    terminal::enable_raw_mode()?;
    let _guard = RawGuard;

    let tail = Arc::new(Mutex::new(Tail::default()));

    // Shell output -> our terminal.
    let out = {
        let alt_screen = Arc::clone(&alt_screen);
        let ghost = Arc::clone(&ghost);
        let tail = Arc::clone(&tail);
        std::thread::spawn(move || {
            let mut stdout = std::io::stdout();
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || stdout.write_all(&buf[..n]).is_err() {
                    break;
                }
                let _ = stdout.flush();
                update_alt_screen(&buf[..n], &alt_screen);
                if let Ok(mut t) = tail.lock() {
                    t.push(&buf[..n]);
                }
                if let Ok(mut g) = ghost.lock() {
                    g.last_output = Instant::now();
                }
            }
        })
    };

    // Keyboard -> router -> shell (or a padd command).
    let master_for_input = Arc::clone(&master);
    std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        let mut router = Router::default();
        let mut session = Session::default();
        let mut fg_cache: Option<(libc::pid_t, bool)> = None;
        let mut history = if suggestions {
            History::load(&shell)
        } else {
            History::empty()
        };
        let mut buf = [0u8; 1024];
        let mut actions = Vec::new();
        while let Ok(n) = read_stdin(&mut buf) {
            if n == 0 {
                break;
            }
            // A program running in the foreground (python, ssh, a full-screen
            // app) gets every key untouched.
            let fg = master_for_input
                .lock()
                .ok()
                .and_then(|m| m.process_group_leader());
            // Cached per foreground group, since the check may run `ps`.
            let shell_in_front = match fg_cache {
                Some((pid, ok)) if Some(pid) == fg => ok,
                _ => {
                    let ok = shell_is_foreground(fg, shell_pid);
                    fg_cache = fg.map(|pid| (pid, ok));
                    ok
                }
            };
            let passthrough = alt_screen.load(Ordering::Relaxed) || !shell_in_front;

            // Right arrow or End takes the grey suggestion; any other key clears it.
            if let Ok(mut g) = ghost.lock()
                && g.shown
            {
                g.shown = false;
                let sfx = g.suffix.take();
                drop(g);
                match sfx {
                    Some(sfx) if ACCEPT_KEYS.contains(&&buf[..n]) => {
                        router.accept(&sfx);
                        send(&mut writer, sfx.as_bytes());
                        continue;
                    }
                    _ => say("\x1b[J"),
                }
            }

            for &b in &buf[..n] {
                router.feed(b, passthrough, &mut actions);
            }
            router.flush(&mut actions);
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
                            Action::Run("/fix") => {
                                let mut cx = Ctx {
                                    shell: &shell,
                                    shell_pid,
                                    session: &mut session,
                                    tail: &tail,
                                };
                                guarded("/fix", &mut writer, |w| handle_fix(w, &mut cx));
                            }
                            Action::Run("/new") => {
                                session.turns.clear();
                                say(
                                    "\r\n\x1b[2mpadd: starting fresh. # won't use your earlier requests.\x1b[0m\r\n",
                                );
                                send(&mut writer, b"\r");
                            }
                            Action::Run("/autocomplete") => {
                                guarded("/autocomplete", &mut writer, |w| {
                                    toggle_ai_autocomplete(&ai_on);
                                    send(w, b"\r");
                                });
                            }
                            Action::Run(c) => {
                                guarded(c, &mut writer, |w| run_command(c, w));
                            }
                            Action::Ask(q) => {
                                let mut cx = Ctx {
                                    shell: &shell,
                                    shell_pid,
                                    session: &mut session,
                                    tail: &tail,
                                };
                                // `#? ...` asks first and explains the command.
                                let (explain, q) = match q.strip_prefix('?') {
                                    Some(rest) => (true, rest.trim()),
                                    None => (false, q.as_str()),
                                };
                                guarded("#", &mut writer, |w| {
                                    handle_ask(q, q, explain, w, &mut cx)
                                });
                            }
                            Action::Submitted(line) => history.add(&line),
                            Action::Entered(line) => {
                                let mark = tail.lock().map(|t| t.line_start()).unwrap_or(0);
                                session.last_run = Some((line, mark));
                            }
                            Action::Forward(_) => unreachable!(),
                        }
                    }
                }
            }
            // Work out the next suggestion before the keys reach the shell, so
            // the painter waits for their echo.
            let line = router.typed().filter(|_| !passthrough);
            let next = line
                .as_deref()
                .filter(|_| suggestions)
                .and_then(|t| history.suggest(t).map(String::from))
                .map(|s| s.chars().take(MAX_GHOST_CHARS).collect::<String>());
            if next.is_none()
                && ai_on.load(Ordering::Relaxed)
                && let Some(l) = &line
                && l.trim().chars().count() >= 2
            {
                let _ = complete_tx.send(l.clone());
            }
            if let Ok(mut g) = ghost.lock() {
                g.line = line;
                g.suffix = next;
                g.since = Instant::now();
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

    // SIGUSR1 from a `padd` typed inside this shell: end the shell and
    // restart, so the user lands in one fresh (possibly upgraded) padd.
    let restart = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGUSR1, Arc::clone(&restart))?;
    let restart_cwd = Arc::new(Mutex::new(None));
    {
        let restart = Arc::clone(&restart);
        let restart_cwd = Arc::clone(&restart_cwd);
        let mut killer = child.clone_killer();
        std::thread::spawn(move || {
            while !restart.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            if let Ok(mut c) = restart_cwd.lock() {
                *c = ai::process_cwd(shell_pid);
            }
            let _ = killer.kill();
        });
    }

    let status = child.wait()?;
    let _ = out.join();
    if restart.load(Ordering::Relaxed) {
        let cwd = restart_cwd.lock().ok().and_then(|mut c| c.take());
        return Ok(Exit::Restart(cwd));
    }
    Ok(Exit::Code(status.exit_code() as i32))
}

/// Called when `padd` is typed inside padd. Asks the padd around this shell
/// to restart, and returns true if it was asked.
pub fn request_restart() -> bool {
    let Some(pid) = std::env::var("PADD_PID")
        .ok()
        .and_then(|p| p.parse::<libc::pid_t>().ok())
        .filter(|p| *p > 1)
    else {
        return false;
    };
    unsafe { libc::kill(pid, libc::SIGUSR1) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_check() {
        let me = std::process::id();
        // Unknown means the shell.
        assert!(shell_is_foreground(None, Some(me)));
        // The shell itself, or its own group, is in front.
        assert!(shell_is_foreground(Some(me as libc::pid_t), Some(me)));
        // A child of ours in front means a program is running.
        let mut child = std::process::Command::new("sleep")
            .arg("2")
            .spawn()
            .unwrap();
        assert!(!shell_is_foreground(
            Some(child.id() as libc::pid_t),
            Some(me)
        ));
        let _ = child.kill();
        let _ = child.wait();
        // Some unrelated process (not our descendant) is not treated as a job.
        assert!(shell_is_foreground(Some(1), Some(me)));
    }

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
