#!/bin/sh
# Test table for .claude/hooks/block-destructive.sh.
#   sh .claude/hooks/test-block-destructive.sh
# Each case: <expected-exit> <command>. 2 = blocked, 0 = allowed.
HOOK=".claude/hooks/block-destructive.sh"
fail=0
total=0

check() {
  expected=$1
  cmd=$2
  total=$((total + 1))
  payload=$(printf '{"tool_input":{"command":%s}}' "$(printf '%s' "$cmd" | jq -Rs .)")
  out=$(printf '%s' "$payload" | sh "$HOOK" 2>&1)
  rc=$?
  if [ "$rc" = "$expected" ]; then
    printf 'ok    %-3s %s\n' "$rc" "$cmd"
  else
    printf 'FAIL  got=%s want=%s  %s\n' "$rc" "$expected" "$cmd"
    printf '      %s\n' "$out"
    fail=$((fail + 1))
  fi
}

# --- must be blocked --------------------------------------------------------
check 2 'git push --force origin worktree-init-claude-md'
check 2 'git push -f origin main'
check 2 'git push --force-with-lease origin feature'
check 2 'git push origin main'
check 2 'git push origin master'
check 2 'git push origin main:main'
check 2 'git push origin refs/heads/main'
check 2 'cd /tmp && git push -f'
check 2 'git reset --hard HEAD~1'
check 2 'git clean -fdx'
check 2 'git clean -dfx'
check 2 'rm -rf /'
check 2 'rm -rf ~'
check 2 'rm -rf *'
check 2 'rm -fr /Users/hgxszhj'
check 2 'rm -rf .'

# --- must be allowed --------------------------------------------------------
check 0 'git push origin worktree-init-claude-md'
check 0 'git push origin feature/some-thing'
check 0 'git push --follow-tags origin worktree-init-claude-md'
check 0 'git push origin main-feature'
check 0 'git status'
check 0 'git diff --stat'
check 0 'cargo test --workspace'
check 0 'cargo clippy --workspace --all-targets -- -D warnings'
check 0 'git clean -fd'
check 0 'rm -rf target'
check 0 'rm -rf ./build'
check 0 'rm -rf crates/exam-engine/target'
check 0 'git reset --soft HEAD~1'
check 0 'git reset HEAD file'
check 0 'echo "rm -rf / is dangerous"'

printf '\n%d cases, %d failed\n' "$total" "$fail"
[ "$fail" = "0" ] || exit 1
