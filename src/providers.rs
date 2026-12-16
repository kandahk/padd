use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Anthropic,
    OpenAI,
    OpenCode,
    Ollama,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 4] =
        [Self::Anthropic, Self::OpenAI, Self::OpenCode, Self::Ollama];

    pub fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic (Claude)",
            Self::OpenAI => "OpenAI",
            Self::OpenCode => "OpenCode Zen",
            Self::Ollama => "Ollama (local models)",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAI => "openai",
            Self::OpenCode => "opencode",
            Self::Ollama => "ollama",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAI => "https://api.openai.com/v1",
            Self::OpenCode => "https://opencode.ai/zen/v1",
            Self::Ollama => "http://localhost:11434",
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, Self::Ollama)
    }

    pub fn key_url(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("https://console.anthropic.com/settings/keys"),
            Self::OpenAI => Some("https://platform.openai.com/api-keys"),
            Self::OpenCode => Some("https://opencode.ai/auth"),
            Self::Ollama => None,
        }
    }

    /// Substrings that mark a fast, cheap model, preferred as the default
    /// because turning English into a shell command should feel instant.
    fn preferred_models(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic => &["haiku", "sonnet"],
            Self::OpenAI | Self::OpenCode => &["mini", "haiku", "flash"],
            Self::Ollama => &["coder", "llama", "qwen"],
        }
    }
}

/// Checks the credentials by listing models, and returns the model ids.
/// Tidies an address typed by the user: adds http:// if missing and drops
/// a trailing slash or API path, so "localhost:11434/v1/" works for Ollama.
pub fn normalize_base_url(kind: ProviderKind, raw: &str) -> String {
    let mut url = raw.trim().to_string();
    if url.is_empty() {
        return kind.default_base_url().to_string();
    }
    if !url.contains("://") {
        url = format!("http://{url}");
    }
    if kind == ProviderKind::Ollama {
        loop {
            let t = url.trim_end_matches('/');
            let stripped = t
                .strip_suffix("/api/tags")
                .or_else(|| t.strip_suffix("/v1"))
                .or_else(|| t.strip_suffix("/api"));
            match stripped {
                Some(s) => url = s.to_string(),
                None => break,
            }
        }
    }
    url.trim_end_matches('/').to_string()
}

/// True for addresses on this machine. Requests to them skip any HTTP proxy,
/// which would otherwise swallow them (a common cause of "can't reach Ollama").
pub fn is_local(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()))
        .is_some_and(|h| h == "localhost" || h == "::1" || h.starts_with("127.") || h == "0.0.0.0")
}

/// An HTTP client for `base_url`, with no proxy for local addresses.
pub fn http_client(base_url: &str, timeout: Duration) -> Result<reqwest::blocking::Client> {
    let mut b = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .user_agent(concat!("padd/", env!("CARGO_PKG_VERSION")));
    if is_local(base_url) {
        b = b.no_proxy();
    }
    Ok(b.build()?)
}

pub fn verify(kind: ProviderKind, base_url: &str, key: Option<&str>) -> Result<Vec<String>> {
    let client = http_client(base_url, Duration::from_secs(15))?;
    let base = base_url.trim_end_matches('/');

    let req = match kind {
        ProviderKind::Anthropic => client
            .get(format!("{base}/v1/models?limit=100"))
            .header("x-api-key", key.unwrap_or_default())
            .header("anthropic-version", "2023-06-01"),
        ProviderKind::OpenAI | ProviderKind::OpenCode => client
            .get(format!("{base}/models"))
            .bearer_auth(key.unwrap_or_default()),
        ProviderKind::Ollama => client.get(format!("{base}/api/tags")),
    };

    let resp = req
        .send()
        .with_context(|| format!("could not reach {base}"))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        bail!("the key was rejected ({status}). Check it and try again.");
    }
    if !status.is_success() {
        bail!("{} answered {status}", kind.label());
    }
    let body: serde_json::Value = resp.json().context("unexpected response")?;
    Ok(parse_models(kind, &body))
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn tidies_addresses() {
        let o = ProviderKind::Ollama;
        assert_eq!(
            normalize_base_url(o, "localhost:11434"),
            "http://localhost:11434"
        );
        assert_eq!(
            normalize_base_url(o, " http://127.0.0.1:11434/v1/ "),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            normalize_base_url(o, "http://box:11434/api/tags"),
            "http://box:11434"
        );
        assert_eq!(normalize_base_url(o, ""), "http://localhost:11434");
        assert!(is_local("http://localhost:11434"));
        assert!(is_local("http://127.0.0.1:11434"));
        assert!(is_local("http://[::1]:11434"));
        assert!(!is_local("https://api.openai.com/v1"));
    }
}

pub fn parse_models(kind: ProviderKind, body: &serde_json::Value) -> Vec<String> {
    let (list, field) = match kind {
        ProviderKind::Ollama => ("models", "name"),
        _ => ("data", "id"),
    };
    let mut models: Vec<String> = body[list]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m[field].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    models.dedup();
    models
}

/// Index of the model to highlight by default.
pub fn default_model_index(kind: ProviderKind, models: &[String]) -> usize {
    for pref in kind.preferred_models() {
        if let Some(i) = models.iter().position(|m| m.to_lowercase().contains(pref)) {
            return i;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openai_style_lists() {
        let body = json!({"data": [{"id": "a"}, {"id": "b-mini"}]});
        let m = parse_models(ProviderKind::OpenAI, &body);
        assert_eq!(m, vec!["a", "b-mini"]);
        assert_eq!(default_model_index(ProviderKind::OpenAI, &m), 1);
    }

    #[test]
    fn parses_ollama_tags() {
        let body = json!({"models": [{"name": "llama3:8b"}, {"name": "qwen2.5-coder"}]});
        let m = parse_models(ProviderKind::Ollama, &body);
        assert_eq!(m.len(), 2);
        assert_eq!(default_model_index(ProviderKind::Ollama, &m), 1);
    }

    #[test]
    fn prefers_haiku_for_anthropic() {
        let m = vec!["claude-opus-x".to_string(), "claude-haiku-x".to_string()];
        assert_eq!(default_model_index(ProviderKind::Anthropic, &m), 1);
    }

    #[test]
    fn provider_round_trips_through_toml() {
        #[derive(Serialize, Deserialize)]
        struct W {
            p: ProviderKind,
        }
        let s = toml::to_string(&W {
            p: ProviderKind::OpenCode,
        })
        .unwrap();
        assert!(s.contains("\"opencode\""));
        let w: W = toml::from_str(&s).unwrap();
        assert_eq!(w.p, ProviderKind::OpenCode);
    }
}
