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
- Keys are stored in the macOS Keychain or the Linux Secret Service. If no keychain is available, they go in `~/.config/padd/credentials.toml`, readable only by you.

## Install from source

```sh
cargo install --git https://github.com/kandahk/padd
```

## Usage

```sh
padd          # start (asks you to log in the first time)
padd login    # choose or change provider and key
padd logout   # remove the saved key
padd status   # show provider, model and config path
```

Settings live in `~/.config/padd/config.toml`.

## License

MIT
