//! One interface for every provider. Anthropic has its own Messages API;
//! OpenAI, OpenCode Zen and Ollama all speak the OpenAI chat completions
//! format, so they share one adapter.

use crate::config::Config;
use crate::providers::ProviderKind;
use crate::secrets;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    #[allow(dead_code)] // used for follow-up turns in step 3
    Assistant,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

pub struct Request<'a> {
    pub system: &'a str,
    pub messages: &'a [Message],
    pub max_tokens: u32,
}

pub struct Client {
    cfg: Config,
    key: Option<String>,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn from_config(cfg: Config) -> Result<Self> {
        let key = if cfg.provider.needs_key() {
            Some(
                secrets::get(cfg.provider.id())?
                    .context("no API key saved. Run `padd login` or `/provider`.")?,
            )
        } else {
            None
        };
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("padd/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { cfg, key, http })
    }

    pub fn load() -> Result<Self> {
        let cfg = crate::config::load()?.context("not logged in. Run `padd login`.")?;
        Self::from_config(cfg)
    }

    /// Sends the request and calls `on_text` with each piece of the reply as
    /// it streams in. Returns the full reply.
    pub fn stream(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        match self.cfg.provider {
            ProviderKind::Anthropic => self.anthropic(req, on_text),
            _ => self.openai_compatible(req, on_text),
        }
    }

    fn base_url(&self) -> String {
        let base = self.cfg.base_url();
        let base = base.trim_end_matches('/');
        match self.cfg.provider {
            // Ollama serves the OpenAI format under /v1.
            ProviderKind::Ollama => format!("{base}/v1"),
            _ => base.to_string(),
        }
    }

    fn anthropic(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let body = json!({
            "model": self.cfg.model,
            "max_tokens": req.max_tokens,
            "system": req.system,
            "stream": true,
            "messages": req.messages.iter()
                .map(|m| json!({"role": m.role.as_str(), "content": m.content}))
                .collect::<Vec<_>>(),
        });
        let resp = self
            .http
            .post(format!("{}/v1/messages", self.base_url()))
            .header("x-api-key", self.key.as_deref().unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .context("could not reach Anthropic")?;
        read_sse(check(resp)?, on_text, |v| {
            if v["type"] == "error" {
                return Err(anyhow::anyhow!(
                    "{}",
                    v["error"]["message"].as_str().unwrap_or("error")
                ));
            }
            Ok((v["type"] == "content_block_delta")
                .then(|| v["delta"]["text"].as_str().map(String::from))
                .flatten())
        })
    }

    fn openai_compatible(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let mut messages = vec![json!({"role": "system", "content": req.system})];
        messages.extend(
            req.messages
                .iter()
                .map(|m| json!({"role": m.role.as_str(), "content": m.content})),
        );
        let body = json!({
            "model": self.cfg.model,
            "max_tokens": req.max_tokens,
            "stream": true,
            "messages": messages,
        });
        let mut r = self
            .http
            .post(format!("{}/chat/completions", self.base_url()))
            .json(&body);
        if let Some(k) = &self.key {
            r = r.bearer_auth(k);
        }
        let resp = r
            .send()
            .with_context(|| format!("could not reach {}", self.cfg.provider.label()))?;
        read_sse(check(resp)?, on_text, |v| {
            if let Some(msg) = v["error"]["message"].as_str() {
                return Err(anyhow::anyhow!("{msg}"));
            }
            Ok(v["choices"][0]["delta"]["content"]
                .as_str()
                .map(String::from))
        })
    }
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let detail = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or(text);
    bail!("{status}: {}", detail.trim())
}

/// Reads a server-sent events stream, pulling text out of each `data:` line.
fn read_sse(
    resp: reqwest::blocking::Response,
    on_text: &mut dyn FnMut(&str),
    extract: impl Fn(&Value) -> Result<Option<String>>,
) -> Result<String> {
    parse_sse(BufReader::new(resp), on_text, extract)
}

fn parse_sse(
    reader: impl BufRead,
    on_text: &mut dyn FnMut(&str),
    extract: impl Fn(&Value) -> Result<Option<String>>,
) -> Result<String> {
    let mut full = String::new();
    for line in reader.lines() {
        let line = line?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(t) = extract(&v)?.filter(|t| !t.is_empty()) {
            on_text(&t);
            full.push_str(&t);
        }
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_stream() {
        let s = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n\
                 data: {\"choices\":[{\"delta\":{\"content\":\"ls \"}}]}\n\n\
                 data: {\"choices\":[{\"delta\":{\"content\":\"-la\"}}]}\n\n\
                 data: [DONE]\n\n";
        let mut seen = vec![];
        let out = parse_sse(s.as_bytes(), &mut |t| seen.push(t.to_string()), |v| {
            Ok(v["choices"][0]["delta"]["content"]
                .as_str()
                .map(String::from))
        })
        .unwrap();
        assert_eq!(out, "ls -la");
        assert_eq!(seen, vec!["ls ", "-la"]);
    }

    #[test]
    fn parses_anthropic_stream() {
        let s = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n\
                 event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"pwd\"}}\n\n\
                 event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let out = parse_sse(s.as_bytes(), &mut |_| {}, |v| {
            Ok((v["type"] == "content_block_delta")
                .then(|| v["delta"]["text"].as_str().map(String::from))
                .flatten())
        })
        .unwrap();
        assert_eq!(out, "pwd");
    }
}
