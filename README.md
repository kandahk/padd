# padd

An AI-assisted terminal for macOS and Linux. Bring your own key.

padd runs your normal shell and adds an AI layer on top:

- **`#` plain English to commands** (coming in step 3): type `# find files over 1GB in Downloads` and padd turns it into a command. Safe commands run straight away. Risky ones (`rm -rf`, `sudo`, writes to system paths and so on) ask first.
- **Autocomplete** (coming in step 4): suggestions from your history, with optional AI suggestions.
- **Your provider, your key**: Anthropic, OpenAI, OpenCode Zen, or local models through Ollama.

## Status

Early development. What works today:

- `padd` starts your `$SHELL` inside padd, so everything works as usual.
- On first run, padd asks which provider to use, checks your key with a test call and lets you pick a model.
- `padd ask "question"` streams an answer from your current model.
- Type `/provider` at the start of a line inside padd to switch provider, model or key. Paths like `/usr/bin/...` still go straight to your shell.
- Keys are stored in the macOS Keychain or the Linux Secret Service. If no keychain is available, they go in `~/.config/padd/credentials.toml`, readable only by you.

## Install from source

```sh
cargo install --git https://github.com/kandahk/padd
```

## Usage

```sh
padd          # start (asks you to log in the first time)
padd login    # choose or change provider and key (alias: padd provider)
padd ask ...  # ask the current model a question
padd logout   # remove the saved key
padd status   # show provider, model and config path
```

Inside padd, type `/provider` or `/help` at the start of a line.

Settings live in `~/.config/padd/config.toml`.

## License

MIT
