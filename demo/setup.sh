#!/bin/sh
# Builds a throwaway demo folder and a clean zsh setup for recording padd GIFs.
# Nothing personal shows: history, prompt and files are all made up.
set -e
# Outside your home folder, and the tapes set HOME to it, so neither the prompt
# nor padd's explanations show your user name.
D="${PADD_DEMO:-/Users/Shared/padd-demo}"
REAL_HOME="$HOME"
rm -rf "$D"
# /Users/Shared is writable by every user: create the folder fresh (fails if
# someone else made it first), private to you, and make sure it's really yours.
mkdir -m 700 "$D"
if [ ! -O "$D" ] || [ -L "$D" ]; then echo "setup.sh: $D is not yours, stopping" >&2; exit 1; fi
mkdir -p "$D/zdot" "$D/projects/backups" "$D/projects/logs" "$D/projects/web/node_modules/left-pad" "$D/projects/api/node_modules/express" "$D/projects/video"

# Clean zsh: short prompt, demo-only history, no plugins.
cat > "$D/zdot/.zshrc" <<'RC'
PROMPT='%F{cyan}%~%f $ '
HISTFILE="$ZDOTDIR/.zsh_history"
SAVEHIST=1000
HISTSIZE=1000
setopt INC_APPEND_HISTORY
RC
cat > "$D/zdot/.zsh_history" <<'H'
git status
git log --oneline -5
docker compose up -d
docker ps
ls -la
H

# Safety net for 4-web: installers in PATH only say they were skipped.
mkdir -p "$D/stubbin"
for c in brew npm npx pnpm yarn bun pip pip3 cargo gem; do
  printf '#!/bin/sh\necho "(demo: $(basename "$0") not run)"; exit 1\n' > "$D/stubbin/$c"
  chmod +x "$D/stubbin/$c"
done

# padd keeps using your real login and settings.
mkdir -p "$D/.config"
ln -s "$REAL_HOME/.config/padd" "$D/.config/padd"

cd "$D/projects"
# Big files are sparse, so they take no real disk space.
mkfile -n 1500m video/raw.mov 2>/dev/null || truncate -s 1500M video/raw.mov
mkfile -n 1200m backups/db-2026-11-30.tar.gz 2>/dev/null || truncate -s 1200M backups/db-2026-11-30.tar.gz
mkfile -n 300m backups/db-2026-12-14.tar.gz 2>/dev/null || truncate -s 300M backups/db-2026-12-14.tar.gz
touch -t 202611300900 backups/db-2026-11-30.tar.gz
for f in app worker cron; do
  printf 'started\nok\n' > "logs/$f.log"
done
touch -t 202612010900 logs/cron.log logs/worker.log
echo '{"name":"web"}' > web/package.json
echo '{"name":"api"}' > api/package.json
printf 'port: 8080\n' > config.yaml
echo "Demo folder ready: $D/projects"
