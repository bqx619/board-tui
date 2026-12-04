#!/bin/sh
# Installs board-tui from its GitHub releases (Linux and macOS, x86_64 and arm64):
#
#   curl -fsSL https://raw.githubusercontent.com/bqx619/board-tui/main/install.sh | sh
#
# BOARD_TUI_VERSION=v0.1.0 installs that release instead of the latest;
# BOARD_TUI_INSTALL_DIR=/somewhere/bin installs there instead of ~/.local/bin.
set -eu

repo="bqx619/board-tui"
version="${BOARD_TUI_VERSION:-latest}"
dir="${BOARD_TUI_INSTALL_DIR:-$HOME/.local/bin}"

say() { echo "board-tui: $*"; }
fail() { echo "board-tui: $*" >&2; exit 1; }

case "$(uname -s)" in
  Linux) os=unknown-linux-musl ;;
  Darwin) os=apple-darwin ;;
  *) fail "no prebuilt binary for $(uname -s); download one from https://github.com/$repo/releases or run: cargo install --locked --git https://github.com/$repo board-tui" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) fail "no prebuilt binary for $(uname -m); try: cargo install --locked --git https://github.com/$repo board-tui" ;;
esac

asset="board-tui-$arch-$os.tar.gz"
if [ "$version" = latest ]; then
  base="https://github.com/$repo/releases/latest/download"
else
  base="https://github.com/$repo/releases/download/$version"
fi

fetch() {
  if command -v curl > /dev/null 2>&1; then
    curl -fsSL "$1" -o "$2"
  elif command -v wget > /dev/null 2>&1; then
    wget -qO "$2" "$1"
  else
    fail "needs curl or wget"
  fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading $asset ($version)"
fetch "$base/$asset" "$tmp/$asset" || fail "couldn't download $base/$asset"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || fail "couldn't download $base/SHA256SUMS"

want=$(awk -v f="$asset" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1 }' "$tmp/SHA256SUMS")
if command -v sha256sum > /dev/null 2>&1; then
  got=$(sha256sum "$tmp/$asset" | cut -d ' ' -f 1)
else
  got=$(shasum -a 256 "$tmp/$asset" | cut -d ' ' -f 1)
fi
[ -n "$want" ] && [ "$want" = "$got" ] || fail "checksum mismatch for $asset"

tar -xzf "$tmp/$asset" -C "$tmp" board-tui
mkdir -p "$dir"
mv -f "$tmp/board-tui" "$dir/board-tui"
chmod 755 "$dir/board-tui"
say "installed $("$dir/board-tui" --version) to $dir/board-tui"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) say "add $dir to your PATH, e.g. echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
say "next: vercel login (once), then board-tui   ·   or board-tui --demo to look around"
