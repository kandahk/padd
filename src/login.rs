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

pub fn run() -> Result<Config> {
    let theme = ColorfulTheme::default();
    let labels: Vec<&str> = ProviderKind::ALL.iter().map(|p| p.label()).collect();
    let current = config::load().ok().flatten();
    let default = current
        .as_ref()
        .and_then(|c| ProviderKind::ALL.iter().position(|p| *p == c.provider))
        .unwrap_or(0);

    let idx = Select::with_theme(&theme)
        .with_prompt("Which AI provider do you want to use?")
        .items(&labels)
        .default(default)
        .interact()?;
    let kind = ProviderKind::ALL[idx];

    let base_url = if kind == ProviderKind::Ollama {
        let url: String = Input::with_theme(&theme)
            .with_prompt("Ollama address")
            .default(kind.default_base_url().to_string())
            .interact_text()?;
        Some(url)
    } else {
        None
    };
    let effective_url = base_url
        .clone()
        .unwrap_or_else(|| kind.default_base_url().to_string());

    // Switching back to a provider used before: offer the saved key.
    let mut saved = if kind.needs_key() {
        secrets::get(kind.id())?.filter(|_| {
            Confirm::with_theme(&theme)
                .with_prompt(format!("Use your saved {} key?", kind.label()))
                .default(true)
                .interact()
                .unwrap_or(false)
        })
    } else {
        None
    };

    let mut attempts = 0;
    let (key, models) = loop {
        attempts += 1;
        let key = if let Some(k) = saved.take() {
            Some(k)
        } else if kind.needs_key() {
            if let Some(url) = kind.key_url() {
                println!("  Get a key at {url}");
            }
            let k = Password::with_theme(&theme)
                .with_prompt(format!("{} API key", kind.label()))
                .interact()?;
            Some(k.trim().to_string())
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
                    bail!(
                        "is Ollama running? Start it with `ollama serve`, then run `padd login`."
                    );
                }
                if attempts >= 3 {
                    bail!(
                        "could not connect to {}. Run `padd login` to try again.",
                        kind.label()
                    );
                }
            }
        }
    };

    if models.is_empty() {
        if kind == ProviderKind::Ollama {
            bail!("Ollama has no models yet. Run `ollama pull <model>` and then `padd login`.");
        }
        bail!("{} returned no models for this key.", kind.label());
    }
    let model_idx = FuzzySelect::with_theme(&theme)
        .with_prompt("Model (type to filter; a fast one is best for commands)")
        .items(&models)
        .default(providers::default_model_index(kind, &models))
        .interact()?;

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
    };
    config::save(&cfg)?;
    println!("  Using {} with {}.", kind.label(), cfg.model);
    Ok(cfg)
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
