#!/bin/sh
# setup-agent-env.sh — one-shot setup for this machine's Claude Code environment.
#
# WHY THIS EXISTS: a worktree-isolated agent session cannot write to ~/.claude,
# ~/.config or the shared git config — the harness sandbox refuses it. So the
# remaining setup steps live here instead, where they are reviewable,
# version-controlled and re-runnable.
#
# It is idempotent: every step checks the current state first and reports
# "already done" rather than repeating the write.
#
#   sh scripts/setup-agent-env.sh            # apply
#   sh scripts/setup-agent-env.sh --dry-run  # print what it would do
#
# Backs up ~/.claude/settings.json before patching it.
set -eu

CFG="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
SETTINGS="$CFG/settings.json"
REPO_ROOT=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
DRY=0
if [ "${1:-}" = "--dry-run" ]; then DRY=1; fi

run() {
  if [ "$DRY" = "1" ]; then
    printf '[dry-run] %s\n' "$*"
  else
    "$@"
  fi
}
say() { printf '%s\n' "$*"; }
note() { printf '  %s\n' "$*"; }

say "== 1. ponytail: default mode off =="
# ponytail reads the mode from $XDG_CONFIG_HOME/ponytail/config.json, then
# ~/.config/ponytail/config.json, then the PONYTAIL_DEFAULT_MODE env var
# (highest priority). Set the file so the mode is off for every project.
if [ -f "$HOME/.config/ponytail/config.json" ] \
   && grep -q '"defaultMode"[[:space:]]*:[[:space:]]*"off"' "$HOME/.config/ponytail/config.json" 2>/dev/null; then
  note "already off (config file)"
else
  run mkdir -p "$HOME/.config/ponytail"
  run sh -c "printf '{\n  \"defaultMode\": \"off\"\n}\n' > '$HOME/.config/ponytail/config.json'"
  note "defaultMode -> off"
fi

say "== 2. cache-clock: wire the status line =="
# Plugins cannot register a status line themselves, so the statusLine command in
# settings.json points at a script that lives in the config dir (not in the
# plugin folder, which is versioned and gets replaced on update).
MOD="$CFG/plugins/marketplaces/claude-code-mods/mods/cache-clock"
CLOCK_DIR="$CFG/cache-clock"

if [ ! -d "$MOD" ]; then
  note "SKIP: $MOD not found — run: claude plugin marketplace add hamzafer/claude-code-mods --sparse .claude-plugin mods shared"
elif [ -f "$CLOCK_DIR/cache-clock.mjs" ]; then
  note "scripts already in place"
else
  run mkdir -p "$CLOCK_DIR"
  run cp "$MOD/statusline/cache-clock.mjs" "$MOD/statusline/render.mjs" "$CLOCK_DIR/"
  note "copied cache-clock.mjs + render.mjs into $CLOCK_DIR"
fi

# The mod keys its saved state by an FNV-1a hash of the settings file path —
# the same function the mod itself uses (hooks/register.ts -> keyFor).
KEY=$(node -e 'const f=process.argv[1];let h=0x811c9dc5;for(let i=0;i<f.length;i++)h=Math.imul(h^f.charCodeAt(i),0x01000193)>>>0;console.log(h.toString(16).padStart(8,"0"))' "$SETTINGS" 2>/dev/null || true)

if [ -n "${KEY:-}" ]; then
  run sh -c "printf '{\n  \"file\": \"%s\",\n  \"previous\": null,\n  \"wrapped\": null\n}\n' '$SETTINGS' > '$CLOCK_DIR/setup-$KEY.json'"
  note "saved previous-statusLine record at setup-$KEY.json"

  if jq -e '.statusLine.command // "" | test("cache-clock/cache-clock.mjs")' "$SETTINGS" >/dev/null 2>&1; then
    note "statusLine already points at cache-clock"
  else
    [ -f "$SETTINGS.bak" ] || run cp "$SETTINGS" "$SETTINGS.bak"
    note "backed up settings.json -> settings.json.bak"
    TMPF=$(mktemp)
    jq --arg cmd "node \"$CLOCK_DIR/cache-clock.mjs\" $KEY" \
       '.statusLine = {type:"command", command:$cmd, refreshInterval:30}' \
       "$SETTINGS" > "$TMPF"
    run mv "$TMPF" "$SETTINGS"
    run chmod 600 "$SETTINGS"
    note "statusLine -> node \"$CLOCK_DIR/cache-clock.mjs\" $KEY"
  fi
fi

say "== 3. claude-ready skill (global) =="
SKILL_DIR="$CFG/skills/claude-ready"
if [ -f "$SKILL_DIR/SKILL.md" ]; then
  note "already installed at $SKILL_DIR/SKILL.md"
else
  TMPD=$(mktemp -d)
  # MIT, github.com/shifulegend/claude-ready — a single SKILL.md, no code to run.
  if curl -fsSL --max-time 60 \
       "https://api.github.com/repos/shifulegend/claude-ready/contents/skills/claude-ready/SKILL.md" \
       | jq -r '.content' | base64 -d > "$TMPD/SKILL.md" 2>/dev/null \
     && [ -s "$TMPD/SKILL.md" ]; then
    run mkdir -p "$SKILL_DIR"
    run cp "$TMPD/SKILL.md" "$SKILL_DIR/SKILL.md"
    note "installed $SKILL_DIR/SKILL.md"
  else
    note "SKIP: could not download SKILL.md (network)"
  fi
  rm -rf "$TMPD"
fi

say "== 4. repo-local pre-commit hook =="
# The machine-wide core.hooksPath points at a lefthook path whose binary is
# gone, so the gate prints a line and exits 0 without checking anything.
if [ "$(git -C "$REPO_ROOT" config --get core.hooksPath 2>/dev/null || true)" = ".githooks" ]; then
  note "core.hooksPath already .githooks"
else
  run git -C "$REPO_ROOT" config core.hooksPath .githooks
  note "set core.hooksPath=.githooks in $REPO_ROOT"
fi

say "== 5. worktree.baseRef = head =="
# Default is "fresh" — new worktrees branch from origin/<default-branch>. On this
# machine origin's default branch is not main, so a new worktree silently starts
# from the wrong base. "head" branches from the local HEAD instead, carrying
# unpushed commits and the current feature branch.
if jq -e '.worktree.baseRef == "head"' "$SETTINGS" >/dev/null 2>&1; then
  note "worktree.baseRef already head"
else
  [ -f "$SETTINGS.bak" ] || run cp "$SETTINGS" "$SETTINGS.bak"
  TMPF=$(mktemp)
  jq '.worktree.baseRef = "head"' "$SETTINGS" > "$TMPF"
  run mv "$TMPF" "$SETTINGS"
  run chmod 600 "$SETTINGS"
  note "worktree.baseRef -> head (new worktrees branch from local HEAD, not origin's default)"
fi

say "== 6. ui-ux-pro-max marketplace: 挪出临时 job 目录 =="
# 这台机器上 ui-ux-pro-max-skill 是用「本地路径 marketplace」装的,路径指向
# ~/.claude/jobs/<job-id>/tmp/... —— job 一结束目录就被清掉,marketplace 指向空气,
# 插件的 skills 会加载失败(claude plugin list 显示 "Read from:" 那个临时路径)。
# 插件本体在 plugins/cache/ 里是完整且持久的副本,只有 marketplace 的 source 路径会失效。
# 修法:从 cache 复制一份到 plugins/marketplaces/,再把 known_marketplaces.json 指过去。
MK="$CFG/plugins/known_marketplaces.json"
DEST="$CFG/plugins/marketplaces/ui-ux-pro-max-skill"
CACHE="$CFG/plugins/cache/ui-ux-pro-max-skill/ui-ux-pro-max/2.15.0"

if [ ! -f "$MK" ]; then
  note "SKIP: $MK not found"
elif [ ! -d "$CACHE" ]; then
  note "SKIP: plugin cache $CACHE not found"
else
  CUR=$(jq -r '.["ui-ux-pro-max-skill"].installLocation // ""' "$MK")
  if [ "$CUR" = "$DEST" ]; then
    note "already at $DEST"
  else
    note "current marketplace path: ${CUR:-<none>}"
    run mkdir -p "$DEST"
    run sh -c "cp -R '$CACHE/.' '$DEST/'"
    TMPF=$(mktemp)
    if jq --arg p "$DEST" '
      .["ui-ux-pro-max-skill"] = ((.["ui-ux-pro-max-skill"] // {})
        | .source = ((.source // {}) + {path: $p})
        | .installLocation = $p)
    ' "$MK" > "$TMPF"; then
      run mv "$TMPF" "$MK"
      rm -f "$TMPF"
      note "marketplace -> $DEST"
    else
      rm -f "$TMPF"
      note "SKIP: jq failed on $MK — $MK left untouched"
    fi
  fi
fi

say "== done =="
note "undo cache-clock: restore $SETTINGS.bak, or run /cache-clock remove in Claude Code"
note "next: /context once for the breakdown; /claude-ready audits a repo"
