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

模块划分(U3a / R-058,2026-11-25 拆分 —— **纯搬移**,行为逐字节不变):
    - `parity_gate.py`    : 判红规则的**唯一实现**(R-055)—— 本次没动。
    - `parity_norm.py`    : 常量 + 归一化(两侧 dump → 可比较的 dict)。
    - `parity_compare.py` : 比较核心(questions / cards / answers 三种模式)。
    - `parity_fixtures.py`: 自测用的合成样本与「必须变红」的用例。
    - `parity_check.py`   : **本文件** = CLI 入口 + 门禁自测(`--self-test`)。
      自测留在本文件是有原因的:`_run_cli` 用 `__file__` 重新 fork 本脚本拿真实
      退出码,`__file__` 变了就会去跑别的脚本。
"""
from __future__ import annotations

import argparse
import copy
import json
import os
import subprocess
import sys
import tempfile
from typing import Any, Dict, List

# 同目录模块(`parity_gate` 等)要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from parity_compare import (  # noqa: E402
    _count_cards,
    _count_questions,
    compare,
    compare_answers,
    compare_cards,
)
from parity_fixtures import (  # noqa: E402
    _as_rust_shape,
    _make_mixed_pairing_dump,
    _make_synthetic,
    _make_synthetic_answers,
    _make_synthetic_cards,
    _mutate,
    _mutate_answers,
    _mutate_cards,
    _red_cases,
)
from parity_gate import gate_passes as _gate_passes_impl  # noqa: E402
from parity_gate import gate_reasons as _gate_reasons  # noqa: E402
from parity_norm import BANK_META_FIELDS  # noqa: E402


def gate_passes(res: Dict[str, Any], threshold: float) -> bool:
    """门禁判定(自测路径用)。

    **判定逻辑只有一份** —— 在 `parity_gate.gate_reasons()` 里
    (2026-11-20 审计 §5.2b 第 20 条:以前这里和 `main()` 里三个 mode 分支
    各写一份判定,今天等价但会漂移)。本函数只是它的布尔外壳。
    """
    return _gate_passes_impl(res, threshold, "questions")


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

        # 判红判定**只有一份**(见 `parity_gate.gate_reasons`)。
        reasons.extend(_gate_reasons(res, args.threshold, "questions"))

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
        # 判红判定**只有一份**(见 `parity_gate.gate_reasons`)。
        reasons.extend(_gate_reasons(res, args.threshold, "cards"))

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
        # 判红判定**只有一份**(见 `parity_gate.gate_reasons`)。
        reasons.extend(_gate_reasons(res, args.threshold, "answers"))

    if reasons:
        print("❌ parity FAIL:" + "; ".join(reasons), file=sys.stderr)
        return 1
    print("✅ parity OK")
    return 0
if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
