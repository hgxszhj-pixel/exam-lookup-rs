#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parity_check.py — Rust `exam-cli dump` vs Python `dump_banks.py` 的**题目级** parity 门禁。

比较口径:分母 = 参与比较的题目对数(按 id 配对);分子 = 字段不一致 / 单侧缺失的题目数;
判定 = 差异率 ≤ threshold(**默认 0%** —— 见下)

为什么默认阈值是 0%(T1)
-----------------------
两侧 dump 读的是**同一份语料**,parity 的定义就是「逐题完全一致」;
真实语料实测 0 / 1768 = 0.00%,说明精确一致是可达成的。
1% 的容差在 1768 题的分母下等于「最多 17 道题可以静默地对不上」——
宽容反序列化悄悄清空 `analysis` 落在这 17 道里就照样绿。
所以默认改成 0(任何差异都红);确实需要容忍时用 `--threshold` /
`PARITY_THRESHOLD` 显式放宽。

T1(2026-11-13)修掉的三个「假绿」
-------------------------------
1. `_norm_question` 把值为 `None` / `""` / `[]` 的字段**整个丢掉**:
   两侧同时把同一字段清空 → 差异被一起丢掉 → parity 绿。
   → 现在**每个字段都保留**,并用 `ABSENT` 区分「键不存在」与「存在但为空」。
2. `compare()` 按**位置**配对同一 bank 内的题目 → 题目对调只能报成
   「N 处字段不同」,定位不到是哪一题;两侧都缺 id 时更是无从谈起。
   → 现在**按 `id` 配对**;顺序单独比对;两侧都缺 id 才回退到位置配对(并在输出里说明)。
3. bank 级 `meta`(title/external/year/sourceNote)和 `_meta.total_questions`
   两侧都导出,但从来不比 → meta 漂移在 0.00% 里完全看不见。
   → 现在都比;meta 漂移 / total_questions 不一致 / 题目顺序不一致 = 直接判红。

用法:
    parity_check.py <py_dump.json> <rust_dump.json> [--threshold 0]
    parity_check.py --self-test      # 门禁自测:证明门禁**能变红**(H1 门禁自举)

退出码:0 = 通过;1 = 门禁判红;2 = 用法/IO 错误
"""
from __future__ import annotations

import argparse
import copy
import json
import os
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Optional, Tuple

# Rust 端 `QuestionType::Unknown` 的字符串形式;语义上等于「没有类型」
UNKNOWN_TYPE = "unknown"

# Rust `QuestionType::from_str_loose`(crates/exam-engine/src/types.rs:82)的别名表。
# 两侧必须用同一套词表,否则 python 的「单选」和 rust 的「single」会被判成假差异。
TYPE_ALIASES: Dict[str, str] = {
    alias: canonical
    for canonical, aliases in {
        "single": ("single", "single_choice", "single-choice", "单选", "单选题"),
        "multiple": ("multiple", "multi", "multi_choice", "multi-choice", "多选", "多选题"),
        "judge": ("judge", "boolean", "true_false", "true-false", "判断", "判断题"),
        "fill": ("fill", "fill_blank", "fill-blank", "填空", "填空题"),
    }.items()
    for alias in aliases
}

# 参与比较的题目字段(两侧 dump 的题目字段集完全一致)
QUESTION_FIELDS: Tuple[str, ...] = (
    "id",
    "number",
    "year",
    "type",
    "typeLabel",
    "question",
    "nq",
    "nqstem",
    "options",
    "answerKeys",
    "answerText",
    "analysis",
    "topic",
    "srcBank",
)

# Rust `BankMeta` 契约(crates/exam-engine/src/types.rs:128)——只比这 4 个字段。
# python 侧的原始 meta 还带 questionCount/volumes/mergeOf/public 等 key,
# 那些不在 Rust 契约里,比了就是假差异(只统计、不判红)。
BANK_META_FIELDS: Tuple[str, ...] = ("title", "external", "year", "sourceNote")

# 参与比较的卡片字段(T7)—— 与 `exam-cli dump-cards` 的卡片对象字段集一一对应。
# `sourceNote` 对应 crawl JSON 里的 `_src`(归属说明,**不进 tags**)。
CARD_FIELDS: Tuple[str, ...] = ("id", "title", "body", "tags", "sourceNote")

# 参与比较的答案字段(T8)—— 只比答案,不比题干:
# `answers` 模式问的是「上游合并出来的答案对不对」,不是「题库整体对不对」。
ANSWER_FIELDS: Tuple[str, ...] = ("answerKeys", "answerText")

# 输出里各类差异样本最多留几条
SAMPLES_MAX = 20
META_SAMPLES_MAX = 10
ORDER_SAMPLES_MAX = 10

# 配对降级时的说明(输出里必须说清楚,否则「按位置配对」是隐形降级)
_PAIR_MODE_NOTE = {
    "positional": "两侧都没有 id → 按位置配对",
    "mixed": "两侧 id 覆盖不一致 → 没有 id 的题按位置配对",
}


class _Absent:
    """「这个键不存在」的标记。

    必须和「存在但为空」(None / "" / [])区分开 —— 否则两侧同时把某字段清空时,
    差异被 `_norm_question` 一起丢掉,parity 假绿(T1)。
    """

    __slots__ = ()

    def __repr__(self) -> str:
        return "<字段缺失>"


ABSENT = _Absent()


def _as_list(value: Any) -> List[Any]:
    """标量 → 单元素列表(与 Python 端 kb_db.py:628 的契约一致:
    `at if isinstance(at, list) else ([at] if at else [])`)。"""
    if value is None or value == "":
        return []
    if isinstance(value, list):
        return list(value)
    return [value]


def _norm_options(options: Any) -> List[Dict[str, Any]]:
    out = []
    for opt in _as_list(options):
        if not isinstance(opt, dict):
            out.append({"key": None, "text": str(opt)})
            continue
        out.append({"key": opt.get("key"), "text": opt.get("text")})
    return out


def _norm_type(value: Any) -> str:
    """题型归一化:用 Rust 同一套词表,「没有题型」统一成 `unknown`。

    Rust 的 `QuestionType` 没有「字段缺失」这个状态(缺字段/字段为 null 都落回
    Unknown),所以这里也把两者折成 `unknown` —— 否则会造出假差异。
    """
    if not isinstance(value, str):
        return UNKNOWN_TYPE
    return TYPE_ALIASES.get(value.strip().lower(), UNKNOWN_TYPE)


def _norm_question(q: Dict[str, Any], bank_key: str, index: int) -> Dict[str, Any]:
    """把一题归一化成可比较的 dict。

    **不丢任何字段**(T1):每个字段都保留;键不存在用 `ABSENT` 表示,
    与「存在但为空」(None / "" / [])区分开 —— 两侧同时把同一字段清空时,
    差异必须仍然看得见,否则 parity 假绿。
    """
    raw: Dict[str, Any] = q if isinstance(q, dict) else {}

    def field(name: str) -> Any:
        return raw[name] if name in raw else ABSENT

    explicit_id = raw.get("id")
    if not isinstance(explicit_id, str) or not explicit_id:
        explicit_id = None

    if isinstance(raw.get("answerText"), str):
        answer_text_text = raw["answerText"]
    else:
        answer_text_text = "、".join(str(x) for x in _as_list(raw.get("answerText")))

    norm = {
        "id": explicit_id if explicit_id is not None else f"{bank_key}-{index}",
        "number": field("number"),
        "year": field("year"),
        "type": _norm_type(raw.get("type")),
        "typeLabel": field("typeLabel"),
        "question": field("question"),
        "nq": field("nq"),
        "nqstem": field("nqstem"),
        "options": _norm_options(raw["options"]) if "options" in raw else ABSENT,
        "answerKeys": (
            [str(x) for x in _as_list(raw["answerKeys"])] if "answerKeys" in raw else ABSENT
        ),
        "answerText": answer_text_text if "answerText" in raw else ABSENT,
        "analysis": field("analysis"),
        "topic": field("topic"),
        "srcBank": field("srcBank"),
        # 私有字段:显式 id(配对用),不参与字段比较
        "__explicit_id__": explicit_id,
        # 私有字段:这道题是否被 `answers_*.json` 的合并覆盖过(T8 用来圈定比较范围)
        "__answer_merged__": bool(raw.get("answerMerged")),
    }
    return norm


def _bank_key(name: str) -> str:
    """Python 端用文件名(含 .json),Rust 端用文件 stem(不含 .json)→ 统一去掉后缀。"""
    return name[:-5] if name.endswith(".json") else name


def _norm_bank_meta(meta: Any) -> Dict[str, Any]:
    """把 bank meta 归一化成 Rust `BankMeta` 契约的 4 个字段。

    Rust 侧的默认值必须在这里复刻,否则 python 侧「没有这个 key」和
    rust 侧「serde default 填出来的值」会被判成不一致:
      title      : String        —— 缺 key 时 Rust 整个 bank 加载失败(会走单侧缺失)
      external   : bool          —— 缺 key / null → false
      year       : Option<String>—— 缺 key / null → null
      sourceNote : Option<String>—— 缺 key / null → null
    """
    m: Dict[str, Any] = meta if isinstance(meta, dict) else {}
    title = m.get("title")
    external = m.get("external")
    year = m.get("year")
    source_note = m.get("sourceNote")
    return {
        "title": title if isinstance(title, str) else "",
        "external": external if isinstance(external, bool) else False,
        "year": year if isinstance(year, str) else None,
        "sourceNote": source_note if isinstance(source_note, str) else None,
    }


def _collect(dump: Dict[str, Any]) -> Dict[str, Dict[str, Dict[str, Any]]]:
    """{source: {bank_key: {"meta": ..., "questions": [归一化后的题目]}}}"""
    out: Dict[str, Dict[str, Dict[str, Any]]] = {}
    for source, banks in dump.items():
        if source == "_meta" or not isinstance(banks, dict):
            continue
        src_out: Dict[str, Dict[str, Any]] = {}
        for bank, val in banks.items():
            if not isinstance(val, dict):
                continue
            key = _bank_key(bank)
            questions = val.get("questions") or []
            src_out[key] = {
                "meta": _norm_bank_meta(val.get("meta")),
                "questions": [
                    _norm_question(q if isinstance(q, dict) else {}, key, i)
                    for i, q in enumerate(questions)
                ],
            }
        out[source] = src_out
    return out


def _pair_questions(
    py_qs: List[Dict[str, Any]], ru_qs: List[Dict[str, Any]]
) -> Tuple[List[Tuple[str, Optional[Dict[str, Any]], Optional[Dict[str, Any]]]], str]:
    """配对同一 bank 内两侧的题目。

    优先按 **显式 id** 配对;两侧都没有 id 的题目才回退到位置配对。
    返回 (pairs, mode),mode ∈ {"id", "positional", "mixed"}:
      - "id"        : 两侧每一题都有显式 id → 完全按 id 配对
      - "positional": 两侧都没有任何显式 id → 按位置配对(退化情形,输出里会说明)
      - "mixed"     : 只有部分题有 id → 有 id 的按 id 配对,剩下的按位置配对
    """
    py_ids = [q.get("__explicit_id__") for q in py_qs]
    ru_ids = [q.get("__explicit_id__") for q in ru_qs]
    has_py = any(i is not None for i in py_ids)
    has_ru = any(i is not None for i in ru_ids)

    pairs: List[Tuple[str, Optional[Dict[str, Any]], Optional[Dict[str, Any]]]] = []

    if has_py or has_ru:
        py_by_id: Dict[str, List[int]] = {}
        ru_by_id: Dict[str, List[int]] = {}
        for i, qid in enumerate(py_ids):
            if qid is not None:
                py_by_id.setdefault(qid, []).append(i)
        for i, qid in enumerate(ru_ids):
            if qid is not None:
                ru_by_id.setdefault(qid, []).append(i)
        for qid in sorted(set(py_by_id) | set(ru_by_id)):
            pa = py_by_id.get(qid, [])
            rb = ru_by_id.get(qid, [])
            for k in range(max(len(pa), len(rb))):
                a = py_qs[pa[k]] if k < len(pa) else None
                b = ru_qs[rb[k]] if k < len(rb) else None
                pairs.append((f"id={qid}", a, b))
        # 两侧都没有 id 的题 → 位置配对
        py_rest = [q for q, qid in zip(py_qs, py_ids) if qid is None]
        ru_rest = [q for q, qid in zip(ru_qs, ru_ids) if qid is None]
        for k in range(max(len(py_rest), len(ru_rest))):
            a = py_rest[k] if k < len(py_rest) else None
            b = ru_rest[k] if k < len(ru_rest) else None
            pairs.append((f"[无 id · 位置 {k}]", a, b))
        mode = (
            "id"
            if has_py and has_ru and not py_rest and not ru_rest
            else "mixed"
        )
    else:
        for k in range(max(len(py_qs), len(ru_qs))):
            a = py_qs[k] if k < len(py_qs) else None
            b = ru_qs[k] if k < len(ru_qs) else None
            pairs.append((f"[位置 {k}]", a, b))
        mode = "positional"

    return pairs, mode


def _diff_fields(a: Dict[str, Any], b: Dict[str, Any], fields: Tuple[str, ...]) -> List[str]:
    """返回两个归一化对象不同的字段名(缺失的键用 ABSENT 参与比较)。"""
    out = []
    for k in fields:
        va = a[k] if k in a else ABSENT
        vb = b[k] if k in b else ABSENT
        if va != vb:
            out.append(k)
    return out


def _meta_total_questions(dump: Dict[str, Any]) -> Optional[int]:
    meta = dump.get("_meta")
    if not isinstance(meta, dict):
        return None
    value = meta.get("total_questions")
    return value if isinstance(value, int) else None


def _count_questions(dump: Dict[str, Any]) -> int:
    """dump 里实际存在的题目数(用于核对 `_meta.total_questions`)。"""
    n = 0
    for source, banks in dump.items():
        if source == "_meta" or not isinstance(banks, dict):
            continue
        for val in banks.values():
            if isinstance(val, dict) and isinstance(val.get("questions"), list):
                n += len(val["questions"])
    return n


def _check_order(
    source: str,
    bank: str,
    py_qs: List[Dict[str, Any]],
    ru_qs: List[Dict[str, Any]],
    mode: str,
) -> Tuple[int, List[str]]:
    """单独比题目顺序。

    按 id 配对之后,「两题对调」在字段层面完全看不出来(每道题的内容都还在自己
    那个 id 上),但对试卷来说顺序就是题号 —— 必须单列出来判。

    C-04(2026-11-20):旧实现**只在 mode=="id" 时才跑**这个检查。配对一旦降级
    (mode="mixed",部分题没 id),检查整个不跑,而汇总行仍然无条件打印
    「题目顺序: 0 处不一致」—— 「0 处不一致」真实含义是「没检查」。
    审计复现:两侧各有一个无 id 的题 + Rust 侧把两道有 id 的题对调 ⇒
    门禁打印「题目顺序: 0 处不一致」并 rc=0;同样的对调在 id 齐备时是红的。

    现在**任何模式下都跑**:
      - mode="id" / "mixed":比归一化后的 id 序列。`_norm_question` 给无 id 的题
        兜一个位置性 id(`<bank>-<序号>`),有 id 的题用自己的 id ——
        所以「两道有 id 的题对调」在 mixed 模式下**照样能看出来**
        (它们在序列里换了位置)。
      - mode="positional":两侧都没有 id ⇒ 位置性 id 序列恒等,比它等于没比。
        退化成**按位置比题干**:题干序列不同 ⇒ 顺序确实变了;
        题干序列相同 ⇒ 顺序没变(题干不同的两道题对调,字段比较那边已经判红)。
    """
    if mode == "positional":
        # 位置性 id 恒等 ⇒ 换成题干序列当身份。
        py_seq = [q.get("question") for q in py_qs]
        ru_seq = [q.get("question") for q in ru_qs]
        what = "题干"
    else:
        py_seq = [q["id"] for q in py_qs]
        ru_seq = [q["id"] for q in ru_qs]
        what = "id"
    diff_pos = [
        i
        for i in range(max(len(py_seq), len(ru_seq)))
        if (py_seq[i] if i < len(py_seq) else None)
        != (ru_seq[i] if i < len(ru_seq) else None)
    ]
    if not diff_pos:
        return 0, []
    i = diff_pos[0]
    py_id = py_seq[i] if i < len(py_seq) else None
    ru_id = ru_seq[i] if i < len(ru_seq) else None
    return len(diff_pos), [
        f"{source}/{bank}: {len(diff_pos)} 处题目顺序不一致"
        f"(首个在位置 {i}: python {what}={py_id!r}, rust {what}={ru_id!r})"
    ]


def _compare_bank(
    source: str,
    bank: str,
    py_b: Optional[Dict[str, Any]],
    ru_b: Optional[Dict[str, Any]],
) -> Dict[str, Any]:
    """比较一个 bank 的两侧 → 该 bank 的统计 + 样本。"""
    res: Dict[str, Any] = {
        "total": 0,
        "mismatched": 0,
        "order_mismatched": 0,
        "order_checked": 0,
        "order_degraded": 0,
        "order_not_applicable": 0,
        "meta_total": 0,
        "meta_mismatched": 0,
        "samples": [],
        "meta_samples": [],
        "order_samples": [],
        "banks_only_one_side": [],
        "notes": [],
    }
    single_side = py_b is None or ru_b is None
    if single_side:
        missing_from = "python" if ru_b is not None else "rust"
        res["banks_only_one_side"].append(f"{source}/{bank}(缺于 {missing_from})")
        py_b = py_b or {"meta": _norm_bank_meta(None), "questions": []}
        ru_b = ru_b or {"meta": _norm_bank_meta(None), "questions": []}
    else:
        res["meta_total"] = 1
        mdiff = _diff_fields(py_b["meta"], ru_b["meta"], BANK_META_FIELDS)
        if mdiff:
            res["meta_mismatched"] = 1
            res["meta_samples"].append(f"{source}/{bank}: meta 字段不同 → {mdiff}")

    pairs, mode = _pair_questions(py_b["questions"], ru_b["questions"])
    if not single_side:
        if mode != "id":
            res["notes"].append(f"{source}/{bank}: {_PAIR_MODE_NOTE[mode]}")
        # C-04:顺序维度**任何配对模式下都要跑**。
        # 旧实现只在 mode=="id" 时跑 ⇒ 配对一降级这个维度就静默消失,
        # 而汇总行照旧打印「0 处不一致」(那个 0 的真实含义是「没检查」)。
        res["order_mismatched"], res["order_samples"] = _check_order(
            source, bank, py_b["questions"], ru_b["questions"], mode
        )
        res["order_checked"] = 1
        if mode != "id":
            res["order_degraded"] = 1
    else:
        # 单侧独有的 bank 没有「两侧顺序」可比 —— 顺序维度**不适用**,
        # 由「单侧独有 bank」那个维度负责报,不算「未检查」。
        res["order_not_applicable"] = 1

    for label, a, b in pairs:
        res["total"] += 1
        if a is None or b is None:
            res["mismatched"] += 1
            res["samples"].append(
                f"{source}/{bank}({label}): 单侧缺失 "
                f"(python={'有' if a else '无'}, rust={'有' if b else '无'})"
            )
            continue
        diff = _diff_fields(a, b, QUESTION_FIELDS)
        if diff:
            res["mismatched"] += 1
            res["samples"].append(f"{source}/{bank}({label}): 字段不同 → {diff}")
    return res


def compare(py: Dict[str, Any], rust: Dict[str, Any]) -> Dict[str, Any]:
    """题目级比较 → 返回统计 + 差异样本。"""
    py_c = _collect(py)
    ru_c = _collect(rust)

    agg: Dict[str, Any] = {
        "total": 0,
        "mismatched": 0,
        "order_mismatched": 0,
        "order_checked": 0,
        "order_degraded": 0,
        "order_not_applicable": 0,
        "meta_total": 0,
        "meta_mismatched": 0,
        "samples": [],
        "meta_samples": [],
        "order_samples": [],
        "banks_only_one_side": [],
        "notes": [],
    }
    for source in sorted(set(py_c) | set(ru_c)):
        py_banks = py_c.get(source, {})
        ru_banks = ru_c.get(source, {})
        for bank in sorted(set(py_banks) | set(ru_banks)):
            r = _compare_bank(source, bank, py_banks.get(bank), ru_banks.get(bank))
            for key in (
                "total",
                "mismatched",
                "order_mismatched",
                "order_checked",
                "order_degraded",
                "order_not_applicable",
                "meta_total",
                "meta_mismatched",
            ):
                agg[key] += r[key]
            for key, cap in (
                ("samples", SAMPLES_MAX),
                ("meta_samples", META_SAMPLES_MAX),
                ("order_samples", ORDER_SAMPLES_MAX),
                ("banks_only_one_side", None),
                ("notes", None),
            ):
                room = (cap - len(agg[key])) if cap is not None else len(r[key])
                agg[key].extend(r[key][: max(0, room)])

    total = agg["total"]
    mismatched = agg["mismatched"]
    pct = (mismatched * 100.0 / total) if total else 0.0

    # _meta.total_questions:两侧一致 + 各自与实际题数自洽
    tq_problems: List[str] = []
    py_tq = _meta_total_questions(py)
    ru_tq = _meta_total_questions(rust)
    if py_tq is None and ru_tq is not None:
        tq_problems.append("python 侧缺 _meta.total_questions")
    elif ru_tq is None and py_tq is not None:
        tq_problems.append("rust 侧缺 _meta.total_questions")
    elif py_tq is not None and ru_tq is not None and py_tq != ru_tq:
        tq_problems.append(f"_meta.total_questions 不一致(python={py_tq}, rust={ru_tq})")
    for side, dump, declared in (("python", py, py_tq), ("rust", rust, ru_tq)):
        if declared is None:
            continue
        actual = _count_questions(dump)
        if actual != declared:
            tq_problems.append(
                f"{side} 侧 _meta.total_questions={declared} 与实际题数 {actual} 不符"
            )

    out = dict(agg)
    out["pct"] = pct
    out["total_questions_problems"] = tq_problems
    out["total_questions"] = {"python": py_tq, "rust": ru_tq}
    return out


# ================ cards 模式(T7)================


def _norm_card(card: Any) -> Dict[str, Any]:
    """把一张卡片归一化成可比较的 dict。

    字段集与 `exam-cli dump-cards` 一一对应:id / title / body / tags / sourceNote。
    """
    raw: Dict[str, Any] = card if isinstance(card, dict) else {}

    def text(name: str) -> str:
        value = raw.get(name)
        return value if isinstance(value, str) else ""

    note = raw.get("sourceNote")
    tags = raw.get("tags")
    return {
        "id": text("id"),
        "title": text("title"),
        "body": text("body"),
        "tags": [str(t) for t in tags] if isinstance(tags, list) else [],
        "sourceNote": note if isinstance(note, str) else None,
    }


def _collect_cards(dump: Dict[str, Any]) -> Dict[str, Dict[str, List[Dict[str, Any]]]]:
    """{source: {bank: [归一化后的卡片]}}"""
    out: Dict[str, Dict[str, List[Dict[str, Any]]]] = {}
    for source, banks in dump.items():
        if source == "_meta" or not isinstance(banks, dict):
            continue
        src_out: Dict[str, List[Dict[str, Any]]] = {}
        for bank, val in banks.items():
            if not isinstance(val, dict):
                continue
            cards = val.get("cards")
            src_out[_bank_key(bank)] = [
                _norm_card(c) for c in (cards if isinstance(cards, list) else [])
            ]
        out[source] = src_out
    return out


def _count_cards(dump: Dict[str, Any]) -> int:
    """dump 里实际存在的卡片数(核对 `_meta.total_cards`)。"""
    n = 0
    for source, banks in dump.items():
        if source == "_meta" or not isinstance(banks, dict):
            continue
        for val in banks.values():
            if isinstance(val, dict) and isinstance(val.get("cards"), list):
                n += len(val["cards"])
    return n


def _meta_int(dump: Dict[str, Any], key: str) -> Optional[int]:
    meta = dump.get("_meta")
    if not isinstance(meta, dict):
        return None
    value = meta.get(key)
    return value if isinstance(value, int) else None


def compare_cards(py: Dict[str, Any], ru: Dict[str, Any]) -> Dict[str, Any]:
    """卡片级比较 → 统计 + 差异样本。

    卡片按 **id 配对**(卡片的身份就是它的 id),并单列结构性差异:
    单侧独有的 bank / `_meta.total_cards` 不一致 —— 这两个一旦漂移,
    哪怕卡片字段 100% 相同也判红(不然「整段卡片丢失」会被 0.00% 吞掉)。
    """
    py_c = _collect_cards(py)
    ru_c = _collect_cards(ru)

    total = 0
    mismatched = 0
    samples: List[str] = []
    structural: List[str] = []

    for source in sorted(set(py_c) | set(ru_c)):
        py_banks = py_c.get(source, {})
        ru_banks = ru_c.get(source, {})
        for bank in sorted(set(py_banks) | set(ru_banks)):
            py_cards = py_banks.get(bank)
            ru_cards = ru_banks.get(bank)
            if py_cards is None or ru_cards is None:
                missing_from = "python" if ru_cards is not None else "rust"
                side = py_cards if py_cards is not None else ru_cards or []
                total += len(side)
                mismatched += len(side)
                samples.append(
                    f"{source}/{bank}(缺于 {missing_from}): {len(side)} 张卡片单侧缺失"
                )
                continue
            py_by_id: Dict[str, List[Dict[str, Any]]] = {}
            ru_by_id: Dict[str, List[Dict[str, Any]]] = {}
            for c in py_cards:
                py_by_id.setdefault(c["id"], []).append(c)
            for c in ru_cards:
                ru_by_id.setdefault(c["id"], []).append(c)
            for cid in sorted(set(py_by_id) | set(ru_by_id)):
                pa = py_by_id.get(cid, [])
                rb = ru_by_id.get(cid, [])
                for k in range(max(len(pa), len(rb))):
                    a = pa[k] if k < len(pa) else None
                    b = rb[k] if k < len(rb) else None
                    total += 1
                    if a is None or b is None:
                        mismatched += 1
                        samples.append(f"{source}/{bank}(id={cid}): 卡片单侧缺失")
                        continue
                    diff = _diff_fields(a, b, CARD_FIELDS)
                    if diff:
                        mismatched += 1
                        samples.append(f"{source}/{bank}(id={cid}): 字段不同 → {diff}")

    py_tc = _meta_int(py, "total_cards")
    ru_tc = _meta_int(ru, "total_cards")
    if py_tc is None and ru_tc is not None:
        structural.append("python 侧缺 _meta.total_cards")
    elif ru_tc is None and py_tc is not None:
        structural.append("rust 侧缺 _meta.total_cards")
    elif py_tc is not None and ru_tc is not None and py_tc != ru_tc:
        structural.append(f"_meta.total_cards 不一致(python={py_tc}, rust={ru_tc})")
    for side, dump, declared in (("python", py, py_tc), ("rust", ru, ru_tc)):
        if declared is None:
            continue
        actual = _count_cards(dump)
        if actual != declared:
            structural.append(
                f"{side} 侧 _meta.total_cards={declared} 与实际卡数 {actual} 不符"
            )

    pct = (mismatched * 100.0 / total) if total else 0.0
    return {
        "total": total,
        "mismatched": mismatched,
        "pct": pct,
        "samples": samples[:SAMPLES_MAX],
        "structural": structural,
        "total_cards": {"python": py_tc, "rust": ru_tc},
    }


# ================ answers 模式(T8)================


def compare_answers(py: Dict[str, Any], ru: Dict[str, Any]) -> Dict[str, Any]:
    """合并答案级比较 → 统计 + 差异样本。

    python 侧是**从 `answers_*.json` 重新合并**出来的结果,rust 侧是
    **banks/ 里烘好的**(上游合并的产物)。两条独立推导路径对得上,
    才说明上游合并没跑偏;将来上游重跑一次合并,这里立刻能看出来。

    比较范围 = python 侧被合并覆盖过的题(`answerMerged` 标记)。
    没被 answers 文件覆盖的题不在范围内 —— 拿它们凑分母只会把
    「有意义的 193 道题」稀释成「1768 道题里的 0.06%」。
    """
    py_c = _collect(py)
    ru_c = _collect(ru)

    total = 0
    mismatched = 0
    samples: List[str] = []
    structural: List[str] = []

    for source in sorted(set(py_c) | set(ru_c)):
        py_banks = py_c.get(source, {})
        ru_banks = ru_c.get(source, {})
        for bank in sorted(set(py_banks) | set(ru_banks)):
            py_b = py_banks.get(bank)
            ru_b = ru_banks.get(bank)
            if py_b is None:
                continue
            merged = [q for q in py_b["questions"] if q.get("__answer_merged__")]
            if not merged:
                continue
            ru_by_id: Dict[str, List[Dict[str, Any]]] = {}
            for q in (ru_b["questions"] if ru_b else []):
                ru_by_id.setdefault(q["id"], []).append(q)
            for q in merged:
                total += 1
                cands = ru_by_id.get(q["id"]) or []
                if not cands:
                    mismatched += 1
                    samples.append(
                        f"{source}/{bank}(id={q['id']}): 合并后的答案在 rust 侧不存在"
                    )
                    continue
                diff = _diff_fields(q, cands[0], ANSWER_FIELDS)
                if diff:
                    mismatched += 1
                    samples.append(
                        f"{source}/{bank}(id={q['id']}): 合并答案不同 → {diff}"
                    )

    # python 侧自洽:声明的合并题数 == dump 里实际被合并的题数。
    py_am = _meta_int(py, "answers_merged")
    if py_am is None:
        structural.append(
            "python 侧缺 _meta.answers_merged —— dump 不是用 `--with-answers` 生成的"
        )
    else:
        actual = sum(
            1
            for banks in py_c.values()
            for bank in banks.values()
            for q in bank["questions"]
            if q.get("__answer_merged__")
        )
        if actual != py_am:
            structural.append(
                f"python 侧 _meta.answers_merged={py_am} 与实际被合并题数 {actual} 不符"
            )

    pct = (mismatched * 100.0 / total) if total else 0.0
    return {
        "total": total,
        "mismatched": mismatched,
        "pct": pct,
        "samples": samples[:SAMPLES_MAX],
        "structural": structural,
        "total_cards": {},
    }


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


def gate_passes(res: Dict[str, Any], threshold: float) -> bool:
    """门禁判定。

    分母为 0 一律判红(否则又是一道永远绿的空门禁);题目差异率超阈值 → 判红;
    题目顺序不一致 / bank meta 漂移 / total_questions 不一致 → 判红
    (这些是结构性差异,不适用「按题目数摊薄的百分比」阈值)。

    C-04:顺序维度**一个 bank 都没核对过** ⇒ 这个维度不可测 ⇒ 判红。
    「不可测」不等于「没问题」——把没量过的东西报成 0 就是说谎(H2)。
    """
    if res["total"] == 0:
        return False
    if res["pct"] > threshold:
        return False
    if res.get("order_mismatched", 0) > 0:
        return False
    if res.get("meta_mismatched", 0) > 0:
        return False
    if res.get("total_questions_problems"):
        return False
    if "order_checked" in res and res["order_checked"] == 0:
        return False
    if res.get("structural"):
        return False
    return True


def _run_cli(
    py_path: str, ru_path: str, threshold: str = "0", mode: str = "questions"
) -> subprocess.CompletedProcess:
    """真的跑一次命令行(同一个脚本、同一个入口)→ 拿真实退出码。"""
    return subprocess.run(
        [
            sys.executable,
            os.path.abspath(__file__),
            py_path,
            ru_path,
            "--mode",
            mode,
            "--threshold",
            threshold,
        ],
        capture_output=True,
        text=True,
    )


def self_test() -> int:
    """门禁自测:同一个比较 + 判定函数,必须能区分「一致」(绿)与「有差异」(红)。

    这是 H1(门禁自举)的落地:没验过能红的门禁,只是看起来在工作。
    红用例**真的 fork 一个进程跑 CLI** → 断言退出码 ≠ 0。
    """
    base_py = _make_synthetic()
    base_ru = _as_rust_shape(base_py)

    same = compare(base_py, base_ru)
    assert same["total"] == 100, same
    assert same["mismatched"] == 0, same
    assert same["pct"] == 0.0, same
    assert same["meta_mismatched"] == 0, same
    assert same["order_mismatched"] == 0, same
    assert not same["total_questions_problems"], same
    assert gate_passes(same, 1.0), "一致样本应判绿"
    print(f"[self-test] 一致样本: {same['mismatched']}/{same['total']} → 判绿 ✓")

    for fraction in (0.005, 0.02, 0.5):
        bad = compare(base_py, _mutate(base_py, fraction))
        assert bad["total"] == 100, bad
        assert bad["mismatched"] > 0, f"变异 {fraction} 却没检出差异: {bad}"
        print(
            f"[self-test] 变异 {fraction:.1%}: {bad['mismatched']}/{bad['total']} "
            f"= {bad['pct']:.2f}% → 检测到差异 ✓"
        )

    # 判定层:超过阈值必须判红(这是「能让它红」的核心断言)
    for fraction in (0.02, 0.5):
        bad = compare(base_py, _mutate(base_py, fraction))
        assert not gate_passes(bad, 1.0), f"变异 {fraction} 超过阈值却判绿: {bad}"
        print(f"[self-test] 变异 {fraction:.1%} → 判定为红 ✓")

    # 分母必须是题目数,不是「文件行数」—— 用一个空 dump 验证分母不会退化成 0
    empty = {"json_banks": {}, "_meta": {}}
    res = compare(base_py, empty)
    assert res["total"] == 100, f"单侧缺失时分母应为题目数: {res}"
    assert res["mismatched"] == 100, res
    assert res["pct"] == 100.0, res
    assert not gate_passes(res, 1.0), "单侧全缺必须判红"
    print(f"[self-test] 单侧全缺: {res['mismatched']}/{res['total']} = {res['pct']:.2f}% → 判红 ✓")

    # 两边都空 → 分母 0 → 判红(空门禁自暴)
    both_empty = compare(empty, empty)
    assert not gate_passes(both_empty, 1.0), "空 dump 必须判红"
    print("[self-test] 双侧皆空:分母 0 → 判红 ✓")

    # ---- T1:必须能红的变异用例(真的 fork 进程跑 CLI,断言退出码 ≠ 0) ----
    with tempfile.TemporaryDirectory(prefix="parity-selftest-") as tmp:
        # 一致样本走一遍真实 CLI → 必须 rc=0
        same_py = os.path.join(tmp, "same.py.json")
        same_ru = os.path.join(tmp, "same.ru.json")
        for path, dump in ((same_py, base_py), (same_ru, base_ru)):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(dump, f, ensure_ascii=False)
        proc = _run_cli(same_py, same_ru, "0")
        assert proc.returncode == 0, f"一致样本 CLI 必须 rc=0,实际 {proc.returncode}\n{proc.stdout}"
        print(f"[self-test] 一致样本 CLI: rc={proc.returncode} = 0 ✓")

        for name, mut_py, mut_ru in _red_cases(base_py, base_ru):
            py_path = os.path.join(tmp, name.replace(" ", "_") + ".py.json")
            ru_path = os.path.join(tmp, name.replace(" ", "_") + ".ru.json")
            for path, dump in ((py_path, mut_py), (ru_path, mut_ru)):
                with open(path, "w", encoding="utf-8") as f:
                    json.dump(dump, f, ensure_ascii=False)
            res = compare(mut_py, mut_ru)
            proc = _run_cli(py_path, ru_path, "0")
            assert proc.returncode != 0, (
                f"变异用例「{name}」没能让门禁变红(rc={proc.returncode})\n"
                f"{proc.stdout}\n{proc.stderr}"
            )
            why = []
            if res["mismatched"]:
                why.append(f"字段不一致 {res['mismatched']}/{res['total']}")
            if res["order_mismatched"]:
                why.append(f"顺序不一致 {res['order_mismatched']} 处")
            if res["meta_mismatched"]:
                why.append(f"meta 不一致 {res['meta_mismatched']} 个 bank")
            if res["total_questions_problems"]:
                why.append("total_questions 不一致")
            tail = (proc.stdout + proc.stderr).strip().splitlines()
            print(
                f"[self-test] 变异「{name}」: {' / '.join(why)} → "
                f"CLI rc={proc.returncode} ≠ 0 ✓  ({tail[-1] if tail else ''})"
            )

    # ---- C-04:配对降级时,顺序维度不许「装没看见」 ----
    with tempfile.TemporaryDirectory(prefix="parity-selftest-order-") as tmp:
        mixed_py = _make_mixed_pairing_dump()
        mixed_ru = _as_rust_shape(mixed_py)

        # 一致样本(两侧都有无 id 的题)→ 必须绿。
        same_py = os.path.join(tmp, "mixed_same.py.json")
        same_ru = os.path.join(tmp, "mixed_same.ru.json")
        for path, dump in ((same_py, mixed_py), (same_ru, mixed_ru)):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(dump, f, ensure_ascii=False)
        proc = _run_cli(same_py, same_ru, "0")
        assert proc.returncode == 0, (
            f"配对降级下的一致样本必须 rc=0,实际 {proc.returncode}\n"
            f"{proc.stdout}\n{proc.stderr}"
        )
        assert "配对降级" in proc.stdout, (
            f"降级必须在输出里说明:\n{proc.stdout}"
        )
        print("[self-test] 配对降级(mixed)的一致样本 CLI: rc=0 = 0 ✓")

        # Rust 侧把两道**有 id** 的题对调 → 旧门禁在这里是绿的
        # (顺序检查压根没跑,汇总行还打印「0 处不一致」)→ 新门禁必须红。
        swapped = copy.deepcopy(mixed_ru)
        qs = swapped["json_banks"]["mixed"]["questions"]
        qs[0], qs[2] = qs[2], qs[0]
        swap_py = os.path.join(tmp, "mixed_swap.py.json")
        swap_ru = os.path.join(tmp, "mixed_swap.ru.json")
        for path, dump in ((swap_py, mixed_py), (swap_ru, swapped)):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(dump, f, ensure_ascii=False)
        res = compare(mixed_py, swapped)
        assert res["mismatched"] == 0, (
            f"这个 fixture 的字段层应完全一致(靠顺序维度抓): {res}"
        )
        proc = _run_cli(swap_py, swap_ru, "0")
        assert proc.returncode != 0, (
            "配对降级下的「两题对调」必须让门禁变红 —— "
            f"顺序维度被静默跳过了(rc={proc.returncode})\n{proc.stdout}\n{proc.stderr}"
        )
        assert "顺序不一致" in (proc.stdout + proc.stderr), (
            f"红因应是顺序不一致:\n{proc.stdout}\n{proc.stderr}"
        )
        print(
            f"[self-test] 变异「配对降级(mixed)+两题对调」: 顺序不一致 "
            f"{res['order_mismatched']} 处 → CLI rc={proc.returncode} ≠ 0 ✓"
        )

        # 一个 bank 都没两侧都有 ⇒ 顺序维度**不可测** ⇒ 必须判红,
        # 而且汇总行不许打印「0 处不一致」,要说「未检查(配对降级)」。
        lonely_py = {
            "json_banks": {"only.json": {"meta": {}, "questions": [
                {"id": "Z", "question": "只有 python 侧有这道题"},
            ]}},
            "_meta": {"total_questions": 1, "schema": "v1"},
        }
        lonely_ru = {"json_banks": {}, "_meta": {"total_questions": 0, "schema": "v1"}}
        lonely_py_path = os.path.join(tmp, "lonely.py.json")
        lonely_ru_path = os.path.join(tmp, "lonely.ru.json")
        for path, dump in ((lonely_py_path, lonely_py), (lonely_ru_path, lonely_ru)):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(dump, f, ensure_ascii=False)
        proc = _run_cli(lonely_py_path, lonely_ru_path, "0")
        assert proc.returncode != 0, "顺序维度不可测时必须判红"
        assert "题目顺序: 未检查(配对降级)" in proc.stdout, (
            f"顺序维度没跑就不许打印「0 处不一致」:\n{proc.stdout}"
        )
        print("[self-test] 顺序维度不可测: 汇总行打印「未检查(配对降级)」→ 判红 ✓")

    # ---- T7:cards 模式必须能红 ----
    with tempfile.TemporaryDirectory(prefix="parity-selftest-cards-") as tmp:
        cards_same = _make_synthetic_cards()
        cases_cards = [
            ("cards 一致样本", cards_same, copy.deepcopy(cards_same), False),
            ("cards 改坏一张卡片的 title", cards_same, _mutate_cards(cards_same), True),
        ]
        for name, py_dump, ru_dump, must_red in cases_cards:
            py_path = os.path.join(tmp, name.replace(" ", "_") + ".py.json")
            ru_path = os.path.join(tmp, name.replace(" ", "_") + ".ru.json")
            for path, dump in ((py_path, py_dump), (ru_path, ru_dump)):
                with open(path, "w", encoding="utf-8") as f:
                    json.dump(dump, f, ensure_ascii=False)
            proc = _run_cli(py_path, ru_path, "0", mode="cards")
            if must_red:
                assert proc.returncode != 0, (
                    f"变异用例「{name}」没能让门禁变红(rc={proc.returncode})\n"
                    f"{proc.stdout}\n{proc.stderr}"
                )
            else:
                assert proc.returncode == 0, (
                    f"{name} 必须 rc=0,实际 {proc.returncode}\n{proc.stdout}\n{proc.stderr}"
                )
            tail = (proc.stdout + proc.stderr).strip().splitlines()
            print(
                f"[self-test] {name}: CLI rc={proc.returncode} "
                f"{'≠ 0 ✓' if must_red else '= 0 ✓'}  ({tail[-1] if tail else ''})"
            )

    # ---- T8:answers 模式必须能红 ----
    with tempfile.TemporaryDirectory(prefix="parity-selftest-answers-") as tmp:
        ans_py, ans_ru = _make_synthetic_answers()
        cases_answers = [
            ("answers 一致样本", ans_py, copy.deepcopy(ans_ru), False),
            ("answers 改坏一道题的合并答案", ans_py, _mutate_answers(ans_ru), True),
        ]
        for name, py_dump, ru_dump, must_red in cases_answers:
            py_path = os.path.join(tmp, name.replace(" ", "_") + ".py.json")
            ru_path = os.path.join(tmp, name.replace(" ", "_") + ".ru.json")
            for path, dump in ((py_path, py_dump), (ru_path, ru_dump)):
                with open(path, "w", encoding="utf-8") as f:
                    json.dump(dump, f, ensure_ascii=False)
            proc = _run_cli(py_path, ru_path, "0", mode="answers")
            if must_red:
                assert proc.returncode != 0, (
                    f"变异用例「{name}」没能让门禁变红(rc={proc.returncode})\n"
                    f"{proc.stdout}\n{proc.stderr}"
                )
            else:
                assert proc.returncode == 0, (
                    f"{name} 必须 rc=0,实际 {proc.returncode}\n{proc.stdout}\n{proc.stderr}"
                )
            tail = (proc.stdout + proc.stderr).strip().splitlines()
            print(
                f"[self-test] {name}: CLI rc={proc.returncode} "
                f"{'≠ 0 ✓' if must_red else '= 0 ✓'}  ({tail[-1] if tail else ''})"
            )

    print("[self-test] OK — 门禁能区分一致(绿) / 有差异(红)")
    return 0


def _print_order_line(res: Dict[str, Any]) -> None:
    """打印「题目顺序」这一行。

    C-04:这一行以前**无条件**打印「N 处不一致」,而 N=0 有时真实含义是
    「压根没检查」(配对降级时顺序检查整个不跑)。
    现在:
      - 核对过 → 打印真实计数(降级核对的 bank 数也一并说明);
      - 一个 bank 都没核对过 → 打印「未检查(配对降级)」——
        **不能把「没检查」读成「检查过且没问题」**。
    """
    checked = res.get("order_checked", 0)
    if checked == 0:
        print("  题目顺序: 未检查(配对降级)")
        return
    degraded = res.get("order_degraded", 0)
    line = f"  题目顺序: {res['order_mismatched']} 处不一致"
    if degraded:
        line += f"(其中 {degraded} 个 bank 按降级口径核对)"
    print(line)


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(description="dump parity 门禁(题目 / 卡片 / 合并答案)")
    ap.add_argument("py_dump", nargs="?", help="Python 侧 dump JSON")
    ap.add_argument("rust_dump", nargs="?", help="Rust 侧 dump JSON")
    ap.add_argument(
        "--mode",
        choices=("questions", "cards", "answers"),
        default="questions",
        help="比较哪个维度:questions=题目 / cards=卡片(T7) / answers=合并后的答案(T8)",
    )
    ap.add_argument(
        "--threshold", type=float, default=0.0,
        help="允许的题目差异率 %% (默认 0 = 精确一致;两侧读同一份语料,parity 就该是精确的)",
    )
    ap.add_argument("--self-test", action="store_true", help="门禁自测(证明能变红)")
    args = ap.parse_args(argv)

    if args.self_test:
        return self_test()

    if not args.py_dump or not args.rust_dump:
        ap.error("需要 <py_dump.json> <rust_dump.json>(或使用 --self-test)")

    try:
        with open(args.py_dump, encoding="utf-8") as f:
            py = json.load(f)
        with open(args.rust_dump, encoding="utf-8") as f:
            rust = json.load(f)
    except OSError as e:
        print(f"读取 dump 失败: {e}", file=sys.stderr)
        return 2
    except json.JSONDecodeError as e:
        print(f"dump 不是合法 JSON: {e}", file=sys.stderr)
        return 2

    reasons: List[str] = []

    if args.mode == "questions":
        res = compare(py, rust)
        tq = res["total_questions"]
        print(
            f"题目级 parity: {res['mismatched']} / {res['total']} 题不一致 "
            f"({res['pct']:.2f}%,阈值 {args.threshold:.2f}%)"
        )
        print(
            f"  分母 = 参与比较的题目对数(python {_count_questions(py)} 题 / "
            f"rust {_count_questions(rust)} 题)"
        )
        print(
            f"  bank meta: {res['meta_mismatched']} / {res['meta_total']} 个 bank 不一致"
            f"(比对字段 {'/'.join(BANK_META_FIELDS)})"
        )
        _print_order_line(res)
        tq_problems = res["total_questions_problems"]
        if tq_problems:
            print(f"  _meta.total_questions: ❌ {'; '.join(tq_problems)}")
        else:
            print(f"  _meta.total_questions: python={tq['python']}, rust={tq['rust']} ✓")
        for note in res["notes"]:
            print(f"  ! 配对降级: {note}")
        if res["banks_only_one_side"]:
            print(
                f"  ! 单侧独有 bank {len(res['banks_only_one_side'])} 个"
                f"(不计入题目级分母,cards 覆盖见 T7):"
            )
            for note in res["banks_only_one_side"]:
                print(f"    - {note}")
        for key in ("samples", "order_samples", "meta_samples"):
            for s in res[key]:
                print(f"  - {s}")

        if res["total"] == 0:
            reasons.append("分母为 0 —— 没有可比较的题目,门禁无法判定")
        if res["pct"] > args.threshold:
            reasons.append(f"题目差异率 {res['pct']:.2f}% > 阈值 {args.threshold:.2f}%")
        if res["order_mismatched"] > 0:
            reasons.append(f"{res['order_mismatched']} 处题目顺序不一致")
        if res["meta_mismatched"] > 0:
            reasons.append(f"{res['meta_mismatched']} 个 bank 的 meta 不一致")
        if tq_problems:
            reasons.extend(tq_problems)
        if res["order_checked"] == 0:
            reasons.append(
                "顺序维度未检查(配对降级)—— 不能把「没检查」读成「检查过且没问题」"
            )

    elif args.mode == "cards":
        res = compare_cards(py, rust)
        print(
            f"卡片级 parity: {res['mismatched']} / {res['total']} 张卡片不一致 "
            f"({res['pct']:.2f}%,阈值 {args.threshold:.2f}%)"
        )
        print(
            f"  分母 = 参与比较的卡片数(python {_count_cards(py)} 张 / "
            f"rust {_count_cards(rust)} 张)"
        )
        tc = res["total_cards"]
        if res["structural"]:
            print(f"  _meta.total_cards: ❌ {'; '.join(res['structural'])}")
        else:
            print(f"  _meta.total_cards: python={tc['python']}, rust={tc['rust']} ✓")
        for s in res["samples"]:
            print(f"  - {s}")
        if res["total"] == 0:
            reasons.append("分母为 0 —— 没有可比较的卡片,门禁无法判定")
        if res["pct"] > args.threshold:
            reasons.append(f"卡片差异率 {res['pct']:.2f}% > 阈值 {args.threshold:.2f}%")
        reasons.extend(res["structural"])

    else:  # answers
        res = compare_answers(py, rust)
        print(
            f"合并答案 parity: {res['mismatched']} / {res['total']} 题答案不一致 "
            f"({res['pct']:.2f}%,阈值 {args.threshold:.2f}%)"
        )
        print(
            "  分母 = 被 answers_*.json 的合并覆盖过的题数"
            "(python 侧重新合并 vs rust 侧 banks/ 里烘好的答案)"
        )
        if res["structural"]:
            print(f"  ! {'; '.join(res['structural'])}")
        for s in res["samples"]:
            print(f"  - {s}")
        if res["total"] == 0:
            reasons.append(
                "分母为 0 —— 没有被合并覆盖的题,门禁无法判定"
                "(python 侧 dump 是不是没用 `--with-answers` 生成的?)"
            )
        if res["pct"] > args.threshold:
            reasons.append(f"合并答案差异率 {res['pct']:.2f}% > 阈值 {args.threshold:.2f}%")
        reasons.extend(res["structural"])

    if reasons:
        print("❌ parity FAIL:" + "; ".join(reasons), file=sys.stderr)
        return 1
    print("✅ parity OK")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
