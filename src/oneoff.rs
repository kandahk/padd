//! `padd # <request>` (or `padd run <request>`): turn one request into a
//! command and run it, without starting the padd shell. Works in scripts
//! and other headless setups too.
//!
//! The command and any prompts go to stderr, so stdout carries only the
//! command's own output (or, with --print, just the command).

use crate::ai::{self, Reply};
use crate::llm::Client;
use crate::risk;
use anyhow::{Result, bail};
use std::io::{IsTerminal, Write};

pub struct Options {
    /// Print the command instead of running it.
    pub print: bool,
    /// Run risky commands without asking.
    pub yes: bool,
}

/// Splits `-p`/`--print` and `-y`/`--yes` out of free-form words, and drops
/// a leading `#`, so `padd # -y clean up logs` and `padd "#list files"` work.
pub fn parse_words(words: &[String]) -> (String, Options) {
    let mut opts = Options {
        print: false,
        yes: false,
    };
    let mut rest = vec![];
    for w in words {
        match w.as_str() {
            "-p" | "--print" => opts.print = true,
            "-y" | "--yes" => opts.yes = true,
            _ => rest.push(w.as_str()),
        }
    }
    let joined = rest.join(" ");
    let request = joined.trim().trim_start_matches('#').trim().to_string();
    (request, opts)
}

/// Asks before a risky step. True means run it.
fn ask_yes(what: &str, cmd: &str, reason: &str) -> Result<bool> {
    eprint!(
        "\x1b[33m⚠ {what} needs a yes because {reason}:\x1b[0m\n  \x1b[1m{cmd}\x1b[0m\n  Run it? [y/N] "
    );
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    let a = answer.trim().to_ascii_lowercase();
    Ok(a == "y" || a == "yes")
}

fn shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
}

pub fn run(request: &str, opts: &Options) -> Result<i32> {
    if request.is_empty() {
        bail!("say what you want after #, for example: padd # 5 largest files here");
    }
    let client = Client::load()?;
    let ctx = ai::Context {
        shell: shell(),
        cwd: std::env::current_dir().ok(),
    };
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let color = std::io::stderr().is_terminal();
    let (dim, yellow, reset) = if color {
        ("\x1b[2m", "\x1b[33m", "\x1b[0m")
    } else {
        ("", "", "")
    };

    let mut steps: Vec<ai::StepRun> = Vec::new();
    let cmd = loop {
        match ai::to_command(&client, &ctx, &[], request, &steps)? {
            Reply::Note(note) => {
                eprintln!("padd: {}", note.replace('\n', "\n      "));
                // An answer after steps means the task is done.
                return Ok(if steps.is_empty() { 1 } else { 0 });
            }
            Reply::Command(c) if c.is_empty() => {
                bail!("the model returned nothing. Try rewording.")
            }
            Reply::Command(c) => break c,
            // --print can't run steps, so it prints the first one.
            Reply::Step(c) if opts.print => break c,
            Reply::Step(c) => {
                if steps.len() >= ai::MAX_STEPS {
                    eprintln!("padd: stopped after {} steps.", ai::MAX_STEPS);
                    return Ok(1);
                }
                let n = steps.len() + 1;
                if let Some(reason) = risk::check(&c) {
                    if opts.yes {
                        eprintln!(
                            "{yellow}step {n}: {}{reset}  (risky: {reason}; running because of --yes)",
                            c.replace('\n', "\n    ")
                        );
                    } else if !opts.yes
                        && !(interactive && ask_yes(&format!("step {n}"), &c, reason)?)
                    {
                        if !interactive {
                            eprintln!(
                                "padd: not running step {n} `{c}` because {reason}. Pass --yes to allow it."
                            );
                            return Ok(2);
                        }
                        eprintln!("Stopped.");
                        return Ok(1);
                    }
                } else {
                    eprintln!("{dim}step {n}: {}{reset}", c.replace('\n', "\n    "));
                }
                let mut err = std::io::stderr();
                let out = crate::agent::run_step(
                    &shell(),
                    ctx.cwd.as_deref(),
                    &c,
                    &mut |b| {
                        let _ = err.write_all(b);
                        let _ = err.flush();
                    },
                    &mut || false,
                )?;
                if out.needs_newline {
                    eprintln!();
                }
                steps.push(ai::StepRun {
                    command: c,
                    output: out.output,
                    code: out.code,
                });
            }
        }
    };

    if opts.print {
        println!("{cmd}");
        return Ok(0);
    }

    match risk::check(&cmd) {
        None => eprintln!("{dim}→ {cmd}{reset}"),
        Some(reason) if opts.yes => {
            eprintln!("{yellow}→ {cmd}{reset}  (risky: {reason}; running because of --yes)")
        }
        Some(reason) if interactive => {
            eprint!(
                "\x1b[33m⚠ This command needs a yes because {reason}:\x1b[0m\n  \x1b[1m{cmd}\x1b[0m\n"
            );
            let mut explained = false;
            loop {
                if explained {
                    eprint!("  Run it? [y/N] ");
                } else {
                    eprint!("  Run it? [y/N, ? to explain] ");
                }
                let _ = std::io::stderr().flush();
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                let answer = answer.trim().to_ascii_lowercase();
                if answer == "?" && !explained {
                    eprint!("{dim}  ");
                    let res = ai::explain(&client, &ctx, &cmd, &mut |t| {
                        eprint!("{}", t.replace('\n', "\n  "));
                        let _ = std::io::stderr().flush();
                    });
                    eprintln!("{reset}");
                    if let Err(e) = res {
                        eprintln!("  could not explain: {e:#}");
                    }
                    explained = true;
                    continue;
                }
                if answer != "y" && answer != "yes" {
                    eprintln!("Not run.");
                    return Ok(1);
                }
                break;
            }
        }
        Some(reason) => {
            eprintln!("padd: not running `{cmd}` because {reason}.");
            eprintln!("padd: pass --yes to allow risky commands, or --print to just print it.");
            return Ok(2);
        }
    }

    let status = std::process::Command::new(shell())
        .arg("-c")
        .arg(&cmd)
        .status()?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &[&str]) -> Vec<String> {
        s.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn parses_hash_forms_and_flags() {
        let (r, o) = parse_words(&words(&["#", "5", "largest", "files"]));
        assert_eq!(r, "5 largest files");
        assert!(!o.print && !o.yes);
        let (r, _) = parse_words(&words(&["#5", "largest"]));
        assert_eq!(r, "5 largest");
        let (r, o) = parse_words(&words(&["#", "-y", "clean", "logs", "--print"]));
        assert_eq!(r, "clean logs");
        assert!(o.print && o.yes);
    }
}
