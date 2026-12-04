#!/bin/sh
# Checks commit messages against Conventional Commits 1.0.0 (see CONTRIBUTING.md).
#
#   scripts/check-commit-msg.sh FILE           one message; the commit-msg hook passes it
#   scripts/check-commit-msg.sh --range A..B   every commit in A..B except merges (CI)
set -eu

types='feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert'
header="^($types)(\([a-z0-9][a-z0-9._/-]*\))?!?: [^ ]"
max=100

# check WHERE: reads one message on stdin, prints what is wrong with it, fails if anything is.
check() {
  where=$1
  # Lines git drops anyway: comments, and blank lines before the subject.
  msg=$(grep -v '^#' | sed '/./,$!d')
  subject=$(printf '%s\n' "$msg" | sed -n 1p)
  second=$(printf '%s\n' "$msg" | sed -n 2p)
  case $subject in
    'Merge '* | 'Revert "'* | 'fixup! '* | 'squash! '* | 'amend! '*) return 0 ;;
  esac
  bad=''
  if ! printf '%s\n' "$subject" | grep -Eq "$header"; then
    bad="the subject must look like 'type(scope): description' with type one of: $(echo "$types" | tr '|' ' ')"
  elif [ "$(printf '%s' "$subject" | wc -m)" -gt "$max" ]; then
    bad="the subject is longer than $max characters"
  else
    case $subject in
      *.) bad='the subject must not end with a period' ;;
    esac
  fi
  if [ -z "$bad" ] && [ -n "$second" ]; then
    bad='leave a blank line between the subject and the body'
  fi
  if [ -n "$bad" ]; then
    printf '%s: %s\n  %s\n' "$where" "$bad" "$subject" >&2
    return 1
  fi
}

if [ "${1:-}" = --range ]; then
  [ $# -eq 2 ] || { echo "usage: $0 --range A..B" >&2; exit 2; }
  failed=0
  for c in $(git rev-list --no-merges --reverse "$2"); do
    git log -1 --format=%B "$c" | check "$(git log -1 --format=%h "$c")" || failed=1
  done
  if [ "$failed" -ne 0 ]; then
    echo 'See CONTRIBUTING.md#commit-messages; rewrite them with git rebase -i and git commit --amend.' >&2
  fi
  exit "$failed"
fi

[ $# -eq 1 ] || { echo "usage: $0 FILE | --range A..B" >&2; exit 2; }
if ! check 'commit message' < "$1"; then
  echo 'See CONTRIBUTING.md#commit-messages. Your message is kept in .git/COMMIT_EDITMSG.' >&2
  exit 1
fi
