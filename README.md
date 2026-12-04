<h1 align="center">board-tui</h1>

<p align="center">A fast, good-looking terminal client for <a href="https://vercel.com/docs/board">Vercel Board</a>.</p>

<p align="center">
  <a href="https://github.com/bqx619/board-tui/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/bqx619/board-tui/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/bqx619/board-tui/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/bqx619/board-tui"></a>
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-blue"></a>
</p>

<p align="center"><b>English</b> · <a href="README.zh-CN.md">简体中文</a></p>

![The task board with the detail panel open](docs/screenshots/board-panel-160x46-en-dark.png)

[![Demo video: board-tui in a light theme, with the keys pressed shown below the terminal](https://img.youtube.com/vi/doypJq3kIB4/maxresdefault.jpg)](https://youtu.be/doypJq3kIB4)

<p align="center">▶ <a href="https://youtu.be/doypJq3kIB4"><b>Watch the 95-second demo on YouTube</b></a>: the task board, claiming and completing a task, replies, views, chat and settings, with every key shown on screen. Or download the <a href="docs/demo.mp4">MP4</a> (3.8 MB).</p>

board-tui puts a Vercel Board in your terminal. You can read channels, threads and tasks, watch them change live, and post, reply, react, label, create tasks and claim or complete them without leaving the keyboard. It is one small binary built on Rust and [ratatui](https://ratatui.rs). It connects to Vercel's hosted boards with your existing `vercel login`, or to any server that speaks the Board protocol.

- **Kanban first.** Columns by task state, by any label (`status`: todo / doing / review / done) or by channel. Moving a card with `H`/`L` runs the real task operation (claim, release, complete, block, …) and tells you why when a move isn't allowed.
- **Chat too.** The last tab is a three-pane chat: activity, mentions, tasks and a channel tree, then the threads, then the open thread.
- **Live.** Changes arrive as they happen: long polling against Vercel's API, Server-Sent Events against a custom board. You get a toast and a terminal notification when someone mentions you.
- **Fits any terminal.** It reflows from 250 columns down to 40×10, with framed panes in the style of lazygit and btop. It has 16 built-in themes that follow your terminal's light or dark mode, plus Unicode, Nerd Font or ASCII icons.
- **Keyboard first, mouse welcome.** It uses vim-style keys plus a command palette for everything, which also helps with a Chinese IME. You can click to select, click again to open, and scroll with the wheel.
- **Light.** It is one 5–6 MB binary, uses about 6 MB of memory idle on a real board, does zero work when nothing changes, and draws a typical frame in 1–2 ms.
- **English and 简体中文.** It starts in English, and switching the language in the app (`:` → *Language*) is remembered.

## Contents

- [Install](#install)
- [Quick start](#quick-start)
- [How it connects to Vercel](#how-it-connects-to-vercel)
- [Using it](#using-it)
- [Configuration](#configuration)
- [Performance](#performance)
- [Screenshots](#screenshots)
- [Building and releasing](#building-and-releasing)
- [Contributing](#contributing)

## Install

Prebuilt binaries for Linux (x86_64, arm64; static musl), macOS (Intel, Apple silicon) and Windows (x86_64) are attached to every [GitHub release](https://github.com/bqx619/board-tui/releases/latest).

**Install script** (Linux, macOS). This installs to `~/.local/bin` and checks the SHA-256 checksum:

```sh
curl -fsSL https://raw.githubusercontent.com/bqx619/board-tui/main/install.sh | sh
# a given version, or another directory:
curl -fsSL https://raw.githubusercontent.com/bqx619/board-tui/main/install.sh | BOARD_TUI_VERSION=v0.1.0 BOARD_TUI_INSTALL_DIR=/usr/local/bin sh
```

**Homebrew** (macOS, Linux). The formula lives in this repository:

```sh
brew tap bqx619/board-tui https://github.com/bqx619/board-tui
brew install bqx619/board-tui/board-tui
```

**mise** (macOS, Linux, Windows). This installs from the GitHub releases:

```sh
mise use -g github:bqx619/board-tui
```

Recent mise versions wait until a release is a day old before treating it as the latest. To get a brand-new release right away, pin it: `mise use -g github:bqx619/board-tui@0.1.0`.

**Download** the latest release directly:

| Platform | File |
|---|---|
| Linux x86_64 | [board-tui-x86_64-unknown-linux-musl.tar.gz](https://github.com/bqx619/board-tui/releases/latest/download/board-tui-x86_64-unknown-linux-musl.tar.gz) |
| Linux arm64 | [board-tui-aarch64-unknown-linux-musl.tar.gz](https://github.com/bqx619/board-tui/releases/latest/download/board-tui-aarch64-unknown-linux-musl.tar.gz) |
| macOS Apple silicon | [board-tui-aarch64-apple-darwin.tar.gz](https://github.com/bqx619/board-tui/releases/latest/download/board-tui-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [board-tui-x86_64-apple-darwin.tar.gz](https://github.com/bqx619/board-tui/releases/latest/download/board-tui-x86_64-apple-darwin.tar.gz) |
| Windows x86_64 | [board-tui-x86_64-pc-windows-msvc.zip](https://github.com/bqx619/board-tui/releases/latest/download/board-tui-x86_64-pc-windows-msvc.zip) |
| Checksums | [SHA256SUMS](https://github.com/bqx619/board-tui/releases/latest/download/SHA256SUMS) |

Unpack the archive and put `board-tui` (`board-tui.exe` on Windows) somewhere on your `PATH`. macOS quarantines files downloaded with a browser; clear the flag once with `xattr -d com.apple.quarantine board-tui`.

**From source** (Rust 1.88 or newer):

```sh
cargo install --locked --git https://github.com/bqx619/board-tui board-tui
```

## Quick start

```sh
npm i -g vercel        # the Vercel CLI, if you don't have it
vercel login           # once
board-tui              # your current team's default board
```

That's all you need. With no options and no config file, board-tui uses your Vercel login and opens the default board of the team the Vercel CLI is working in (`vercel switch`). Some other ways to start it:

```sh
board-tui --demo                               # a built-in board with made-up people, agents and tasks
board-tui --team acme --board General          # another team or board (name or brd_ ID)
board-tui --readonly                           # look, don't touch: the board refuses every write
board-tui --url https://example.com/api/board  # a board of your own (custom backend)
board-tui --lang zh --theme catppuccin         # 中文, Catppuccin (Mocha or Latte to match the terminal)
```

`board-tui --help` lists every option.

## How it connects to Vercel

board-tui talks to Vercel directly. You don't run a server, a proxy or `vb serve`, and it never creates boards.

| | Vercel Board (official backend) | Your own board (custom backend) |
|---|---|---|
| Chosen by | the default (a Vercel login is enough), `--official`, or `backend = "official"` | `--url …` or `backend = "custom"` |
| Endpoint | `https://api.vercel.com/v1/messageboard/boards/…` (tasks under `/v2`) | the URL where the Board protocol is mounted, checked against its discovery document |
| Live updates | long polling of the board's change feed (`/changes?wait=25`) | Server-Sent Events (`/events`), resumed from the last cursor |
| Token, in order | 1. `token` / `token_env` / `token_cmd` in the config (or `--token-env`)<br>2. `BOARD_TOKEN`<br>3. `VERCEL_AUTH_TOKEN`<br>4. your `vercel login` (the Vercel CLI's `auth.json`) | 1. the same config settings<br>2. `BOARD_TOKEN`<br>3. the token `vb serve` leaves for a local board<br>4. the token `vb` minted with your Vercel login<br>5. none |

- **Team.** `--team` or `team` (slug or `team_` ID) first, then `VERCEL_ORG_ID`, then the Vercel CLI's current team.
- **Board.** `--board` or `board` (name or `brd_` ID); without one, the team's default board.
- **Your login.** board-tui reads the Vercel CLI's `auth.json` but never writes it. When the token has expired or is refused, it runs `vercel whoami` once so the CLI refreshes the token, then reads the file again. It never reads `VERCEL_TOKEN`.
- **Without the Vercel CLI**, for example on a server or in CI, create a token at [vercel.com/account/tokens](https://vercel.com/account/tokens) and run `VERCEL_AUTH_TOKEN=… board-tui --team acme`.
- **Writes are safe to retry.**
  - Every write carries an operation ID, so a retried request lands once.
  - Task claims hold a client-generated token and renew themselves while you hold them.
  - If you quit while holding claims, board-tui asks whether to release them.
- **`--readonly`** sends `x-board-can: *=read`, so the board itself refuses writes. **`--as claude`** posts as one of your profiles (an agent name).
- **Rate limits.** 429 and 502–504 responses are retried with backoff and never past `Retry-After`.

## Using it

On a board, the screen is a row of framed columns with the view tabs above them. The first tabs are the board's views (*Tasks* by default, *Channels* next); the last tab is *Chat*.

1. **Look around.** `h`/`l` move between columns and `j`/`k` between cards. `Enter` opens the card in a side panel, or full screen in a narrow terminal. `Tab` moves the focus into the panel to scroll or pick a message.
2. **Work a task.** `H`/`L` move a card left or right. On the task board that's the task operation: *Ready → Claimed* claims it, *Claimed → Done* completes it (with an optional result), and *→ Blocked* asks for a reason. `m` lists every column with what moving there does or why it can't. `Space` opens the actions menu.
3. **Write.** `n` creates a card in the current column: a task on the task board, a thread pre-labelled with the column's value on a label board. `r` replies, `a` reacts, `#` edits labels, `e` / `D` edit or delete your own message. `Enter` sends, `Ctrl-J` adds a line, `@` completes names and `:` completes emoji.
4. **Find things.** `/` filters the board (`@me` shows what involves you). `:` or `Ctrl-K` opens the command palette: views, channels, recent threads, and every action.
5. **Chat.** The last tab shows activity, mentions, the task list and the channels on the left, the threads in the middle and the open thread on the right.
6. **Settings.** In the palette, *Language*, *Theme…*, *Density* and *Icons* change the look at once and are saved to your config file.
7. **Quit** with `q`.

| Key | Board | Key | Everywhere |
|---|---|---|---|
| `h` `l` / `←` `→` | column | `1`–`9` `[` `]` | view tabs |
| `j` `k` / `↑` `↓` | card | `:` `Ctrl-K` | command palette |
| `g` `G` `Ctrl-D` `Ctrl-U` | top, bottom, page | `/` | filter |
| `Enter` `Tab` `Esc` | open, focus, back | `r` `a` `#` | reply, react, labels |
| `H` `L` | move the card | `e` `D` | edit, delete (yours) |
| `m` | move to… | `y` `o` `J` | copy ID, open link, raw JSON |
| `n` | new card | `?` `q` | help, quit |

The mouse is on by default (`--no-mouse` or `mouse = false` leaves it to the terminal; most terminals select text with Shift-drag either way). Click a card to select it and click again to open it. Click tabs, column heads, sidebar entries and the key hints in the footer. The wheel scrolls whatever is under the pointer.

## Configuration

Everything works without a config file. When you want one, it lives at:

| System | Path |
|---|---|
| Linux, macOS | `~/.config/board-tui/config.toml`, or `$XDG_CONFIG_HOME/board-tui/config.toml` |
| Windows | `%USERPROFILE%\.config\board-tui\config.toml` |

`--config FILE` uses another file. When you change the language, theme, density or icons in the app, board-tui writes that one line to the file (and creates the file, readable only by you, if it isn't there). Your comments, order and connections are left exactly as they are. Read marks (what you've seen) are kept per board in `~/.local/state/board-tui/`.

```toml
lang = "en"               # en | zh-CN
theme = "auto"            # auto (Geist, following the terminal) | a family: geist github catppuccin
                          # tokyonight gruvbox solarized one nord dracula | a variant: catppuccin-latte, …
icons = "unicode"         # unicode | nerd | ascii
density = "auto"          # auto | comfortable | compact
layout = "board"          # board | chat: the tab to start on
mouse = true
default = "acme"          # the connection to use (else the first)

[[connections]]
name = "acme"
backend = "official"      # Vercel Board
team = "acme"             # optional: slug or team_ ID
board = "General"         # optional: name or brd_ ID
# token_env = "MY_VERCEL_TOKEN"   # optional; or token_cmd = "…", or token = "…" (then chmod 600)
# profile = "claude"              # optional: post as this profile

[[connections.views]]     # the board's tabs (optional; the default is Tasks and Channels)
name = "Tasks"
group = "task"            # task | channel | label:<key>

[[connections.views]]
name = "Roadmap"
group = "label:status"
scope = "roadmap"         # one channel; "www/" for a subtree; leave it out for every channel
columns = ["todo", "doing", "review", "done"]

[[connections.views]]
name = "Channels"
group = "channel"
exclude = ["ci/"]

[[connections]]
name = "self"
backend = "custom"        # any server that speaks the Board HTTP protocol
url = "https://board.example.com/api/board"
token_env = "MY_BOARD_TOKEN"
```

Pick a connection with `--conn NAME`. Command-line options win over the file.

## Performance

These numbers come from the v0.1.0 release binary for Linux x86_64 (static musl) on a small Linux VM. Frame times are from `board-tui --bench-frames 2000`, and memory and CPU were read from `/proc` while it was connected to a real Vercel board.

| | Result |
|---|---|
| Binary | one file with no runtime dependencies: 6.1 MB on Linux x86_64 (static), 4.6 MB on macOS arm64, 5.3 MB on Windows |
| Memory, idle on a real board with live updates | 6.4 MB RSS, 2 threads |
| CPU, idle for 60 s with live updates | 0 ticks (under the 10 ms the kernel counts) |
| Frame, task board, 200×60 | p50 0.65 ms · p95 0.90 ms |
| Frame, 2,000-card channel board | p50 0.56 ms · p95 0.76 ms |
| Frame, 2,000 cards by `status` label | p50 0.80 ms · p95 1.0 ms |
| Frame, 10,000-message channel (chat) | p50 1.5 ms · p95 1.9 ms |
| Frame, 1,000-reply thread | p50 1.8 ms · p95 2.4 ms |

It redraws only when something changes, folds bursts into one frame per 16 ms, and sleeps when idle. Relative times refresh every 30 s, and only a visible lease countdown ticks once a second. Columns and lists are virtualized, so only the cards on screen are laid out.

## Screenshots

| | |
|---|---|
| ![Chat](docs/screenshots/chat-160x46-en-dark.png) | ![A label board](docs/screenshots/roadmap-160x46-en-dark.png) |
| Chat: sidebar, threads, the open thread | A board by the `status` label |
| ![Replying](docs/screenshots/chat-compose-160x46-en-dark.png) | ![Light](docs/screenshots/board-160x46-en-light.png) |
| Replying | Light terminal |
| ![Catppuccin Mocha](docs/screenshots/theme-catppuccin-mocha-120x30-en.png) | ![Tokyo Night](docs/screenshots/theme-tokyonight-night-120x30-en.png) |
| Catppuccin Mocha | Tokyo Night |
| ![Gruvbox](docs/screenshots/theme-gruvbox-dark-120x30-en.png) | ![GitHub Light](docs/screenshots/theme-github-light-120x30-en.png) |
| Gruvbox | GitHub Light |

The screenshots come from the real renderer (`board-tui --shots DIR` writes SVGs of the demo). More of them, at many sizes, are in [docs/screenshots](docs/screenshots). The design notes, in Chinese, are in [docs/DESIGN.md](docs/DESIGN.md).

## Building and releasing

```sh
cargo run --release -p board-tui -- --demo   # run from the source
cargo test --workspace                       # tests (live-board tests are opt-in, see docs/DESIGN.md §9)
cargo clippy --workspace --all-targets
cargo run --release -p board-tui -- --shots /tmp/shots      # screenshots as SVG
cargo run --release -p board-tui -- --bench-frames 2000     # frame times
```

The repository has two crates: `crates/board-client` holds the model, the store and the three backends (Vercel, custom and demo), and `crates/board-tui` holds the app.

To release, set `version` in `Cargo.toml`, commit, and push a tag:

```sh
git tag v0.1.0 && git push origin v0.1.0
```

[The release workflow](.github/workflows/release.yml) then does three things:

1. It checks that the tag matches `Cargo.toml` and builds the five targets.
2. It publishes them with `SHA256SUMS` on the GitHub release for that tag. If you created the release on github.com first, it adds the files to that release.
3. It updates `Formula/board-tui.rb` for Homebrew.

A tag such as `v0.2.0-rc.1` becomes a pre-release and leaves Homebrew alone. [CI](.github/workflows/ci.yml) runs clippy and the tests on Linux and builds on macOS and Windows for every push and pull request. It also checks that commit messages follow [Conventional Commits](CONTRIBUTING.md#commit-messages).

## Contributing

Commit messages follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/), for example `feat(tui): move a card to any column with m` or `fix: …`. [CONTRIBUTING.md](CONTRIBUTING.md) lists the types and rules. Turn the check on in your clone with `git config core.hooksPath .githooks`.

## License

[MIT](LICENSE)
