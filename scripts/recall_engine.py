#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""recall_engine.py — 检索召回差分的**判定与解释引擎**。

本文件从 `scripts/recall_diff.py` 拆出(见 `docs/reports/R-059-recall-diff-split.md`)。
装的是:命中路径反推、差异分类、期望题位置分桶、**逐条差异解释**(`explain`)、
以及在一份 Rust 索引上跑完整差分(`run_one_corpus`)。

`explain()` 收一个 `ExplainInput` **具名结构**(不是一串位置参数)—— 见该类的定义。
"""
from __future__ import annotations

import collections
import os
import sys
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple

# 同目录模块(`recall_core`)要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from recall_core import (  # noqa: E402
    CATEGORIES,
    FAMILIES,
    MIXED_FAMILIES,
    PY_FLOOR,
    RUST_LIKE_SCORE,
    RUST_STEM_EXACT_SCORE,
    has_cjk_ascii_boundary,
    py_lookup,
    read_rust_corpus,
    run_rust_search,
    rust_like_match,
    src_stem,
)

# ---------------------------------------------------------------------------
# 差分
# ---------------------------------------------------------------------------

def rust_path_of(hit: Dict[str, Any]) -> str:
    """从 hit 的 score / match_kind 反推 Rust 走的是哪条路径。"""
    score = hit.get("score")
    if isinstance(score, (int, float)):
        if abs(score - RUST_STEM_EXACT_SCORE) < 1e-9:
            return "stem_exact"
        if abs(score - RUST_LIKE_SCORE) < 1e-9:
            return "like"
    return "fts"


def classify(
    py_key: Optional[Tuple[str, str]],
    rust_hits: List[Dict[str, Any]],
    rust_keys: List[Tuple[str, str]],
) -> str:
    """把一条查询归到六个分类之一。

    判据只用「Python 命中了没有」(`py_key`)和「Rust 命中了没有、在第几位」——
    Python 的 score 只决定**它算不算命中**(`floor` 判据在 `py_lookup` 里已经生效:
    低于 floor 时 `py_key` 就是 `None`),分类本身不再看分数。
    """
    if py_key is None:
        return "both_empty" if not rust_hits else "rust_only"
    if not rust_hits:
        return "py_only"
    if rust_keys[0] == py_key:
        return "same_top1"
    if py_key in rust_keys:
        return "py_in_topn"
    return "disjoint"


def _expected_bucket(expected_rank: Optional[int], n_hits: int) -> str:
    """期望题在 Rust 结果里的位置分桶。"""
    if n_hits == 0:
        return "rust_empty"
    if expected_rank is None:
        return "not_in_topn"
    if expected_rank == 1:
        return "rank1"
    return "in_topn_not_first"


@dataclass(frozen=True)
class ExplainInput:
    """`explain()` 的输入 —— **具名结构**,不是一串位置参数。

    为什么不用位置参数(这是 2026-11-20 审计 §21 指出的问题):`explain()` 原来收 9 个位置
    参数,其中 3 个是**裸 bool**(`like_expected` / `like_py_key` / `expected_in_corpus`),
    它们语义相近、**成群出现**,调用点里光看 `True` / `False` **看不出是哪个意思**
    —— 传反了会**静默**污染结论(「缺陷」与「FTS 遮蔽」两种完全不同的归因)。

    字段名**逐字取自**产物 JSON 里的同名字段(`like_would_match_expected` /
    `like_would_match_python_hit` / `expected_in_rust_corpus`),这样「字段 ↔ JSON 键」
    一一对应,读代码时不必再在脑子里做一次翻译。

    字段**顺序**与改造前的位置参数顺序**完全一致**(见 `docs/reports/R-059-recall-diff-split.md`
    的对照表),所以即使有人改成位置构造,语义也不会变。
    """

    #: 差异分类 —— `classify()` 的返回值。
    category: str
    #: Python 侧命中的跨侧主键 `(src 去后缀, norm(题干))`;`None` = Python 没命中。
    python_key: Optional[Tuple[str, str]]
    #: Python 侧 SequenceMatcher 比值(低于 floor 时 row 是 None,但 score 仍是实际比值)。
    python_score: float
    #: Rust 侧命中列表(每条含 `key` / `score` / `path`)。
    rust_hits: List[Dict[str, Any]]
    #: 期望题(查询由哪道题派生)的跨侧主键。
    expected_key: List[str]
    #: LIKE 兜底**本该**命中期望题吗?(产物 JSON 的 `like_would_match_expected`)
    like_would_match_expected: bool
    #: LIKE 兜底**本该**命中 Python 命中的那道题吗?(产物 JSON 的 `like_would_match_python_hit`)
    like_would_match_python_hit: bool
    #: 期望题在 Rust 索引语料里吗?(产物 JSON 的 `expected_in_rust_corpus`)
    expected_in_rust_corpus: bool
    #: 期望题在 Rust top-N 里的名次;`None` = 不在 top-N 里。
    expected_rank: Optional[int] = None


def explain(inp: ExplainInput) -> str:
    """给一条差异生成**基于可观测事实**的解释(不猜)。"""
    if inp.category in ("same_top1", "both_empty"):
        return ""
    paths = sorted({rust_path_of(h) for h in inp.rust_hits})
    path_s = ",".join(paths) if paths else "(无命中)"
    if inp.category == "rust_only":
        rank_s = (
            f"期望题在 Rust 结果里排第 {inp.expected_rank}"
            if inp.expected_rank
            else "期望题不在 Rust 的 top-N 里"
        )
        return (
            f"Python 侧 score={inp.python_score:.3f} < floor={PY_FLOOR}(3-gram 粗筛 + "
            f"SequenceMatcher 没到阈值);Rust 走 {path_s} 路径命中 —— "
            f"Rust 没有阈值,召回更宽(R-009 已接受)。{rank_s}"
        )
    if inp.category == "py_only":
        if inp.like_would_match_python_hit:
            return (
                "**缺陷**:Rust 零命中,但 Rust 自己的 LIKE 兜底"
                "(nq LIKE '%norm(query)%')在它的索引里能匹配到 Python 命中的那道题 —— "
                "Rust 的 LIKE 路径没生效"
            )
        return (
            f"Rust 零命中;Python 的答案题**不**满足 Rust 的 LIKE 兜底条件"
            f"(norm(query) 不是该题 nq 的子串)⇒ Rust 无从命中。"
            f"Python 靠的是 SequenceMatcher 模糊匹配(R-009 已接受的偏差)"
        )
    if inp.category == "py_in_topn":
        rank = next(
            (i for i, h in enumerate(inp.rust_hits, 1) if tuple(h["key"]) == inp.python_key),
            None,
        )
        return (
            f"同一道题,Python 排第一、Rust 排第 {rank} —— 排序口径差"
            f"(Python 按 SequenceMatcher ratio,Rust 按 bm25;R-009 已接受)"
        )
    # disjoint
    if inp.like_would_match_expected:
        return (
            f"**FTS 遮蔽**:Rust 走 {path_s} 路径返回了别的题;"
            f"若 FTS 零命中,Rust 的 LIKE 兜底本可以命中期望题 —— "
            f"但 LIKE 只在 FTS 零命中时才跑(R-033 同类机制)"
        )
    if not inp.expected_in_rust_corpus:
        return "期望题不在 Rust 索引里 —— 语料差,不是检索差"
    return (
        f"Rust 走 {path_s} 路径;期望题既不在 top-N,也不满足 Rust 的 LIKE 兜底"
        f"(norm(query) 不是它的 nq 子串)⇒ Rust 侧确实匹配不上 —— "
        f"Python 靠 SequenceMatcher 模糊匹配命中(R-009 已接受的偏差)"
    )


def run_one_corpus(
    corpus_name: str,
    rust_cli: str,
    rust_db: str,
    solve,
    queries: List[Dict[str, Any]],
    limit: int,
    norm,
) -> Dict[str, Any]:
    """在一份 Rust 索引上跑完整差分。"""
    rust_corpus = read_rust_corpus(rust_db)
    rust_keys_all = {(src_stem(c["src"]), c["nq"]) for c in rust_corpus}
    rust_by_key = {(src_stem(c["src"]), c["nq"]): c for c in rust_corpus}
    # 语料里有多少道题是「CJK 与 ASCII 紧邻」的(R-033 的触发面)
    mixed_rows = [c for c in rust_corpus if has_cjk_ascii_boundary(c["nq"])]

    records: List[Dict[str, Any]] = []
    cat_counter: collections.Counter = collections.Counter()
    fam_counter: collections.Counter = collections.Counter()
    fam_cat: Dict[str, collections.Counter] = collections.defaultdict(collections.Counter)
    exp_counter: collections.Counter = collections.Counter()
    mixed_counter: collections.Counter = collections.Counter()
    defects: List[Dict[str, Any]] = []
    shadowed: List[Dict[str, Any]] = []

    for q in queries:
        text = q["query"]
        # ---- Python 侧 ----
        row, py_score = py_lookup(solve, text)
        py_key = (src_stem(row["src"]), row["nq"]) if row is not None else None
        # 「忽略阈值」的 Python 最佳候选:floor=0 时 `lookup` 仍按 SequenceMatcher
        # 选出最优候选,只是不再因低于 floor 而丢弃。它用来解释「Rust 命中、
        # Python 说不命中」的那些差异 —— 读者能看到 Python 心里想的是哪道题。
        any_row, any_score = py_lookup(solve, text, floor=0.0)
        py_any_key = (src_stem(any_row["src"]), any_row["nq"]) if any_row is not None else None

        # ---- Rust 侧 ----
        hits = run_rust_search(rust_cli, rust_db, text, limit)
        rust_hits = []
        rust_keys = []
        for i, h in enumerate(hits, 1):
            key = (src_stem(h.get("src") or ""), norm(h.get("question") or ""))
            rust_keys.append(key)
            rust_hits.append(
                {
                    "rank": i,
                    "key": list(key),
                    "id": h.get("id"),
                    "src": h.get("src"),
                    "score": h.get("score"),
                    "match_kind": h.get("match_kind"),
                    "path": rust_path_of(h),
                }
            )

        category = classify(py_key, rust_hits, rust_keys)

        # 期望题(查询从哪道题派生的)在 Rust 结果里的位置
        expected_key = tuple(q["expected_key"])
        expected_hit = next((h for h in rust_hits if tuple(h["key"]) == expected_key), None)
        expected_rank = expected_hit["rank"] if expected_hit else None
        expected_score = expected_hit["score"] if expected_hit else None
        expected_path = expected_hit["path"] if expected_hit else None

        # ---- LIKE 兜底本该命中什么(直接问 Rust 自己的索引库) ----
        needle = norm(text)
        like_rows = rust_like_match(rust_db, needle)
        like_keys = {(src_stem(s), n) for s, n in like_rows}
        like_expected = expected_key in like_keys
        like_py_key = py_key in like_keys if py_key is not None else False
        expected_in_corpus = expected_key in rust_keys_all

        if category == "py_only" and like_py_key:
            defects.append(
                {
                    "query": text,
                    "family": q["family"],
                    "expected_id": q["expected_id"],
                    "expected_src": q["expected_key"][0],
                    "expected_question": q["expected_question"],
                    "python_id": row["id"] if row else None,
                    "python_score": py_score,
                    "python_src": row["src"] if row else None,
                    "rust_hits": rust_hits,
                    "why": "Rust 零命中,但其 LIKE 兜底 SQL 在自己的索引里能匹配到该题",
                }
            )
        if category == "disjoint" and like_expected:
            shadowed.append(
                {
                    "query": text,
                    "family": q["family"],
                    "expected_id": q["expected_id"],
                    "expected_src": q["expected_key"][0],
                    "expected_question": q["expected_question"],
                    "python_id": row["id"] if row else None,
                    "python_score": py_score,
                    "rust_hits": rust_hits,
                    "why": "期望题满足 Rust 的 LIKE 兜底条件,但被 FTS 路径的其它结果遮蔽",
                }
            )

        rec = {
            "family": q["family"],
            "query": text,
            "category": category,
            "query_is_mixed_cjk_ascii": has_cjk_ascii_boundary(text),
            "python": {
                "hit": py_key is not None,
                "id": row["id"] if row else None,
                "src": row["src"] if row else None,
                "score": py_score,
                "key": list(py_key) if py_key else None,
            },
            "python_best_any": {
                "id": any_row["id"] if any_row else None,
                "score": any_score,
                "key": list(py_any_key) if py_any_key else None,
            },
            "rust": {
                "n_hits": len(rust_hits),
                "paths": sorted({h["path"] for h in rust_hits}),
                "hits": rust_hits,
            },
            "expected": {
                "id": q["expected_id"],
                "question": q["expected_question"],
                "rank": expected_rank,
                "score": expected_score,
                "path": expected_path,
            },
            "expected_key": list(expected_key),
            "expected_in_rust_corpus": expected_in_corpus,
            "like_would_match_expected": like_expected,
            "like_would_match_python_hit": like_py_key,
            "like_match_count": len(like_rows),
            "explanation": explain(
                ExplainInput(
                    category=category,
                    python_key=py_key,
                    python_score=py_score,
                    rust_hits=rust_hits,
                    expected_key=expected_key,
                    like_would_match_expected=like_expected,
                    like_would_match_python_hit=like_py_key,
                    expected_in_rust_corpus=expected_in_corpus,
                    expected_rank=expected_rank,
                )
            ),
        }
        records.append(rec)
        cat_counter[category] += 1
        fam_counter[q["family"]] += 1
        fam_cat[q["family"]][category] += 1
        exp_counter[_expected_bucket(expected_rank, len(rust_hits))] += 1
        if q["family"] in MIXED_FAMILIES:
            mixed_counter["total"] += 1
            mixed_counter[_expected_bucket(expected_rank, len(rust_hits))] += 1
            mixed_counter[f"{q['family']}_total"] += 1
            mixed_counter[
                f"{q['family']}_{_expected_bucket(expected_rank, len(rust_hits))}"
            ] += 1
            if expected_score is not None and abs(expected_score) < 1e-3:
                mixed_counter["score_about_zero"] += 1
                mixed_counter[f"{q['family']}_score_about_zero"] += 1

    total = len(records)
    return {
        "corpus": corpus_name,
        "rust_db": rust_db,
        "rust_corpus_size": len(rust_corpus),
        "queries": total,
        "categories": {c: cat_counter.get(c, 0) for c in CATEGORIES},
        "expected_retrieval": dict(exp_counter),
        "mixed_window": dict(mixed_counter),
        "mixed_rows_in_corpus": len(mixed_rows),
        "mixed_rows_in_corpus_pct": round(100.0 * len(mixed_rows) / len(rust_corpus), 2)
        if rust_corpus
        else 0.0,
        "mixed_rows_by_src": {
            s: sum(1 for c in mixed_rows if src_stem(c["src"]) == s)
            for s in sorted({src_stem(c["src"]) for c in mixed_rows})
        },
        "families": {
            f: {"total": fam_counter.get(f, 0), **{c: fam_cat[f].get(c, 0) for c in CATEGORIES}}
            for f, _n, _d, _m in FAMILIES
        },
        "defects": defects,
        "shadowed": shadowed,
        "records": records,
    }
