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

### 模块结构

本文件是**入口**(argparse + 编排)。实现拆在同目录的三个模块里
(见 `docs/reports/R-059-recall-diff-split.md`):

| 模块 | 装什么 |
|---|---|
| `scripts/recall_core.py` | 常量、文本归一、Python 侧 / Rust 侧的索引与检索适配层、查询派生、`solve.py::lookup` 适配层 |
| `scripts/recall_engine.py` | 命中路径反推、差异分类、期望题分桶、逐条解释(`explain`)、完整差分(`run_one_corpus`) |
| `scripts/recall_report.py` | 把 summary 渲染成 Markdown |
"""
from __future__ import annotations

import argparse
import collections
import datetime as _dt
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path
from typing import Any, Dict, Iterable, List

# 同目录模块要先能 import —— 不管从哪个 cwd 跑本脚本。
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from recall_core import (  # noqa: E402
    CATEGORIES,
    FAMILIES,
    PY_FLOOR,
    PY_KEEP,
    build_python_index,
    derive_queries,
    load_solve_module,
    read_python_corpus,
    read_rust_corpus,
    run_rust_index,
    src_stem,
)
from recall_engine import run_one_corpus  # noqa: E402
from recall_report import render_markdown  # noqa: E402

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
