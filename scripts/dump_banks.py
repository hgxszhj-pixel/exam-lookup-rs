#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""dump_banks.py — 给 dump_parity.sh 用的 Python 基线。

读取 banks/*.json + 跳过 answers_*.json / selftest / *.json.bak,
输出与 Rust `exam-cli dump` 同结构的 JSON,方便 diff。

`--with-answers`(T8)
--------------------
默认 dump 出来的答案是 **banks/ 里烘好的**那份 —— 那是上游合并的**产物**。
加 `--with-answers` 后,本脚本会**从 `answers_*.json` 重新合并一遍**:
`answers_<key>.json` ↔ `banks/docs-<key>.json`(上游 `ingest_answers.py` 的配对),
按题号取判定、重算 `answerKeys` / `answerText`,并给被合并的题打上
`answerMerged` 标记。

于是「上游重跑一次合并」这件事就有了差分覆盖:
python 侧 = 重新合并的产物,rust 侧 = banks/ 里烘好的产物,
两条独立推导路径对不上 ⇒ 门禁判红(而不是悄悄分叉)。
"""
from __future__ import annotations
import argparse, json, re, sys, pathlib, datetime

_PUNC = re.compile(
    r"[\s，。、；：！？（）《》【】<>,.;:!?()\[\]\"'’‘“”\-—_/\\|]+"
)
def norm(s: str) -> str:
    return _PUNC.sub("", s or "")

def stem_of(s: str) -> str:
    """对齐 Python `solve.py::stem_of`(Rust `parse::stem_of` 对齐的也是它)。

    原实现是另写的一套(剥前导 A-F / 剥前导括号数字 / 剥前导题号),
    与 solve.py 无关 —— parity 比的是同一套契约,两边必须用同一个定义。
    """
    t = re.split(r"[（(]\s*[)）]\s*", s or "")[0]
    if norm(t) == norm(s):
        t = re.split(r"\s*A[.、．]\s*", s or "")[0]
    return t.strip()

def as_list(v):
    """标量 → 单元素列表。

    与 Python 端 kb_db.py:628 的契约一致:
        at = q.get("answerText")
        items = at if isinstance(at, list) else ([at] if at else [])
    真实数据里 answerText 确实存在标量形态(如 "30分钟"),不做这层归一化
    会被 join 成 "3、0、分、钟" —— parity 假差异。
    """
    if v is None or v == "":
        return []
    return list(v) if isinstance(v, list) else [v]

def load_answers(answers_root: pathlib.Path):
    """读 `answers_*.json` → ({bank 文件名: {题号: 判定}}, [说明]).

    上游 `ingest_answers.py` 的配对关系:`answers_<key>.json` → `banks/docs-<key>.json`。
    """
    per_bank = {}
    notes = []
    if not answers_root.is_dir():
        return per_bank, notes
    for path in sorted(answers_root.glob("answers_*.json")):
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            # 与题库文件同款规矩:解析失败**不许静默跳过**(C-01)。
            notes.append("解析失败 %s: %s: %s" % (path.name, type(exc).__name__, exc))
            continue
        if isinstance(data, dict):
            for key, lst in data.items():
                if not isinstance(lst, list):
                    continue
                amap = {}
                for item in lst:
                    if isinstance(item, dict) and item.get("id"):
                        amap[item["id"]] = item
                per_bank["docs-%s.json" % key] = (path.name, amap)
        elif isinstance(data, list):
            amap = {}
            for item in data:
                if isinstance(item, dict) and item.get("id"):
                    amap[item["id"]] = item
            per_bank[path.name] = (path.name, amap)
    return per_bank, notes

def merge_answer(question, verdict):
    """把一条判定合进题目 → (answerKeys, answerText)。

    复刻上游 `ingest_answers.py` 的判定闸门:
      G2 answerKeys 非空;G3 每个 key 必须真实存在于该题 options。
    过不了闸门 ⇒ 合并结果为空(判红:上游判它无效,而 banks/ 里还留着旧答案)。
    """
    keys = sorted({str(k).upper() for k in (verdict.get("answerKeys") or [])})
    if not keys:
        return [], []
    options = {}
    for o in question.get("options") or []:
        if isinstance(o, dict) and isinstance(o.get("key"), str):
            options[o["key"].upper()] = o.get("text") or ""
    if any(k not in options for k in keys):
        return [], []
    return keys, [options[k] for k in keys]

def main() -> int:
    ap = argparse.ArgumentParser(description="Python 侧题库 dump(parity 基线)")
    ap.add_argument("banks_root", help="banks/ 目录")
    ap.add_argument("out", help="输出 JSON 路径")
    ap.add_argument(
        "--with-answers", action="store_true",
        help="从 answers_*.json 重新合并答案(T8:上游合并的差分覆盖)",
    )
    ap.add_argument(
        "--answers-root", default=None,
        help="answers_*.json 所在目录(默认 = banks_root 的上一级)",
    )
    args = ap.parse_args()

    root = pathlib.Path(args.banks_root)
    out = pathlib.Path(args.out)

    answer_map = {}
    answer_notes = []
    if args.with_answers:
        answers_root = (
            pathlib.Path(args.answers_root)
            if args.answers_root
            else root.parent
        )
        answer_map, answer_notes = load_answers(answers_root)

    out_obj = {}
    total = 0
    merged_total = 0
    parse_failures = []
    for path in sorted(root.glob("*.json")):
        name = path.name
        if name.startswith("answers_"):
            continue
        if name.endswith(".bak"):
            continue
        if "selftest" in name:
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            # C-01(2026-11-20):解析失败**不许静默跳过**。
            #
            # 旧实现在这里是 `continue`,而 Rust 侧对同一个坏文件也是「跳过并留痕」
            # —— 两侧共享同一套「坏文件就跳过」的语义 ⇒ **语料级的回归被两侧同步吞掉**。
            # 实测:把一个 bank 文件截断(1768 → 1718 题),parity 门禁照样输出
            # 「✅ parity OK」/ rc=0 —— 而门禁的唯一价值恰恰是
            # 「Rust 侧没有比 Python 侧少东西」。
            #
            # 所以这里必须**非零退出**:坏语料直接判红,而不是两侧一致地少一块。
            parse_failures.append((name, f"{type(exc).__name__}: {exc}"))
            continue
        meta = data.get("meta") or {}
        answer_src, verdicts = answer_map.get(name, (None, {}))
        questions = []
        for q in data.get("questions", []):
            stem = q.get("question", "")
            item = {
                "id": q.get("id") or f"{path.stem}-{len(questions)}",
                "number": q.get("number"),
                "year": q.get("year"),
                "type": q.get("type"),
                "typeLabel": q.get("typeLabel"),
                "question": stem,
                "nq": norm(stem),
                "nqstem": norm(stem_of(stem)),
                "options": q.get("options") or [],
                "answerKeys": as_list(q.get("answerKeys")),
                "answerText": "、".join(str(x) for x in as_list(q.get("answerText"))),
                "analysis": q.get("analysis"),
                "topic": q.get("topic"),
                "srcBank": q.get("srcBank"),
            }
            verdict = verdicts.get(item["id"]) if verdicts else None
            if verdict is not None:
                keys, texts = merge_answer(q, verdict)
                item["answerKeys"] = keys
                item["answerText"] = "、".join(texts)
                item["answerMerged"] = True
                item["answerSource"] = answer_src
                merged_total += 1
            questions.append(item)
        out_obj.setdefault("json_banks", {})[path.name] = {
            "meta": meta,
            "questions": questions,
        }
        total += len(questions)

    out_obj["_meta"] = {
        "total_questions": total,
        "schema": "v1",
        "generated": datetime.datetime.now().isoformat(timespec="seconds"),
    }
    if args.with_answers:
        out_obj["_meta"]["answers_merged"] = merged_total
    if parse_failures:
        # 先报清楚,再失败 —— 不落盘半份 dump(免得被下一次运行当成上次的残留)。
        print(
            f"dump_banks: {len(parse_failures)} 个题库文件解析失败 —— 语料不完整,门禁必须判红:",
            file=sys.stderr,
        )
        for name, why in parse_failures:
            print(f"  ! 解析失败 {name}: {why}", file=sys.stderr)
        return 1
    if answer_notes:
        print("dump_banks: 答案文件解析失败 —— 语料不完整,门禁必须判红:", file=sys.stderr)
        for note in answer_notes:
            print(f"  ! {note}", file=sys.stderr)
        return 1
    out.write_text(json.dumps(out_obj, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"dump_banks: wrote {total} questions to {out}", file=sys.stderr)
    if args.with_answers:
        print(f"dump_banks: merged answers for {merged_total} questions", file=sys.stderr)
    return 0

if __name__ == "__main__":
    sys.exit(main())
