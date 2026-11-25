#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""recall_core.py — 检索召回差分的**公共底座**。

本文件从 `scripts/recall_diff.py` 拆出(见 `docs/reports/R-059-recall-diff-split.md`)。
装的是**两侧语料怎么读**与**查询怎么派生**:常量、文本归一、Python 侧 / Rust 侧的
索引与检索适配层、查询族派生、`solve.py::lookup` 适配层。

**不依赖当前工作目录** —— 调用方负责把本目录加进 `sys.path`(见 `recall_diff.py`)。
"""
from __future__ import annotations

import importlib.util
import json
import os
import random
import sqlite3
import subprocess
from typing import Any, Dict, List, Optional, Tuple

# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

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

# ---------------------------------------------------------------------------
# 文本归一
# ---------------------------------------------------------------------------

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
