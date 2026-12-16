use crate::providers::ProviderKind;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub provider: ProviderKind,
    pub model: String,
    /// Overrides the provider's default API address (required for Ollama).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Show grey history suggestions while typing (turn off if you already
    /// use zsh-autosuggestions or fish's built-in ones).
    #[serde(default = "default_true")]
    pub suggestions: bool,
    /// Ask the AI to complete the line when you pause while typing. Off by
    /// default because each pause is a request to your provider.
    #[serde(default)]
    pub ai_autocomplete: bool,
    /// Let `#` and `padd ask` search the web when the AI thinks it needs to.
    /// Off by default because searches cost money and send your request to a
    /// search engine.
    #[serde(default)]
    pub web_search: bool,
}

fn default_true() -> bool {
    true
}

impl Config {
    pub fn base_url(&self) -> String {
        self.base_url
            .clone()
            .unwrap_or_else(|| self.provider.default_base_url().to_string())
    }
}

pub fn dir() -> Result<PathBuf> {
    // Use ~/.config on both macOS and Linux so the file is easy to find.
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .context("could not find your home directory")?;
    Ok(base.join("padd"))
}

pub fn path() -> Result<PathBuf> {
    Ok(dir()?.join("config.toml"))
}

pub fn load() -> Result<Option<Config>> {
    let p = path()?;
    if !p.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    let cfg = toml::from_str(&text).with_context(|| format!("parsing {}", p.display()))?;
    Ok(Some(cfg))
}

pub fn save(cfg: &Config) -> Result<()> {
    std::fs::create_dir_all(dir()?)?;
    let p = path()?;
    std::fs::write(&p, toml::to_string_pretty(cfg)?)
        .with_context(|| format!("writing {}", p.display()))?;
    Ok(())
}
