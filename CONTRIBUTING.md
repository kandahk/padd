# Contributing to padd

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

## Reporting a bug

Open an issue at https://github.com/kandahk/padd/issues with:

- your OS, terminal and shell (for example macOS 15, Ghostty, zsh)
- `padd --version` and your provider (Anthropic, OpenAI, Google, OpenRouter, Ollama, ...)
- what you typed, what you expected and what happened

If it's about what padd typed or sent, run padd with `PADD_DEBUG=1` and attach the relevant lines of `~/.config/padd/debug.log`. Check them first: they include your requests and the commands padd ran. Never paste API keys.

Report security problems privately, through GitHub's "Report a vulnerability" button on the Security tab, not in a public issue.

## Making a change

1. Fork the repo and create a branch.
2. Make your change. Keep pull requests focused on one thing.
3. Run the same checks CI runs:

   ```sh
   cargo fmt --all
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

4. If you changed behaviour people see, update `README.md`.
5. Open a pull request that says what changed and how you tested it. For terminal behaviour, say which terminal and shell you tried.

For bigger changes, such as a new provider or a new `/` command, open an issue first so we can agree on the approach.

## Sign your commits (DCO)

padd uses the [Developer Certificate of Origin](https://developercertificate.org/) (DCO). By signing off, you confirm that you wrote the change, or otherwise have the right to submit it under the project's MIT license.

Add a sign-off line to every commit with `-s`:

```sh
git commit -s -m "Fix the thing"
```

This adds a line like the one below, using your git name and email:

```
Signed-off-by: Your Name <you@example.com>
```

A check on every pull request makes sure each commit has a sign-off that matches its author. If you forgot, fix it with:

```sh
git rebase --signoff main
git push --force-with-lease
```

## License

padd is MIT licensed. By contributing, you agree that your contributions are licensed under the same terms.
