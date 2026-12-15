#!/usr/bin/env bash
# Prints a Homebrew formula for a release.
# Usage: render.sh v0.1.0 <folder with the .sha256 files>
set -euo pipefail
tag="$1"
dir="$2"
version="${tag#v}"
repo="${GITHUB_REPOSITORY:-kandahk/padd}"
sha() { cut -d' ' -f1 "$dir/padd-$tag-$1.tar.gz.sha256"; }
url() { echo "https://github.com/$repo/releases/download/$tag/padd-$tag-$1.tar.gz"; }

cat <<RUBY
class Padd < Formula
  desc "AI-assisted terminal: type # and plain English to get commands. Bring your own key"
  homepage "https://github.com/$repo"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
      url "$(url aarch64-apple-darwin)"
      sha256 "$(sha aarch64-apple-darwin)"
    end
    on_intel do
      url "$(url x86_64-apple-darwin)"
      sha256 "$(sha x86_64-apple-darwin)"
    end
  end

  on_linux do
    on_arm do
      url "$(url aarch64-unknown-linux-gnu)"
      sha256 "$(sha aarch64-unknown-linux-gnu)"
    end
    on_intel do
      url "$(url x86_64-unknown-linux-gnu)"
      sha256 "$(sha x86_64-unknown-linux-gnu)"
    end
  end

  def install
    bin.install "padd"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/padd --version")
  end
end
RUBY
