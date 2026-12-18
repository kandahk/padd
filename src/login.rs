use crate::config::{self, Config};
use crate::providers::{self, ProviderKind};
use crate::secrets::{self, Stored};
use anyhow::Result;
use dialoguer::{Confirm, FuzzySelect, Input, Password, Select, theme::ColorfulTheme};

/// True when a provider is configured and (if it needs one) its key is saved.
pub fn is_ready() -> Result<bool> {
    let Some(cfg) = config::load()? else {
        return Ok(false);
    };
    if cfg.provider.needs_key() {
        return Ok(secrets::get(cfg.provider.id())?.is_some());
    }
    Ok(true)
}

/// Cleans a pasted API key. Terminals wrap pastes in bracketed-paste
/// markers (ESC[200~ ... ESC[201~) when the shell asked for them, and those
/// can land inside the key, which then breaks the HTTP header.
pub fn clean_key(raw: &str) -> String {
    raw.replace("\x1b[200~", "")
        .replace("\x1b[201~", "")
        .replace("[200~", "")
        .replace("[201~", "")
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .collect()
}

/// What happened in one provider's setup.
enum Setup {
    Done(Config),
    /// Go back to the provider list.
    Back,
    Cancel,
}

/// Asks for provider, key and model. Returns None if the user pressed Esc
/// (or left the key empty), in which case nothing is changed. A failed
/// check never ends the flow: the user can retry, pick another provider or
/// cancel.
pub fn run() -> Result<Option<Config>> {
    let theme = ColorfulTheme::default();
    let current = config::load().ok().flatten();
    let mut last_choice = None;
    loop {
        let labels: Vec<String> = ProviderKind::ALL
            .iter()
            .map(|p| match &current {
                Some(c) if c.provider == *p => format!("{}  (current · {})", p.label(), c.model),
                _ => p.label().to_string(),
            })
            .collect();
        let default = last_choice
            .or_else(|| {
                current
                    .as_ref()
                    .and_then(|c| ProviderKind::ALL.iter().position(|p| *p == c.provider))
            })
            .unwrap_or(0);
        let Some(idx) = Select::with_theme(&theme)
            .with_prompt("Which AI provider do you want to use? (Esc to cancel)")
            .items(&labels)
            .default(default)
            .interact_opt()?
        else {
            return Ok(None);
        };
        last_choice = Some(idx);
        match setup(ProviderKind::ALL[idx], current.as_ref(), &theme)? {
            Setup::Done(cfg) => return Ok(Some(cfg)),
            Setup::Back => continue,
            Setup::Cancel => return Ok(None),
        }
    }
}

/// After a failure: try again, go back to the provider list, or cancel.
/// `extra` adds options before "Pick another provider"; returns the index
/// among them, or Err(setup) for back/cancel.
fn after_failure(theme: &ColorfulTheme, extra: &[&str]) -> Result<Result<usize, Setup>> {
    let mut items: Vec<&str> = extra.to_vec();
    items.push("Pick another provider");
    items.push("Cancel");
    let choice = Select::with_theme(theme)
        .with_prompt("What now?")
        .items(&items)
        .default(0)
        .interact_opt()?;
    Ok(match choice {
        Some(i) if i < extra.len() => Ok(i),
        Some(i) if i == extra.len() => Err(Setup::Back),
        _ => Err(Setup::Cancel),
    })
}

fn setup(kind: ProviderKind, current: Option<&Config>, theme: &ColorfulTheme) -> Result<Setup> {
    let same = current.filter(|c| c.provider == kind);

    let mut base_url = None;
    let mut ask_address = kind.asks_address();

    // Switching back to a provider used before: offer the saved key.
    let mut saved = None;
    if kind.takes_key()
        && let Some(k) = secrets::get(kind.id()).unwrap_or_else(|e| {
            println!("  Could not read the saved key: {e:#}");
            None
        })
    {
        match Confirm::with_theme(theme)
            .with_prompt(format!("Use your saved {} key?", kind.name()))
            .default(true)
            .interact_opt()?
        {
            None => return Ok(Setup::Cancel),
            Some(true) => saved = Some(k),
            Some(false) => {}
        }
    }

    let (key, models) = loop {
        if ask_address {
            let start = base_url
                .clone()
                .or_else(|| same.and_then(|c| c.base_url.clone()))
                .unwrap_or_else(|| kind.default_base_url().to_string());
            let prompt = if kind == ProviderKind::Custom {
                "Server address (its OpenAI-compatible base URL, usually ending in /v1)"
            } else {
                "Ollama address"
            };
            let url: String = Input::with_theme(theme)
                .with_prompt(prompt)
                .default(start)
                .interact_text()?;
            base_url = Some(providers::normalize_base_url(kind, &url));
            ask_address = false;
        }
        let effective_url = base_url
            .clone()
            .unwrap_or_else(|| kind.default_base_url().to_string());

        let key = if let Some(k) = saved.take() {
            Some(k)
        } else if kind.needs_key() {
            if let Some(url) = kind.key_url() {
                println!("  Get a key at {url}");
            }
            let k = Password::with_theme(theme)
                .with_prompt(format!("{} API key (leave empty to cancel)", kind.name()))
                .allow_empty_password(true)
                .interact()?;
            let k = clean_key(&k);
            if k.is_empty() {
                return Ok(Setup::Cancel);
            }
            Some(k)
        } else if kind.takes_key() {
            let k = Password::with_theme(theme)
                .with_prompt("API key (leave empty if the server needs none)")
                .allow_empty_password(true)
                .interact()?;
            Some(clean_key(&k)).filter(|k| !k.is_empty())
        } else {
            None
        };
        print!("  Checking with {}... ", kind.name());
        let _ = std::io::Write::flush(&mut std::io::stdout());
        match providers::verify(kind, &effective_url, key.as_deref()) {
            Ok(models) if !models.is_empty() => {
                println!("ok");
                break (key, models);
            }
            Ok(_) => {
                println!("no models found.");
                if kind == ProviderKind::Ollama {
                    println!(
                        "  Ollama has no models yet. In another terminal, run `ollama pull llama3.2`."
                    );
                } else if kind == ProviderKind::Custom {
                    println!("  The server didn't list any models.");
                } else {
                    println!("  {} returned no models for this key.", kind.name());
                }
                let mut options = vec!["Check again"];
                if kind == ProviderKind::Custom {
                    options.push("Type the model name");
                }
                match after_failure(theme, &options)? {
                    Ok(1) => match ask_model_name(theme)? {
                        Some(m) => break (key, vec![m]),
                        None => saved = key,
                    },
                    Ok(_) => saved = key,
                    Err(s) => return Ok(s),
                }
            }
            Err(e) => {
                println!("failed: {e:#}");
                if kind == ProviderKind::Ollama {
                    println!(
                        "  Is Ollama running? Open the Ollama app, or run `ollama serve` in another terminal."
                    );
                    match after_failure(theme, &["Try again", "Change the address"])? {
                        Ok(0) => {}
                        Ok(_) => ask_address = true,
                        Err(s) => return Ok(s),
                    }
                } else if kind == ProviderKind::Custom {
                    println!(
                        "  Check the address and that the server is running. Some servers don't list models; you can type the name instead."
                    );
                    match after_failure(
                        theme,
                        &["Try again", "Change the address", "Type the model name"],
                    )? {
                        Ok(0) => {}
                        Ok(1) => ask_address = true,
                        Ok(_) => {
                            if let Some(m) = ask_model_name(theme)? {
                                break (key, vec![m]);
                            }
                        }
                        Err(s) => return Ok(s),
                    }
                }
                // With a key: ask for it again; an empty key cancels.
            }
        }
    };

    let default_model = same
        .and_then(|c| models.iter().position(|m| *m == c.model))
        .unwrap_or_else(|| providers::default_model_index(kind, &models));
    let Some(model_idx) = FuzzySelect::with_theme(theme)
        .with_prompt("Model (type to filter, Esc to cancel; a fast one is best for commands)")
        .items(&models)
        .default(default_model)
        .interact_opt()?
    else {
        return Ok(Setup::Cancel);
    };

    if let Some(k) = &key {
        let in_file = secrets::stored_in_file(kind.id());
        let Some(where_idx) = Select::with_theme(theme)
            .with_prompt("Where should padd keep the key?")
            .items([
                "System keychain (safest; macOS may ask for your password after each padd upgrade)",
                "A private file, ~/.config/padd/credentials.toml (readable only by you; never asks)",
            ])
            .default(usize::from(in_file))
            .interact_opt()?
        else {
            return Ok(Setup::Cancel);
        };
        let store = if where_idx == 1 {
            secrets::Store::File
        } else {
            secrets::Store::Keychain
        };
        match secrets::set(kind.id(), k, store) {
            Ok(Stored::Keychain) => println!("  Key saved to your system keychain."),
            Ok(Stored::File(p)) if store == secrets::Store::File => {
                println!("  Key saved to {} (readable only by you).", p.display())
            }
            Ok(Stored::File(p)) => println!(
                "  No system keychain found, so the key was saved to {} (readable only by you).",
                p.display()
            ),
            Err(e) => {
                println!("  Could not save the key: {e:#}");
                return Ok(Setup::Cancel);
            }
        }
    }

    let cfg = Config {
        provider: kind,
        model: models[model_idx].clone(),
        base_url,
        // Keep the user's choice when switching providers.
        suggestions: current.is_none_or(|c| c.suggestions),
        ai_autocomplete: current.is_some_and(|c| c.ai_autocomplete),
        web_search: current.is_some_and(|c| c.web_search),
    };
    config::save(&cfg)?;
    println!("  Using {} with {}.", kind.name(), cfg.model);
    Ok(Setup::Done(cfg))
}

/// For servers that don't list their models. None if left empty.
fn ask_model_name(theme: &ColorfulTheme) -> Result<Option<String>> {
    let m: String = Input::with_theme(theme)
        .with_prompt("Model name (as the server expects it)")
        .allow_empty(true)
        .interact_text()?;
    let m = m.trim().to_string();
    Ok(Some(m).filter(|m| !m.is_empty()))
}

/// Says what stayed in place after a cancelled login.
pub fn print_cancelled() {
    match config::load().ok().flatten() {
        Some(c) => println!(
            "  Cancelled. Still using {} with {}.",
            c.provider.name(),
            c.model
        ),
        None => println!("  Cancelled."),
    }
}

pub fn logout() -> Result<()> {
    match config::load()? {
        Some(cfg) => {
            secrets::delete(cfg.provider.id())?;
            println!("Removed saved credentials for {}.", cfg.provider.name());
        }
        None => println!("Not logged in."),
    }
    Ok(())
}

pub fn status() -> Result<()> {
    match config::load()? {
        Some(cfg) => {
            let key = if !cfg.provider.takes_key() {
                "not needed"
            } else if secrets::get(cfg.provider.id())?.is_some() {
                "saved"
            } else if !cfg.provider.needs_key() {
                "none"
            } else {
                "missing (run `padd login`)"
            };
            println!("Provider: {}", cfg.provider.label());
            println!("Model:    {}", cfg.model);
            println!(
                "Address:  {}",
                cfg.base_url
                    .as_deref()
                    .unwrap_or(cfg.provider.default_base_url())
            );
            println!("Key:      {key}");
            println!(
                "Web:      {}",
                if cfg.web_search {
                    "on (/web)"
                } else {
                    "off (/web)"
                }
            );
        }
        None => println!("Not logged in. Run `padd` or `padd login`."),
    }
    println!("Config:   {}", config::path()?.display());
    Ok(())
}

/// `/web`: lets `#` search the web when the AI thinks it needs to, or turns
/// that off again.
pub fn toggle_web() -> Result<()> {
    use crate::llm;
    let Some(mut cfg) = config::load()? else {
        println!("  Not logged in. Run /provider first.");
        return Ok(());
    };
    if cfg.web_search {
        cfg.web_search = false;
        config::save(&cfg)?;
        println!("  Web search is off. # answers from what the model already knows.");
        return Ok(());
    }

    let label = cfg.provider.name();
    if !llm::native_web_search(cfg.provider) && secrets::get(llm::OLLAMA_WEB_ACCOUNT)?.is_none() {
        println!("  {label} can't search the web by itself, so padd uses Ollama's web search.");
        println!("  It needs a free key: https://ollama.com/settings/keys");
        let theme = ColorfulTheme::default();
        let key = Password::with_theme(&theme)
            .with_prompt("ollama.com key (leave empty to cancel)")
            .allow_empty_password(true)
            .interact()?;
        let key = clean_key(&key);
        if key.is_empty() {
            println!("  Cancelled. Web search stays off.");
            return Ok(());
        }
        print!("  Checking the key... ");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        if let Err(e) = llm::verify_ollama_web_key(&key) {
            println!("failed: {e:#}");
            println!("  Web search stays off.");
            return Ok(());
        }
        println!("ok");
        // Keep it next to the provider's key.
        let store = if secrets::stored_in_file(cfg.provider.id()) || !cfg.provider.needs_key() {
            secrets::Store::File
        } else {
            secrets::Store::Keychain
        };
        secrets::set(llm::OLLAMA_WEB_ACCOUNT, &key, store)?;
    }

    cfg.web_search = true;
    config::save(&cfg)?;
    println!(
        "  Web search is on. When a # request needs current facts, padd lets the AI search the web."
    );
    match cfg.provider {
        ProviderKind::Anthropic => {
            println!(
                "  Anthropic runs the search and charges about $0.01 per search (at most 3 per request)."
            )
        }
        ProviderKind::OpenAI => println!("  OpenAI runs the search and bills it to your key."),
        _ => println!(
            "  Searches go through ollama.com. Your model needs tool calling (for example qwen3 or llama3.1); \
             if it can't, padd answers without the web."
        ),
    }
    println!("  The search engine sees words from your request. Type /web again to turn it off.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clean_key;

    #[test]
    fn strips_paste_markers_and_whitespace() {
        assert_eq!(clean_key("\x1b[200~sk-abc123\x1b[201~"), "sk-abc123");
        assert_eq!(clean_key("[200~sk-abc123[201~\n"), "sk-abc123");
        assert_eq!(clean_key("  sk-abc 123\t"), "sk-abc123");
        assert_eq!(clean_key(""), "");
    }
}
