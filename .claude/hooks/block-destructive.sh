#!/bin/sh
# PreToolUse guard for Bash — blocks the destructive commands this repo's rules forbid.
#
# WHY A HOOK AND NOT A MOD: a PreToolUse hook that exits 2 stops the call BEFORE
# permission rules are evaluated and before a mod's `tool.check` handler runs.
# Mod-based guards (blast-radius, secret-guard) are only a soft guarantee on this
# machine — see HANDOFF.md "mod 批准会绕过权限规则" — but this hook cannot be
# approved away by a mod.
#
# Contract: exit 0 = allow, exit 2 = block (reason on stderr), other = non-blocking error.
#
# Invoked as `sh .claude/hooks/block-destructive.sh` from .claude/settings.json, so it
# does not depend on the executable bit surviving a clone.

block() {
  printf 'blocked by .claude/hooks/block-destructive.sh: %s\n' "$1" >&2
  printf 'If this was intentional, run it yourself in a terminal, or tell Claude to use a different command.\n' >&2
  exit 2
}

cmd=$(jq -r '.tool_input.command // empty' 2>/dev/null)
[ -z "$cmd" ] && exit 0

# Every shell word in the command, so `git push origin main` and
# `cd x && git push -f` are both seen.
words=$(printf '%s\n' "$cmd" | tr '\n;|&' '   ' | tr -s ' ' '\n' | grep -v '^$')

has_word_re() { printf '%s\n' "$words" | grep -qE "$1"; }

# --- force push -------------------------------------------------------------
if has_word_re '^git$' && has_word_re '^push$'; then
  if has_word_re '^--force$' || has_word_re '^--force-with-lease$' \
     || has_word_re '^-f$' || has_word_re '^--force-if-includes$'; then
    block "force push is not allowed in this repo"
  fi
  # a refspec like main:main, or a bare main/master target
  if has_word_re '^(main|master)$' || has_word_re '^(main|master):' \
     || has_word_re ':(main|master)$' || has_word_re '^(refs/heads/)?(main|master)$'; then
    block "pushing to main/master is not allowed in this repo"
  fi
fi

# --- git reset --hard -------------------------------------------------------
if has_word_re '^git$' && has_word_re '^reset$' && has_word_re '^--hard$'; then
  block "git reset --hard discards uncommitted work"
fi

# --- git clean -fdx ---------------------------------------------------------
# Only the -x variant is blocked: it also deletes gitignored files, which in this
# repo means .env and *.db. Plain `git clean -fd` (untracked only) is left alone —
# that is ordinary cleanup.
if has_word_re '^git$' && has_word_re '^clean$' && has_word_re '^-[a-zA-Z]*f[a-zA-Z]*x[a-zA-Z]*$'; then
  block "git clean -fdx deletes gitignored files (.env, *.db) too"
fi

# --- rm -rf aimed at a root or home directory -------------------------------
if has_word_re '^rm$' \
   && { has_word_re '^-[a-zA-Z]*[rR][a-zA-Z]*f[a-zA-Z]*$' || has_word_re '^-[a-zA-Z]*f[a-zA-Z]*[rR][a-zA-Z]*$'; }; then
  if has_word_re '^/$' || has_word_re '^\*$' || has_word_re '^~$' \
     || has_word_re '^~/\*$' || has_word_re '^\.\.$' || has_word_re '^\.$' \
     || has_word_re '^/Users/[^ ]*$' || has_word_re '^/home/[^ ]*$'; then
    block "rm -rf against a root, home or wildcard target"
  fi
fi

exit 0
