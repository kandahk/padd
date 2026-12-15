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

fn main() -> Result<()> {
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
            // First run, or credentials missing: ask the user to log in.
            if !login::is_ready()? {
                println!("Welcome to padd. Let's connect an AI provider first.\n");
                if login::run()?.is_none() {
                    println!("padd needs a provider to work. Run `padd` again when you're ready.");
                    return Ok(());
                }
                println!();
            }
            if let Some(cfg) = config::load()? {
                println!(
                    "padd is running your shell ({} · {}). Start a line with # to ask in plain English, or /help. Type `exit` to leave.",
                    cfg.provider.label(),
                    cfg.model
                );
            }
            let code = shell::run()?;
            std::process::exit(code);
        }
    }
    Ok(())
}

fn ask(question: &str) -> Result<()> {
    use std::io::Write;
    let client = llm::Client::load()?;
    let messages = [llm::Message {
        role: llm::Role::User,
        content: question.to_string(),
    }];
    let req = llm::Request {
        system: "You are a helpful assistant inside a terminal. Keep answers short and use plain text.",
        messages: &messages,
        max_tokens: 1024,
    };
    let mut out = std::io::stdout();
    client.stream(&req, &mut |t| {
        let _ = out.write_all(t.as_bytes());
        let _ = out.flush();
    })?;
    println!();
    Ok(())
}
