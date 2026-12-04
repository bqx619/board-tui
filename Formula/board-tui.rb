# Written by the release workflow (scripts/homebrew-formula.sh): don't edit it by hand.
class BoardTui < Formula
  desc "Fast, beautiful terminal UI for Vercel Board"
  homepage "https://github.com/bqx619/board-tui"
  version "0.1.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/bqx619/board-tui/releases/download/v0.1.0/board-tui-aarch64-apple-darwin.tar.gz"
      sha256 "8e8f584ef65d8e548a493730f51a4b711a5c65b9e72e9f95e7a317981d1b3716"
    end
    on_intel do
      url "https://github.com/bqx619/board-tui/releases/download/v0.1.0/board-tui-x86_64-apple-darwin.tar.gz"
      sha256 "cc5c8fa2e8a92ac22bf7bccbec5b1eec39f6457f329dd1f09c0593672d2b8ea1"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/bqx619/board-tui/releases/download/v0.1.0/board-tui-aarch64-unknown-linux-musl.tar.gz"
      sha256 "3bc08f93a81933b9235dd6f8e317578365e82b801e816f236cbf022218dd729e"
    end
    on_intel do
      url "https://github.com/bqx619/board-tui/releases/download/v0.1.0/board-tui-x86_64-unknown-linux-musl.tar.gz"
      sha256 "8f2f5a177854c360b14024c4a24e7ff3c0859d1107719128e40e2cf5c94002b7"
    end
  end

  def install
    bin.install "board-tui"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/board-tui --version")
  end
end
