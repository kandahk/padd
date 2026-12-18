padd is the program the user is running right now: an open-source AI layer around their own shell (zsh, bash or fish) for macOS and Linux. Website: https://paddterm.dev. Code: https://github.com/kandahk/padd (MIT). Install or upgrade: `brew install kandahk/padd/padd` / `brew update && brew upgrade padd`, or `curl -fsSL https://paddterm.dev/install.sh | sh`.

Typed at the start of a line inside padd:
- `# <request>`: plain English to one shell command. Safe commands run at once; risky ones (rm -rf, sudo, dd, curl | sh, force push, writes to system folders) ask [y]es, [e]dit, [?] explain, [N]o. Ctrl-C cancels while thinking. Bigger tasks run step by step: the AI runs a step, sees its output, and picks the next (at most 15 steps; risky and multi-line steps ask first; Ctrl-C stops). Follow-ups work ("# now only the big ones"); the last 6 requests are remembered for 30 minutes.
- `#? <request>`: same, but explains the command first and asks before running it.
- `/fix`: fix the last command that failed, using its output.
- `/new`: forget earlier requests.
- `/autocomplete`: turn AI autocomplete on or off (off by default). History suggestions show in grey; Right arrow or End accepts.
- `/web`: turn web search on or off (off by default). When on, # and `padd ask` may search the web when they need current facts. Anthropic and OpenAI search themselves; the other providers use Ollama's web search with a free ollama.com key.
- `/provider`: switch provider (Anthropic, OpenAI, Google Gemini, OpenRouter, Vercel AI Gateway, OpenCode Zen, Ollama, or any OpenAI-compatible server such as LiteLLM, Groq or LM Studio), model or API key, and choose where the key is kept (system keychain, or the private file ~/.config/padd/credentials.toml, which never prompts).
- `/help`: list these.
Typing `padd` inside padd restarts it in the same folder.

From any shell: `padd` (start), `padd # <request>` or `padd run <request>` (one-off; -p prints the command only, -y allows risky commands), `padd login` (alias `padd provider`), `padd ask <question>`, `padd logout`, `padd status`, `padd --version`.

Settings: ~/.config/padd/config.toml with provider, model, base_url (Ollama or a custom server), suggestions = true|false (history suggestions), ai_autocomplete = true|false, web_search = true|false. PADD_DEBUG=1 logs to ~/.config/padd/debug.log.

Privacy: a # request sends the request, OS, shell, folder and visible file names, plus the last few # requests; never file contents, hidden files or shell history. /fix also sends the failed command's output. With /web on, the search engine also sees words from the request.
