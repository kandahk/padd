use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Anthropic,
    OpenAI,
    OpenCode,
    Google,
    OpenRouter,
    Vercel,
    Ollama,
    /// Any server that speaks the OpenAI chat completions format: LiteLLM,
    /// Portkey, Cloudflare AI Gateway, Groq, Together, LM Studio and others.
    Custom,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 8] = [
        Self::Anthropic,
        Self::OpenAI,
        Self::Google,
        Self::OpenRouter,
        Self::Vercel,
        Self::OpenCode,
        Self::Ollama,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic (Claude)",
            Self::OpenAI => "OpenAI",
            Self::OpenCode => "OpenCode Zen",
            Self::Google => "Google (Gemini)",
            Self::OpenRouter => "OpenRouter (one key, hundreds of models)",
            Self::Vercel => "Vercel AI Gateway",
            Self::Ollama => "Ollama (local models)",
            Self::Custom => "Other OpenAI-compatible (LiteLLM, Groq, LM Studio, ...)",
        }
    }

    /// A short name for messages ("Checking with OpenRouter...").
    pub fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAI => "OpenAI",
            Self::OpenCode => "OpenCode Zen",
            Self::Google => "Google",
            Self::OpenRouter => "OpenRouter",
            Self::Vercel => "Vercel AI Gateway",
            Self::Ollama => "Ollama",
            Self::Custom => "your server",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAI => "openai",
            Self::OpenCode => "opencode",
            Self::Google => "google",
            Self::OpenRouter => "openrouter",
            Self::Vercel => "vercel",
            Self::Ollama => "ollama",
            Self::Custom => "custom",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAI => "https://api.openai.com/v1",
            Self::OpenCode => "https://opencode.ai/zen/v1",
            Self::Google => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Vercel => "https://ai-gateway.vercel.sh/v1",
            Self::Ollama => "http://localhost:11434",
            Self::Custom => "http://localhost:4000/v1",
        }
    }

    /// Whether a key is required. A custom server may not need one, so
    /// padd asks for it there but lets it stay empty.
    pub fn needs_key(self) -> bool {
        !matches!(self, Self::Ollama | Self::Custom)
    }

    /// Whether padd asks for a key at all (required or optional).
    pub fn takes_key(self) -> bool {
        self != Self::Ollama
    }

    /// Whether padd asks for the server's address during setup.
    pub fn asks_address(self) -> bool {
        matches!(self, Self::Ollama | Self::Custom)
    }

    pub fn key_url(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("https://console.anthropic.com/settings/keys"),
            Self::OpenAI => Some("https://platform.openai.com/api-keys"),
            Self::OpenCode => Some("https://opencode.ai/auth"),
            Self::Google => Some("https://aistudio.google.com/apikey"),
            Self::OpenRouter => Some("https://openrouter.ai/settings/keys"),
            Self::Vercel => {
                Some("https://vercel.com/d?to=%2F%5Bteam%5D%2F%7E%2Fai-gateway%2Fapi-keys")
            }
            Self::Ollama | Self::Custom => None,
        }
    }

    /// Substrings that mark a fast, cheap model, preferred as the default
    /// because turning English into a shell command should feel instant.
    fn preferred_models(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic => &["haiku", "sonnet"],
            Self::OpenAI | Self::OpenCode | Self::Custom => &["mini", "haiku", "flash"],
            Self::Google => &["flash-lite", "flash"],
            // Gateways list models from many labs as "lab/model".
            Self::OpenRouter | Self::Vercel => {
                &["claude-haiku", "gemini-2.5-flash", "mini", "flash"]
            }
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
    if kind == ProviderKind::Custom {
        // People often paste the full endpoint.
        let t = url.trim_end_matches('/');
        if let Some(s) = t.strip_suffix("/chat/completions") {
            url = s.to_string();
        }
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
        ProviderKind::Ollama => client.get(format!("{base}/api/tags")),
        _ => {
            let r = client.get(format!("{base}/models"));
            match key {
                Some(k) => r.bearer_auth(k),
                None => r,
            }
        }
    };

    // These gateways list models without looking at the key, so ask them
    // about the key itself first.
    let key_check = match kind {
        ProviderKind::OpenRouter => Some(format!("{base}/key")),
        ProviderKind::Vercel => Some(format!("{base}/credits")),
        _ => None,
    };
    if let Some(url) = key_check {
        let resp = client
            .get(url)
            .bearer_auth(key.unwrap_or_default())
            .send()
            .with_context(|| format!("could not reach {base}"))?;
        if resp.status().as_u16() == 401 {
            bail!(
                "the key was rejected ({}). Check it and try again.",
                resp.status()
            );
        }
    }

    let resp = req
        .send()
        .with_context(|| format!("could not reach {base}"))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        bail!("the key was rejected ({status}). Check it and try again.");
    }
    let body: serde_json::Value = match resp.json() {
        Ok(b) => b,
        Err(_) if !status.is_success() => bail!("{} answered {status}", kind.name()),
        Err(e) => return Err(e).context("unexpected response"),
    };
    if !status.is_success() {
        // Gemini answers a bad key with 400 "Please pass a valid API key".
        let msg = body["error"]["message"].as_str().unwrap_or_default();
        if msg.to_lowercase().contains("api key") {
            bail!("the key was rejected ({msg}). Check it and try again.");
        }
        if msg.is_empty() {
            bail!("{} answered {status}", kind.name());
        }
        bail!("{} answered {status}: {msg}", kind.name());
    }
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
        let c = ProviderKind::Custom;
        assert_eq!(
            normalize_base_url(c, "localhost:4000/v1/chat/completions"),
            "http://localhost:4000/v1"
        );
        assert_eq!(
            normalize_base_url(c, "https://gateway.example.com/v1/"),
            "https://gateway.example.com/v1"
        );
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
    if kind == ProviderKind::Google {
        // Gemini lists ids as "models/gemini-...", along with embedding,
        // image and speech models that can't chat.
        models = models
            .into_iter()
            .map(|m| m.strip_prefix("models/").map(String::from).unwrap_or(m))
            .filter(|m| {
                (m.starts_with("gemini") || m.starts_with("gemma"))
                    && !["embedding", "tts", "image", "audio", "live"]
                        .iter()
                        .any(|bad| m.contains(bad))
            })
            .collect();
    }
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
    fn tidies_gemini_models() {
        let body = json!({"data": [
            {"id": "models/gemini-2.5-pro"},
            {"id": "models/gemini-2.5-flash"},
            {"id": "models/gemini-embedding-001"},
            {"id": "models/imagen-4.0-generate-001"},
            {"id": "models/gemini-2.5-flash-preview-tts"},
        ]});
        let m = parse_models(ProviderKind::Google, &body);
        assert_eq!(m, vec!["gemini-2.5-pro", "gemini-2.5-flash"]);
        assert_eq!(default_model_index(ProviderKind::Google, &m), 1);
    }

    #[test]
    fn gateways_prefer_a_fast_model() {
        let m = vec![
            "anthropic/claude-opus-4.5".to_string(),
            "openai/gpt-5".to_string(),
            "anthropic/claude-haiku-4.5".to_string(),
        ];
        assert_eq!(default_model_index(ProviderKind::OpenRouter, &m), 2);
    }

    #[test]
    fn every_provider_round_trips() {
        #[derive(Serialize, Deserialize)]
        struct W {
            p: ProviderKind,
        }
        for p in ProviderKind::ALL {
            let s = toml::to_string(&W { p }).unwrap();
            assert!(s.contains(&format!("\"{}\"", p.id())), "{s}");
            assert_eq!(toml::from_str::<W>(&s).unwrap().p, p);
        }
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
