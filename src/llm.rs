//! One interface for every provider. Anthropic has its own Messages API;
//! OpenAI, OpenCode Zen and Ollama all speak the OpenAI chat completions
//! format, so they share one adapter.
//!
//! Web search (the `/web` setting): Anthropic and OpenAI run searches
//! themselves. For Ollama and OpenCode Zen, padd offers the model
//! `web_search` and `web_fetch` tools and runs them through Ollama's web
//! search API, which needs a free ollama.com key.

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
    /// May this request search the web? It only does if `/web` is on too.
    pub web: bool,
}

/// The secrets account for the ollama.com key used for web search.
pub const OLLAMA_WEB_ACCOUNT: &str = "ollama-web-search";
const OLLAMA_WEB_URL: &str = "https://ollama.com/api";

fn ollama_web_url() -> String {
    // Overridable for tests against a local mock.
    std::env::var("PADD_OLLAMA_WEB_URL").unwrap_or_else(|_| OLLAMA_WEB_URL.to_string())
}
/// Searches per request, to keep cost and time down.
const MAX_SEARCHES: u32 = 3;

/// Set when the model starts a web search, so the UI can say so.
pub static SEARCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn note_search() {
    SEARCHED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A piece of a streamed reply.
enum Piece {
    Text(String),
    /// The model started a search: drop the text so far ("Let me look that
    /// up"), so only the answer remains.
    Restart,
}

pub struct Client {
    cfg: Config,
    key: Option<String>,
    http: reqwest::blocking::Client,
    /// ollama.com key for web search with Ollama and OpenCode Zen.
    web_key: Option<String>,
}

impl Client {
    pub fn from_config(cfg: Config) -> Result<Self> {
        let key = if cfg.provider.needs_key() {
            Some(
                secrets::get(cfg.provider.id())?
                    .context("no API key saved. Run `padd login` or `/provider`.")?,
            )
        } else if cfg.provider.takes_key() {
            // Optional (a custom server may need none).
            secrets::get(cfg.provider.id()).ok().flatten()
        } else {
            None
        };
        let http = crate::providers::http_client(&cfg.base_url(), Duration::from_secs(120))?;
        let web_key = if cfg.web_search && !native_web_search(cfg.provider) {
            secrets::get(OLLAMA_WEB_ACCOUNT).ok().flatten()
        } else {
            None
        };
        Ok(Self {
            cfg,
            key,
            http,
            web_key,
        })
    }

    /// Whether requests that allow it can search the web right now.
    pub fn web_enabled(&self) -> bool {
        self.cfg.web_search && (native_web_search(self.cfg.provider) || self.web_key.is_some())
    }

    pub fn load() -> Result<Self> {
        let cfg = crate::config::load()?
            .context("no AI provider set yet. Type /provider inside padd, or run `padd login`.")?;
        Self::from_config(cfg)
    }

    /// Sends the request and calls `on_text` with each piece of the reply as
    /// it streams in. Returns the full reply.
    pub fn stream(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let web = req.web && self.web_enabled();
        let searched = match self.cfg.provider {
            _ if !web => None,
            ProviderKind::Anthropic => Some(self.anthropic(req, true, on_text)),
            ProviderKind::OpenAI => Some(self.openai_responses(req, on_text)),
            _ => Some(self.with_ollama_search(req, on_text)),
        };
        match searched {
            Some(Ok(text)) => return Ok(text),
            // The model or account can't search: answer without the web.
            Some(Err(e)) if is_unsupported(&e) => {
                crate::shell::debug_log(&format!("web search unavailable: {e:#}"));
            }
            Some(Err(e)) => return Err(e),
            None => {}
        }
        match self.cfg.provider {
            ProviderKind::Anthropic => self.anthropic(req, false, on_text),
            _ => self.openai_compatible(req, on_text),
        }
    }

    /// A POST to the chat completions endpoint, with the key if there is one.
    fn chat_completions(&self) -> reqwest::blocking::RequestBuilder {
        let mut r = self
            .http
            .post(format!("{}/chat/completions", self.base_url()));
        if let Some(k) = &self.key {
            r = r.bearer_auth(k);
        }
        if self.cfg.provider == ProviderKind::OpenRouter {
            // OpenRouter's optional app attribution.
            r = r
                .header("HTTP-Referer", "https://paddterm.dev")
                .header("X-Title", "padd");
        }
        r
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

    fn anthropic(&self, req: &Request, web: bool, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let mut body = json!({
            "model": self.cfg.model,
            "max_tokens": req.max_tokens,
            "system": req.system,
            "stream": true,
            "messages": req.messages.iter()
                .map(|m| json!({"role": m.role.as_str(), "content": m.content}))
                .collect::<Vec<_>>(),
        });
        if web {
            body["tools"] = json!([{
                "type": "web_search_20250305",
                "name": "web_search",
                "max_uses": MAX_SEARCHES,
            }]);
        }
        let resp = self
            .http
            .post(format!("{}/v1/messages", self.base_url()))
            .header("x-api-key", self.key.as_deref().unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        let resp = send_retrying(resp).context("could not reach Anthropic")?;
        read_sse(check(resp)?, on_text, |v| {
            if v["type"] == "error" {
                return Err(anyhow::anyhow!(
                    "{}",
                    v["error"]["message"].as_str().unwrap_or("error")
                ));
            }
            if v["type"] == "content_block_start" && v["content_block"]["type"] == "server_tool_use"
            {
                return Ok(Some(Piece::Restart));
            }
            Ok((v["type"] == "content_block_delta")
                .then(|| v["delta"]["text"].as_str().map(|t| Piece::Text(t.into())))
                .flatten())
        })
    }

    /// OpenAI's Responses API, which can search the web itself.
    fn openai_responses(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let input: Vec<Value> = req
            .messages
            .iter()
            .map(|m| json!({"role": m.role.as_str(), "content": m.content}))
            .collect();
        let body = json!({
            "model": self.cfg.model,
            "instructions": req.system,
            "input": input,
            "tools": [{"type": "web_search"}],
            "max_output_tokens": req.max_tokens.max(1024),
            "stream": true,
        });
        let resp = self
            .http
            .post(format!("{}/responses", self.base_url()))
            .bearer_auth(self.key.as_deref().unwrap_or_default())
            .json(&body);
        let resp = send_retrying(resp).context("could not reach OpenAI")?;
        read_sse(check(resp)?, on_text, |v| match v["type"].as_str() {
            Some("response.output_text.delta") => {
                Ok(v["delta"].as_str().map(|t| Piece::Text(t.into())))
            }
            Some("response.output_item.added") if v["item"]["type"] == "web_search_call" => {
                Ok(Some(Piece::Restart))
            }
            Some("error") => Err(anyhow::anyhow!(
                "{}",
                v["message"]
                    .as_str()
                    .or(v["error"]["message"].as_str())
                    .unwrap_or("error")
            )),
            Some("response.failed") => Err(anyhow::anyhow!(
                "{}",
                v["response"]["error"]["message"]
                    .as_str()
                    .unwrap_or("request failed")
            )),
            _ => Ok(None),
        })
    }

    /// Chat completions with `web_search` and `web_fetch` tools that padd
    /// runs through ollama.com. Not streamed: tool calls come back whole.
    fn with_ollama_search(&self, req: &Request, on_text: &mut dyn FnMut(&str)) -> Result<String> {
        let web_key = self.web_key.as_deref().context("no ollama.com key")?;
        let mut messages = vec![json!({"role": "system", "content": req.system})];
        messages.extend(
            req.messages
                .iter()
                .map(|m| json!({"role": m.role.as_str(), "content": m.content})),
        );
        let tools = json!([
            {"type": "function", "function": {
                "name": "web_search",
                "description": "Search the web. Returns titles, URLs and snippets.",
                "parameters": {"type": "object", "required": ["query"], "properties": {
                    "query": {"type": "string", "description": "What to search for"}
                }}
            }},
            {"type": "function", "function": {
                "name": "web_fetch",
                "description": "Read the main text of one web page.",
                "parameters": {"type": "object", "required": ["url"], "properties": {
                    "url": {"type": "string", "description": "The page's URL"}
                }}
            }}
        ]);
        let web = crate::providers::http_client(&ollama_web_url(), Duration::from_secs(30))?;
        let mut calls = 0;
        loop {
            let mut body = json!({
                "model": self.cfg.model,
                "max_tokens": req.max_tokens.max(1024),
                "messages": messages,
            });
            // Out of searches: make the model answer with what it has.
            if calls < MAX_SEARCHES {
                body["tools"] = tools.clone();
            }
            let resp = send_retrying(self.chat_completions().json(&body))
                .with_context(|| format!("could not reach {}", self.cfg.provider.name()))?;
            let v: Value = check(resp)?.json()?;
            let msg = &v["choices"][0]["message"];
            let tool_calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
            if tool_calls.is_empty() || calls >= MAX_SEARCHES {
                let text = msg["content"].as_str().unwrap_or_default().to_string();
                on_text(&text);
                return Ok(text);
            }
            messages.push(msg.clone());
            note_search();
            for call in tool_calls {
                calls += 1;
                let name = call["function"]["name"].as_str().unwrap_or_default();
                let args: Value = call["function"]["arguments"]
                    .as_str()
                    .and_then(|a| serde_json::from_str(a).ok())
                    .unwrap_or_else(|| call["function"]["arguments"].clone());
                let result = ollama_web_tool(&web, web_key, name, &args)
                    .unwrap_or_else(|e| format!("error: {e:#}"));
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call["id"],
                    "name": name,
                    "content": result,
                }));
            }
        }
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
        let resp = send_retrying(self.chat_completions().json(&body))
            .with_context(|| format!("could not reach {}", self.cfg.provider.name()))?;
        read_sse(check(resp)?, on_text, |v| {
            if let Some(msg) = v["error"]["message"].as_str() {
                return Err(anyhow::anyhow!("{msg}"));
            }
            Ok(v["choices"][0]["delta"]["content"]
                .as_str()
                .map(|t| Piece::Text(t.into())))
        })
    }
}

/// Providers that search the web themselves.
pub fn native_web_search(kind: ProviderKind) -> bool {
    matches!(kind, ProviderKind::Anthropic | ProviderKind::OpenAI)
}

/// An error that means "this model or account can't search", so padd should
/// answer without the web instead of failing.
fn is_unsupported(e: &anyhow::Error) -> bool {
    let m = format!("{e:#}").to_lowercase();
    m.starts_with("400")
        || m.starts_with("404")
        || m.contains("web search")
        || m.contains("web_search")
        || m.contains("tool")
        || m.contains("no ollama.com key")
}

/// Runs one `web_search` or `web_fetch` call through ollama.com.
fn ollama_web_tool(
    http: &reqwest::blocking::Client,
    key: &str,
    name: &str,
    args: &Value,
) -> Result<String> {
    let (path, body) = match name {
        "web_search" => (
            "web_search",
            json!({"query": args["query"].as_str().unwrap_or_default(), "max_results": 5}),
        ),
        "web_fetch" => (
            "web_fetch",
            json!({"url": args["url"].as_str().unwrap_or_default()}),
        ),
        other => bail!("unknown tool {other}"),
    };
    let resp = http
        .post(format!("{}/{path}", ollama_web_url()))
        .bearer_auth(key)
        .json(&body)
        .send()
        .context("could not reach ollama.com")?;
    let v: Value = check(resp)?.json()?;
    let mut text = if name == "web_search" {
        v["results"]
            .as_array()
            .map(|rs| {
                rs.iter()
                    .map(|r| {
                        format!(
                            "{}\n{}\n{}",
                            r["title"].as_str().unwrap_or_default(),
                            r["url"].as_str().unwrap_or_default(),
                            r["content"].as_str().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default()
    } else {
        format!(
            "{}\n{}",
            v["title"].as_str().unwrap_or_default(),
            v["content"].as_str().unwrap_or_default()
        )
    };
    // Keep pages from flooding a small local model's context.
    if let Some((i, _)) = text.char_indices().nth(6000) {
        text.truncate(i);
    }
    Ok(text)
}

/// Checks an ollama.com key with one tiny search.
pub fn verify_ollama_web_key(key: &str) -> Result<()> {
    let http = crate::providers::http_client(&ollama_web_url(), Duration::from_secs(20))?;
    ollama_web_tool(&http, key, "web_search", &json!({"query": "padd terminal"})).map(|_| ())
}

/// Sends a request, retrying a couple of times when the provider says it is
/// busy (429, 5xx, Anthropic's 529), which is usually brief.
fn send_retrying(req: reqwest::blocking::RequestBuilder) -> Result<reqwest::blocking::Response> {
    const TRIES: u32 = 3;
    let mut wait = Duration::from_secs(1);
    for attempt in 1.. {
        let resp = match req.try_clone() {
            Some(r) => r.send()?,
            None => return Ok(req.send()?),
        };
        if attempt >= TRIES || !busy(resp.status().as_u16()) {
            return Ok(resp);
        }
        let after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        crate::shell::debug_log(&format!("provider busy ({}), retrying", resp.status()));
        std::thread::sleep(after.unwrap_or(wait).min(Duration::from_secs(8)));
        wait *= 2;
    }
    unreachable!()
}

fn busy(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504 | 529)
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let detail = error_detail(&text);
    if detail.contains("high demand") {
        // Gemini says this to keys without billing too, not just when busy.
        bail!(
            "{status}: {detail}\n  If this keeps happening, link a billing account to your Gemini API key at https://aistudio.google.com/apikey, or pick another model with /provider."
        )
    }
    if matches!(status.as_u16(), 500 | 502 | 503 | 504 | 529) {
        bail!(
            "{status}: {detail}\n  The provider is overloaded right now. Try again in a minute, or pick another model with /provider."
        )
    }
    bail!("{status}: {detail}")
}

/// The message out of a provider's error body. Most send {"error": {...}};
/// Gemini wraps that in a list.
fn error_detail(text: &str) -> String {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            let v = if v.is_array() { v[0].clone() } else { v };
            v["error"]["message"].as_str().map(String::from)
        })
        .unwrap_or_else(|| text.trim().to_string())
}

/// Reads a server-sent events stream, pulling text out of each `data:` line.
fn read_sse(
    resp: reqwest::blocking::Response,
    on_text: &mut dyn FnMut(&str),
    extract: impl Fn(&Value) -> Result<Option<Piece>>,
) -> Result<String> {
    parse_sse(BufReader::new(resp), on_text, extract)
}

fn parse_sse(
    reader: impl BufRead,
    on_text: &mut dyn FnMut(&str),
    extract: impl Fn(&Value) -> Result<Option<Piece>>,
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
        match extract(&v)? {
            Some(Piece::Text(t)) if !t.is_empty() => {
                on_text(&t);
                full.push_str(&t);
            }
            Some(Piece::Restart) => {
                note_search();
                if !full.is_empty() && !full.ends_with('\n') {
                    on_text("\n");
                }
                full.clear();
            }
            _ => {}
        }
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_detail_reads_gemini_lists() {
        let gemini = r#"[{"error": {"code": 503, "message": "This model is currently experiencing high demand.", "status": "UNAVAILABLE"}}]"#;
        assert_eq!(
            error_detail(gemini),
            "This model is currently experiencing high demand."
        );
        let openai = r#"{"error": {"message": "bad key"}}"#;
        assert_eq!(error_detail(openai), "bad key");
        assert_eq!(error_detail(" oops "), "oops");
    }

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
                .map(|t| Piece::Text(t.into())))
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
                .then(|| v["delta"]["text"].as_str().map(|t| Piece::Text(t.into())))
                .flatten())
        })
        .unwrap();
        assert_eq!(out, "pwd");
    }

    #[test]
    fn a_search_drops_the_text_before_it() {
        let s = "data: {\"t\":\"Let me check.\"}\n\n\
                 data: {\"search\":true}\n\n\
                 data: {\"t\":\"# It's 1.2.3\"}\n\n";
        let out = parse_sse(s.as_bytes(), &mut |_| {}, |v| {
            if v["search"] == true {
                return Ok(Some(Piece::Restart));
            }
            Ok(v["t"].as_str().map(|t| Piece::Text(t.into())))
        })
        .unwrap();
        assert_eq!(out, "# It's 1.2.3");
    }
}
