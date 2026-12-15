mod config;
mod login;
mod providers;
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
    Login,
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
                    "padd is running your shell ({} · {}). AI commands with `#` are coming soon. Type `exit` to leave padd.",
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
