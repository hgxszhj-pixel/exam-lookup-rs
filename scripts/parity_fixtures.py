#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parity_fixtures.py — 门禁自测用的**合成样本 / 变异用例 / 必红用例**。

自测要证明的是「门禁**能变红**」(H1 门禁自举):这里造出**确定有差异**的
两侧 dump,以及一组「旧实现全都判绿」的盲区变异用例。

拆分自 `parity_check.py`(U3a / R-058,2026-11-25)—— **纯搬移**,行为逐字节不变。
"""
from __future__ import annotations

import copy
import os
import sys
from typing import Any, Dict, List, Tuple
# 同目录模块(`parity_norm` 等)要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from parity_norm import _bank_key  # noqa: E402


def _make_synthetic(n_banks: int = 2, n_q: int = 50) -> Dict[str, Any]:
    """构造 python 侧形状的合成 dump(bank key 带 `.json` 后缀)。"""
    banks: Dict[str, Any] = {}
    for b in range(n_banks):
        questions = []
        for i in range(n_q):
            questions.append(
                {
                    "id": f"b{b}-{i}",
                    "number": i + 1,
                    "year": "2024",
                    "type": "single",
                    "typeLabel": "单选题",
                    "question": f"题干 {b}-{i}",
                    "nq": f"题干{b}-{i}",
                    "nqstem": f"题干{b}-{i}",
                    "options": [{"key": "A", "text": "选项"}],
                    "answerKeys": ["A"],
                    "answerText": "选项",
                    "analysis": f"解析 {b}-{i}",
                    "topic": "t",
                    "srcBank": f"bank{b}",
                }
            )
        banks[f"bank{b}.json"] = {
            "meta": {
                "title": f"题库 {b}",
                "external": False,
                "year": "2024",
                "sourceNote": f"note {b}",
            },
            "questions": questions,
        }
    return {"json_banks": banks, "_meta": {"total_questions": n_banks * n_q, "schema": "v1"}}


def _as_rust_shape(py_dump: Dict[str, Any]) -> Dict[str, Any]:
    """把 python 侧形状转成 rust 侧形状(bank key 去 `.json`、`_meta` 去掉 `generated`)。"""
    out: Dict[str, Any] = {}
    for source, banks in py_dump.items():
        if source == "_meta":
            out["_meta"] = {
                "total_questions": banks.get("total_questions"),
                "schema": banks.get("schema", "v1"),
            }
            continue
        out[source] = {}
        for bank, val in banks.items():
            out[source][_bank_key(bank)] = {
                "meta": copy.deepcopy(val.get("meta", {})),
                "questions": copy.deepcopy(val.get("questions", [])),
            }
    return out


def _mutate(dump: Dict[str, Any], fraction: float) -> Dict[str, Any]:
    """把 fraction 比例的题目改坏(改 answerText + 删掉一部分)。"""
    out = copy.deepcopy(dump)
    banks = out["json_banks"]
    all_q = [q for bank in banks.values() for q in bank["questions"]]
    for q in all_q[: max(1, int(len(all_q) * fraction))]:
        q["answerText"] = "改坏了"
    return out


# ================ 合成样本:配对降级 / 卡片 / 合并答案 ================


def _make_mixed_pairing_dump() -> Dict[str, Any]:
    """两侧都带一道**无 id** 的题 ⇒ 配对降级到 mode="mixed"。

    这是 C-04 的复现装置:无 id 的题让 `_pair_questions` 走 "mixed" 分支,
    而旧实现在这个分支**整个跳过顺序检查** ⇒ 「两道有 id 的题对调」看不出来。
    """
    bank = {
        "meta": {"title": "mixed", "external": False, "year": None, "sourceNote": None},
        "questions": [
            {
                "id": "A",
                "question": "题干 A",
                "options": [],
                "answerKeys": ["A"],
                "answerText": "甲",
            },
            {"question": "题干 B"},  # **无 id** —— 两侧都有 ⇒ 配对降级
            {
                "id": "C",
                "question": "题干 C",
                "options": [],
                "answerKeys": ["C"],
                "answerText": "丙",
            },
        ],
    }
    return {
        "json_banks": {"mixed.json": bank},
        "_meta": {"total_questions": 3, "schema": "v1"},
    }


def _make_synthetic_cards(n_banks: int = 2, n_c: int = 20) -> Dict[str, Any]:
    """合成卡片 dump(两侧同形:bank key 用 stem,不带 `.json` 后缀)。"""
    banks: Dict[str, Any] = {}
    total = 0
    for b in range(n_banks):
        cards = []
        for i in range(n_c):
            cards.append({
                "id": f"cb{b}-{i}",
                "title": f"问 {b}-{i}",
                "body": f"答 {b}-{i}",
                "tags": ["章节", "书名"],
                # 一半带 sourceNote、一半不带 → 覆盖 null / 非 null 两种形态
                "sourceNote": "语料库" if i % 2 == 0 else None,
            })
        banks[f"bank{b}"] = {"cards": cards}
        total += n_c
    return {"crawl_cards": banks, "_meta": {"total_cards": total, "schema": "cards-v1"}}


def _mutate_cards(dump: Dict[str, Any]) -> Dict[str, Any]:
    """改坏一张卡片的 title(cards 模式的红用例)。"""
    out = copy.deepcopy(dump)
    bank = sorted(out["crawl_cards"])[0]
    out["crawl_cards"][bank]["cards"][0]["title"] = "改坏了"
    return out


def _make_synthetic_answers(n_q: int = 20) -> Tuple[Dict[str, Any], Dict[str, Any]]:
    """合成「合并答案」样本:(python 侧带 answerMerged 标记,rust 侧不带)。

    rust 侧是 banks/ 里烘好的答案;python 侧是重新合并出来的 —— 两边字段一样,
    只有 python 侧多一个 `answerMerged` 标记(用来圈定比较范围)。
    """
    py_questions = []
    ru_questions = []
    for i in range(n_q):
        base = {
            "id": f"ans-{i}",
            "question": f"题干 {i}",
            "options": [{"key": "A", "text": "甲"}, {"key": "B", "text": "乙"}],
            "answerKeys": ["A"],
            "answerText": "甲",
        }
        py_questions.append(dict(base, answerMerged=True))
        ru_questions.append(dict(base))
    py = {
        "json_banks": {"docs-demo.json": {"meta": {"title": "demo"}, "questions": py_questions}},
        "_meta": {"total_questions": n_q, "answers_merged": n_q, "schema": "v1"},
    }
    ru = {
        "json_banks": {"docs-demo": {"meta": {"title": "demo"}, "questions": ru_questions}},
        "_meta": {"total_questions": n_q, "schema": "v1"},
    }
    return py, ru


def _mutate_answers(dump: Dict[str, Any]) -> Dict[str, Any]:
    """改坏一道题的合并答案(answers 模式的红用例)。"""
    out = copy.deepcopy(dump)
    bank = sorted(out["json_banks"])[0]
    out["json_banks"][bank]["questions"][0]["answerKeys"] = ["B"]
    out["json_banks"][bank]["questions"][0]["answerText"] = "乙"
    return out


def _red_cases(
    py: Dict[str, Any], ru: Dict[str, Any]
) -> List[Tuple[str, Dict[str, Any], Dict[str, Any]]]:
    """产出「必须让门禁变红」的变异用例:[(名称, 变异后 py, 变异后 ru)]。

    每条都对应旧实现的一个盲区 —— 旧门禁对这些全部判绿(rc=0)。
    """
    cases: List[Tuple[str, Dict[str, Any], Dict[str, Any]]] = []

    def case(name: str, fn: Any) -> None:
        p, r = copy.deepcopy(py), copy.deepcopy(ru)
        fn(p, r)
        cases.append((name, p, r))

    def empty_both_sides(p: Dict[str, Any], r: Dict[str, Any]) -> None:
        """(a) 两侧同一字段**同时变空** —— 空值拼写不同:py 空串 / rust null。

        参考 dump 里该字段是有内容的。旧实现把两侧的空值一起丢掉 → 判等(假绿)。
        """
        p["json_banks"]["bank0.json"]["questions"][0]["analysis"] = ""
        r["json_banks"]["bank0"]["questions"][0]["analysis"] = None

    def missing_vs_empty(p: Dict[str, Any], r: Dict[str, Any]) -> None:
        """一侧字段的键**不存在**、另一侧是空值 → 旧实现两侧都丢 → 判等(假绿)。"""
        p["json_banks"]["bank0.json"]["questions"][0]["analysis"] = ""
        del r["json_banks"]["bank0"]["questions"][0]["analysis"]

    def swap_two_questions(p: Dict[str, Any], r: Dict[str, Any]) -> None:
        """(b) 同一 bank 内**两题对调** → 按位置配对看不出来,必须按 id 配对 + 单独比顺序。"""
        qs = r["json_banks"]["bank0"]["questions"]
        qs[0], qs[1] = qs[1], qs[0]

    def meta_drift(p: Dict[str, Any], r: Dict[str, Any]) -> None:
        """bank meta 漂移(title 改了)→ 旧实现从不比 meta → 假绿。"""
        r["json_banks"]["bank0"]["meta"]["title"] = "改坏的标题"

    def total_mismatch(p: Dict[str, Any], r: Dict[str, Any]) -> None:
        """`_meta.total_questions` 不一致 → 旧实现从不比 → 假绿。"""
        r["_meta"]["total_questions"] = 99

    case("两侧同一字段同时变空(空值拼写不同)", empty_both_sides)
    case("一侧字段缺失 vs 另一侧空值", missing_vs_empty)
    case("同一 bank 内两题对调", swap_two_questions)
    case("bank meta 漂移", meta_drift)
    case("_meta.total_questions 不一致", total_mismatch)
    return cases
