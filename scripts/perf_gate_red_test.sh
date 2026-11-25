#!/usr/bin/env bash
#
# perf_gate_red_test.sh —— 证明 perf 门禁**能变红**。
#
# 为什么需要这个脚本:
# 2026-11-13 审计 T2 的教训是「**codified ≠ 有效**」—— 一道抓不住自己要抓的
# 回归的门禁,比没有门禁更坏(它给人虚假的安全感)。
# 2026-11-25(U7)实测又踩了一次:比值门禁最初把「生产路径」写死成
# `RowidStrategy::Lookup`,于是**把生产代码改成 `RETURNING` 之后门禁仍然是绿的**
# —— 它量的是一个硬编码常量,不是生产代码。
#
# 这个脚本把那一步固化成可重复执行的检查:
#   1. 把生产路径临时改成已知回归版(`RETURNING` upsert);
#   2. 跑一次 perf bench;
#   3. 断言 **退出码 ≠ 0** 且输出里有比值门禁的失败行;
#   4. **原样恢复**生产路径(无论成败都恢复)。
#
# 用法:bash scripts/perf_gate_red_test.sh
#
# 退出码:0 = 门禁确实变红了(符合预期);1 = 门禁没红 —— 门禁坏了。

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="$ROOT/crates/exam-engine/src/index.rs"
CARGO=/usr/local/bin/cargo

PROD_LINE='self.rebuild_with(data_root, RowidStrategy::Lookup)'
REGRESSED_LINE='self.rebuild_with(data_root, RowidStrategy::Returning)'

if ! grep -qF "$PROD_LINE" "$TARGET"; then
  echo "✗ 找不到生产路径那一行: $PROD_LINE" >&2
  echo "  —— 引擎的 rowid 取法改了?这个脚本要跟着改(它就是靠这行注入回归的)。" >&2
  exit 1
fi

BACKUP="$(mktemp "${TMPDIR:-/tmp}/perf-gate-red-XXXXXX.rs")"
LOG="$(mktemp "${TMPDIR:-/tmp}/perf-gate-red-XXXXXX.log")"
cp "$TARGET" "$BACKUP"

restore() {
  cp "$BACKUP" "$TARGET"
  rm -f "$BACKUP"
}
# 无论怎么退出,生产路径都要还原 —— 留一个被注入过回归的工作树比门禁红了更糟。
trap restore EXIT INT TERM

echo "→ 注入已知回归(把生产路径改成 RETURNING upsert)…"
python3 - "$TARGET" "$PROD_LINE" "$REGRESSED_LINE" <<'PY'
import pathlib, sys
path, old, new = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
t = path.read_text(encoding="utf-8")
if t.count(old) != 1:
    raise SystemExit(f"注入失败:找到 {t.count(old)} 处 {old!r}")
path.write_text(t.replace(old, new, 1), encoding="utf-8")
PY

echo "→ 跑 perf bench(期望:比值门禁变红,退出码 ≠ 0)…"
(cd "$ROOT" && "$CARGO" bench --bench perf) >"$LOG" 2>&1
RC=$?

restore
trap - EXIT INT TERM

echo "--- bench 输出(门禁相关行)---"
grep -E "perf gate|✗|退出门禁|退出码" "$LOG" || true
echo "--- 实际退出码: $RC ---"

FAILED=0
if [ "$RC" -eq 0 ]; then
  echo "✗ 注入已知回归之后门禁**仍然是绿的**(rc=0)—— 比值判据没有真的接上生产路径。" >&2
  FAILED=1
fi
if ! grep -q "比值门禁" "$LOG"; then
  echo "✗ 输出里没有「比值门禁」的失败行 —— 门禁红的不是它,判据接错了地方。" >&2
  FAILED=1
fi

if [ "$FAILED" -eq 0 ]; then
  echo "✓ 门禁在已知回归下**确实变红**(rc=$RC)—— 比值判据有效。"
  rm -f "$LOG"
  exit 0
fi

echo "--- 完整输出 ---" >&2
cat "$LOG" >&2
rm -f "$LOG"
exit 1
