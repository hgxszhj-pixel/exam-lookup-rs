#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""dump_cards.py — 卡片侧 dump(对照 Rust `exam-cli dump-cards`)。

复刻 `crates/exam-engine/src/source/crawl_cards.rs` 的 `CrawlCardsSource`:
- 文件 glob:`<data_root>/crawl/*问答*.json`(文件名含「问答」且以 `.json` 结尾)
- bank_id = 文件 stem(去掉 `.json`);bank 按 bank_id 排序
- 每条 `questions[]` → `{id, title=q, body=a, tags=[chapter,_book], sourceNote=_src}`
- 跳过:`q`+`a` 全空(占位符);只有 `a` 没有 `q`(畸形卡片 —— 卡片的身份就是问题)
- `id` = `<bank>-<num 或 idx>`;文件内重名时依次追加 `-1` / `-2` …
  (真实数据:`网信安-应知应会-问答` 里有 230 处重名)
- 没有卡片的 bank 不出现;整个 source 没有卡片时 `crawl_cards` 这个 key 也不出现

`_src` 是**归属说明**,不进 `tags`(分类命名空间)—— 与 Rust 侧同一条规矩。

C-01(2026-11-20):**坏文件不许静默跳过**。
Rust 侧对坏卡片文件是「记 issue 后 continue」(stderr 打印 `! 跳过 …`),
Python 侧如果也 `continue`,两侧就共享了同一套「坏文件就跳过」的语义 ——
语料级的回归会被**两侧同步吞掉**,parity 门禁反而绿。
所以这里解析失败一律**非零退出**,让门禁判红。

用法:dump_cards.py <data-root> <out>
输出:{"<source>": {"<bank>": {"cards": [...]}}, "_meta": {"total_cards": N, "schema": "cards-v1"}}
"""
from __future__ import annotations

import argparse
import json
import pathlib
import sys

# Rust `RawCard.num: Option<u32>` —— serde 对 u32 的取值范围是 0..=4294967295。
# Python 侧若放行别的数值,两侧就会对同一个文件得出不同的卡片 id。
U32_MAX = 4294967295


class CardFileError(Exception):
    """卡片文件不符合 Rust 侧的 schema(等价于 serde 反序列化失败)。"""


def _opt_str(raw: dict, name: str) -> str | None:
    """Rust `Option<String>` 的等价读法:缺失 / null → None;非字符串 → schema 错误。"""
    if name not in raw or raw[name] is None:
        return None
    value = raw[name]
    if not isinstance(value, str):
        raise CardFileError(f"字段 {name} 应是字符串,实际是 {type(value).__name__}")
    return value


def _opt_u32(raw: dict, name: str) -> int | None:
    """Rust `Option<u32>` 的等价读法:缺失 / null → None;非 u32 → schema 错误。"""
    if name not in raw or raw[name] is None:
        return None
    value = raw[name]
    # bool 是 int 的子类,但 Rust 的 u32 不收 bool。
    if isinstance(value, bool) or not isinstance(value, int):
        raise CardFileError(f"字段 {name} 应是整数,实际是 {type(value).__name__}")
    if value < 0 or value > U32_MAX:
        raise CardFileError(f"字段 {name} 超出 u32 范围: {value}")
    return value


def load_cards(crawl_dir: pathlib.Path) -> tuple[dict, list]:
    """读 `crawl/*问答.json` → ({bank_id: {"cards": [卡片]}}, [畸形卡片留痕])。"""
    banks: dict = {}
    malformed: list = []
    for path in sorted(crawl_dir.iterdir()):
        fname = path.name
        # 与 Rust 侧同款条件:含「问答」且以 `.json` 结尾。
        if not fname.endswith(".json") or "问答" not in fname:
            continue
        with path.open(encoding="utf-8") as f:
            raw = json.load(f)
        if not isinstance(raw, dict):
            raise CardFileError(f"{fname}: 顶层应是对象")
        bank_id = path.stem
        cards: list = []
        used_ids: set = set()
        skipped_without_question = 0
        for idx, rc in enumerate(raw.get("questions") or []):
            if not isinstance(rc, dict):
                raise CardFileError(f"{fname}: questions[{idx}] 应是对象")
            q = _opt_str(rc, "q") or ""
            a = _opt_str(rc, "a") or ""
            if not q.strip() and not a.strip():
                continue                      # 占位符,不是卡片
            if not q.strip():
                skipped_without_question += 1  # 畸形卡片:卡片的身份就是问题
                continue
            tags: list = []
            chapter = _opt_str(rc, "chapter")
            if chapter:
                tags.append(chapter)
            book = _opt_str(rc, "_book")
            if book:
                tags.append(book)
            src = _opt_str(rc, "_src")
            source_note = src.strip() if src is not None else ""
            num = _opt_u32(rc, "num")
            base = "%s-%s" % (bank_id, num) if num is not None else "%s-%s" % (bank_id, idx)
            cid = base
            dup = 1
            while cid in used_ids:
                cid = "%s-%d" % (base, dup)
                dup += 1
            used_ids.add(cid)
            cards.append({
                "id": cid,
                "title": q,
                "body": a,
                "tags": tags,
                "sourceNote": source_note or None,
            })
        if cards:
            banks[bank_id] = {"cards": cards}
        if skipped_without_question:
            malformed.append(
                "%s: %d 张卡片缺少问题字段(q),已跳过" % (fname, skipped_without_question)
            )
    return dict(sorted(banks.items())), malformed


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Python 侧卡片 dump(parity 基线)")
    ap.add_argument("data_root", help="数据根目录(crawl/ 在它下面)")
    ap.add_argument("out", help="输出 JSON 路径")
    args = ap.parse_args(argv)

    crawl_dir = pathlib.Path(args.data_root) / "crawl"
    if not crawl_dir.is_dir():
        # Rust 侧 `CrawlCardsSource::load` 在 crawl/ 缺失时返回 source 级错误 ⇒ 命令非零退出。
        print("dump_cards: 找不到卡片目录 %s" % crawl_dir, file=sys.stderr)
        return 2
    out = pathlib.Path(args.out)

    try:
        banks, malformed = load_cards(crawl_dir)
    except (OSError, ValueError, CardFileError) as exc:
        # C-01:解析失败**不许静默跳过** —— 语料不完整,门禁必须判红。
        print("dump_cards: 卡片语料解析失败 —— 语料不完整,门禁必须判红:", file=sys.stderr)
        print("  ! %s" % exc, file=sys.stderr)
        return 1

    total = sum(len(b["cards"]) for b in banks.values())
    dump: dict = {}
    # Rust 侧只导出**有卡片**的 source(顶层 key 缺一个 → parity 判单侧缺失)。
    # 这里同款:没有卡片就不出现这个 key。
    if banks:
        dump["crawl_cards"] = banks
    dump["_meta"] = {"total_cards": total, "schema": "cards-v1"}

    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(dump, ensure_ascii=False, indent=2), encoding="utf-8")
    for note in malformed:
        print("  ! %s" % note, file=sys.stderr)
    print("dump_cards: wrote %d cards to %s" % (total, out), file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
