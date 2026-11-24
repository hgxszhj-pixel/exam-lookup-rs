#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parity_gate.py — parity 门禁**唯一的判红规则**(R-050)。

改这个模块之前先读这段:

* 判红条件**只有这一份实现**。CLI 主路径(`parity_check.main`)与 `--self-test`
  自测路径都调用 `gate_reasons()` —— 旧实现有两份(`gate_passes()` 与 `main()`
  里三个 mode 分支各自重写的判定),今天逐条等价,但会漂移
  (见 2026-11-20 审计 §5.2b 第 20 条)。
* 条件对三个 mode(questions / cards / answers)**完全相同**,只有判红**文案**不同
  —— 文案按 mode 从 `MODE_RULES` 取。
* 「没量过」不等于「没问题」:顺序维度一个 bank 都没核对过 ⇒ 判红(H2)。
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Dict, List


@dataclass(frozen=True)
class ModeRule:
    """一个比较模式的判红文案。

    判红**条件**对所有 mode 相同(见 `gate_reasons`),只有措辞不同:
    「题目差异率」/「卡片差异率」/「合并答案差异率」,以及分母为 0 时的说明。
    """

    zero_denominator: str
    pct_exceeded: str


MODE_RULES: Dict[str, ModeRule] = {
    "questions": ModeRule(
        zero_denominator="分母为 0 —— 没有可比较的题目,门禁无法判定",
        pct_exceeded="题目差异率 {pct:.2f}% > 阈值 {threshold:.2f}%",
    ),
    "cards": ModeRule(
        zero_denominator="分母为 0 —— 没有可比较的卡片,门禁无法判定",
        pct_exceeded="卡片差异率 {pct:.2f}% > 阈值 {threshold:.2f}%",
    ),
    "answers": ModeRule(
        zero_denominator=(
            "分母为 0 —— 没有被合并覆盖的题,门禁无法判定"
            "(python 侧 dump 是不是没用 `--with-answers` 生成的?)"
        ),
        pct_exceeded="合并答案差异率 {pct:.2f}% > 阈值 {threshold:.2f}%",
    ),
}


def gate_reasons(res: Dict[str, Any], threshold: float, mode: str = "questions") -> List[str]:
    """判红规则 —— **唯一实现**。返回判红理由列表;空列表 = 绿。

    条件(任一成立即判红):
      1. 分母为 0 —— 没有可比较的对象,门禁无法判定(空门禁自暴);
      2. 差异率超阈值;
      3. 题目顺序不一致(只有 questions mode 才有这个维度);
      4. bank meta 漂移(只有 questions mode 才有这个维度);
      5. `_meta.total_questions` 不一致 / 与实际题数不符(只有 questions mode);
      6. 顺序维度一个 bank 都没核对过 ⇒ **不可测** ⇒ 判红
         (C-04;「没量过」不等于「没问题」);
      7. 结构性差异(`structural`:cards / answers mode 的 `_meta.total_cards` 等)。

    第 3/4/5 条用 `.get()` 读 —— cards / answers 的结果 dict 里没有这些键,
    取不到就是「该维度不存在」⇒ 不判红(与旧实现逐条等价)。
    第 6 条必须显式判断键是否存在:cards / answers 的结果 dict 里**没有**
    `order_checked` 这个键,`res.get("order_checked", 0) == 0` 会恒真 ⇒
    把 cards / answers 全部误判成红。
    """
    rule = MODE_RULES[mode]
    reasons: List[str] = []

    if res["total"] == 0:
        reasons.append(rule.zero_denominator)
    if res["pct"] > threshold:
        reasons.append(rule.pct_exceeded.format(pct=res["pct"], threshold=threshold))
    if res.get("order_mismatched", 0) > 0:
        reasons.append(f"{res['order_mismatched']} 处题目顺序不一致")
    if res.get("meta_mismatched", 0) > 0:
        reasons.append(f"{res['meta_mismatched']} 个 bank 的 meta 不一致")
    reasons.extend(res.get("total_questions_problems", []))
    if "order_checked" in res and res["order_checked"] == 0:
        reasons.append(
            "顺序维度未检查(配对降级)—— 不能把「没检查」读成「检查过且没问题」"
        )
    reasons.extend(res.get("structural", []))
    return reasons


def gate_passes(res: Dict[str, Any], threshold: float, mode: str = "questions") -> bool:
    """门禁是否放行 —— `gate_reasons()` 的布尔外壳。

    自测路径用这个;CLI 主路径直接用 `gate_reasons()`(要拿到理由文案)。
    两者走的是**同一份**规则。
    """
    return not gate_reasons(res, threshold, mode)
