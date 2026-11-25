#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parity_compare.py — parity 门禁的**比较核心**。

三种比较模式共用一套「按 id 配对 + 逐字段比对 + 顺序单独核对」的口径:

* `compare()`        —— 题目级(questions);
* `compare_cards()`  —— 卡片级(cards,T7);
* `compare_answers()`—— 合并答案级(answers,T8)。

**判红规则不在这里** —— 判红只有一份,在 `parity_gate.py` 里(R-055)。
本模块只负责「量出差异」(统计 + 样本),不负责「判红」。

拆分自 `parity_check.py`(U3a / R-058,2026-11-25)—— **纯搬移**,行为逐字节不变。
"""
from __future__ import annotations

import os
import sys
from typing import Any, Dict, List, Optional, Tuple
# 同目录模块(`parity_norm` 等)要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from parity_norm import (  # noqa: E402
    ABSENT,
    ANSWER_FIELDS,
    BANK_META_FIELDS,
    CARD_FIELDS,
    META_SAMPLES_MAX,
    ORDER_SAMPLES_MAX,
    QUESTION_FIELDS,
    SAMPLES_MAX,
    _PAIR_MODE_NOTE,
    _collect,
    _collect_cards,
    _meta_int,
    _norm_bank_meta,
)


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
    }
