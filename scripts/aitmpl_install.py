#!/usr/bin/env python3
"""从 aitmpl.com 目录装 Claude Code 组件 —— 不走 GitHub。

为什么不用官方的 `npx claude-code-templates`:
那 CLI 从 **raw.githubusercontent.com** 拉组件正文,而本机到该主机超时
(http=000,实测 115s 无响应)⇒ 官方 CLI 装组件必然 `Error installing skill: fetch failed`。

本脚本改走两条本机通的链路:
- 主文件正文:https://www.aitmpl.com/component-content/<type>/<cat>/<name>.json  (1.3s)
- 附带的其它文件:https://api.github.com/repos/davila7/claude-code-templates/contents/<path>
  (base64,0.95s —— api.github.com 通,raw.githubusercontent 不通)

用法:
  aitmpl_install.py --dry-run skills/security/vulnerability-scanner
  aitmpl_install.py --dir ~/proj agents/development-team/frontend-developer
  aitmpl_install.py --scope user settings/statusline/context-monitor
  aitmpl_install.py --list skills
"""
import argparse
import base64
import json
import os
import pathlib
import subprocess
import sys
import time
import urllib.error
import urllib.request

CONTENT_API = "https://www.aitmpl.com/component-content"
GH_API = "https://api.github.com/repos/davila7/claude-code-templates/contents"
UA = {"User-Agent": "claude-code-local", "Accept": "application/vnd.github+json"}
REPO_ROOT = "cli-tool/components"
CACHE = pathlib.Path(os.path.expanduser("~")) / ".cache" / "aitmpl" / "files"

# 类型 → (主文件名, 目标子路径)
LAYOUT = {
    "skills":  ("SKILL.md", ".claude/skills/{name}"),
    "mods":    ("SKILL.md", ".claude/skills/{name}"),
    "agents":  ("{name}.md", ".claude/agents"),
    "commands": ("{name}.md", ".claude/commands"),
    "loops":   ("{name}.md", ".claude/loops"),
}
MERGE_TYPES = ("mcps", "hooks", "settings")


def get(url, timeout=60):
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


def fetch_json(url):
    return json.loads(get(url).decode("utf-8"))


def catalog_entry(cat_dir, comp_id):
    """从本地目录索引拿 scan 结果与文件清单(可选)。"""
    idx = pathlib.Path(__file__).resolve().parent.parent / "references" / "catalog-index.json"
    if not idx.is_file():
        return None
    try:
        data = json.loads(idx.read_text(encoding="utf-8"))
    except Exception:
        return None
    for c in data:
        if c.get("id") == comp_id:
            return c
    return None


def gh_file(repo_path):
    """从 api.github.com 取一个文件的内容(base64)。

    未认证的 GitHub API 是 **60 次/小时** —— 本机取几个组件就把额度用完了。
    ⇒ ① 结果落本地缓存,重复装不再请求;② 撞到限额时读 reset 时间等一会儿。
    """
    CACHE.mkdir(parents=True, exist_ok=True)
    cached = CACHE / repo_path.replace("/", "__")
    if cached.is_file():
        return cached.read_text(encoding="utf-8")

    for attempt in range(3):
        try:
            raw = get(f"{GH_API}/{repo_path}")
        except urllib.error.HTTPError as e:
            if e.code in (403, 429):
                wait = gh_rate_limit_wait()
                if wait is None:
                    raise
                print(f"     (GitHub 限额中,等 {wait} 秒)")
                time.sleep(wait)
                continue
            raise
        j = json.loads(raw.decode("utf-8"))
        txt = ""
        if j.get("encoding") == "base64" and j.get("content"):
            txt = base64.b64decode(j["content"]).decode("utf-8", "replace")
        else:
            txt = j.get("content") or ""
        cached.write_text(txt, encoding="utf-8")
        return txt
    raise RuntimeError(f"取不到 {repo_path}(GitHub 限额)")


def gh_rate_limit_wait():
    """撞限额时:读 reset 时间,返回要等多少秒(超过 5 分钟就放弃)。"""
    try:
        req = urllib.request.Request("https://api.github.com/rate_limit", headers=UA)
        d = json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
        core = d.get("resources", {}).get("core", {})
        reset = core.get("reset") or 0
        wait = int(reset - time.time()) + 5
        return wait if 0 < wait <= 300 else None
    except Exception:
        return 60


def merge_json(target: pathlib.Path, fragment: dict):
    """逐键合并 JSON(不覆盖已有键)。"""
    if not target.is_file():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(json.dumps(fragment, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return
    try:
        cur = json.loads(target.read_text(encoding="utf-8"))
    except Exception:
        cur = {}
    for k, v in fragment.items():
        if k in ("description", "_description"):
            continue
        if isinstance(v, dict) and isinstance(cur.get(k), dict):
            for kk, vv in v.items():
                cur[k].setdefault(kk, vv)
        else:
            cur.setdefault(k, v)
    target.write_text(json.dumps(cur, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("components", nargs="*", help="<type>/<category>/<name>")
    ap.add_argument("--dry-run", action="store_true", help="只列会写什么,不写")
    ap.add_argument("--dir", default=".", help="目标目录(默认当前目录)")
    ap.add_argument("--scope", default="local", choices=["local", "project", "user"])
    ap.add_argument("--list", metavar="TYPE", help="列出该类型在本地索引里的组件")
    a = ap.parse_args()

    if a.list:
        idx = pathlib.Path(__file__).resolve().parent.parent / "references" / "catalog-index.json"
        data = json.loads(idx.read_text(encoding="utf-8"))
        for c in data:
            if c.get("type") == a.list:
                sc = (c.get("scan") or {}).get("score")
                print(f"  {c['id']:<60} scan={sc}  ↓{c.get('downloads')}")
        return

    if not a.components:
        ap.print_help()
        return

    base = pathlib.Path(a.dir).expanduser()
    failed = []

    for comp_id in a.components:
        parts = comp_id.split("/")
        if len(parts) != 3:
            print(f"✗ {comp_id}:id 要写成 <type>/<category>/<name>")
            failed.append(comp_id)
            continue
        ctype, cat, name = parts
        if ctype not in LAYOUT and ctype not in MERGE_TYPES:
            print(f"✗ {comp_id}:未知类型 {ctype}")
            failed.append(comp_id)
            continue

        print(f"\n=== {comp_id} ===")
        try:
            j = fetch_json(f"{CONTENT_API}/{ctype}/{cat}/{name}.json")
        except urllib.error.HTTPError as e:
            print(f"  ✗ 取不到正文:HTTP {e.code}")
            failed.append(comp_id)
            continue
        except Exception as e:
            print(f"  ✗ 取不到正文:{e}")
            failed.append(comp_id)
            continue

        content = j.get("content") or ""
        meta = j.get("meta") or {}

        # 扫描分(来自本地目录索引;目录里每个组件都有)
        entry = catalog_entry(None, comp_id)
        scan = (entry or {}).get("scan") or {}
        if scan:
            print(f"  scan:score={scan.get('score')} severity={scan.get('severity')} "
                  f"({scan.get('tool')} {scan.get('toolVersion')})")
        else:
            print("  scan:本地索引里没有这条(目录本身自带扫描结果)")

        files = meta.get("files") or []
        extra = []
        for f in files:
            fp = f.get("path") if isinstance(f, dict) else f
            if fp and fp not in ("SKILL.md", f"{name}.md"):
                extra.append(fp)
        if extra:
            print(f"  附带文件:{', '.join(extra)}")

        if ctype in MERGE_TYPES:
            try:
                frag = json.loads(content)
            except Exception as e:
                print(f"  ✗ 不是合法 JSON:{e}")
                failed.append(comp_id)
                continue
            if ctype == "mcps":
                target = base / ".mcp.json"
            elif ctype == "hooks":
                target = (pathlib.Path.home() / ".claude" / "settings.json" if a.scope == "user"
                          else base / (".claude/settings.json" if a.scope == "project"
                                       else ".claude/settings.local.json"))
            else:  # settings
                target = (pathlib.Path.home() / ".claude" / "settings.json" if a.scope == "user"
                          else base / (".claude/settings.json" if a.scope == "project"
                                       else ".claude/settings.local.json"))
            print(f"  → 合并进 {target}")
            if a.dry_run:
                print("     (dry-run,没写)")
            else:
                merge_json(target, frag)
                print("     ✓ 已合并")
            continue

        main_name, sub = LAYOUT[ctype]
        main_name = main_name.format(name=name)
        d = base / sub.format(name=name)
        print(f"  → {d}/{main_name}")
        if a.dry_run:
            print("     (dry-run,没写)")
        else:
            d.mkdir(parents=True, exist_ok=True)
            (d / main_name).write_text(content, encoding="utf-8")
            print(f"     ✓ 写了 {main_name}")
            for fp in extra:
                try:
                    txt = gh_file(f"{REPO_ROOT}/{ctype}/{cat}/{name}/{fp}")
                except Exception as e:
                    print(f"     ! 附属文件取不到 {fp}:{e}")
                    continue
                out = d / fp
                out.parent.mkdir(parents=True, exist_ok=True)
                out.write_text(txt, encoding="utf-8")
                print(f"     ✓ 写了 {fp}")

    if failed:
        print(f"\n失败 {len(failed)} 个:{', '.join(failed)}")
        sys.exit(1)


if __name__ == "__main__":
    main()
