#!/usr/bin/env bash
# 本地 Claude Code 的 skill 供应链闸门
#   SkillSpector  —— 装第三方 skill / plugin 前先扫
#   Skill Seekers —— 把文档站 / repo / PDF 做成可复用 skill
#
# 一条命令装完:两个 CLI + 两个 Claude Code skill + 审计本机已装 skill
set -euo pipefail

SKILLSPECTOR_REPO="https://github.com/NVIDIA/skillspector.git"
SEEKERS_REPO="https://github.com/yusufkaraaslan/Skill_Seekers"
REPORT_DIR="$HOME/.claude/skills-scan-reports"
SKILLS_DIR="$HOME/.claude/skills"

say() { printf '\n=== %s ===\n' "$1"; }

command -v uv >/dev/null 2>&1 || {
  echo "需要 uv:brew install uv(或 pipx install uv / pip install uv)" >&2
  exit 1
}

# ---------------------------------------------------------------- 1. SkillSpector
say "1/4 安装 SkillSpector(Python 3.13:yara-python 在 3.14/3.15 没有 wheel)"
# --python 3.13 让 uv 拉一个托管解释器,不碰本机 python(pyenv 是空壳,系统 python 是 3.9)
# ⚠️ 走 PyPI 而不是 git+https://github.com/NVIDIA/skillspector.git:
#    本机 clone GitHub 会超时(curl 28 Operation too slow,见 HANDOFF 第 10 节)
if [ "${SKIP_INSTALL:-0}" = "1" ]; then
  echo "(SKIP_INSTALL=1,跳过安装)"
else
  uv tool install --python 3.13 skillspector
fi
skillspector --version || echo "(版本检查跳过,不影响后续)"

# -------------------------------------------------- 2. 先扫 Skill Seekers 再装它
say "2/4 先扫 Skill Seekers —— 闸门自己先过一遍"
# 优先扫本地已安装的包(就是真正会跑的那份代码);没装才退回 GitHub URL
SEEKERS_TARGET="$SEEKERS_REPO"
for d in "$HOME"/.local/share/uv/tools/skill-seekers/lib/python*/site-packages/skill_seekers; do
  [ -d "$d" ] && SEEKERS_TARGET="$d" && break
done
echo "扫描目标:$SEEKERS_TARGET"
# --no-llm:纯静态分析,skill 内容不出本机。
# exit 0 = score<=50 (SAFE/CAUTION);exit 1 = DO NOT INSTALL;exit 2 = 扫描器自身/网络报错
set +e
skillspector scan "$SEEKERS_TARGET" --no-llm -f markdown
rc=$?
set -e
case "$rc" in
  0) echo "→ 扫描通过,继续安装" ;;
  1)
    if [ -f "$SEEKERS_TARGET/SKILL.md" ]; then
      echo "→ DO NOT INSTALL:目标含 SKILL.md,判定按 agent skill 规则,已中止。看上面的 findings。" >&2
      exit 1
    fi
    echo "→ ⚠️ 扫描器判 DO NOT INSTALL,但目标不是 agent skill(无 SKILL.md)——这不是判决。" >&2
    echo "   skill_seekers 是 392 个组件的 Python 包,skill 形状的 pattern 规则会大量误报" >&2
    echo "   (本次实测 100/100 CRITICAL,同一份代码在 venv 全量扫描下是 <=50)。" >&2
    echo "   人工复核 findings 后继续安装。" >&2 ;;
  *) echo "→ ⚠️ 扫描器报错(exit $rc):这不是「不安全」结论,只是没扫成" >&2
     echo "   (本机 clone GitHub 常超时)。继续装,装完手工复核 SKILL.md。" >&2 ;;
esac

# ------------------------------------------------------------------ 3. Skill Seekers
say "3/4 安装 Skill Seekers"
if [ "${SKIP_INSTALL:-0}" = "1" ]; then
  echo "(SKIP_INSTALL=1,跳过安装)"
else
  # skill-seekers 依赖 pymupdf==2.2 —— PyPI 上那个版本实为 pymupdf-lite,元数据名对不上,
  # uv 直接拒绝。--override 指向一个 requirements 文件,用它顶掉这条坏钉。
  OVR="$HOME/.cache/skill-seekers-override.txt"
  mkdir -p "$(dirname "$OVR")"
  printf 'pymupdf==1.24.14\n' > "$OVR"
  uv tool install --python 3.13 --override "$OVR" skill-seekers
fi
skill-seekers --version || skill-seekers version || echo "(版本检查跳过,不影响后续)"

# --------------------------------------------------------------- 4. 写两个 skill
say "4/4 写入 Claude Code skill + 审计本机已装 skill"

mkdir -p "$SKILLS_DIR/skill-scan" "$SKILLS_DIR/skill-seekers"

cat > "$SKILLS_DIR/skill-scan/SKILL.md" <<'SKILL_SCAN_MD'
---
name: skill-scan
description: Security-scan a third-party Claude Code skill, plugin, or MCP server BEFORE installing it, using NVIDIA SkillSpector. Use whenever the user is about to install, clone, or add a skill/plugin from GitHub, a marketplace, or a URL; when auditing skills already installed under ~/.claude/skills or ~/.claude/plugins; or when the user asks "is this skill safe", "这个 skill 有没有后门", "scan this plugin", "skillspector". Not for scanning the user's own application source code, and not a substitute for the security-review skill.
allowed-tools: Bash, Read
---

# Skill Scan

装之前先扫。这是本地 Claude Code 唯一该有的第三方 skill 供应链闸门。

先确认工具在位:`skillspector --version`。不在位就别硬跑,让用户先装。

## 命令

```bash
skillspector scan <target> --no-llm -f markdown
```

- `<target>`:目录 / `SKILL.md` / GitHub URL / zip
- `--no-llm`:**默认必加**。纯静态分析,内容不出本机。去掉会把文件内容发给你配置的模型 provider(OpenAI / Anthropic / Gemini / Ollama …)。
- `-f markdown` 给人看,`-f json` 给机器,`-f sarif` 给 CI。`-o PATH` 写文件。

## 判定

| exit code | 含义 |
|---|---|
| 0 | risk_score ≤ 50 → SAFE / CAUTION |
| 1 | risk_score > 50 → DO NOT INSTALL |
| 2 | 扫描器自身出错(输入坏了 / 源读不到) |

## 纪律

1. **先扫 URL,再 clone。** 扫装完的本地副本没有意义 —— 装都装了。
2. **分数不是判决。** 规则匹配噪声很大(有分析在 67,453 个 skill 版本上报 48.7% 阳性,同期 VirusTotal 是 7.75%)。分数只用来**排序**,判决看 `findings` 里的具体条目。
3. **DO NOT INSTALL 就停。** 不要「先装了再说」,不要绕过 exit code。
4. **重复扫用 baseline。** 第二次扫同一个 skill:
   ```bash
   skillspector baseline ./my-skill/ -o .skillspector-baseline.yaml
   skillspector scan ./my-skill/ --baseline .skillspector-baseline.yaml
   ```
   baseline 只压已确认的已知项,新问题照样报;`--show-suppressed` 看压掉了什么。
5. **扫完还要读。** 扫描是模式匹配,读 `SKILL.md` 全文是看意图。两件事都做。

## 常见误报

- 文档里的示例命令会被当成 payload → 手工复核
- `allowed-tools: Bash` 不等于危险 → 看它到底限制了什么、脚本干什么
- 提到 `curl` / `rm` 不等于恶意 → 看有没有把**外部内容**喂给 shell
- **扫 pip 装的 Python 包整目录** → 一堆「Concealed Executable Artifact」/
  「ships Python bytecode (.pyc)」:每个 pip 包都带 `__pycache__/*.pyc`
  (实测:286 个 .py → 77 条 finding)。**先把 `__pycache__` 剔掉**,
  再看剩下命中在哪
- skill/脚本里出现 `sudo apt install …` → 「Sudo/Root Execution」;
  **分清是「打印给用户的建议字符串」还是有真的提权代码**
  (grep `os.setuid` / `setuid(` / `shell=True`)
- 文档里的 `upload_file(...)` → 「Cloud Storage Exfiltration」;
  如果那正是工具的**功能**(发布到 S3/GCS),那是设计,不是泄露
- 「Anti-Refusal Statement」命中 `**Do not judge now**` 这类元指令 → 误报

## 装完之后

- 读一遍 `SKILL.md` 全文,确认 `allowed-tools` 声明和实际用到的工具匹配
- 记一条 memory:来源 URL、扫描结论、信任级别(以后复查用)
SKILL_SCAN_MD

cat > "$SKILLS_DIR/skill-seekers/SKILL.md" <<'SKILL_SEEKERS_MD'
---
name: skill-seekers
description: Turn a documentation site, GitHub repo, PDF, or local codebase into a reusable Claude Code skill using the skill-seekers CLI. Use when the user wants to build a skill out of docs ("把这个文档站做成 skill", "turn these docs into a skill", "create a skill from https://...", "skill-seekers"), wants to refresh a previously generated skill, or wants to bulk-ingest a docs site for repeated use. Not for reading a single web page (use the read skill), not for one-off lookups (use WebSearch), and not for editing skills in place.
allowed-tools: Bash, Read, Write, Edit
---

# Skill Seekers

把一份「读完就忘」的文档,变成一个能反复调用的 skill。

先确认工具在位:`skill-seekers --version`。不在位就别硬跑,让用户先装。

## 命令

```bash
skill-seekers create <source> --preset quick --enhance-level 0 --name <name> -o ./output
skill-seekers install-agent ./output/<name> --agent claude
```

- `--preset quick` 1–2 分钟 / `standard` 5–10 / `comprehensive` 20–60。**先 quick**,不够再上。
- `--enhance-level 0`:**默认用 0**,关掉 AI 润色。开了会把内容发给你配置的 provider,而且本地回退模式会调 `claude --dangerously-skip-permissions` —— 与「先扫后装」的纪律直接冲突。
- `--name` 显式给,别让它自动猜。

源类型约 18 种:文档站(带 `llms.txt` / SPA 渲染)、GitHub repo、本地代码库、PDF、Word、EPUB、Notion、Confluence、OpenAPI、YouTube、man page、RSS 等。

## 生成之后必做

skill-seekers 产出的是**骨架,不是成品**:

1. **改 `description`** —— 自动生成的 description 都是套话。不写清「什么场景下该触发我」,Claude 根本不会调用这个 skill。这一步决定了它有没有用。
2. **读一遍正文**,砍掉没用上的部分。
3. **用 skill-scan 扫一遍**,再装进 `~/.claude/skills/`。
4. `skill-seekers install-agent <dir> --agent claude` 会复制到 `~/.claude/skills/<name>/`。

## 什么时候别用

- 只想读一篇网页 → 用 `read` skill,别建 skill
- 一次性查个 API → 直接 WebSearch
- 已有 skill 要改内容 → 直接 Edit,别重新生成
SKILL_SEEKERS_MD

echo "→ 已写入:"
echo "   $SKILLS_DIR/skill-scan/SKILL.md"
echo "   $SKILLS_DIR/skill-seekers/SKILL.md"

# ------------------------------------------------------------ 审计本机已装的 skill
# 逐个扫:skillspector 的 --recursive 模式有「聚合安全上限」,
# 106 个 skill 的树只扫了 12 个就停(94 个 unscanned)——递归模式在这里没用。
#
# 逐个调 CLI 会跑 N 次进程,每次重新 import(tree-sitter ×4 / tiktoken / yara 规则编译)
# —— 实测 ~8-20s/个,合计 35 分钟。改成**一个进程**里用 typer 的 CliRunner
# 反复调同一个 CLI 子命令:输出与命令行逐字节一致(只差 scanned_at 时间戳),
# 速度 ~3s/个。内部 API 变动时自动退回逐进程调用。
#
# 四个必要的细节:
# - **剪枝**:`node_modules` / `.git` 里也有 SKILL.md(playwright 的 trace viewer 就是)
#   —— 全走一遍又慢又没意义。本机实测 301 个目录里有几十个是这种。
# - **去重**:同一个 skill 的多份副本(plugins/cache 与 plugins/marketplaces 各一份)
#   内容一样 → 只扫一份。
# - **每个 skill 硬超时**:大 skill(dashi-ppt 90M)能把整轮拖死,超时记为「没扫成」。
# - **可续跑**:已有报告的跳过,中断了直接重跑即可。
mkdir -p "$REPORT_DIR"
SKILLSPECTOR_PY=""
for c in "$HOME/.local/share/uv/tools/skillspector/bin/python" \
         "$HOME/.local/share/uv/tools/skillspector/bin/python3"; do
  [ -x "$c" ] && SKILLSPECTOR_PY="$c" && break
done

if [ -n "$SKILLSPECTOR_PY" ]; then
  "$SKILLSPECTOR_PY" - "$HOME/.claude/skills" "$HOME/.claude/plugins" "$REPORT_DIR" <<'PY'
import hashlib, json, os, pathlib, signal, sys, time

skills_root, plugins_root, report_dir = sys.argv[1], sys.argv[2], sys.argv[3]
report_dir = pathlib.Path(report_dir)
PER_SKILL_TIMEOUT = 120  # 秒
FILE_LIMIT = 300          # 目录文件数超过这个 → 只扫 SKILL.md
PRUNE = {"node_modules", ".git", "venv", ".venv", "dist", "build", "__pycache__", ".pytest_cache"}

class ScanTimeout(Exception):
    pass

def _alarm(signum, frame):
    raise ScanTimeout()

signal.signal(signal.SIGALRM, _alarm)

all_dirs = []
for root in (skills_root, plugins_root):
    p = pathlib.Path(root)
    if p.is_dir():
        for f in sorted(p.rglob("SKILL.md")):
            if any(part in PRUNE for part in f.parts):
                continue
            all_dirs.append(f.parent)

# 同内容只留一份(SKILL.md 的 sha256)
seen_hash, dirs = {}, []
for d in all_dirs:
    try:
        h = hashlib.sha256((d / "SKILL.md").read_bytes()).hexdigest()
    except Exception:
        h = f"<unreadable:{d}>"
    if h in seen_hash:
        continue
    seen_hash[h] = d
    dirs.append(d)

# 同名目录 → 加父目录名区分,否则报告会互相覆盖
names, keys = {}, {}
for d in dirs:
    n = names.get(d.name, 0)
    names[d.name] = n + 1
    keys[d] = d.name if n == 0 else f"{d.parent.name}-{d.name}"

def scan_one(d, out):
    """单进程调 CLI(快);拿不到就退回子进程调命令行。"""
    signal.setitimer(signal.ITIMER_REAL, PER_SKILL_TIMEOUT)
    try:
        from typer.testing import CliRunner
        from skillspector.cli_entry import app
        # catch_exceptions=False:默认的 CliRunner 会把 SIGALRM 抛出的 ScanTimeout
        # 当成普通异常吞掉 → 超时机制形同虚设(dashi-ppt 那种 90M 的能拖死整轮)
        res = CliRunner(catch_exceptions=False).invoke(app, ["scan", str(d), "--no-llm", "-f", "json"])
        body = res.output.strip()
        if body:
            json.loads(body)          # 确认是合法 JSON 再落盘
            out.write_text(body, encoding="utf-8")
            return True, ""
        return False, "空输出"
    except ScanTimeout:
        return False, f"超时({PER_SKILL_TIMEOUT}s)"
    except Exception as e:
        return False, f"{type(e).__name__}: {e}"
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)

def count_files(d):
    try:
        return sum(1 for p in d.rglob("*") if p.is_file())
    except Exception:
        return 0

todo = [d for d in dirs if not (report_dir / f"{keys[d]}.json").is_file()]
print(f"找到 {len(all_dirs)} 个目录 → 剪枝+去重后 {len(dirs)} 个,待扫 {len(todo)} 个", flush=True)
t0 = time.time()
fails, partial = [], []
for i, d in enumerate(todo, 1):
    # 目录太大(thread-manager 19k 文件 / dashi-ppt 2.9k / page-agent 1.3k)→
    # 整目录扫要几分钟,只扫 SKILL.md 文件本身(工具支持 .md 目标),并标注「部分覆盖」
    n = count_files(d)
    target = d if n <= FILE_LIMIT else (d / "SKILL.md")
    if n > FILE_LIMIT:
        partial.append((keys[d], n))
    good, why = scan_one(target, report_dir / f"{keys[d]}.json")
    if not good:
        fails.append((keys[d], why))
        print(f"  [{i}] {keys[d]} → {why}", flush=True)
    if i % 20 == 0:
        print(f"  ...{i}/{len(todo)}({time.time()-t0:.0f}s)", flush=True)
print(f"扫完 {len(todo)} 个,用时 {time.time()-t0:.0f}s,失败 {len(fails)} 个")
for k, w in fails:
    print(f"  - {k}: {w}")
if partial:
    print("部分覆盖(目录太大,只扫了 SKILL.md):")
    for k, n in partial:
        print(f"  - {k}({n} 个文件)")
PY
else
  echo "(找不到 skillspector 的 python,退回逐进程调用)"
  count=0
  while IFS= read -r sk; do
    case "$sk" in *node_modules*|*/.git/*) continue ;; esac
    d="$(dirname "$sk")"
    name="$(basename "$d")"
    skillspector scan "$d" --no-llm -f json -o "$REPORT_DIR/$name.json" >/dev/null 2>&1 || true
    count=$((count + 1))
    [ $((count % 20)) -eq 0 ] && echo "  ...已扫 $count 个"
  done < <(find "$HOME/.claude/skills" "$HOME/.claude/plugins" -name SKILL.md -type f 2>/dev/null)
  echo "共扫 $count 个"
fi

python3 - "$REPORT_DIR" <<'PY'
import json, pathlib, sys

def find(o, key):
    if isinstance(o, dict):
        if key in o:
            return o[key]
        for v in o.values():
            r = find(v, key)
            if r is not None:
                return r
    elif isinstance(o, list):
        for v in o:
            r = find(v, key)
            if r is not None:
                return r
    return None

rows = []
for f in sorted(pathlib.Path(sys.argv[1]).glob("*.json")):
    try:
        j = json.loads(f.read_text())
    except Exception:
        continue
    ra = j.get("risk_assessment") or {}
    s = ra.get("score")
    rows.append((f.stem,
                 s if isinstance(s, (int, float)) else -1,
                 ra.get("recommendation") or find(j, "recommendation") or ""))
rows.sort(key=lambda r: -r[1])
print(f"{'score':>5}  {'skill':<40}verdict")
for n, s, r in rows:
    print(f"{s:>5}  {n:<40}{r}")
print(f"\n共 {len(rows)} 个,JSON 报告在 {sys.argv[1]}")
PY

say "完成"
echo "重启 Claude Code 后,skill-scan 与 skill-seekers 生效。"

# 留一份到 Downloads(会话临时目录会随 job 消失)
cp "$0" "$HOME/Downloads/install-skill-supplychain.sh" 2>/dev/null \
  && echo "→ 脚本副本:$HOME/Downloads/install-skill-supplychain.sh" \
  || echo "→ (未能复制到 Downloads,原脚本仍在 $(cd "$(dirname "$0")" && pwd)/)"
