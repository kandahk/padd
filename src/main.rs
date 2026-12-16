mod agent;
mod ai;
mod config;
mod input;
mod llm;
mod login;
mod oneoff;
mod providers;
mod risk;
mod secrets;
mod shell;
mod suggest;
mod tail;

use anyhow::Result;
use clap::{Parser, Subcommand};

/// padd: an AI-assisted terminal. Bring your own key.
///
/// Run `padd` to start your shell inside padd, or `padd # <request>` to turn
/// one request into a command and run it.
#[derive(Parser)]
#[command(name = "padd", version, about, long_about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Choose a provider and save its credentials
    #[command(alias = "provider")]
    Login,
    /// Ask the current model a question and stream the answer
    Ask {
        /// Your question
        #[arg(required = true, trailing_var_arg = true)]
        question: Vec<String>,
    },
    /// Remove saved credentials for the current provider
    Logout,
    /// Show the current provider, model and config path
    Status,
    /// Turn a plain-English request into a command and run it (same as `padd # ...`)
    #[command(alias = "do")]
    Run {
        /// Print the command instead of running it
        #[arg(short, long)]
        print: bool,
        /// Run risky commands without asking (for scripts)
        #[arg(short, long)]
        yes: bool,
        /// What you want to do
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        request: Vec<String>,
    },
    #[command(external_subcommand)]
    Other(Vec<String>),
}

fn main() {
    // Errors become one short line, never a raw Rust error or backtrace.
    if let Err(e) = run() {
        eprintln!("padd: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Login) => {
            if login::run()?.is_none() {
                login::print_cancelled();
            }
        }
        Some(Command::Ask { question }) => ask(&question.join(" "))?,
        Some(Command::Logout) => login::logout()?,
        Some(Command::Status) => login::status()?,
        Some(Command::Run {
            print,
            yes,
            request,
        }) => {
            let (request, mut opts) = oneoff::parse_words(&request);
            opts.print |= print;
            opts.yes |= yes;
            std::process::exit(oneoff::run(&request, &opts)?);
        }
        Some(Command::Other(words)) => {
            if !words[0].starts_with('#') {
                eprintln!(
                    "padd: unknown command `{}`. Try `padd --help`, or `padd # {}` to ask in plain English.",
                    words[0],
                    words.join(" ")
                );
                std::process::exit(2);
            }
            let (request, opts) = oneoff::parse_words(&words);
            std::process::exit(oneoff::run(&request, &opts)?);
        }
        None => {
            // Starting padd inside padd stacks a second copy on the same
            // terminal, which confuses both. Say so instead.
            // Restart the outer one instead, so there's only ever one.
            if std::env::var_os("PADD").is_some_and(|v| v == "1") {
                if shell::request_restart() {
                    println!("Restarting padd…");
                } else {
                    println!(
                        "You're already inside padd. Type `exit` to leave it, or `/help` for its commands."
                    );
                }
                return Ok(());
            }
            // First run, or credentials missing: offer to log in. padd starts
            // either way, so a failed or skipped login never ends it.
            let ready = login::is_ready().unwrap_or_else(|e| {
                println!("padd: {e:#}");
                false
            });
            if !ready {
                println!("Welcome to padd. Let's connect an AI provider first.\n");
                match login::run() {
                    Ok(Some(_)) => println!(),
                    Ok(None) => println!("  Skipped for now.\n"),
                    Err(e) => println!("  padd: {e:#}\n"),
                }
            }
            match config::load() {
                Ok(Some(cfg)) if login::is_ready().unwrap_or(false) => println!(
                    "padd is running your shell ({} · {}). Start a line with # to ask in plain English, or /help. Type `exit` to leave.",
                    cfg.provider.label(),
                    cfg.model
                ),
                Ok(_) => println!(
                    "padd is running your shell, but no AI provider is set yet. Type /provider to set one. Type `exit` to leave."
                ),
                Err(e) => println!(
                    "padd is running your shell, but its settings couldn't be read ({e:#}). Type /provider to set them again."
                ),
            }
            match shell::run()? {
                shell::Exit::Code(code) => std::process::exit(code),
                shell::Exit::Restart(cwd) => restart(cwd),
            }
        }
    }
    Ok(())
}

/// Replaces this process with a fresh `padd` from PATH (so an upgraded
/// version is picked up), in the folder the shell was in.
fn restart(cwd: Option<std::path::PathBuf>) -> ! {
    use std::os::unix::process::CommandExt;
    if let Some(dir) = cwd {
        let _ = std::env::set_current_dir(dir);
    }
    let err = std::process::Command::new("padd").exec();
    // Fall back to this same binary if `padd` isn't on PATH.
    let err = match std::env::current_exe() {
        Ok(me) => std::process::Command::new(me).exec(),
        Err(_) => err,
    };
    eprintln!("padd: could not restart: {err}");
    std::process::exit(1);
}

fn ask(question: &str) -> Result<()> {
    use std::io::Write;
    let client = llm::Client::load()?;
    let messages = [llm::Message {
        role: llm::Role::User,
        content: question.to_string(),
    }];
    let mut system =
        "You are a helpful assistant inside a terminal. Keep answers short and use plain text."
            .to_string();
    if ai::mentions_padd([question]) {
        system.push_str("\n\n");
        system.push_str(&ai::about_padd());
    }
    if client.web_enabled() {
        system.push_str("\nYou can search the web when the question needs current facts. Mention the sources you used.");
    }
    let req = llm::Request {
        system: &system,
        messages: &messages,
        max_tokens: 1024,
        web: true,
    };
    let mut out = std::io::stdout();
    client.stream(&req, &mut |t| {
        let _ = out.write_all(t.as_bytes());
        let _ = out.flush();
    })?;
    println!();
    Ok(())
}
