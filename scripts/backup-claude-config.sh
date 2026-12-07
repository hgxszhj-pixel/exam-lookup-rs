#!/usr/bin/env bash
# 每月备份 Claude Code 的主要配置 + skill / rule 文件。
#
# 为什么:Claude Code 升级 / 换机器 / 手滑删配置时,~/.claude/ 与 ~/.claude.json
# 会被重写或清空,而 skill、rule、全局 CLAUDE.md 都是**手工攒出来的**,重建成本高。
# 这个脚本做的是**可回滚的快照**:按月一份,保留最近 12 个月。
#
# 用法:
#   bash scripts/backup-claude-config.sh              # 做本月快照 + 清理 12 个月前的
#   bash scripts/backup-claude-config.sh --install    # 额外装 launchd 定时(每月 1 日 03:17)
#   bash scripts/backup-claude-config.sh --restore 2026-11
#   bash scripts/backup-claude-config.sh --list
set -euo pipefail

BACKUP_ROOT="/Users/hgxszhj/develop_software/claude-config-backup"
KEEP_SNAPSHOTS=12
PLIST="$HOME/Library/LaunchAgents/com.hgxszhj.claude-config-backup.plist"
LABEL="com.hgxszhj.claude-config-backup"
SELF="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"

say() { printf '\n=== %s ===\n' "$1"; }

# ---------------------------------------------------------------- 拷贝一个条目
copy() {
  local src="$1" rel="$2"
  if [ ! -e "$src" ]; then
    echo "  - 跳过(不存在) $rel"
    return 0
  fi
  mkdir -p "$DEST/$(dirname "$rel")"
  # 先清空再拷:`cp -R src dst` 在 dst 已存在时会把 src 套进 dst 里(src/src/…)
  rm -rf "$DEST/$rel"
  if [ -d "$src" ]; then
    mkdir -p "$DEST/$rel"
    # rsync 而非 cp -R:① 不会套娃;② 能排除 .git(手工装的几百 MB git 仓,备份没意义,
    # 原仓还在);③ 重跑时能覆盖只读文件(cp 会 Permission denied)
    rsync -a --exclude '.git/' --exclude '__pycache__/' --exclude 'node_modules/' \
          "$src/" "$DEST/$rel/" 2>/dev/null || cp -R "$src" "$DEST/$rel"
  else
    # 单文件:只建父目录,别把 $rel 建成目录(否则变成 settings.json/settings.json,
    # 恢复时会把 ~/.claude/settings.json 弄坏)
    cp "$src" "$DEST/$rel"
  fi
  chmod -R u+w "$DEST/$rel" 2>/dev/null || true
  echo "  + $rel"
}

# ------------------------------------------------------------------ 做快照
do_backup() {
  local stamp dest
  # 目录名用日期时间戳:一个月内可以有多份,按名字排序就是时间序
  stamp="$(date +%Y-%m-%d_%H%M%S)"
  dest="$BACKUP_ROOT/$stamp"
  DEST="$dest"
  mkdir -p "$dest"

  say "备份到 $dest"

  # --- 用户级 Claude Code 配置 ---
  copy "$HOME/.claude/settings.json"            "claude/settings.json"
  copy "$HOME/.claude/settings.local.json"      "claude/settings.local.json"
  copy "$HOME/.claude/CLAUDE.md"                "claude/CLAUDE.md"
  copy "$HOME/.claude/rules"                    "claude/rules"
  copy "$HOME/.claude/skills"                   "claude/skills"
  copy "$HOME/.claude/agents"                   "claude/agents"
  copy "$HOME/.claude/commands"                 "claude/commands"
  copy "$HOME/.claude/hooks"                    "claude/hooks"
  copy "$HOME/.claude/plugins/known_marketplaces.json" "claude/plugins/known_marketplaces.json"
  copy "$HOME/.claude/plugins/config.json"      "claude/plugins/config.json"
  # 已装插件的登记册(装了什么、什么版本、装在哪)—— settings.json 的 enabledPlugins
  # 只说「启用」,这里说的是「装着」
  copy "$HOME/.claude/plugins/installed_plugins.json" "claude/plugins/installed_plugins.json"
  # 本地路径注册的 marketplace(不自动更新,丢了得重下)
  copy "$HOME/.claude/plugins/marketplaces"     "claude/plugins/marketplaces"
  copy "$HOME/.config/ponytail/config.json"     "config/ponytail/config.json"

  # --- ~/.claude.json 只取有用的部分(整个文件含大量 per-project 状态,会很大)---
  if [ -f "$HOME/.claude.json" ]; then
    mkdir -p "$dest/claude"
    python3 - "$HOME/.claude.json" "$dest/claude/mcpServers.json" <<'PY'
import json, sys
src, dst = sys.argv[1], sys.argv[2]
try:
    d = json.load(open(src, encoding="utf-8"))
except Exception as e:
    print(f"  - 跳过 ~/.claude.json(解析失败:{e})")
    sys.exit(0)
out = {"user_scope": d.get("mcpServers", {})}
for path, cfg in (d.get("projects") or {}).items():
    m = (cfg or {}).get("mcpServers") or {}
    if m:
        out.setdefault("project_scope", {})[path] = m
json.dump(out, open(dst, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
print(f"  + claude/mcpServers.json({sum(len(v) for v in out.values() if isinstance(v, dict))} 个 server)")
PY
  else
    echo "  - 跳过 ~/.claude.json(不存在)"
  fi

  # --- 本仓库的项目级配置 ---
  # 主 checkout 可能停在旧分支上(CLAUDE.md / .claude/settings.json 还没合回去),
  # 活文件在 worktree 里 —— 两个都备份,各自一份。
  local repo="/Users/hgxszhj/develop_software/exam-lookup-rs"
  local wt="$repo/.claude/worktrees/init-claude-md"
  copy "$wt/CLAUDE.md"                           "repo/CLAUDE.md"
  copy "$wt/.claude/settings.json"               "repo/.claude/settings.json"
  copy "$wt/.claude/hooks"                       "repo/.claude/hooks"
  copy "$wt/.githooks"                           "repo/.githooks"
  copy "$wt/docs/agents"                         "repo/docs/agents"
  copy "$wt/scripts"                             "repo/scripts"
  copy "$wt/.gitignore"                          "repo/.gitignore"
  copy "$repo/CLAUDE.md"                         "repo-main/CLAUDE.md"
  copy "$repo/.claude/settings.json"             "repo-main/.claude/settings.json"
  copy "$repo/.claude/hooks"                     "repo-main/.claude/hooks"
  copy "$repo/.githooks"                         "repo-main/.githooks"

  # --- 清单 + 恢复脚本 ---
  cat > "$dest/restore.sh" <<EOF
#!/usr/bin/env bash
# 恢复本快照:bash restore.sh
exec /bin/bash "$BACKUP_ROOT/backup-claude-config.sh" --restore "$stamp"
EOF
  chmod +x "$dest/restore.sh" 2>/dev/null || true
  cat > "$dest/MANIFEST.md" <<EOF
# Claude Code 配置快照 $stamp

生成时间:$(date '+%Y-%m-%d %H:%M:%S')  ·  主机:$(hostname)

## 目录含义

| 路径 | 内容 | 恢复到 |
|---|---|---|
| \`claude/settings.json\` | 用户级设置(env / model / 插件开关 / statusLine) | \`~/.claude/settings.json\` |
| \`claude/settings.local.json\` | 用户级本地覆盖 | \`~/.claude/settings.local.json\` |
| \`claude/CLAUDE.md\` | 全局指令 | \`~/.claude/CLAUDE.md\` |
| \`claude/rules/\` | 全局规则文件 | \`~/.claude/rules/\` |
| \`claude/skills/\` | **个人 skill**(装插件另算) | \`~/.claude/skills/\` |
| \`claude/agents/\` | 自定义 subagent | \`~/.claude/agents/\` |
| \`claude/commands/\` | 自定义 slash command | \`~/.claude/commands/\` |
| \`claude/hooks/\` | 用户级 hook | \`~/.claude/hooks/\` |
| \`claude/plugins/known_marketplaces.json\` | marketplace 注册表 | 同名路径 |
| \`claude/plugins/marketplaces/\` | 本地路径注册的 marketplace | 同名路径 |
| \`claude/mcpServers.json\` | MCP server 定义(从 \`~/.claude.json\` 抽出) | 手工并回 \`~/.claude.json\` |
| \`config/ponytail/config.json\` | ponytail 模式设置 | \`~/.config/ponytail/config.json\` |
| \`repo/\` | exam-lookup-rs 的项目级配置 | 仓库对应路径 |

**不在备份里**(可再生或不该备份):\`~/.claude/plugins/cache/\`(marketplace 克隆,重装即可)、
\`~/.claude/jobs/\`(会话临时目录)、\`~/.claude.json\` 里的 per-project 历史状态。

## 恢复

\`\`\`bash
bash restore.sh          # 会先做 dry-run,确认后再拷
\`\`\`
或手工:把 \`claude/\` 下对应项拷回 \`~/.claude/\`,把 \`repo/\` 拷回仓库。
EOF

  # --- 保留最近 KEEP_SNAPSHOTS 份(BSD 的 head/tail 没有 -z,别用 GNU 那套)---
  say "只保留最近 $KEEP_SNAPSHOTS 份快照"
  find "$BACKUP_ROOT" -maxdepth 1 -mindepth 1 -type d \
       \( -name '20??-??-??_??????' -o -name '20??-??' \) | sort -r \
    | tail -n "+$((KEEP_SNAPSHOTS + 1))" \
    | while read -r d; do echo "  - 删除旧快照 $(basename "$d")"; rm -rf "$d"; done
  ls -1 "$BACKUP_ROOT" 2>/dev/null | sed 's/^/  /'

  # --- 脚本自拷贝一份到备份根,脱离仓库也能跑(失败不要掐断后面的定时安装)---
  # ⚠️ 定时任务跑的就是 $BACKUP_ROOT/backup-claude-config.sh 自己 → 别 cp 自己
  #    (否则 cp 报 "are identical (not copied)",还会打一条误导性的警告)
  mkdir -p "$BACKUP_ROOT"
  if [ "$SELF" != "$BACKUP_ROOT/backup-claude-config.sh" ]; then
    cp "$0" "$BACKUP_ROOT/backup-claude-config.sh" || echo "  ! 自拷贝失败(定时任务可能指不到)"
  fi
  chmod +x "$BACKUP_ROOT/backup-claude-config.sh" 2>/dev/null || true
}

# ------------------------------------------------------------------ 恢复
do_restore() {
  local want="$1" src=""
  if [ -d "$BACKUP_ROOT/$want" ]; then
    src="$BACKUP_ROOT/$want"
  else
    # 允许只给前缀(比如 2026-12-07)
    src="$(find "$BACKUP_ROOT" -maxdepth 1 -mindepth 1 -type d -name "$want*" | sort -r | head -1)"
    [ -n "$src" ] || {
      echo "没有匹配的快照:$want" >&2
      echo "现有的:" >&2
      ls -1 "$BACKUP_ROOT" 2>/dev/null | sed 's/^/  /' >&2
      exit 1
    }
    echo "→ 匹配到 $(basename "$src")"
  fi
  echo "将把 $src/claude/ 下的内容拷回 ~/.claude/。先 dry-run:"
  ( cd "$src/claude" && find . -maxdepth 2 -mindepth 1 | sed 's/^/  /' | head -60 )
  echo
  read -r -p "确认恢复?(yes/no) " ans
  [ "$ans" = "yes" ] || { echo "取消"; exit 0; }
  cp -R "$src/claude/." "$HOME/.claude/"
  [ -f "$src/config/ponytail/config.json" ] && mkdir -p "$HOME/.config/ponytail" && \
    cp "$src/config/ponytail/config.json" "$HOME/.config/ponytail/config.json"
  echo "恢复完成。重启 Claude Code 后生效。"
}

# ------------------------------------------------------------ 装 launchd 定时
install_schedule() {
  mkdir -p "$HOME/Library/LaunchAgents"
  cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array><string>/bin/bash</string><string>$BACKUP_ROOT/backup-claude-config.sh</string></array>
  <key>StartCalendarInterval</key>
  <dict><key>Day</key><integer>1</integer><key>Hour</key><integer>3</integer><key>Minute</key><integer>17</integer></dict>
  <key>StandardOutPath</key><string>$BACKUP_ROOT/backup.log</string>
  <key>StandardErrorPath</key><string>$BACKUP_ROOT/backup.err.log</string>
</dict>
</plist>
EOF
  launchctl unload "$PLIST" 2>/dev/null || true
  launchctl load "$PLIST" && echo "已装 launchd 定时:每月 1 日 03:17 → $BACKUP_ROOT/backup.log"
}

case "${1:-}" in
  --install)  do_backup; install_schedule ;;
  --restore)  do_restore "${2:?用法:--restore 2026-12-07_111900 或它的前缀}" ;;
  --list)     ls -1 "$BACKUP_ROOT" 2>/dev/null || echo "还没有备份" ;;
  *)          do_backup ;;
esac
