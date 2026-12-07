#!/usr/bin/env python3
"""把 SkillSpector 审计报告注入 HANDOFF.md 的标记之间。

用法:
    python3 scripts/refresh-audit-table.py                 # 用默认路径
    python3 scripts/refresh-audit-table.py --reports <dir> --handoff <file>

先跑审计(脚本在仓库外的 job 目录里,逻辑见 HANDOFF 第 29 节):
剪枝 node_modules/.git → 按 SKILL.md 内容去重 → 目录文件数超 40 的只扫 SKILL.md
→ 每个 skill 一个子进程(OS 级 timeout)+ 10 并行,报告落在
`~/.claude/skills-scan-reports/`。

坑:aitmpl 这个 skill 目录里有个 3MB 的 catalog-index.json,整目录扫会超时 ⇒
它按「部分覆盖」口径只扫 SKILL.md。
"""
from __future__ import annotations

import argparse
import json
import pathlib
import sys

BEG, END = "<!-- AUDIT-TABLE-BEGIN -->", "<!-- AUDIT-TABLE-END -->"
DEFAULT_REPORTS = pathlib.Path.home() / ".claude" / "skills-scan-reports"
DEFAULT_HANDOFF = pathlib.Path(__file__).resolve().parent.parent / "HANDOFF.md"


def collect(reports: pathlib.Path) -> tuple[list[dict], dict]:
    partial: dict = {}
    pf = reports / "partial-coverage.json"
    if pf.is_file():
        partial = json.loads(pf.read_text())

    rows = []
    for f in sorted(reports.glob("*.json")):
        if f.name == "partial-coverage.json":
            continue
        try:
            j = json.loads(f.read_text())
        except Exception:
            continue
        ra = j.get("risk_assessment") or {}
        score = ra.get("score")
        rows.append({
            "name": f.stem,
            "score": score if isinstance(score, (int, float)) else -1,
            "rec": ra.get("recommendation") or "?",
            "sev": ra.get("severity") or "?",
            "issues": j.get("issues") or [],
        })
    rows.sort(key=lambda r: -r["score"])
    return rows, partial


def render(rows: list[dict], partial: dict) -> list[str]:
    out = [
        "**扫描范围**:`~/.claude/skills` + `~/.claude/plugins`,剪枝 node_modules/.git 后",
        f"按 SKILL.md 内容去重 —— 共 **{len(rows)} 个 skill**。",
        "报告 JSON 在 `~/.claude/skills-scan-reports/`。",
    ]
    if partial:
        out.append(f"其中 **{len(partial)} 个**目录文件数多,只扫了 `SKILL.md` 本身(表里标 `*`)。")
    out += ["", "| score | severity | verdict | skill | issues |", "|---:|---|---|---|---:|"]
    for r in rows:
        mark = " \\*" if r["name"] in partial else ""
        out.append(f"| {r['score']} | {r['sev']} | {r['rec']} | `{r['name']}`{mark} | {len(r['issues'])} |")
    out.append("")

    hot = [r for r in rows if r["score"] > 50]
    out += ["#### 需要人工看的(score > 50)", ""]
    if hot:
        for r in hot:
            out.append(f"- **`{r['name']}` — {r['score']} 分 / {r['rec']}**")
            pats: list[str] = []
            for iss in r["issues"]:
                p = iss.get("pattern") or iss.get("title") or iss.get("rule") or ""
                if p and p not in pats:
                    pats.append(p)
            out.append(f"  - 命中 pattern:{', '.join(pats[:8]) or '(见报告)'}")
    else:
        out.append("无。")
    out.append("")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description="把审计表注入 HANDOFF.md")
    ap.add_argument("--reports", default=str(DEFAULT_REPORTS))
    ap.add_argument("--handoff", default=str(DEFAULT_HANDOFF))
    args = ap.parse_args()

    reports = pathlib.Path(args.reports).expanduser()
    handoff = pathlib.Path(args.handoff).expanduser()
    if not reports.is_dir():
        print(f"✗ 报告目录不存在:{reports}", file=sys.stderr)
        return 2

    rows, partial = collect(reports)
    text = handoff.read_text(encoding="utf-8")
    if BEG not in text or END not in text:
        print("✗ HANDOFF 里没有 AUDIT-TABLE 标记", file=sys.stderr)
        return 2
    head, rest = text.split(BEG, 1)
    _, tail = rest.split(END, 1)
    handoff.write_text(head + BEG + "\n" + "\n".join(render(rows, partial)) + "\n" + END + tail,
                       encoding="utf-8")
    print(f"✓ 已注入 {len(rows)} 行表格(其中 {len(partial)} 个部分覆盖)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
