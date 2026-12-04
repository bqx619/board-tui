# Contributing

[中文](CONTRIBUTING.zh-CN.md)

## Commit messages

Every commit message follows [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/):

```
<type>[(<scope>)][!]: <description>

[body]

[footers]
```

### Types

These are the types of [@commitlint/config-conventional](https://github.com/conventional-changelog/commitlint/tree/master/%40commitlint/config-conventional), which come from the Angular convention.

| Type | Use it for | Version bump |
|---|---|---|
| `feat` | a new feature for people who use board-tui | minor |
| `fix` | a bug fix | patch |
| `docs` | documentation only: README, `docs/`, comments | — |
| `style` | formatting and whitespace only, no change in behavior | — |
| `refactor` | a code change that neither fixes a bug nor adds a feature | — |
| `perf` | a change that makes it faster or smaller | — |
| `test` | tests only | — |
| `build` | `Cargo.toml`, `Cargo.lock`, build profiles, dependencies | — |
| `ci` | the GitHub Actions workflows and the scripts they run | — |
| `chore` | anything else that touches neither the code nor its tests, e.g. the Homebrew formula | — |
| `revert` | undoing an earlier commit | — |

A breaking change bumps the major version, whatever its type. Until 1.0, it bumps the minor version instead.

### Scopes

A scope is optional. When the change is about one part, name that part: `client` (the `board-client` crate), `tui`, `config`, `i18n`, `theme`, `demo`, `release`, `homebrew`, `deps`. Leave the scope out when the change is broad.

### Rules

- Write the type and the scope in lowercase.
- Write the description in the imperative ("add", not "added" or "adds"), without a capital first letter or a period at the end.
- Keep the whole first line under 72 characters. The check allows up to 100.
- Put a blank line before the body. In the body, say what changed and why, wrapped at 72 characters.
- Mark a breaking change with `!` before the colon, a `BREAKING CHANGE: <what users must do>` footer, or both.
- Put references in footers, e.g. `Refs: #12` or `Closes #12`.
- Make one change per commit. If a change fits two types, split it into two commits.

### Examples

```
feat(tui): move a card to any column with m
fix(i18n): say "1 reply" instead of "1 replies"
docs: add a demo video to the README
ci: check commit messages
build(deps): update ratatui to 0.30
chore(homebrew): update formula to 0.1.1
```

```
feat(config)!: rename the views table to boards

BREAKING CHANGE: rename [[connections.views]] to [[connections.boards]]
in config.toml.
```

### Checks

- **Locally:** turn the hook on once per clone with `git config core.hooksPath .githooks`. It runs [scripts/check-commit-msg.sh](scripts/check-commit-msg.sh) on every commit and rejects a message that doesn't follow these rules. `sh scripts/check-commit-msg.sh --range origin/main..HEAD` checks the commits you haven't pushed yet.
- **In CI:** the *Commit messages* job checks every commit pushed to `main` and every commit in a pull request.
- **Exempt:** merge commits, the messages `git revert` writes, and `fixup!`/`squash!`/`amend!` commits.

Commits made before this rule, up to v0.1.0, are left as they are.

## Before you open a pull request

Keep to the style of the code around your change; the code base is not formatted with rustfmt. Then run:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Give the pull request a title in the same format, because a squash merge uses it as the commit message.
