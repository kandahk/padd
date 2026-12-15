use crate::config::{self, Config};
use crate::providers::{self, ProviderKind};
use crate::secrets::{self, Stored};
use anyhow::{Result, bail};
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

/// Asks for provider, key and model. Returns None if the user pressed Esc
/// (or left the key empty), in which case nothing is changed.
pub fn run() -> Result<Option<Config>> {
    let theme = ColorfulTheme::default();
    let current = config::load().ok().flatten();
    let labels: Vec<String> = ProviderKind::ALL
        .iter()
        .map(|p| match &current {
            Some(c) if c.provider == *p => format!("{}  (current · {})", p.label(), c.model),
            _ => p.label().to_string(),
        })
        .collect();
    let default = current
        .as_ref()
        .and_then(|c| ProviderKind::ALL.iter().position(|p| *p == c.provider))
        .unwrap_or(0);

    let Some(idx) = Select::with_theme(&theme)
        .with_prompt("Which AI provider do you want to use? (Esc to cancel)")
        .items(&labels)
        .default(default)
        .interact_opt()?
    else {
        return Ok(None);
    };
    let kind = ProviderKind::ALL[idx];

    let base_url = if kind == ProviderKind::Ollama {
        let url: String = Input::with_theme(&theme)
            .with_prompt("Ollama address")
            .default(kind.default_base_url().to_string())
            .interact_text()?;
        Some(url.trim().to_string())
    } else {
        None
    };
    let effective_url = base_url
        .clone()
        .unwrap_or_else(|| kind.default_base_url().to_string());

    // Switching back to a provider used before: offer the saved key.
    let mut saved = None;
    if kind.needs_key()
        && let Some(k) = secrets::get(kind.id())?
    {
        match Confirm::with_theme(&theme)
            .with_prompt(format!("Use your saved {} key?", kind.label()))
            .default(true)
            .interact_opt()?
        {
            None => return Ok(None),
            Some(true) => saved = Some(k),
            Some(false) => {}
        }
    }

    let (key, models) = loop {
        let key = if let Some(k) = saved.take() {
            Some(k)
        } else if kind.needs_key() {
            if let Some(url) = kind.key_url() {
                println!("  Get a key at {url}");
            }
            let k = Password::with_theme(&theme)
                .with_prompt(format!("{} API key (leave empty to cancel)", kind.label()))
                .allow_empty_password(true)
                .interact()?;
            let k = clean_key(&k);
            if k.is_empty() {
                return Ok(None);
            }
            Some(k)
        } else {
            None
        };
        print!("  Checking with {}... ", kind.label());
        let _ = std::io::Write::flush(&mut std::io::stdout());
        match providers::verify(kind, &effective_url, key.as_deref()) {
            Ok(models) => {
                println!("ok");
                break (key, models);
            }
            Err(e) => {
                println!("failed: {e:#}");
                if !kind.needs_key() {
                    bail!("is Ollama running? Start it with `ollama serve`, then try again.");
                }
                // Loop to ask for the key again; an empty key cancels.
            }
        }
    };

    if models.is_empty() {
        if kind == ProviderKind::Ollama {
            bail!("Ollama has no models yet. Run `ollama pull <model>` and then try again.");
        }
        bail!("{} returned no models for this key.", kind.label());
    }
    let default_model = current
        .as_ref()
        .filter(|c| c.provider == kind)
        .and_then(|c| models.iter().position(|m| *m == c.model))
        .unwrap_or_else(|| providers::default_model_index(kind, &models));
    let Some(model_idx) = FuzzySelect::with_theme(&theme)
        .with_prompt("Model (type to filter, Esc to cancel; a fast one is best for commands)")
        .items(&models)
        .default(default_model)
        .interact_opt()?
    else {
        return Ok(None);
    };

    if let Some(k) = &key {
        match secrets::set(kind.id(), k)? {
            Stored::Keychain => println!("  Key saved to your system keychain."),
            Stored::File(p) => println!(
                "  No system keychain found, so the key was saved to {} (readable only by you).",
                p.display()
            ),
        }
    }

    let cfg = Config {
        provider: kind,
        model: models[model_idx].clone(),
        base_url,
        // Keep the user's choice when switching providers.
        suggestions: current.as_ref().is_none_or(|c| c.suggestions),
        ai_autocomplete: current.as_ref().is_some_and(|c| c.ai_autocomplete),
    };
    config::save(&cfg)?;
    println!("  Using {} with {}.", kind.label(), cfg.model);
    Ok(Some(cfg))
}

/// Says what stayed in place after a cancelled login.
pub fn print_cancelled() {
    match config::load().ok().flatten() {
        Some(c) => println!(
            "  Cancelled. Still using {} with {}.",
            c.provider.label(),
            c.model
        ),
        None => println!("  Cancelled."),
    }
}

pub fn logout() -> Result<()> {
    match config::load()? {
        Some(cfg) => {
            secrets::delete(cfg.provider.id())?;
            println!("Removed saved credentials for {}.", cfg.provider.label());
        }
        None => println!("Not logged in."),
    }
    Ok(())
}

pub fn status() -> Result<()> {
    match config::load()? {
        Some(cfg) => {
            let key = if !cfg.provider.needs_key() {
                "not needed"
            } else if secrets::get(cfg.provider.id())?.is_some() {
                "saved"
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
        }
        None => println!("Not logged in. Run `padd` or `padd login`."),
    }
    println!("Config:   {}", config::path()?.display());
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
