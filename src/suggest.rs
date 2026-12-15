//! History-based suggestions: as you type, padd finds the most recent
//! command from your shell history that starts with the same text.

use std::path::PathBuf;

pub struct History {
    /// Newest first, no duplicates.
    entries: Vec<String>,
}

const MAX_ENTRIES: usize = 20_000;

fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Reads one history file in zsh, bash or fish format, oldest first.
fn parse(text: &str, fish: bool) -> Vec<String> {
    let mut out = vec![];
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let cmd = if fish {
            match line.strip_prefix("- cmd: ") {
                Some(c) => c.replace("\\n", " "),
                None => continue,
            }
        } else if let Some(rest) = line.strip_prefix(": ") {
            // zsh extended history: ": <time>:<duration>;<command>"
            match rest.split_once(';') {
                Some((_, c)) => c.to_string(),
                None => continue,
            }
        } else if line.starts_with('#') && line[1..].chars().all(|c| c.is_ascii_digit()) {
            continue; // bash timestamp line
        } else {
            line.to_string()
        };
        // Multi-line entries end with a backslash: skip them entirely.
        if cmd.ends_with('\\') {
            for l in lines.by_ref() {
                if !l.ends_with('\\') {
                    break;
                }
            }
            continue;
        }
        let cmd = cmd.trim();
        if !cmd.is_empty() {
            out.push(cmd.to_string());
        }
    }
    out
}

impl History {
    pub fn from_entries_oldest_first(list: Vec<String>) -> Self {
        let mut h = History { entries: vec![] };
        let mut seen = std::collections::HashSet::new();
        for e in list.into_iter().rev() {
            if seen.insert(e.clone()) {
                h.entries.push(e);
                if h.entries.len() >= MAX_ENTRIES {
                    break;
                }
            }
        }
        h
    }

    pub fn empty() -> Self {
        History { entries: vec![] }
    }

    /// Loads the history file for the user's shell.
    pub fn load(shell: &str) -> Self {
        let name = shell.rsplit('/').next().unwrap_or(shell);
        let Some(home) = home() else {
            return Self::from_entries_oldest_first(vec![]);
        };
        let (path, fish) = match name {
            "fish" => (home.join(".local/share/fish/fish_history"), true),
            "bash" => (home.join(".bash_history"), false),
            _ => (home.join(".zsh_history"), false),
        };
        let path = std::env::var_os("HISTFILE")
            .map(PathBuf::from)
            .unwrap_or(path);
        let text = std::fs::read(&path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        Self::from_entries_oldest_first(parse(&text, fish))
    }

    pub fn add(&mut self, cmd: &str) {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return;
        }
        self.entries.retain(|e| e != cmd);
        self.entries.insert(0, cmd.to_string());
    }

    /// The rest of the newest entry that starts with `typed`.
    pub fn suggest(&self, typed: &str) -> Option<&str> {
        if typed.trim().len() < 2 {
            return None;
        }
        self.entries
            .iter()
            .find(|e| e.len() > typed.len() && e.starts_with(typed))
            .map(|e| &e[typed.len()..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zsh_extended_and_bash() {
        let z = ": 1700000000:0;git status\n: 1700000001:0;echo a \\\nb\n: 1700000002:0;ls -la\n";
        assert_eq!(parse(z, false), vec!["git status", "ls -la"]);
        let b = "#1700000000\ncargo build\ncargo test\n";
        assert_eq!(parse(b, false), vec!["cargo build", "cargo test"]);
        let f = "- cmd: npm run dev\n  when: 1700000000\n";
        assert_eq!(parse(f, true), vec!["npm run dev"]);
    }

    #[test]
    fn suggests_newest_match() {
        let mut h = History::from_entries_oldest_first(vec![
            "git commit -m old".into(),
            "git status".into(),
            "git commit -m new".into(),
        ]);
        assert_eq!(h.suggest("git c"), Some("ommit -m new"));
        assert_eq!(h.suggest("git s"), Some("tatus"));
        assert_eq!(h.suggest("g"), None); // too short
        assert_eq!(h.suggest("git status"), None); // already complete
        h.add("git checkout main");
        assert_eq!(h.suggest("git c"), Some("heckout main"));
    }
}
