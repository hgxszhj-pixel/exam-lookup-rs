#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""recall_report.py — 检索召回差分的**报告渲染**。

本文件从 `scripts/recall_diff.py` 拆出(见 `docs/reports/R-059-recall-diff-split.md`)。
把 `summary` dict 渲染成 Markdown。**文案一个字都不改** —— 报告是基线的一部分。
"""
from __future__ import annotations

import os
import sys
from typing import Any, Dict, List

# 同目录模块(`recall_core`)要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from recall_core import (  # noqa: E402
    CATEGORIES,
    CATEGORY_LABEL,
    FAMILIES,
    PY_FLOOR,
    PY_KEEP,
)

# ---------------------------------------------------------------------------
# 报告
# ---------------------------------------------------------------------------

def pct(n: int, total: int) -> str:
    return f"{(100.0 * n / total):.2f}%" if total else "-"


def render_markdown(summary: Dict[str, Any]) -> str:
    out: List[str] = []
    a = out.append
    a("# 检索召回差分 — Rust `exam-cli search` vs Python `solve.py::lookup`")
    a("")
    a(f"- 生成时间:{summary['generated_at']}")
    a(f"- data_root:`{summary['params']['data_root']}`")
    a(f"- rust-cli:`{summary['params']['rust_cli']}`")
    per_family = summary["params"].get("per_family")
    per_family_s = str(per_family) if per_family is not None else "各族默认"
    a(f"- seed:{summary['params']['seed']} · 每族取样:{per_family_s} · "
      f"Rust top-N:{summary['params']['limit']}")
    a(f"- Python 侧:`floor={PY_FLOOR}`,`keep={PY_KEEP}`(源码默认值,未改)")
    a("")

    a("## 1. 语料对齐")
    a("")
    a("| 侧 | 题数 | bank 数 |")
    a("|---|---|---|")
    for name, c in summary["corpora"].items():
        a(f"| {name} | {c['rows']} | {c['banks']} |")
    a("")
    for corpus_name, d in summary.get("corpus_delta", {}).items():
        a(f"- `{corpus_name}` 轮:Python 独有 key **{d['python_only_count']}** 个"
          f"(分布 {d['python_only_by_src']});Rust 独有 key **{d['rust_only_count']}** 个"
          f"(分布 {d['rust_only_by_src']})")
    a("")

    for corpus_name, run in summary["runs"].items():
        a(f"## 2.{'1' if corpus_name == 'mirror' else '2'} `{corpus_name}` 轮")
        a("")
        a(f"Rust 索引:{run['rust_corpus_size']} 题 · 查询 {run['queries']} 条")
        a("")
        a("| 分类 | 条数 | 占比 | 含义 |")
        a("|---|---|---|---|")
        for c in CATEGORIES:
            n = run["categories"][c]
            a(f"| `{c}` | {n} | {pct(n, run['queries'])} | {CATEGORY_LABEL[c]} |")
        a("")
        a("### 按查询族")
        a("")
        a("| 族 | 条数 | " + " | ".join(f"`{c}`" for c in CATEGORIES) + " |")
        a("|---|---|" + "---|" * len(CATEGORIES))
        for f, _n, desc, _m in FAMILIES:
            fr = run["families"][f]
            a(
                f"| `{f}`({desc}) | {fr['total']} | "
                + " | ".join(str(fr[c]) for c in CATEGORIES)
                + " |"
            )
        a("")
        a("### 期望题(查询由哪道题派生)在 Rust 结果里的位置")
        a("")
        er = run.get("expected_retrieval", {})
        a("| 位置 | 条数 | 占比 |")
        a("|---|---|---|")
        for k, label in (
            ("rank1", "排第 1"),
            ("in_topn_not_first", "在 top-N 里但不是第 1"),
            ("not_in_topn", "不在 top-N 里"),
            ("rust_empty", "Rust 零命中"),
        ):
            n = er.get(k, 0)
            a(f"| {label} | {n} | {pct(n, run['queries'])} |")
        a("")
        a("### R-033(CJK+ASCII 混排)影响面")
        a("")
        mw = run.get("mixed_window", {})
        a(f"- 语料里「CJK 与 ASCII 紧邻」的题:**{run['mixed_rows_in_corpus']}** / "
          f"{run['rust_corpus_size']} = **{run['mixed_rows_in_corpus_pct']}%**")
        a(f"- 按 bank 分布:{run['mixed_rows_by_src']}")
        a(f"- `mixed_window` 族查询 {mw.get('mixed_window_total', 0)} 条,期望题位置分布:")
        a(
            "  - rank1 = %d,in_topn_not_first = %d,not_in_topn = %d,rust_empty = %d"
            % (
                mw.get("mixed_window_rank1", 0),
                mw.get("mixed_window_in_topn_not_first", 0),
                mw.get("mixed_window_not_in_topn", 0),
                mw.get("mixed_window_rust_empty", 0),
            )
        )
        a(f"- `mixed_token` 族查询(最小触发单元){mw.get('mixed_token_total', 0)} 条,期望题位置分布:")
        a(
            "  - rank1 = %d,in_topn_not_first = %d,not_in_topn = %d,rust_empty = %d"
            % (
                mw.get("mixed_token_rank1", 0),
                mw.get("mixed_token_in_topn_not_first", 0),
                mw.get("mixed_token_not_in_topn", 0),
                mw.get("mixed_token_rust_empty", 0),
            )
        )
        a(f"- 期望题 FTS 分数 ≈ 0(|score| < 1e-3):"
          f"全部 {mw.get('score_about_zero', 0)} 条"
          f"(mixed_window {mw.get('mixed_window_score_about_zero', 0)}、"
          f"mixed_token {mw.get('mixed_token_score_about_zero', 0)})")
        a("")
        a(f"### 缺陷清单(Rust 零命中 ∧ 其 LIKE 兜底能命中)")
        a("")
        if not run["defects"]:
            a("**无。**")
        else:
            a("| # | 查询 | 族 | 期望题 id | 期望题 | Python(score) | Rust 结果 |")
            a("|---|---|---|---|---|---|---|")
            for i, d in enumerate(run["defects"], 1):
                a(
                    f"| {i} | `{d['query']}` | `{d['family']}` | `{d['expected_id']}` | "
                    f"{d['expected_question'][:40]} | `{d['python_id']}`({d['python_score']:.3f}) | "
                    f"{len(d['rust_hits'])} 命中 |"
                )
        a("")
        a(f"### FTS 遮蔽(Rust 有命中但期望题被挤掉,而 LIKE 兜底本可命中)")
        a("")
        if not run["shadowed"]:
            a("**无。**")
        else:
            a("| # | 查询 | 族 | 期望题 id | Python(score) | Rust top-3 |")
            a("|---|---|---|---|---|---|")
            for i, d in enumerate(run["shadowed"][:50], 1):
                top = "; ".join(
                    f"{h['id']}({h['path']},{h['score']:.4g})" for h in d["rust_hits"][:3]
                )
                a(
                    f"| {i} | `{d['query']}` | `{d['family']}` | `{d['expected_id']}` | "
                    f"{d['python_score']:.3f} | {top} |"
                )
        a("")
        a("### 差异明细(逐条)")
        a("")
        diffs = [r for r in run["records"] if r["category"] not in ("same_top1", "both_empty")]
        if not diffs:
            a("**无差异。**")
        else:
            a(f"共 {len(diffs)} 条差异,下表最多列 {min(len(diffs), 200)} 条"
              f"(完整记录见同名 JSON)。")
            a("")
            a("| # | 族 | 查询 | 分类 | Python | Python 最佳候选(忽略阈值) | 期望题排名 | Rust top-3 | 解释 |")
            a("|---|---|---|---|---|---|---|---|---|")
            for i, r in enumerate(diffs[:200], 1):
                top = "; ".join(
                    f"{h['id']}({h['path']},{h['score']:.4g})" for h in r["rust"]["hits"][:3]
                )
                py = (
                    f"{r['python']['id']}({r['python']['score']:.3f})"
                    if r["python"]["hit"]
                    else f"无({r['python']['score']:.3f})"
                )
                pba = r.get("python_best_any") or {}
                pba_s = (
                    f"{pba.get('id')}({pba.get('score', 0.0):.3f})"
                    if pba.get("id")
                    else "无"
                )
                exp = r.get("expected") or {}
                exp_s = str(exp.get("rank")) if exp.get("rank") else "—"
                a(
                    f"| {i} | `{r['family']}` | `{r['query']}` | `{r['category']}` | "
                    f"{py} | {pba_s} | {exp_s} | {top} | {r['explanation']} |"
                )
        a("")
    return "\n".join(out)
