#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""检索召回差分(Rust `exam-cli search` vs Python `solve.py::lookup`)。

### 这份脚本存在的理由

R-009 记的是「已知偏差,无基线」——Rust 侧用 FTS5 bm25 + LIKE 兜底,
Python 侧用「精确 → 3-gram 粗筛 → SequenceMatcher 精算」,两边排序必然不同。
但「必然不同」不是测量。本脚本把这句话变成**数字**:同一批真实查询,
两边各跑一遍,逐条比对,差异**分类 + 逐条列出 + 给出解释**。

### 三条容易量错、这里刻意处理掉的坑

1. **两侧的 id 命名空间不一样,不能直接比 id**
   - Python `solve.py::build`:`src` 写的是**文件名带后缀**(`dtzx-safety.json`),
     id 缺失时合成 `"{fn}-{number}"`。
   - Rust `JsonBanksSource`:`src` 写的是**去后缀的 bank_id**(`dtzx-safety`),
     id 缺失时合成 `"{bank_id}-{idx}"`。
   → 本脚本一律用 `(src 去后缀, norm(题干))` 作跨侧主键。

2. **两侧的语料集合不一样,不隔离就会把「语料差」量成「检索差」**
   - Python `build()` **跳过** `meta.generated / mergeOf / derived` 的 bank
     (源码注释:生成题的答案是挖空值,混进查题结果会跟真题抢命中),
     并且额外并入 `learned.jsonl`。
   - Rust `JsonBanksSource` **不跳过**这些 bank,也不读 `learned.jsonl`。
   → 本脚本默认跑**两轮**:
     - `mirror` 轮:Rust 索引只用 Python 真正索引到的那些 bank(软链接搭出来的镜像根),
       两边语料只剩 `learned.jsonl` 的 2 行差 → 这一轮量到的是**纯检索算法差**。
     - `full` 轮:Rust 索引直接建在真实 data_root 上 → 这一轮量到的是
       **端到端差**(语料差 + 检索差)。

3. **Python 侧没有 top-N,它只返回一条**
   `solve.py::lookup(question, floor=0.72, keep=60)` 返回 `(row, score)`:
   `row` 是最佳命中(没有就是 `None`),`score` 是 SequenceMatcher 比值,
   低于 `floor=0.72` 就算「没命中」。
   → 所以本脚本比的是「Python 的那条是不是落在 Rust 的 top-N 里、在第几位」,
     而不是「两个 top-N 列表逐位相等」。

### 缺陷判定:必须是**可证**的,不是「看着不对」

一条查询算缺陷,必须同时成立:
  (a) Rust 侧 **零命中**;
  (b) Rust 自己的 LIKE 兜底路径(`nq LIKE '%norm(query)%'`)在它自己的索引里
      **能匹配到 Python 命中的那道题** —— 直接对 Rust 索引库跑同一条 SQL 验证;
  (c) Python 侧 `lookup` 命中了该题(score ≥ 0.72)。

因为 Rust `search` 的顺序是 `stem_exact → FTS → LIKE`,FTS 零命中时**必然**走到 LIKE;
(b) 成立而 (a) 成立 ⇒ Rust 的 LIKE 兜底没生效 ⇒ 这是真缺陷,不是「两边算法不同」。
(b) 不成立 ⇒ 那是 Python 的模糊匹配优势(R-009 已接受的偏差),不是缺陷。

### 用法

    recall_diff.py --data-root <DIR> --rust-cli <PATH> [--out-dir DIR]
                    [--queries-per-family N] [--seed N] [--limit N]
                    [--runs mirror,full] [--full-records]

退出码:
    0 = 跑完了,且**没有**「语料里有、Rust 却零命中」的缺陷
    1 = 跑完了,但**有**上述缺陷(差分脚本本身当门禁用)
    2 = 用法 / IO 错误
"""
from __future__ import annotations

import argparse
import collections
import datetime as _dt
import importlib.util
import json
import os
import random
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

#: Python `solve.py::lookup` 的默认参数(源码: `def lookup(question, floor=0.72, keep=60)`)。
PY_FLOOR = 0.72
PY_KEEP = 60

#: Rust `search.rs` 的 score 哨兵值 —— 用来反推命中走的是哪条路径。
#: `try_stem_exact` 写死 `score = 1.0`;`LIKE_FALLBACK_SCORE = -1000.0`;FTS 是 bm25 负值。
RUST_STEM_EXACT_SCORE = 1.0
RUST_LIKE_SCORE = -1000.0

#: 查询族 —— 全部**从语料派生**,不手工挑选。
#: (族名, 默认每族取几条, 注释, 是否 R-033 混排族);
#: `--queries-per-family` 会覆盖每族的默认条数。
#:
#: **族名单只在这里写一次** —— `derive_queries` 按这张表逐族遍历去派生查询,
#: 混排族名单也从这张表派生(`MIXED_FAMILIES`)。往表里加一族却忘了在
#: `derive_queries` 里实现 ⇒ 那里会**显式报错**,而不是静默报「0 条」。
FAMILIES: List[Tuple[str, int, str, bool]] = [
    ("full_stem", 120, "完整题干 —— 用户原样粘进来的形态", False),
    ("prefix", 120, "题干前 6..20 字 —— 用户只打了一半", False),
    ("tail", 120, "题干末 6..20 字 —— 用户只记得结尾", False),
    ("keyword", 120, "题干里最长的连续中文词 —— 关键词检索", False),
    ("answer_fragment", 120, "答案解析片段 —— 拿答案反查题干", False),
    ("typo", 120, "题干里替换掉一个字 —— 模拟用户打错字", False),
    ("mixed_window", 120, "跨 CJK/ASCII 边界的 12 字窗口 —— R-033 的触发形态", True),
    ("mixed_token", 120, "索引侧被粘成单个 token 的 CJK+ASCII 片段 —— R-033 的最小触发单元", True),
]

#: R-033 混排族名单 —— **从 `FAMILIES` 派生**,不另写一份。
MIXED_FAMILIES: Tuple[str, ...] = tuple(f for f, _n, _d, mixed in FAMILIES if mixed)

#: 差异分类的先后顺序(报告里按这个顺序列)。
CATEGORIES = [
    "same_top1",
    "py_in_topn",
    "disjoint",
    "rust_only",
    "py_only",
    "both_empty",
]

CATEGORY_LABEL = {
    "same_top1": "两侧一致(都是第一名)",
    "py_in_topn": "Python 命中在 Rust top-N 里,但不是第一名",
    "disjoint": "Python 命中,Rust top-N 里没有",
    "rust_only": "Python 没命中(低于 floor),Rust 有命中",
    "py_only": "Python 命中,Rust 零命中",
    "both_empty": "两侧都没命中",
}


def src_stem(src: Optional[str]) -> str:
    """bank 名归一:Python 的 `foo.json` 与 Rust 的 `foo` 归一到同一个 key。"""
    if not src:
        return ""
    return src[:-5] if src.endswith(".json") else src


def is_cjk(ch: str) -> bool:
    """与 Rust `parse.rs::is_cjk` 同一套范围(CJK Unified / Ext A / Compat)。"""
    o = ord(ch)
    return 0x4E00 <= o <= 0x9FFF or 0x3400 <= o <= 0x4DBF or 0xF900 <= o <= 0xFAFF


def is_ascii_alnum(ch: str) -> bool:
    return ch.isascii() and ch.isalnum()


def has_cjk_ascii_boundary(text: str) -> bool:
    """文本里有没有「CJK 字符与 ASCII 字母数字**紧邻**」的位置。

    这正是 R-033 §2 的触发形态:索引侧 `cjk_expand` 只在 CJK↔CJK 之间插空格,
    「文abc」被 unicode61 粘成**一个** token;查询侧 `build_fts_term` 却把
    CJK 与 ASCII **拆开**成两个 token —— 两边对不上。
    """
    for i in range(len(text) - 1):
        a, b = text[i], text[i + 1]
        if (is_cjk(a) and is_ascii_alnum(b)) or (is_ascii_alnum(a) and is_cjk(b)):
            return True
    return False


def cjk_runs(text: str) -> List[str]:
    """抽出所有连续中文段。"""
    runs, cur = [], []
    for ch in text:
        if is_cjk(ch):
            cur.append(ch)
        elif cur:
            runs.append("".join(cur))
            cur = []
    if cur:
        runs.append("".join(cur))
    return runs


def cjk_expand_py(text: str) -> str:
    """复刻 Rust `parse.rs::cjk_expand`:只在**相邻两个 CJK** 之间插空格。

    这是 FTS 索引侧的文本(`index.rs` 把 `cjk_expand(&q.stem)` 写进 `q_fts`)。
    """
    out: List[str] = []
    prev: Optional[str] = None
    for ch in text:
        if is_cjk(ch) and prev is not None and is_cjk(prev):
            out.append(" ")
        out.append(ch)
        prev = ch
    return "".join(out)


def glued_tokens(text: str) -> List[str]:
    """索引侧被 unicode61 粘成**一个 token** 的片段(含 CJK 且含 ASCII 字母数字)。

    `cjk_expand` 只在 CJK↔CJK 之间插空格,所以「文abc」在索引里是**一个** token;
    而查询侧 `build_fts_term` 把 CJK 与 ASCII **拆开**成两个 token —— 两边对不上。
    这些 token 就是 R-033 的最小触发单元。
    """
    out = []
    for tok in cjk_expand_py(text).split():
        if any(is_cjk(c) for c in tok) and any(is_ascii_alnum(c) for c in tok):
            out.append(tok)
    return out


# ---------------------------------------------------------------------------
# Python 侧
# ---------------------------------------------------------------------------


def load_solve_module(data_root: str):
    """把 `<data_root>/solve.py` 當模块加载进来。

    只 import、不执行 `main()` —— `solve.py` 的命令行入口挂在 `if __name__ == "__main__"`
    下面,import 不会有任何副作用(模块级只有常量 / dict 初始化)。
    """
    path = os.path.join(data_root, "solve.py")
    if not os.path.isfile(path):
        raise FileNotFoundError(f"找不到 Python 端实现: {path}")
    spec = importlib.util.spec_from_file_location("exam_lookup_solve", path)
    if spec is None or spec.loader is None:
        raise ImportError(f"无法加载 {path}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def build_python_index(solve, data_root: str, work_dir: str) -> str:
    """在**临时目录**里重建 Python 侧的 `q` 表(绝不写 data_root)。

    `solve.build()` 写的是模块级 `DB` 路径,所以这里先把 `BANKS` / `LEARNED` /
    `DB` 三个全局量改掉再调用 —— 语义与 `solve.py build` 完全一致,只是落盘位置不同。
    """
    solve.BANKS = os.path.join(data_root, "banks")
    solve.LEARNED = os.path.join(data_root, "learned.jsonl")
    solve.DB = os.path.join(work_dir, "py_qb.sqlite3")
    if os.path.exists(solve.DB):
        os.remove(solve.DB)
    solve.build()
    return solve.DB


def read_python_corpus(db_path: str) -> List[Dict[str, Any]]:
    """把 Python 的 `q` 表读成内存里的题目列表。

    列序来自 `solve.py::COLS`:
    `["id","num","type","question","nq","nqstem","answer","answerText","analysis","src","chapter"]`
    """
    conn = sqlite3.connect(db_path)
    try:
        rows = conn.execute(
            "SELECT id,num,type,question,nq,nqstem,answer,answerText,analysis,src,chapter FROM q"
        ).fetchall()
    finally:
        conn.close()
    out = []
    for r in rows:
        out.append(
            {
                "id": r[0],
                "num": r[1],
                "type": r[2],
                "question": r[3] or "",
                "nq": r[4] or "",
                "nqstem": r[5] or "",
                "answer": r[6] or "",
                "answerText": r[7] or "",
                "analysis": r[8] or "",
                "src": r[9] or "",
                "chapter": r[10] or "",
            }
        )
    return out


# ---------------------------------------------------------------------------
# Rust 侧
# ---------------------------------------------------------------------------


def run_rust_index(rust_cli: str, data_root: str, out_db: str) -> None:
    """`exam-cli --data-root <root> index --out <db> --rebuild`。"""
    if os.path.exists(out_db):
        os.remove(out_db)
    proc = subprocess.run(
        [rust_cli, "--data-root", data_root, "index", "--out", out_db, "--rebuild"],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"exam-cli index 失败(rc={proc.returncode})\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )


def run_rust_search(rust_cli: str, db: str, query: str, limit: int) -> List[Dict[str, Any]]:
    """`exam-cli search --db <db> --json --limit <n> <query>` → 命中列表。"""
    proc = subprocess.run(
        [rust_cli, "search", "--db", db, "--json", "--limit", str(limit), query],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"exam-cli search 失败(query={query!r}, rc={proc.returncode})\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    out = proc.stdout.strip()
    if not out:
        return []
    return json.loads(out)


def read_rust_corpus(db_path: str) -> List[Dict[str, Any]]:
    # 注意:索引库是 WAL 模式(`IndexBuilder::open` 设了 `journal_mode=WAL`),
    # 只读 URI(`mode=ro`)在 WAL 下打不开 —— 要么带 `immutable=1`(会忽略未
    # checkpoint 的 WAL),要么就用普通连接。这里用普通连接:库在本脚本的临时目录里。
    conn = sqlite3.connect(db_path)
    try:
        rows = conn.execute("SELECT id,src,question,nq,nqstem FROM q").fetchall()
    finally:
        conn.close()
    return [
        {
            "id": r[0],
            "src": r[1] or "",
            "question": r[2] or "",
            "nq": r[3] or "",
            "nqstem": r[4] or "",
        }
        for r in rows
    ]


def rust_like_match(db_path: str, needle: str, limit: int = 50) -> List[Tuple[str, str]]:
    """对 Rust 索引库跑**LIKE 兜底的同款谓词**,看 LIKE 本该命中什么。

    Rust `crates/exam-engine/src/search.rs::try_like` 现在是:
        WHERE nq LIKE ? ESCAPE '\\' AND (? IS NULL OR src = ?)
    后半段是**可选的 bank 过滤**(`bank_filter` 为 NULL 时恒真)。
    本脚本不传 bank ⇒ 该子句恒真 ⇒ 这里只保留 LIKE 谓词本身。

    needle 是 `norm(query)`(Rust 那边先 `norm` 再 `escape_like`)。
    """
    if not needle:
        return []
    esc = needle.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
    conn = sqlite3.connect(db_path)
    try:
        rows = conn.execute(
            "SELECT src, nq FROM q WHERE nq LIKE ? ESCAPE '\\' ORDER BY length(nq) LIMIT ?",
            (f"%{esc}%", limit),
        ).fetchall()
    finally:
        conn.close()
    return [(r[0] or "", r[1] or "") for r in rows]


# ---------------------------------------------------------------------------
# 查询派生
# ---------------------------------------------------------------------------


def derive_queries(
    corpus: List[Dict[str, Any]],
    eligible_keys: set,
    norm,
    per_family: Optional[int],
    seed: int,
) -> List[Dict[str, Any]]:
    """从语料派生查询。

    抽样用 `random.Random(seed)` 打乱**已排序**的题目列表 —— 同 seed 必得同结果。
    每条查询都带 `expected_key`(它是从哪道题派生的)⇒ 这道题就是「语料里确实存在
    的匹配题」,缺陷判定用它当基准。

    **族名单只来自 `FAMILIES`** —— 本函数按那张表逐族遍历,族名不在这里重写第二遍。
    每族取几条:`per_family` 给了就用它(全局覆盖),没给就用该族在 `FAMILIES`
    里的默认条数。
    """
    pool = sorted(
        (q for q in corpus if (src_stem(q["src"]), q["nq"]) in eligible_keys),
        key=lambda q: (src_stem(q["src"]), q["nq"], q["id"]),
    )
    rng = random.Random(seed)

    def pick(items: List[Dict[str, Any]], k: int) -> List[Dict[str, Any]]:
        if not items:
            return []
        k = min(k, len(items))
        idx = rng.sample(range(len(items)), k)
        return [items[i] for i in idx]

    # 各族的候选池:只依赖 `pool`,**不消耗随机数** ⇒ 提前算不影响抽样结果。
    long_enough = [q for q in pool if len(q["nq"]) >= 12]
    with_cjk = [q for q in pool if any(len(r) >= 3 for r in cjk_runs(q["question"]))]
    with_answer = [q for q in pool if (q.get("answerText") or "").strip()]
    typo_pool = [q for q in pool if len(q["question"]) >= 10]
    mixed_pool = [q for q in pool if has_cjk_ascii_boundary(q["question"])]
    token_pool = [q for q in pool if glued_tokens(q["question"])]

    # 每族的实现:吃一个「本族取几条」,吐出 (题目, 查询文本) 列表。
    # 抽样顺序 = `FAMILIES` 的顺序 ⇒ 与随机数流的消耗顺序保持一致(同 seed 同结果)。
    def full_stem(k: int) -> List[Tuple[Dict[str, Any], str]]:
        return [(q, q["question"]) for q in pick(pool, k)]

    def prefix(k: int) -> List[Tuple[Dict[str, Any], str]]:
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(long_enough, k):
            n = 6 + rng.randrange(0, 15)
            out.append((q, q["question"][:n]))
        return out

    def tail(k: int) -> List[Tuple[Dict[str, Any], str]]:
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(long_enough, k):
            n = 6 + rng.randrange(0, 15)
            out.append((q, q["question"][-n:]))
        return out

    def keyword(k: int) -> List[Tuple[Dict[str, Any], str]]:
        # 取题干里最长的连续中文段(截到 8 字)
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(with_cjk, k):
            runs = cjk_runs(q["question"])
            best = max(runs, key=len) if runs else ""
            out.append((q, best[:8]))
        return out

    def answer_fragment(k: int) -> List[Tuple[Dict[str, Any], str]]:
        # 取答案解析前 8 字
        return [(q, q["answerText"].strip()[:8]) for q in pick(with_answer, k)]

    def typo(k: int) -> List[Tuple[Dict[str, Any], str]]:
        # 替换掉题干中间的一个字(模拟用户打错)
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(typo_pool, k):
            text = q["question"]
            pos = len(text) // 2
            if pos < len(text):
                text = text[:pos] + "错" + text[pos + 1 :]
            out.append((q, text))
        return out

    def mixed_window(k: int) -> List[Tuple[Dict[str, Any], str]]:
        # 跨 CJK/ASCII 边界的 12 字窗口(R-033 触发形态)
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(mixed_pool, k):
            text = q["question"]
            cut = 0
            for i in range(len(text) - 1):
                if has_cjk_ascii_boundary(text[i : i + 2]):
                    cut = i
                    break
            start = max(0, cut - 5)
            out.append((q, text[start : start + 12]))
        return out

    def mixed_token(k: int) -> List[Tuple[Dict[str, Any], str]]:
        # 索引侧被 unicode61 粘成**一个** token 的 CJK+ASCII 片段。
        # 这是 R-033 的最小触发单元:查询侧会把它拆成两个 token,两边对不上。
        out: List[Tuple[Dict[str, Any], str]] = []
        for q in pick(token_pool, k):
            toks = glued_tokens(q["question"])
            out.append((q, toks[0] if toks else ""))
        return out

    builders = {
        "full_stem": full_stem,
        "prefix": prefix,
        "tail": tail,
        "keyword": keyword,
        "answer_fragment": answer_fragment,
        "typo": typo,
        "mixed_window": mixed_window,
        "mixed_token": mixed_token,
    }

    # `FAMILIES` 与实现表必须**完全一致**:
    # 登记了没实现 ⇒ 显式报错(而不是静默报「0 条」——不可测 ≠ 零值);
    # 实现了没登记 ⇒ 同样报错(那一族永远不会被跑到 = 死代码)。
    declared = {name for name, _n, _d, _m in FAMILIES}
    if declared != set(builders):
        raise ValueError(
            "查询族登记表与实现不一致:只登记未实现=%s,只实现未登记=%s"
            % (sorted(declared - set(builders)), sorted(set(builders) - declared))
        )

    queries: List[Dict[str, Any]] = []

    def add(family: str, q: Dict[str, Any], text: str) -> None:
        text = (text or "").strip()
        if not text:
            return
        queries.append(
            {
                "family": family,
                "query": text,
                "expected_key": [src_stem(q["src"]), q["nq"]],
                "expected_id": q["id"],
                "expected_question": q["question"],
                "expected_src": src_stem(q["src"]),
            }
        )

    for family, default_n, _desc, _mixed in FAMILIES:
        k = per_family if per_family is not None else default_n
        for q, text in builders[family](k):
            add(family, q, text)

    return queries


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


def explain(
    category: str,
    py_key: Optional[Tuple[str, str]],
    py_score: float,
    rust_hits: List[Dict[str, Any]],
    expected_key: List[str],
    like_expected: bool,
    like_py_key: bool,
    expected_in_corpus: bool,
    expected_rank: Optional[int] = None,
) -> str:
    """给一条差异生成**基于可观测事实**的解释(不猜)。"""
    if category in ("same_top1", "both_empty"):
        return ""
    paths = sorted({rust_path_of(h) for h in rust_hits})
    path_s = ",".join(paths) if paths else "(无命中)"
    if category == "rust_only":
        rank_s = (
            f"期望题在 Rust 结果里排第 {expected_rank}"
            if expected_rank
            else "期望题不在 Rust 的 top-N 里"
        )
        return (
            f"Python 侧 score={py_score:.3f} < floor={PY_FLOOR}(3-gram 粗筛 + "
            f"SequenceMatcher 没到阈值);Rust 走 {path_s} 路径命中 —— "
            f"Rust 没有阈值,召回更宽(R-009 已接受)。{rank_s}"
        )
    if category == "py_only":
        if like_py_key:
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
    if category == "py_in_topn":
        rank = next(
            (i for i, h in enumerate(rust_hits, 1) if tuple(h["key"]) == py_key),
            None,
        )
        return (
            f"同一道题,Python 排第一、Rust 排第 {rank} —— 排序口径差"
            f"(Python 按 SequenceMatcher ratio,Rust 按 bm25;R-009 已接受)"
        )
    # disjoint
    if like_expected:
        return (
            f"**FTS 遮蔽**:Rust 走 {path_s} 路径返回了别的题;"
            f"若 FTS 零命中,Rust 的 LIKE 兜底本可以命中期望题 —— "
            f"但 LIKE 只在 FTS 零命中时才跑(R-033 同类机制)"
        )
    if not expected_in_corpus:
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
                category,
                py_key,
                py_score,
                rust_hits,
                expected_key,
                like_expected,
                like_py_key,
                expected_in_corpus,
                expected_rank,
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


# ---------------------------------------------------------------------------
# Python `lookup` 适配层
# ---------------------------------------------------------------------------


def py_lookup(solve, question: str, floor: Optional[float] = None) -> Tuple[Optional[Dict[str, Any]], float]:
    """调用 Python 原版 `solve.py::lookup`,并把返回的 tuple 行转成 dict。

    原版签名:`lookup(question, floor=0.72, keep=60) -> (row, score)`。
    `row` 是 `q` 表的一行(列序见 `solve.py::COLS`),`score` 是 SequenceMatcher 比值;
    低于 `floor` 时 `row` 是 `None` 但 `score` 仍是实际比值。

    `floor=None` ⇒ 用源码默认值 0.72(原样调用,不改行为)。
    `floor=0.0` ⇒ 「忽略阈值」,只取 Python 心里最好的那道题(用于解释差异)。
    """
    if floor is None:
        row, score = solve.lookup(question)
    else:
        row, score = solve.lookup(question, floor)
    if row is None:
        return None, float(score)
    return (
        {
            "id": row[0],
            "question": row[3],
            "nq": row[4],
            "nqstem": row[5],
            "src": row[9],
        },
        float(score),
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


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def stage_mirror_root(data_root: str, py_srcs: Iterable[str], dest: str) -> str:
    """搭一个「只含 Python 真正索引到的 bank」的镜像 data_root。

    用软链接,不改原数据;`crawl/` 也链过去(索引命令需要这个目录存在),
    卡片不参与题目检索,只是为了 index 不报错。
    """
    os.makedirs(os.path.join(dest, "banks"), exist_ok=True)
    for src in py_srcs:
        if not src.endswith(".json"):
            continue
        real = os.path.join(data_root, "banks", src)
        if not os.path.isfile(real):
            continue
        link = os.path.join(dest, "banks", src)
        if not os.path.exists(link):
            os.symlink(real, link)
    crawl = os.path.join(data_root, "crawl")
    if os.path.isdir(crawl):
        link = os.path.join(dest, "crawl")
        if not os.path.exists(link):
            os.symlink(crawl, link)
    return dest


def default_data_root() -> str:
    """默认数据根 —— **派生**,不硬编码某个人的家目录。

    与 Rust 侧 `default_data_root_from` 同款判据:环境变量给值就用它(非空才算),
    否则按**当前用户**的家目录推导 `<home>/x_videos-dowloads/exam-lookup`。
    """
    env = os.environ.get("EXAM_DATA_ROOT", "").strip()
    if env:
        return env
    return str(Path.home() / "x_videos-dowloads" / "exam-lookup")


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(
        description="Rust exam-cli search 与 Python solve.py::lookup 的检索召回差分"
    )
    ap.add_argument(
        "--data-root",
        default=default_data_root(),
        help="Python 端数据根(默认:环境变量 EXAM_DATA_ROOT,否则 <home>/x_videos-dowloads/exam-lookup)",
    )
    ap.add_argument(
        "--rust-cli",
        default=os.environ.get("EXAM_CLI", ""),
        help="exam-cli 可执行文件路径(默认 <repo>/target/debug/exam-cli)",
    )
    ap.add_argument("--out-dir", default="", help="产物目录(默认:系统临时目录,结束时打印路径)")
    ap.add_argument(
        "--queries-per-family",
        type=int,
        default=None,
        help="每个查询族取几条(默认 = FAMILIES 里各族自己的默认条数)",
    )
    ap.add_argument("--seed", type=int, default=20261120, help="抽样随机种子")
    ap.add_argument("--limit", type=int, default=16, help="Rust top-N")
    ap.add_argument("--runs", default="mirror,full", help="跑哪几轮:mirror / full")
    ap.add_argument(
        "--full-records", action="store_true", help="JSON 里保留全部查询记录(默认只留差异)"
    )
    args = ap.parse_args(argv)

    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    rust_cli = args.rust_cli or os.path.join(repo_root, "target", "debug", "exam-cli")
    if not os.path.isfile(rust_cli) or not os.access(rust_cli, os.X_OK):
        print(f"找不到可执行的 exam-cli: {rust_cli}", file=sys.stderr)
        return 2
    if not os.path.isdir(args.data_root):
        print(f"data_root 不存在: {args.data_root}", file=sys.stderr)
        return 2

    out_dir = args.out_dir or tempfile.mkdtemp(prefix="recall-diff-")
    os.makedirs(out_dir, exist_ok=True)
    # 产物落在哪个目录必须**说清楚** —— 自动建的临时目录没人知道路径,
    # 等于把产物丢在一个没人找得到的地方(旧实现只在最后打印文件名,没打印目录)。
    print(f"[产物] 输出目录:{out_dir}")
    work_dir = tempfile.mkdtemp(prefix="recall-diff-work-")

    try:
        # ---------- Python 侧 ----------
        solve = load_solve_module(args.data_root)
        py_db = build_python_index(solve, args.data_root, work_dir)
        py_rows = read_python_corpus(py_db)
        norm = solve.norm
        print(f"[python] 索引 {len(py_rows)} 题 -> {py_db}")

        py_keys = {(src_stem(r["src"]), r["nq"]) for r in py_rows}

        # ---------- Rust 侧:两轮 ----------
        runs_to_do = [x.strip() for x in args.runs.split(",") if x.strip()]
        rust_dbs: Dict[str, str] = {}
        if "mirror" in runs_to_do:
            py_srcs = sorted({r["src"] for r in py_rows})
            mirror_root = stage_mirror_root(args.data_root, py_srcs, os.path.join(work_dir, "mirror"))
            db = os.path.join(work_dir, "rust-mirror.db")
            run_rust_index(rust_cli, mirror_root, db)
            rust_dbs["mirror"] = db
            print(f"[rust:mirror] 索引 {len(read_rust_corpus(db))} 题")
        if "full" in runs_to_do:
            db = os.path.join(work_dir, "rust-full.db")
            run_rust_index(rust_cli, args.data_root, db)
            rust_dbs["full"] = db
            print(f"[rust:full] 索引 {len(read_rust_corpus(db))} 题")

        # ---------- 查询派生 ----------
        # 期望题必须**两侧都有**,否则「Rust 没找到」只是语料差。
        eligible = set(py_keys)
        for db in rust_dbs.values():
            eligible &= {(src_stem(c["src"]), c["nq"]) for c in read_rust_corpus(db)}
        queries = derive_queries(
            py_rows, eligible, norm, args.queries_per_family, args.seed
        )
        print(f"[queries] 派生 {len(queries)} 条查询")

        # ---------- 跑差分 ----------
        summary_runs: Dict[str, Any] = {}
        for corpus_name, db in rust_dbs.items():
            run = run_one_corpus(
                corpus_name, rust_cli, db, solve, queries, args.limit, norm
            )
            summary_runs[corpus_name] = run
            print(
                f"[{corpus_name}] {run['queries']} 条查询 → "
                + " ".join(f"{c}={run['categories'][c]}" for c in CATEGORIES)
                + f" · 缺陷 {len(run['defects'])}"
            )

        # ---------- 汇总 ----------
        corpora: Dict[str, Any] = {}
        corpora["python"] = {
            "rows": len(py_rows),
            "banks": len({r["src"] for r in py_rows}),
        }
        rust_key_sets: Dict[str, set] = {}
        for corpus_name, db in rust_dbs.items():
            rc = read_rust_corpus(db)
            corpora[f"rust_{corpus_name}"] = {
                "rows": len(rc),
                "banks": len({c["src"] for c in rc}),
            }
            rust_key_sets[corpus_name] = {(src_stem(c["src"]), c["nq"]) for c in rc}

        # 语料差:Python 独有的 key、Rust 独有的 key(按 bank 分布)
        corpus_delta: Dict[str, Any] = {}
        for corpus_name, rkeys in rust_key_sets.items():
            py_only = sorted(py_keys - rkeys)
            rust_only = sorted(rkeys - py_keys)
            by_src: collections.Counter = collections.Counter()
            for s, _n in rust_only:
                by_src[s] += 1
            corpus_delta[corpus_name] = {
                "python_only_count": len(py_only),
                "python_only_by_src": {
                    s: sum(1 for k in py_only if k[0] == s) for s in sorted({k[0] for k in py_only})
                },
                "python_only_keys": [list(k) for k in py_only[:20]],
                "rust_only_count": len(rust_only),
                "rust_only_by_src": dict(by_src),
            }

        summary: Dict[str, Any] = {
            "schema": "recall-diff/v1",
            "generated_at": _dt.datetime.now().astimezone().isoformat(timespec="seconds"),
            "params": {
                "data_root": args.data_root,
                "rust_cli": rust_cli,
                "seed": args.seed,
                "per_family": args.queries_per_family,
                "per_family_defaults": {name: n for name, n, _d, _m in FAMILIES},
                "limit": args.limit,
                "runs": runs_to_do,
                "python_floor": PY_FLOOR,
                "python_keep": PY_KEEP,
            },
            "corpora": corpora,
            "corpus_delta": corpus_delta,
            "runs": {},
        }

        for corpus_name, run in summary_runs.items():
            run_out = {k: v for k, v in run.items() if k != "records"}
            recs = run["records"]
            if not args.full_records:
                recs = [r for r in recs if r["category"] not in ("same_top1", "both_empty")]
            run_out["records"] = recs
            run_out["records_kept"] = len(recs)
            run_out["records_total"] = run["queries"]
            summary["runs"][corpus_name] = run_out

        json_path = os.path.join(out_dir, "recall_diff.json")
        with open(json_path, "w", encoding="utf-8") as fh:
            json.dump(summary, fh, ensure_ascii=False, indent=2)
        md_path = os.path.join(out_dir, "recall_diff.md")
        with open(md_path, "w", encoding="utf-8") as fh:
            fh.write(render_markdown(summary))

        n_defects = sum(len(r["defects"]) for r in summary_runs.values())
        print(f"\n产物:{json_path}\n      {md_path}")
        if n_defects:
            print(f"❌ 召回缺陷 {n_defects} 条(Rust 零命中 ∧ 其 LIKE 兜底能命中)", file=sys.stderr)
            return 1
        print("✅ 未发现「语料里有、Rust 却零命中」的召回缺陷")
        return 0
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
