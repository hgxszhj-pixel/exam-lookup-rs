#!/usr/bin/env bash
# dump_parity.sh — 对比 Rust exam-cli dump vs Python dump_banks.py dump。
#
# 用法:
#   bash scripts/dump_parity.sh <exam-lookup-root> <tmp-dir>
#
# 流程:
#   1) 门禁自测(parity_check.py --self-test)→ 先证明门禁**能变红**,再拿它判绿
#   2) 跑 Python 侧 dump:题库 / 卡片 / 重新合并过的答案
#   3) 跑 Rust  侧 dump:题库 / 卡片
#   4) 题目级比较(parity_check.py --mode questions)
#   5) 卡片级比较(parity_check.py --mode cards)        ← T7
#   6) 合并答案比较(parity_check.py --mode answers)    ← T8
#
# P0-2 修复记录:
#   旧版用 `diff` 行数 / `wc -l` 行数当差异率。两个 dump 都是单行 JSON,
#   `wc -l` = 0 → 分母 0 → 差异率恒为 0.00% → 门禁永远绿(Rust 少导出题库也发现不了)。
#   现在改成题目级比较,分母 = 参与比较的题目对数。
#
# T1 修复记录(2026-11-13):
#   自测提到**第 1 步** —— 门禁自测必须先过,否则后面的「绿」没有意义(H1 门禁自举)。
#   比较步骤不再被 `set -e` 提前打断:全部步骤跑完再按比较结果退出,
#   这样「跑完」和「给出可解释的数字」永远同时成立。
#   默认阈值改成 0%(精确一致):两侧读同一份语料,1% 容差 = 1768 题里允许 17 题静默对不上,
#   正是 T1 要消灭的盲区。确实要容忍时用 PARITY_THRESHOLD=1.0 覆盖。
#
# T7/T8(2026-11-20):
#   卡片语料(1278 张)此前**从不进任何 dump** ⇒ 覆盖率 0 ⇒ 新增第 5 步。
#   `answers_*.json` 的上游合并此前**没有差分覆盖** ⇒ 新增第 6 步:
#   python 侧用 `dump_banks.py --with-answers` **重新合并**一遍,
#   rust 侧是 banks/ 里烘好的那份 —— 两条独立推导路径对不上就判红。
set -euo pipefail

PY_ROOT="${1:-$(python3 -c 'import os,pathlib; e=os.environ.get("EXAM_DATA_ROOT","").strip(); print(e or str(pathlib.Path.home()/"x_videos-dowloads"/"exam-lookup"))')}"
TMP_DIR="${2:-/tmp/exam-parity}"
THRESHOLD="${PARITY_THRESHOLD:-0.0}"
mkdir -p "$TMP_DIR"

PY_DUMP="$TMP_DIR/py_dump.json"
PY_DUMP_ANS="$TMP_DIR/py_dump_answers.json"
PY_CARDS="$TMP_DIR/py_cards.json"
RUST_DUMP="$TMP_DIR/rust_dump.json"
RUST_CARDS="$TMP_DIR/rust_cards.json"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

echo "[1/6] 门禁自测(必须能变红)..."
python3 "$SCRIPT_DIR/parity_check.py" --self-test

echo "[2/6] Python dump ..."
python3 "$SCRIPT_DIR/dump_banks.py" "$PY_ROOT/banks" "$PY_DUMP"
# 重新合并答案的那一份:从 answers_*.json 出发,不走 banks/ 里烘好的答案。
python3 "$SCRIPT_DIR/dump_banks.py" "$PY_ROOT/banks" "$PY_DUMP_ANS" --with-answers
python3 "$SCRIPT_DIR/dump_cards.py" "$PY_ROOT" "$PY_CARDS"

echo "[3/6] Rust dump ..."
RUST_STDERR="$TMP_DIR/rust_dump.stderr"
# stderr 先落盘再回显 —— 下面要按它判定「Rust 侧跳过了文件」。
if ! ( cd "$SCRIPT_DIR/.." && cargo run -q --bin exam-cli -- --data-root "$PY_ROOT" dump "$RUST_DUMP" ) 2> "$RUST_STDERR"; then
    cat "$RUST_STDERR" >&2
    echo "❌ parity FAIL:Rust dump 失败(见上方 stderr)" >&2
    exit 1
fi
cat "$RUST_STDERR" >&2
# C-01(2026-11-20):Rust 侧**跳过文件** ⇒ 语料不完整 ⇒ 判红。
#
# 旧实现只把 Rust 的 stderr 打给眼睛看,判绿与否只看 parity_check.py 的退出码 ——
# 而两侧共享同一套「坏文件就跳过」的语义(见 dump_banks.py 的说明),
# 于是「整个题库读不出来」恰好是门禁抓不到的那类回归:
# 实测截断一个 bank 文件(1768 → 1718 题)后,门禁仍输出「✅ parity OK」/ rc=0。
#
# 只匹配**文件级**跳过(`! 跳过 <path>`):整个 source 加载失败(Rust 侧会直接非零退出)
# 由上面的分支兜住,不会重复判红。
if grep -q '^! 跳过 ' "$RUST_STDERR"; then
    echo "--- Rust 侧跳过的文件 ---" >&2
    grep '^! 跳过 ' "$RUST_STDERR" >&2
    echo "❌ parity FAIL:Rust 侧跳过题库文件 —— 语料不完整,门禁必须判红" >&2
    exit 1
fi

CARDS_STDERR="$TMP_DIR/rust_cards.stderr"
if ! ( cd "$SCRIPT_DIR/.." && cargo run -q --bin exam-cli -- --data-root "$PY_ROOT" dump-cards "$RUST_CARDS" ) 2> "$CARDS_STDERR"; then
    cat "$CARDS_STDERR" >&2
    echo "❌ parity FAIL:Rust dump-cards 失败(见上方 stderr)" >&2
    exit 1
fi
cat "$CARDS_STDERR" >&2
# 卡片侧同款 C-01:坏卡片文件被跳过 ⇒ 卡片语料不完整 ⇒ 判红。
if grep -q '^! 跳过 ' "$CARDS_STDERR"; then
    echo "--- Rust 侧跳过的卡片文件 ---" >&2
    grep '^! 跳过 ' "$CARDS_STDERR" >&2
    echo "❌ parity FAIL:Rust 侧跳过卡片文件 —— 卡片语料不完整,门禁必须判红" >&2
    exit 1
fi

echo "[4/6] 题目级比较 ..."
set +e
python3 "$SCRIPT_DIR/parity_check.py" "$PY_DUMP" "$RUST_DUMP" --mode questions --threshold "$THRESHOLD"
PARITY_RC=$?
set -e

if [ "$PARITY_RC" -ne 0 ]; then
    echo "❌ parity FAIL(比较步骤 rc=$PARITY_RC)" >&2
    exit "$PARITY_RC"
fi

echo "[5/6] 卡片级比较(T7)..."
set +e
python3 "$SCRIPT_DIR/parity_check.py" "$PY_CARDS" "$RUST_CARDS" --mode cards --threshold "$THRESHOLD"
CARDS_RC=$?
set -e

if [ "$CARDS_RC" -ne 0 ]; then
    echo "❌ parity FAIL(卡片比较 rc=$CARDS_RC)" >&2
    exit "$CARDS_RC"
fi

echo "[6/6] 合并答案比较(T8)..."
set +e
python3 "$SCRIPT_DIR/parity_check.py" "$PY_DUMP_ANS" "$RUST_DUMP" --mode answers --threshold "$THRESHOLD"
ANSWERS_RC=$?
set -e

if [ "$ANSWERS_RC" -ne 0 ]; then
    echo "❌ parity FAIL(合并答案比较 rc=$ANSWERS_RC)" >&2
    exit "$ANSWERS_RC"
fi

echo "✅ parity 流程全部通过(题目级 + 卡片级 + 合并答案 + 门禁自测)"
