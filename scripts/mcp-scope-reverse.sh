#!/usr/bin/env bash
# 把三个逆向/浏览器 MCP server 从 user scope(每个项目都挂)挪到逆向工程目录的 local scope。
#
# 效果:除逆向项目外,所有会话少挂 189 个工具名
#       camoufox-reverse 43 + js-reverse-mcp 88 + cua-computer-use 58
#       ——这些工具名每轮常驻上下文(Freehand 论文里被列为「执行接口」这类人工先验)。
#
# 可逆:末尾打印回滚命令。
set -euo pipefail

REV_DIR="$HOME/web-reverse-mcps-tool"
CUA_BIN="/Users/hgxszhj/.local/bin/cua-driver"
JS_ENTRY="/Users/hgxszhj/.local/share/mcp-tools/CloakBrowser/js-reverse-mcp-local-cloak/build/src/index.js"
CAMOUFOX_DIR="/Users/hgxszhj/web-reverse-mcps-tool/Camoufox/camoufox-reverse-mcp"
CAMOUFOX_ROOT="/Users/hgxszhj/camoufox-reverse"
CAMOUFOX_EXE="/Users/hgxszhj/camoufox-reverse/Camoufox.app/Contents/MacOS/camoufox"

[ -d "$REV_DIR" ] || { echo "逆向工程目录不存在:$REV_DIR" >&2; exit 1; }
cd "$REV_DIR"

echo "=== 1/2 在 $REV_DIR 建立 local scope 配置 ==="
claude mcp add -s local cua-computer-use -- "$CUA_BIN" mcp
claude mcp add -s local js-reverse-mcp -- node "$JS_ENTRY"
claude mcp add -s local camoufox-reverse \
  -e "CAMOUFOX_BROWSER_ROOT=$CAMOUFOX_ROOT" \
  -e "CAMOUFOX_EXECUTABLE_PATH=$CAMOUFOX_EXE" \
  -- uv run --directory "$CAMOUFOX_DIR" camoufox-reverse-mcp

echo
echo "=== 2/2 从 user scope 摘掉(逆向项目以外不再加载) ==="
claude mcp remove cua-computer-use -s user
claude mcp remove js-reverse-mcp -s user
claude mcp remove camoufox-reverse -s user

echo
echo "=== 现状 ==="
claude mcp list

cat <<'EOF'

------------------------------------------------------------
回滚(想恢复成「每个项目都能用」):
  claude mcp add -s user cua-computer-use -- /Users/hgxszhj/.local/bin/cua-driver mcp
  claude mcp add -s user js-reverse-mcp -- node /Users/hgxszhj/.local/share/mcp-tools/CloakBrowser/js-reverse-mcp-local-cloak/build/src/index.js
  claude mcp add -s user camoufox-reverse \
    -e CAMOUFOX_BROWSER_ROOT=/Users/hgxszhj/camoufox-reverse \
    -e CAMOUFOX_EXECUTABLE_PATH=/Users/hgxszhj/camoufox-reverse/Camoufox.app/Contents/MacOS/camoufox \
    -- uv run --directory /Users/hgxszhj/web-reverse-mcps-tool/Camoufox/camoufox-reverse-mcp camoufox-reverse-mcp

逆向时:cd ~/web-reverse-mcps-tool 再开 Claude Code,三个 server 会以 local scope 自动加载。
------------------------------------------------------------
EOF
