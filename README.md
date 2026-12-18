# padd

**Make your terminal agentic.** Start a line with `#` and say what you want.

padd runs your own shell (zsh, bash or fish) and turns plain English into commands. It runs safe ones straight away and asks before anything risky. Open source, for macOS and Linux, and it uses your own AI key.

Website: [paddterm.dev](https://paddterm.dev)

![padd turning "# find files over 1GB here" into a find command and running it](site/demo/hero.gif)

## Features

- **`#` plain English to commands**: type `# find files over 1GB in Downloads` at the start of a line and padd types the command for you. It sees your OS, shell and folder, so it picks the right flags. Ctrl-C cancels while it's thinking.
- **Asks only when it matters**: safe commands run at once. Risky ones (`rm -rf`, `sudo`, `dd`, `curl | sh`, writes to system folders, `git push --force` and so on) show the command and ask `[y]es, [e]dit, [?] explain, [N]o`.
- **Multi-step tasks**: for bigger jobs, like "get tea search results with curl and make them readable", `#` works step by step. It runs a step, reads its output and decides the next one, until the task is done. You see every step, risky or multi-line steps ask first, Ctrl-C stops, and it stops after 15 steps.
- **Follow-ups**: padd remembers your last few requests, so `# now only the big ones` just works. `/new` starts fresh.
- **`/fix`**: a command failed? Type `/fix` and padd reads the error and suggests the fixed command.
- **`#?` explain first**: see what a command does, part by part, before you decide to run it.
- **Autocomplete**: grey suggestions from your history as you type (Right arrow or End accepts). Turn on `/autocomplete` to let the AI finish lines too.
- **Headless**: `padd # list open ports` works from any shell or script, with `-p` to print only and `-y` to allow risky commands.
- **Web search when it helps**: turn on `/web` and padd can look things up, like the latest install steps for a tool. While it searches, padd shows "searching the web…".
- **Ask anything**: `#` also answers short questions, including how to use padd itself (`# how do I switch models in padd?`).
- **Your provider, your key**: Anthropic, OpenAI, Google Gemini, the OpenRouter and Vercel AI gateways, OpenCode Zen, local models through Ollama (no key), or any OpenAI-compatible server (LiteLLM, Portkey, Cloudflare AI Gateway, Groq, Together, LM Studio and more). Switch any time with `/provider`.

### See it work

| Risky commands wait for a yes | Follow-ups and `/fix` |
| --- | --- |
| ![padd asking before an rm -rf, then explaining it](site/demo/safety.gif) | ![a follow-up request, then /fix repairing a typo](site/demo/followup-fix.gif) |

![the /provider menu](site/demo/providers.gif)

With `/web` on:

```text
~/projects $ # install the latest bun   thinking… · searching the web…
⚠ This command needs a yes because it runs a script downloaded from the internet:
  curl -fsSL https://bun.sh/install | bash
  Run it? [y]es, [e]dit, [?] explain, [N]o: y
```

## Install

With Homebrew:

```sh
brew install kandahk/padd/padd
```

Or with the install script, which downloads the latest release, checks its checksum and puts `padd` in `~/.local/bin`. If that folder isn't on your `PATH`, it adds it to your shell's startup file (`~/.zshrc`, `~/.bashrc`, fish's `conf.d`, or `~/.profile`); set `PADD_NO_MODIFY_PATH=1` to skip that:

```sh
curl -fsSL https://paddterm.dev/install.sh | sh
```

From source (needs [Rust](https://rustup.rs)):

```sh
git clone https://github.com/kandahk/padd.git
cd padd
cargo install --path .
```

## Usage

```sh
padd                    # start your shell inside padd (asks you to log in the first time)
padd # <request>        # one-off: turn a request into a command and run it
padd login              # choose or change provider and key (alias: padd provider)
padd ask <question>     # ask the current model a question
padd logout             # remove the saved key
padd status             # show provider, model and config path
```

Inside padd, at the start of a line:

- `# <request>` turns plain English into a command. Follow-ups work: after `# find big log files`, try `# now delete the ones older than a week`.
- `#` also answers short questions, including questions about padd itself: `# how do I switch models in padd?`
- If a request needs several steps, `#` runs them one at a time and reads each step's output before choosing the next. Steps run in a separate non-interactive shell in your current folder; the last command usually runs in your own shell. Risky and multi-line steps (such as short scripts) ask first. Ctrl-C stops.
- `#? <request>` does the same, but explains the command and asks before running it. Any risky command prompt also takes `?` to explain first.
- `/fix` asks the AI to fix the last command that went wrong, using what it printed
- `/autocomplete` turns AI autocomplete on or off. When you pause while typing and there's no history match, padd asks the AI how to finish the line and shows it in grey. Right arrow or End accepts it.
- `/new` starts fresh, so `#` forgets your earlier requests (it also forgets after 30 minutes)
- `/web` turns web search on or off. When it's on, `#` and `padd ask` can search the web when they need current facts, such as the latest version of a tool or how to install something new.
- `/provider` switches provider, model or key
- `/help` lists these

Typing `padd` inside padd restarts it in the same folder instead of starting a second copy inside the first.

### One-off and scripts

```sh
padd # 5 largest files here          # shows the command, then runs it
padd run -p list open ports          # -p / --print: print the command only
padd run -y clean up old log files   # -y / --yes: allow risky commands without asking
```

At the prompt for a risky command, answer `?` to get an explanation before deciding.

In bash, `#` starts a comment, so quote it (`padd "# list files"`) or use `padd run ...`. zsh passes it through as is.

The command and any prompts go to stderr, so stdout only carries the command's output (or the command itself with `-p`). With no terminal attached, risky commands are refused unless you pass `--yes`, and padd exits with code 2. Otherwise the exit code is the command's own.

## Privacy

For `#` requests, padd sends your request, OS, shell, current folder and the names of the visible files in it to your chosen provider. It also sends your last few `#` requests in this session, so follow-ups work. It never sends file contents, hidden files or your shell history.

In a multi-step task, each step's output (the last 6,000 characters) also goes to your provider, so the AI can decide the next step.

`/fix` also sends the last command and the last screenful of what it printed, so only use it on output you're happy to share with your provider.

Web search is off unless you turn it on with `/web`. When it's on and the AI decides to search, the search engine sees words from your request. Anthropic and OpenAI run the search themselves and bill it to your key (Anthropic charges about $0.01 per search; padd allows at most 3 per request). The other providers can't search for padd by themselves, so padd uses [Ollama's web search](https://docs.ollama.com/web-search), which needs a free ollama.com key; your model needs tool calling. If the model or account can't search, padd answers without the web.

History suggestions run locally from your shell's history file. AI autocomplete is off unless you turn it on with `/autocomplete`. When it's on, each pause while typing sends the line you've typed, your OS, shell, folder and visible file names to your provider (and costs a small request).

When you add a key, `/provider` asks where to keep it: the macOS Keychain or Linux Secret Service (the default), or a private file, `~/.config/padd/credentials.toml`, readable only by you. If no keychain is available, the file is used. padd reads the key once when it starts, so the keychain asks at most once per session. macOS asks again after each padd upgrade, because the new binary is a different app to the Keychain; pick the file in `/provider` if you'd rather it never asked.

## Settings

Settings live in `~/.config/padd/config.toml`:

```toml
provider = "anthropic"
model = "..."
suggestions = true       # set to false if you already use zsh-autosuggestions or fish
ai_autocomplete = false  # same as /autocomplete
web_search = false       # same as /web
```

Set `PADD_DEBUG=1` to log what the model replied and what padd sent to your shell in `~/.config/padd/debug.log`.

## Website

The [paddterm.dev](https://paddterm.dev) page and `install.sh` live in `site/` and are published to GitHub Pages on every push to `main` that changes them.

## Releasing

Push a tag like `v0.1.0`. The Release workflow builds macOS (Apple Silicon and Intel) and Linux (x86_64 and arm64) binaries, attaches them to a GitHub release and generates a filled-in `padd.rb` Homebrew formula. Copy that file to `Formula/padd.rb` in a `kandahk/homebrew-padd` repository to publish the tap. Homebrew can only download from a public repository.

## Contributing

Pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md). Commits need a DCO sign-off (`git commit -s`).

## License

MIT

If padd saves you time, you can [buy me a coffee](https://buymeacoffee.com/kandahk).
