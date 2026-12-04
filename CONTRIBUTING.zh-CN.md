# 参与贡献

[English](CONTRIBUTING.md)

## 提交信息

所有提交信息都遵循 [Conventional Commits 1.0.0](https://www.conventionalcommits.org/zh-hans/v1.0.0/)（约定式提交）：

```
<type>[(<scope>)][!]: <description>

[正文]

[脚注]
```

### 类型

类型取自 [@commitlint/config-conventional](https://github.com/conventional-changelog/commitlint/tree/master/%40commitlint/config-conventional)，它沿用的是 Angular 约定。

| 类型 | 用途 | 版本号变化 |
|---|---|---|
| `feat` | 面向使用者的新功能 | minor |
| `fix` | 修复 bug | patch |
| `docs` | 只改文档：README、`docs/`、注释 | — |
| `style` | 只调整格式和空白，不改变行为 | — |
| `refactor` | 既不修 bug 也不加功能的代码改动 | — |
| `perf` | 让它更快或更小的改动 | — |
| `test` | 只改测试 | — |
| `build` | `Cargo.toml`、`Cargo.lock`、构建配置、依赖 | — |
| `ci` | GitHub Actions 工作流及其调用的脚本 | — |
| `chore` | 不动代码也不动测试的其它改动，例如 Homebrew formula | — |
| `revert` | 撤销之前的提交 | — |

不管是哪种类型，只要是破坏性变更，就升 major 版本；1.0 之前改为升 minor 版本。

### 范围

范围（scope）可选。改动集中在某一部分时写上那部分：`client`（`board-client` crate）、`tui`、`config`、`i18n`、`theme`、`demo`、`release`、`homebrew`、`deps`。改动涉及面广时就不写。

### 规则

- 类型和范围用小写。
- 描述用祈使句（写 "add"，不写 "added" 或 "adds"），首字母不大写，结尾不加句号。
- 第一行整体不超过 72 个字符；检查脚本的上限是 100。
- 正文前空一行。正文写改了什么、为什么改，每行不超过 72 个字符。
- 破坏性变更在冒号前加 `!`，或者加脚注 `BREAKING CHANGE: <使用者需要做什么>`，两者也可以都写。
- 关联的 issue 写在脚注里，例如 `Refs: #12` 或 `Closes #12`。
- 一个提交只做一件事。一个改动同时属于两种类型时，拆成两个提交。

### 示例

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

### 检查

- **本地：** 每次 clone 后运行一次 `git config core.hooksPath .githooks` 开启钩子。之后每次提交都会运行 [scripts/check-commit-msg.sh](scripts/check-commit-msg.sh)，不符合规则的提交信息会被拒绝。`sh scripts/check-commit-msg.sh --range origin/main..HEAD` 可以检查还没推送的提交。
- **CI：** *Commit messages* 任务会检查推送到 `main` 的每个提交，以及 pull request 里的每个提交。
- **不检查：** 合并提交、`git revert` 自动生成的提交信息，以及 `fixup!`、`squash!`、`amend!` 提交。

这条规则生效之前的提交（v0.1.0 及更早）保持原样。

## 提 pull request 之前

代码风格跟周围的代码保持一致（这个仓库没有用 rustfmt 统一格式），然后运行：

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

pull request 的标题也用同样的格式，因为 squash 合并时会把它用作提交信息。
