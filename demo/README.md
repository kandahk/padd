# Demo GIFs

VHS tapes for the README, paddterm.dev and launch galleries (1270x760).

```sh
brew install vhs
padd login        # once, any provider
demo/record.sh               # all tapes
demo/record.sh 3-safety.tape # one tape
```

`setup.sh` builds `/Users/Shared/padd-demo` (the tapes use it as HOME, so your user name never shows) with made-up files and a clean zsh (own prompt
and history via `ZDOTDIR`), so nothing personal shows. AI output varies, so
re-record a take if it looks off. `4-web` needs web search to work for your
provider; it answers `n` so nothing is installed.
