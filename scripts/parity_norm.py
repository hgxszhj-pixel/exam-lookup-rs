#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parity_norm.py — parity 门禁的**常量 + 归一化**层。

两侧(Rust `exam-cli dump` / Python `dump_banks.py dump`)读的是同一份语料,
但导出的 JSON 形状有细微差别(字段缺失 vs 字段为空、类型别名、meta 冗余 key)。
本模块把两边**各自归一化成同一种可比较的 dict**,并给出「参与比较的字段集」。

拆分自 `parity_check.py`(U3a / R-058,2026-11-25)—— **纯搬移**,行为逐字节不变。
"""
from __future__ import annotations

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


def _meta_int(dump: Dict[str, Any], key: str) -> Optional[int]:
    meta = dump.get("_meta")
    if not isinstance(meta, dict):
        return None
    value = meta.get(key)
    return value if isinstance(value, int) else None
