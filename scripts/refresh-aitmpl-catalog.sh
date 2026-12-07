#!/usr/bin/env bash
# 重新拉 aitmpl.com 的目录,生成本地索引(给 ~/.claude/skills/aitmpl 用)。
#
# 目录 API:https://www.aitmpl.com/api/v1/catalog/{type}.json
# 版本信息:https://www.aitmpl.com/api/v1/version.json
# 文档索引:https://docs.aitmpl.com/llms.txt
set -euo pipefail

SKILL_DIR="${1:-$HOME/.claude/skills/aitmpl}"
API="https://www.aitmpl.com/api/v1"
TYPES="skills agents commands hooks mcps settings loops mods"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

say() { printf '\n=== %s ===\n' "$1"; }

say "1/4 版本信息"
curl -sSL --max-time 60 "$API/version.json" -o "$TMP/version.json"
python3 -c "
import json
d = json.load(open('$TMP/version.json'))
print(f\"  schemaVersion {d.get('schemaVersion')}  生成于 {d.get('generatedAt')}\")
print(f\"  共 {d.get('count')} 个组件  sha256 {d.get('sha256','')[:16]}…\")
print('  各类计数:', d.get('counts'))
"

say "2/4 拉各类型目录"
for ty in $TYPES; do
  curl -sSL --max-time 180 "$API/catalog/$ty.json" -o "$TMP/$ty.json"
  printf '  %-10s %s 字节\n' "$ty" "$(wc -c < "$TMP/$ty.json" | tr -d ' ')"
done

say "3/4 生成索引"
mkdir -p "$SKILL_DIR/references"
TMPDIR_CAT="$TMP" python3 - "$SKILL_DIR/references" <<'PY'
import json, os, pathlib, sys
from collections import Counter, defaultdict

cat = pathlib.Path(os.environ["TMPDIR_CAT"])
out = pathlib.Path(sys.argv[1])
TYPES = ["skills", "agents", "commands", "hooks", "mcps", "settings", "loops", "mods"]
LABEL = {"skills": "Skill", "agents": "Agent", "commands": "Command", "hooks": "Hook",
         "mcps": "MCP", "settings": "Setting", "loops": "Loop", "mods": "Mod"}

comps = []
for t in TYPES:
    data = json.loads((cat / f"{t}.json").read_text())
    items = data.get("components") if isinstance(data, dict) else data
    if items is None and isinstance(data, dict):
        items = data.get("data") or []
    for c in items or []:
        c.setdefault("type", t)
        comps.append(c)

by_type = defaultdict(lambda: defaultdict(list))
for c in comps:
    by_type[c["type"]][c.get("category") or "-"].append(c)

idx = ["# aitmpl.com 组件全量索引", "",
       f"生成自 `{os.environ.get('CAT_API','https://www.aitmpl.com/api/v1')}/catalog/*.json`。",
       f"共 **{len(comps)}** 个组件。**这是数据文件,不是手写的** —— 重新生成见 `scripts/refresh-aitmpl-catalog.sh`。", "",
       "安装命令格式:`npx claude-code-templates@1.33.1 --<type> <category>/<name>`", ""]
for t in TYPES:
    if t not in by_type:
        continue
    cats = by_type[t]
    idx.append(f"## {LABEL[t]} ({t}) —— {sum(len(v) for v in cats.values())} 个,{len(cats)} 个分类")
    idx.append("")
    for catn in sorted(cats):
        items = sorted(cats[catn], key=lambda c: c.get("name") or "")
        idx.append(f"### {catn} ({len(items)})")
        idx.append("")
        for c in items:
            d = (c.get("description") or "").replace("\n", " ").strip()
            if len(d) > 150:
                d = d[:147] + "…"
            sc = (c.get("scan") or {}).get("score")
            flag = f" `[scan {sc}]`" if isinstance(sc, (int, float)) else ""
            dl = c.get("downloads")
            dls = f" ↓{dl}" if isinstance(dl, int) and dl else ""
            idx.append(f"- **{c.get('name')}**{dls}{flag} — {d}")
        idx.append("")
(out / "catalog-index.md").write_text("\n".join(idx), encoding="utf-8")

s = ["# aitmpl.com 目录摘要", "", f"共 {len(comps)} 个组件。数据源 `https://www.aitmpl.com/api/v1/`", ""]
s += ["## 按类型", "", "| 类型 | flag | 数量 | 分类数 |", "|---|---|---:|---:|"]
for t in TYPES:
    if t in by_type:
        s.append(f"| {LABEL[t]} | `--{t}` | {sum(len(v) for v in by_type[t].values())} | {len(by_type[t])} |")
s.append("")
s += ["## 分类一览", ""]
for t in TYPES:
    if t not in by_type:
        continue
    cats = by_type[t]
    s += [f"### {LABEL[t]} (`--{t}`)", "", "| 分类 | 数量 | 分类 | 数量 |", "|---|---:|---|---:|"]
    names = sorted(cats)
    half = (len(names) + 1) // 2
    for i in range(half):
        a = names[i]
        row = f"| {a} | {len(cats[a])} |"
        if i + half < len(names):
            b = names[i + half]
            row += f" {b} | {len(cats[b])} |"
        else:
            row += " | |"
        s.append(row)
    s.append("")
s += ["## 安装量最高的组件(每类前 15)", ""]
for t in TYPES:
    if t not in by_type:
        continue
    flat = sorted((c for v in by_type[t].values() for c in v),
                  key=lambda c: (c.get("downloads") or 0), reverse=True)[:15]
    s += [f"### {LABEL[t]}", "", "| 组件 | 安装量 | 说明 |", "|---|---:|---|"]
    for c in flat:
        d = (c.get("description") or "").replace("\n", " ").strip()
        if len(d) > 110:
            d = d[:107] + "…"
        s.append(f"| `{c.get('category')}/{c.get('name')}` | {c.get('downloads') or 0} | {d} |")
    s.append("")
(out / "catalog-summary.md").write_text("\n".join(s), encoding="utf-8")

(out / "catalog-index.json").write_text(json.dumps(
    [{k: c.get(k) for k in ("id", "type", "name", "category", "description", "install",
                            "urls", "downloads", "scan", "files", "license", "author")}
     for c in comps], ensure_ascii=False, indent=1), encoding="utf-8")
print(f"  {len(comps)} 个组件 → 3 个索引文件")
PY

say "4/4 校验"
for f in catalog-index.md catalog-summary.md catalog-index.json; do
  printf '  %-22s %s 字节\n' "$f" "$(wc -c < "$SKILL_DIR/references/$f" | tr -d ' ')"
done
python3 -c "
import json
d = json.load(open('$SKILL_DIR/references/catalog-index.json'))
print(f'  JSON 可解析,{len(d)} 条')
"
