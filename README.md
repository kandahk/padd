# padd

An AI-assisted terminal for macOS and Linux. Bring your own key.

padd runs your normal shell and adds an AI layer on top:

- **`#` plain English to commands**: type `# find files over 1GB in Downloads` at the start of a line and padd turns it into a command. Safe commands run straight away. Risky ones (`rm -rf`, `sudo`, `dd`, `curl | sh`, writes to system folders, `git push --force` and so on) show the command and ask `[y]es, [e]dit, [N]o`. Ctrl-C cancels while it's thinking.
- **One-off and headless use**: `padd # 5 largest files here` works from any shell or script, without starting padd.
- **Autocomplete from your history**: grey suggestions appear as you type. Press → (Right arrow) or End to accept.
- **Your provider, your key**: Anthropic, OpenAI, OpenCode Zen, or local models through Ollama.

## Install

With Homebrew:

```sh
brew install kandahk/padd/padd
```

Or with the install script, which downloads the latest release, checks its checksum and puts `padd` in `~/.local/bin`:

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
- `#? <request>` does the same, but explains the command and asks before running it. Any risky command prompt also takes `?` to explain first.
- `/fix` asks the AI to fix the last command that went wrong, using what it printed
- `/autocomplete` turns AI autocomplete on or off. When you pause while typing and there's no history match, padd asks the AI how to finish the line and shows it in grey. Right arrow or End accepts it.
- `/new` starts fresh, so `#` forgets your earlier requests (it also forgets after 30 minutes)
- `/provider` switches provider, model or key
- `/help` lists these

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

`/fix` also sends the last command and the last screenful of what it printed, so only use it on output you're happy to share with your provider.

History suggestions run locally from your shell's history file. AI autocomplete is off unless you turn it on with `/autocomplete`. When it's on, each pause while typing sends the line you've typed, your OS, shell, folder and visible file names to your provider (and costs a small request).

When you add a key, `/provider` asks where to keep it: the macOS Keychain or Linux Secret Service (the default), or a private file, `~/.config/padd/credentials.toml`, readable only by you. If no keychain is available, the file is used. padd reads the key once when it starts, so the keychain asks at most once per session. macOS asks again after each padd upgrade, because the new binary is a different app to the Keychain; pick the file in `/provider` if you'd rather it never asked.

## Settings

Settings live in `~/.config/padd/config.toml`:

```toml
provider = "anthropic"
model = "..."
suggestions = true       # set to false if you already use zsh-autosuggestions or fish
ai_autocomplete = false  # same as /autocomplete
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
