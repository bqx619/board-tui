#!/bin/sh
# Prints the Homebrew formula for a release: homebrew-formula.sh v0.1.0 owner/board-tui SHA256SUMS
# (the release workflow writes it to Formula/board-tui.rb).
set -eu
tag="$1"
repo="$2"
sums="$3"
version="${tag#v}"
base="https://github.com/$repo/releases/download/$tag"

sha() {
  s=$(awk -v f="board-tui-$1.tar.gz" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1 }' "$sums")
  if [ -z "$s" ]; then
    echo "homebrew-formula: no checksum for board-tui-$1.tar.gz in $sums" >&2
    exit 1
  fi
  echo "$s"
}

asset() {
  printf '      url "%s/board-tui-%s.tar.gz"\n      sha256 "%s"\n' "$base" "$1" "$(sha "$1")"
}

cat <<EOF
# Written by the release workflow (scripts/homebrew-formula.sh): don't edit it by hand.
class BoardTui < Formula
  desc "Fast, beautiful terminal UI for Vercel Board"
  homepage "https://github.com/$repo"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
$(asset aarch64-apple-darwin)
    end
    on_intel do
$(asset x86_64-apple-darwin)
    end
  end

  on_linux do
    on_arm do
$(asset aarch64-unknown-linux-musl)
    end
    on_intel do
$(asset x86_64-unknown-linux-musl)
    end
  end

  def install
    bin.install "board-tui"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/board-tui --version")
  end
end
EOF
