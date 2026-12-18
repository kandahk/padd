#!/bin/sh
# Installs the latest padd release for macOS or Linux.
#   curl -fsSL https://paddterm.dev/install.sh | sh
# Set PADD_VERSION=v0.1.2 to pick a version, or PADD_INSTALL_DIR to choose
# where the binary goes (default: ~/.local/bin). If that folder isn't on
# your PATH, the installer adds it to your shell's startup file; set
# PADD_NO_MODIFY_PATH=1 to skip that.
set -eu

repo="kandahk/padd"
dir="${PADD_INSTALL_DIR:-$HOME/.local/bin}"

say() { printf '%s\n' "$*" >&2; }
fail() { say "padd install: $*"; exit 1; }

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-gnu" ;;
  *) fail "padd runs on macOS and Linux only." ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  arm64 | aarch64) arch="aarch64" ;;
  *) fail "no build for $(uname -m) yet." ;;
esac
target="$arch-$os"

if command -v curl >/dev/null 2>&1; then
  get() { curl -fsSL "$1"; }
  fetch() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  get() { wget -qO- "$1"; }
  fetch() { wget -qO "$2" "$1"; }
else
  fail "needs curl or wget."
fi

version="${PADD_VERSION:-}"
if [ -z "$version" ]; then
  version=$(get "https://api.github.com/repos/$repo/releases/latest" |
    sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
  [ -n "$version" ] || fail "could not find the latest release."
fi

name="padd-$version-$target"
url="https://github.com/$repo/releases/download/$version/$name.tar.gz"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

say "Downloading padd $version for $target..."
fetch "$url" "$tmp/$name.tar.gz" || fail "download failed: $url"
fetch "$url.sha256" "$tmp/$name.tar.gz.sha256" || fail "checksum download failed."

want=$(cut -d ' ' -f 1 "$tmp/$name.tar.gz.sha256")
if command -v sha256sum >/dev/null 2>&1; then
  have=$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
else
  have=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
fi
[ "$want" = "$have" ] || fail "checksum mismatch, not installing."

tar xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
install -m 755 "$tmp/$name/padd" "$dir/padd"
say "Installed padd $version to $dir/padd"

# Put $dir on PATH for new shells, unless it already is.
add_to_path() {
  case "$(basename "${SHELL:-sh}")" in
    zsh) rc="${ZDOTDIR:-$HOME}/.zshrc"; line="export PATH=\"$dir:\$PATH\"" ;;
    bash)
      if [ "$(uname -s)" = Darwin ]; then rc="$HOME/.bash_profile"; else rc="$HOME/.bashrc"; fi
      line="export PATH=\"$dir:\$PATH\"" ;;
    fish)
      rc="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/padd.fish"
      line="fish_add_path -g \"$dir\"" ;;
    *) rc="$HOME/.profile"; line="export PATH=\"$dir:\$PATH\"" ;;
  esac
  if [ -f "$rc" ] && grep -qF "$line" "$rc"; then
    return 0
  fi
  mkdir -p "$(dirname "$rc")"
  printf '\n# Added by the padd installer\n%s\n' "$line" >> "$rc" || return 1
  say "Added $dir to your PATH in $rc"
}

case ":$PATH:" in
  *":$dir:"*) say "Run \`padd\` to start." ;;
  *)
    if [ -n "${PADD_NO_MODIFY_PATH:-}" ]; then
      say "Add $dir to your PATH, then run \`padd\`."
    elif add_to_path; then
      say "Open a new terminal (or run: export PATH=\"$dir:\$PATH\"), then run \`padd\`."
    else
      say "Could not update your shell config. Add $dir to your PATH, then run \`padd\`."
    fi
    ;;
esac
