mod ai;
mod config;
mod input;
mod llm;
mod login;
mod providers;
mod risk;
mod secrets;
mod shell;

use anyhow::Result;
use clap::{Parser, Subcommand};

/// padd: an AI-assisted terminal. Bring your own key.
#[derive(Parser)]
#[command(name = "padd", version, about)]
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
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Login) => {
            login::run()?;
        }
        Some(Command::Ask { question }) => ask(&question.join(" "))?,
        Some(Command::Logout) => login::logout()?,
        Some(Command::Status) => login::status()?,
        None => {
            // First run, or credentials missing: ask the user to log in.
            if !login::is_ready()? {
                println!("Welcome to padd. Let's connect an AI provider first.\n");
                login::run()?;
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
