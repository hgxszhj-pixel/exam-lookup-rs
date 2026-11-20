#!/usr/bin/env bash
# dump_parity.sh — 对比 Rust exam-cli dump vs Python dump_banks.py dump。
#
# 用法:
#   bash scripts/dump_parity.sh <exam-lookup-root> <tmp-dir>
#
# 流程:
#   1) 门禁自测(parity_check.py --self-test)→ 先证明门禁**能变红**,再拿它判绿
#   2) 跑 Python `dump_banks.py` → py_dump.json
#   3) 跑 Rust  `exam-cli dump` → rust_dump.json
#   4) 题目级比较(parity_check.py)→ 差异率 = 不一致题数 / 参与比较题数
#
# P0-2 修复记录:
#   旧版用 `diff` 行数 / `wc -l` 行数当差异率。两个 dump 都是单行 JSON,
#   `wc -l` = 0 → 分母 0 → 差异率恒为 0.00% → 门禁永远绿(Rust 少导出题库也发现不了)。
#   现在改成题目级比较,分母 = 参与比较的题目对数。
#
# T1 修复记录(2026-11-13):
#   自测提到**第 1 步** —— 门禁自测必须先过,否则后面的「绿」没有意义(H1 门禁自举)。
#   比较步骤不再被 `set -e` 提前打断:四步全部跑完再按比较结果退出,
#   这样「跑完」和「给出可解释的数字」永远同时成立。
#   默认阈值改成 0%(精确一致):两侧读同一份语料,1% 容差 = 1768 题里允许 17 题静默对不上,
#   正是 T1 要消灭的盲区。确实要容忍时用 PARITY_THRESHOLD=1.0 覆盖。
set -euo pipefail

PY_ROOT="${1:-/Users/hgxszhj/x_videos-dowloads/exam-lookup}"
TMP_DIR="${2:-/tmp/exam-parity}"
THRESHOLD="${PARITY_THRESHOLD:-0.0}"
mkdir -p "$TMP_DIR"

PY_DUMP="$TMP_DIR/py_dump.json"
RUST_DUMP="$TMP_DIR/rust_dump.json"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

echo "[1/4] 门禁自测(必须能变红)..."
python3 "$SCRIPT_DIR/parity_check.py" --self-test

echo "[2/4] Python dump ..."
python3 "$SCRIPT_DIR/dump_banks.py" "$PY_ROOT/banks" "$PY_DUMP"

echo "[3/4] Rust dump ..."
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

echo "[4/4] 题目级比较 ..."
set +e
python3 "$SCRIPT_DIR/parity_check.py" "$PY_DUMP" "$RUST_DUMP" --threshold "$THRESHOLD"
PARITY_RC=$?
set -e

if [ "$PARITY_RC" -ne 0 ]; then
    echo "❌ parity FAIL(比较步骤 rc=$PARITY_RC)" >&2
    exit "$PARITY_RC"
fi

echo "✅ parity 流程全部通过(题目级比较 + 门禁自测)"
