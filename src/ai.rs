//! Turns a plain-English request into one shell command.

use crate::llm::{Client, Message, Request, Role};
use anyhow::Result;
use std::path::{Path, PathBuf};

pub enum Reply {
    /// The final command: padd runs it in your shell and is done.
    Command(String),
    /// One step of a longer task: padd runs it, sends back what it printed,
    /// and asks for the next step.
    Step(String),
    /// The model couldn't make a command and explained why.
    Note(String),
}

/// One earlier request and what padd answered, so a new request can refer
/// back to it ("now only the big ones").
#[derive(Clone)]
pub struct Turn {
    pub request: String,
    pub reply: String,
}

/// How many earlier turns go with each request.
pub const MAX_TURNS: usize = 6;

/// Steps one `#` request may run before padd stops it.
pub const MAX_STEPS: usize = 15;

/// A step padd ran for a multi-step task, and what came of it.
#[derive(Clone)]
pub struct StepRun {
    pub command: String,
    /// What it printed (stdout and stderr), trimmed to the end.
    pub output: String,
    /// Exit code, or None if it was stopped or killed.
    pub code: Option<i32>,
}

pub struct Context {
    pub shell: String,
    pub cwd: Option<PathBuf>,
}

fn os_name() -> String {
    match std::env::consts::OS {
        "macos" => {
            let v = std::process::Command::new("sw_vers")
                .arg("-productVersion")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            format!("macOS {v} (BSD userland: use BSD flags for sed, find, date, stat)")
        }
        "linux" => {
            let pretty = std::fs::read_to_string("/etc/os-release")
                .ok()
                .and_then(|s| {
                    s.lines().find_map(|l| {
                        l.strip_prefix("PRETTY_NAME=")
                            .map(|v| v.trim_matches('"').to_string())
                    })
                })
                .unwrap_or_else(|| "Linux".into());
            format!("{pretty} (GNU userland)")
        }
        other => other.to_string(),
    }
}

fn list_dir(dir: &Path) -> String {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        // Hidden files stay private; only visible names give the model context.
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                format!("{n}/")
            } else {
                n
            }
        })
        .collect();
    names.sort();
    let total = names.len();
    names.truncate(40);
    let mut s = names.join("  ");
    if total > 40 {
        s.push_str(&format!("  … ({} more)", total - 40));
    }
    s
}

/// Added when `/web` is on.
pub const WEB_NOTE: &str = "\nYou can search the web. Do it only when the request needs current or specific \
     facts you don't reliably know (latest versions, install steps for a new tool, recent news, docs). \
     After searching, still reply in the format above: one command, or \"# \" lines.\n";

/// What padd knows about itself, sent only when a request mentions padd.
const ABOUT: &str = include_str!("about.md");

/// padd's own docs and version, for prompts where the user asks about padd.
pub fn about_padd() -> String {
    format!(
        "About padd (version {}):\n{ABOUT}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Whether any of `texts` mentions padd, so its docs should go along.
pub fn mentions_padd<'a>(texts: impl IntoIterator<Item = &'a str>) -> bool {
    texts.into_iter().any(|t| {
        t.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "padd")
    })
}

pub fn system_prompt(ctx: &Context) -> String {
    format!(
        "You turn a request written in plain English into a single shell command.\n\
         Reply with the command only: no explanation, no markdown, no code fences, no leading $.\n\
         Use one line. Chain steps with && or pipes if needed.\n\
         Prefer standard tools that are already installed. Do not add sudo unless the request needs it.\n\
         If the task needs several steps where a later step depends on what an earlier one prints (look something up, then act on it; fetch data, then format it), reply with a line starting with \">> \" followed by the first step instead. padd runs it and sends you its output and exit code, and you reply again the same way: \">> \" for another step, a plain command for the last step (padd runs it in the user's shell), or \"# \" lines to report the result and stop. Each \">> \" step runs in a fresh non-interactive shell in the current folder, so cd only lasts within one step. A step may span several lines, for example a short python3 or jq script in a heredoc. Use as few steps as you can, and prefer one plain command when one is enough.\n\
         If the request is a question rather than a task (for example about padd itself, or how something works), answer it briefly instead: plain text, at most 8 lines, every line starting with \"# \".\n\
         If the request is unclear, unsafe to guess, or not something a shell command can do, reply with a single line starting with \"# \" that briefly says why.\n\
         Earlier requests from this session may come first. A new request can build on them (\"now only the big ones\", \"undo that\").\n\n{}",
        system_prompt_context(ctx)
    )
}

/// The machine facts every prompt shares: OS, shell, folder and its files.
fn system_prompt_context(ctx: &Context) -> String {
    let shell = Path::new(&ctx.shell)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| ctx.shell.clone());
    let mut s = format!("Operating system: {}\nShell: {shell}\n", os_name());
    if let Some(cwd) = &ctx.cwd {
        s.push_str(&format!("Current folder: {}\n", cwd.display()));
        let ls = list_dir(cwd);
        if !ls.is_empty() {
            s.push_str(&format!("Folder contents: {ls}\n"));
        }
    }
    s
}

/// Strips the wrapping that models add despite being asked not to.
pub fn clean(reply: &str) -> Reply {
    let mut t = reply.trim();
    let step = match t.strip_prefix(">>") {
        Some(rest) => {
            t = rest.trim_start();
            true
        }
        None => false,
    };
    // A chatty reply with a code block somewhere: keep just the block.
    if let Some(i) = t.find("```") {
        let after = &t[i + 3..];
        // Drop an optional language tag on the fence line.
        let body = after
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(after);
        t = body.split("```").next().unwrap_or(body).trim();
    }
    let t = t.trim_matches('`').trim();
    let t = t.strip_prefix("$ ").unwrap_or(t).trim();
    let t = t.strip_prefix(">> ").unwrap_or(t).trim();
    if step {
        return Reply::Step(t.to_string());
    }
    if t.starts_with('#') {
        // A note or an answer, possibly over several "# " lines.
        let note: Vec<&str> = t
            .lines()
            .map(|l| {
                let l = l.trim_end();
                l.strip_prefix("# ")
                    .or_else(|| l.strip_prefix('#'))
                    .unwrap_or(l)
            })
            .collect();
        return Reply::Note(note.join("\n").trim().to_string());
    }
    Reply::Command(t.to_string())
}

pub fn to_command(
    client: &Client,
    ctx: &Context,
    history: &[Turn],
    request: &str,
    steps: &[StepRun],
) -> Result<Reply> {
    let start = history.len().saturating_sub(MAX_TURNS);
    let mut system = system_prompt(ctx);
    let texts = history[start..]
        .iter()
        .map(|t| t.request.as_str())
        .chain([request]);
    if mentions_padd(texts) {
        system.push('\n');
        system.push_str(&about_padd());
    }
    if client.web_enabled() {
        system.push_str(WEB_NOTE);
    }
    let mut messages = Vec::new();
    for t in &history[start..] {
        messages.push(Message {
            role: Role::User,
            content: t.request.clone(),
        });
        messages.push(Message {
            role: Role::Assistant,
            content: t.reply.clone(),
        });
    }
    messages.push(Message {
        role: Role::User,
        content: request.to_string(),
    });
    for (i, s) in steps.iter().enumerate() {
        messages.push(Message {
            role: Role::Assistant,
            content: format!(">> {}", s.command),
        });
        let code = s
            .code
            .map(|c| format!("exit code {c}"))
            .unwrap_or_else(|| "stopped".into());
        let left = MAX_STEPS.saturating_sub(i + 1);
        messages.push(Message {
            role: Role::User,
            content: format!(
                "Step {} finished ({code}). Output:\n<output>\n{}\n</output>\n\
                 {left} steps left. Reply with the next \">> \" step, a final command, or \"# \" lines with the result.",
                i + 1,
                s.output
            ),
        });
    }
    let reply = client.stream(
        &Request {
            system: &system,
            messages: &messages,
            max_tokens: 1500,
            web: true,
        },
        &mut |_| {},
    )?;
    Ok(clean(&reply))
}

const COMPLETE_PROMPT: &str = "You complete the shell command a user is typing, like autocomplete.\n\
     Reply with the whole command line, starting with exactly what they typed, on one line.\n\
     No explanation, no markdown, no code fences. Keep it short and likely: the most common way to finish it here.\n\
     If you can't guess a useful completion, reply with only what they typed.";

/// Suggests how to finish `typed`. Returns only the new text, if any.
pub fn complete(client: &Client, ctx: &Context, typed: &str) -> Result<Option<String>> {
    let system = format!("{COMPLETE_PROMPT}\n\n{}", system_prompt_context(ctx));
    let messages = [Message {
        role: Role::User,
        content: typed.to_string(),
    }];
    let reply = client.stream(
        &Request {
            system: &system,
            messages: &messages,
            max_tokens: 80,
            web: false,
        },
        &mut |_| {},
    )?;
    Ok(completion_suffix(typed, &reply))
}

/// The part of the model's line that comes after what was typed.
pub fn completion_suffix(typed: &str, reply: &str) -> Option<String> {
    let Reply::Command(line) = clean(reply) else {
        return None;
    };
    let line = line.lines().next().unwrap_or("");
    let rest = line.strip_prefix(typed)?;
    let rest = rest.trim_end();
    (!rest.is_empty()).then(|| rest.to_string())
}

/// The request `/fix` sends: the command that went wrong and what the
/// terminal showed after it.
pub fn fix_request(cmd: Option<&str>, output: &str) -> String {
    let what = match cmd {
        Some(c) => format!("This command did not work: {c}\n"),
        None => "The last command did not work.\n".to_string(),
    };
    format!(
        "{what}Here is what the terminal showed after it (the command line is usually at the top):\n\
         <output>\n{output}\n</output>\n\
         Reply with one corrected command that does what was intended. \
         If something has to be installed or set up first, give the command for that. \
         If no command can fix it, reply with a line starting with \"# \" that says what is wrong."
    )
}

const EXPLAIN_PROMPT: &str = "You explain shell commands to someone about to run them.\n\
     Plain text only: no markdown, no code fences, no headings.\n\
     First line: what the command does overall, in one sentence.\n\
     Then up to 5 short lines, one per important part, each starting with \"- \".\n\
     If it deletes, overwrites, changes permissions, uses the network or is hard to undo, end with a line starting with \"Watch out: \".";

/// Explains `cmd`, calling `on_text` as the explanation streams in.
pub fn explain(
    client: &Client,
    ctx: &Context,
    cmd: &str,
    on_text: &mut dyn FnMut(&str),
) -> Result<String> {
    let system = format!("{EXPLAIN_PROMPT}\n\n{}", system_prompt_context(ctx));
    let messages = [Message {
        role: Role::User,
        content: cmd.to_string(),
    }];
    client.stream(
        &Request {
            system: &system,
            messages: &messages,
            max_tokens: 400,
            web: false,
        },
        on_text,
    )
}

/// The shell's own working directory, which changes as the user `cd`s.
pub fn process_cwd(pid: Option<u32>) -> Option<PathBuf> {
    let pid = pid?;
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        // macOS: ask lsof for the cwd file descriptor.
        let out = std::process::Command::new("lsof")
            .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|l| l.strip_prefix('n').map(PathBuf::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(s: &str) -> String {
        match clean(s) {
            Reply::Command(c) => c,
            Reply::Note(n) => panic!("got note {n}"),
            Reply::Step(n) => panic!("got step {n}"),
        }
    }

    #[test]
    fn cleans_model_output() {
        assert_eq!(cmd("ls -la"), "ls -la");
        assert_eq!(cmd("```bash\nls -la\n```"), "ls -la");
        assert_eq!(cmd("```\ndu -sh *\n```\n"), "du -sh *");
        assert_eq!(cmd("`pwd`"), "pwd");
        assert_eq!(
            cmd("Here you go:\n```sh\nls -lS | head -5\n```\nThis lists..."),
            "ls -lS | head -5"
        );
        assert_eq!(cmd("$ git status"), "git status");
        assert!(
            matches!(clean("# I can't order pizza"), Reply::Note(n) if n == "I can't order pizza")
        );
    }

    #[test]
    fn completion_keeps_only_new_text() {
        assert_eq!(
            completion_suffix("git ch", "git checkout main").as_deref(),
            Some("eckout main")
        );
        assert_eq!(
            completion_suffix("ls ", "```\nls -la\n```").as_deref(),
            Some("-la")
        );
        // Not starting with what was typed, or nothing new: no suggestion.
        assert_eq!(completion_suffix("git ch", "cd ~"), None);
        assert_eq!(completion_suffix("ls", "ls"), None);
        assert_eq!(completion_suffix("ls", "# no idea"), None);
    }

    #[test]
    fn prompt_includes_context() {
        let ctx = Context {
            shell: "/bin/zsh".into(),
            cwd: Some(std::env::temp_dir()),
        };
        let p = system_prompt(&ctx);
        assert!(p.contains("Shell: zsh"));
        assert!(p.contains("Current folder:"));
    }

    #[test]
    fn finds_own_cwd() {
        let me = std::process::id();
        assert_eq!(process_cwd(Some(me)), std::env::current_dir().ok());
    }

    #[test]
    fn multi_line_answers_keep_their_lines() {
        let reply =
            "# padd turns English into commands.\n# Type /help for more.\n#\n# Site: paddterm.dev";
        assert!(matches!(clean(reply), Reply::Note(n)
            if n == "padd turns English into commands.\nType /help for more.\n\nSite: paddterm.dev"));
    }

    #[test]
    fn padd_docs_only_when_asked_about_padd() {
        assert!(mentions_padd(["how do I switch models in padd?"]));
        assert!(mentions_padd(["what is Padd"]));
        assert!(!mentions_padd(["list paddings in css", "5 largest files"]));
        assert!(about_padd().contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn steps_are_recognised() {
        assert!(
            matches!(clean(">> curl -s example.com"), Reply::Step(c) if c == "curl -s example.com")
        );
        assert!(matches!(
            clean(">> ```sh\npython3 - <<'EOF'\nprint(1)\nEOF\n```"),
            Reply::Step(c) if c == "python3 - <<'EOF'\nprint(1)\nEOF"
        ));
        assert!(matches!(clean("ls -la"), Reply::Command(_)));
    }
}
