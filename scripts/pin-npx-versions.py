#!/usr/bin/env python3
"""给 skill 里的 `npx <pkg>` 调用钉死版本号。

背景:SkillSpector 把「npx 未钉版本」列为最大的 pattern(审计里 272 条 npx hyperframes)。
未钉版本 = 每次跑都可能拉到一个新的包,供应链窗口开着。

为什么用 Python 而不是 perl:`s/npx $pkg\@$ver/` 在双引号 shell 里会让 perl 把 `@$ver`
读成数组 → 写成 `npx pkg.2.3`;scoped 包(`@scope/pkg`)在 perl 里直接编译失败。

用法:
    python3 scripts/pin-npx-versions.py --check     # 只报,不改(有未钉版本则 exit 1)
    python3 scripts/pin-npx-versions.py --apply     # 钉死
    python3 scripts/pin-npx-versions.py --apply --root <dir>

判定「已钉」:版本号是完整 semver(`1.2.3`)。`@latest` 视作未钉;只钉 major(`pnpm@10`)
视作「有意为之」,不改,只在 --check 里单列出来。

散文里的 `npx and` / `npx for` / `npx so` **在 npm 上是真有包的**
(`and@0.0.3` / `for@0.0.1-dev.0` / `so@1.0.1`)⇒ 「registry 上查得到」不能用来识别散文,
得靠下面那份英文常用词表。见 ENGLISH_STOPWORDS 的注释。
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import sys
import urllib.error
import urllib.request

DEFAULT_ROOT = pathlib.Path.home() / ".claude" / "skills"

# 目录级排除:别人的依赖、构建产物、虚拟环境
SKIP_DIRS = {
    "node_modules", ".git", "__pycache__", "dist", "build",
    "venv", ".venv", "vendor", ".next", "target",
}
# 上游原文目录(改了会被重新生成覆盖):aitmpl 的目录索引是上游 catalog 的 description
SKIP_REL_PREFIXES = ("aitmpl/references",)

TEXT_EXT = {".md", ".json", ".js", ".jsx", ".ts", ".tsx", ".sh", ".yaml", ".yml", ".txt", ".py"}

# 故意不钉的:`npx tsc` 走的是本地 node_modules/.bin 的 TypeScript,
# 而 npm 上的 `tsc` 是无关的废弃包(TypeScript 1.x)⇒ 钉了反而装错东西。
SKIP_PACKAGES = {"tsc"}

# 这些 flag 表示「只跑本地已装的,别装」—— 此时包名后跟的版本必须和本地装的一致,
# 否则 npx 直接报 "not found"。`npx --no-install playwright-core` 就是这种:
# 钉成 playwright-core@1.65.2 反而会让脚本挂掉。
LOCAL_ONLY_FLAGS = {"--no", "--no-install", "--no-yes"}

# 英文常用词 —— 这些在 npm 上**真的存在包**(and@0.0.3 / for@0.0.1-dev.0 / so@1.0.1),
# 所以「registry 上查得到」并不能把散文里的 `npx and` 过滤掉。
# 只有这些词会被跳过,其余查不到的包一律当散文处理。
ENGLISH_STOPWORDS = frozenset("""
a about above after again against all also am an and any are aren't as at be because been
before being below between both but by can cannot could couldn't did didn't do does doesn't
doing don't down during each few for from further had hadn't has hasn't have haven't having
he her here hers herself him himself his how i if in into is isn't it its itself just let's
me more most mustn't my myself no nor not of off on once only or other ought our ours
ourselves out over own same shan't she should shouldn't so some such than that the their
theirs them themselves then there these they this those through to too under until up very
was wasn't we were weren't what when where which while who whom why with won't would
you your yours yourself yourselves add get give go help keep let look make move put read
run see set show start stop take tell try turn use work write
""".split())

# npx 后面可以跟 flag:`npx --yes foo`
NPX_RE = re.compile(
    r"npx\s+"
    r"((?:--?[\w-]+(?:=[^\s]+)?\s+)*)"
    r"((?:@[a-z0-9-*~][a-z0-9-._~]*/)?[a-z0-9-*~][a-z0-9-._~]*)"
    r"(@[^\s'\"`)\],;]+)?"
)

SEMVER_RE = re.compile(r"^@\d+\.\d+\.\d+")
MAJOR_RE = re.compile(r"^@\d+$")


class Registry:
    """npm registry 查询 + 版本缓存(同一进程内只查一次每个包)。"""

    def __init__(self) -> None:
        self._cache: dict[str, str | None] = {}

    def latest(self, pkg: str) -> str | None:
        if pkg in self._cache:
            return self._cache[pkg]
        url = f"https://registry.npmjs.org/{pkg.replace('/', '%2f')}/latest"
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "claude-code-local"})
            with urllib.request.urlopen(req, timeout=25) as resp:
                data = json.loads(resp.read())
            ver = data.get("version") or None
        except (urllib.error.URLError, TimeoutError, ValueError, OSError):
            ver = None
        self._cache[pkg] = ver
        return ver

    def exists(self, pkg: str) -> bool:
        """registry 上有没有这个包 —— 用来把散文里的 `npx and` 过滤掉。"""
        return self.latest(pkg) is not None


def iter_files(root: pathlib.Path) -> list[pathlib.Path]:
    out: list[pathlib.Path] = []
    for path in root.rglob("*"):
        if not path.is_file() or path.suffix.lower() not in TEXT_EXT:
            continue
        if SKIP_DIRS & set(path.parts):
            continue
        rel = path.relative_to(root).as_posix()
        if any(rel.startswith(prefix) for prefix in SKIP_REL_PREFIXES):
            continue
        out.append(path)
    return out


def classify(pkg: str, version: str | None) -> str:
    """→ 'pinned' | 'major' | 'latest' | 'unpinned'"""
    if version is None:
        return "unpinned"
    if SEMVER_RE.match(version):
        return "pinned"
    if MAJOR_RE.match(version):
        return "major"
    if version == "@latest":
        return "latest"
    return "unpinned"


def scan(root: pathlib.Path, registry: Registry) -> tuple[list[dict], list[dict], list[dict], list[dict]]:
    """→ (需要修的, 已钉的, 只钉 major 的, 跳过的)"""
    todo: list[dict] = []
    pinned: list[dict] = []
    major: list[dict] = []
    skipped: list[dict] = []
    for f in iter_files(root):
        try:
            text = f.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        if "npx " not in text:
            continue
        for m in NPX_RE.finditer(text):
            flags, pkg, version = m.group(1), m.group(2), m.group(3)
            line = text.count("\n", 0, m.start()) + 1
            rec = {"file": str(f), "line": line, "pkg": pkg, "version": version,
                   "flags": flags, "match": m.group(0)}
            if pkg in SKIP_PACKAGES:
                skipped.append({**rec, "why": "本地二进制,不是 npm 包"})
                continue
            if pkg.lower() in ENGLISH_STOPWORDS:
                skipped.append({**rec, "why": "英文常用词(npm 上碰巧有同名包)"})
                continue
            if LOCAL_ONLY_FLAGS & set(flags.split()):
                skipped.append({**rec, "why": "只跑本地已装的,不能加版本号"})
                continue
            kind = classify(pkg, version)
            if kind == "pinned":
                pinned.append(rec)
                continue
            if kind == "major":
                major.append(rec)
                continue
            if not registry.exists(pkg):
                skipped.append({**rec, "why": "registry 上没有这个包(散文)"})
                continue
            rec["target"] = registry.latest(pkg)
            todo.append(rec)
    return todo, pinned, major, skipped


def apply(root: pathlib.Path, todo: list[dict]) -> tuple[int, int]:
    # 同一个文件里同一个包只处理一次:重复的 record 会把已经钉好的
    # `npx pkg@1.2.3` 再匹配一遍(替换成同样的文本)⇒ 计数虚高。
    by_file: dict[pathlib.Path, dict[str, dict]] = {}
    for rec in todo:
        by_file.setdefault(pathlib.Path(rec["file"]), {}).setdefault(rec["pkg"], rec)

    nfiles = nrepl = 0
    for path, by_pkg in by_file.items():
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        original = text
        # 长包名优先,避免 `npx foo` 先替换掉 `npx foo-bar` 的前缀
        for rec in sorted(by_pkg.values(), key=lambda r: -len(r["pkg"])):
            pattern = re.compile(
                r"npx\s+" + re.escape(rec["flags"]) + re.escape(rec["pkg"]) + r"(?:@[^\s'\"`)\],;]+)?"
            )
            replacement = f"npx {rec['flags']}{rec['pkg']}@{rec['target']}"
            text, cnt = pattern.subn(replacement, text)
            nrepl += cnt
        if text != original:
            path.write_text(text, encoding="utf-8")
            nfiles += 1
    return nfiles, nrepl


def main() -> int:
    ap = argparse.ArgumentParser(description="给 npx 调用钉版本")
    ap.add_argument("--root", default=str(DEFAULT_ROOT), help="要扫的目录(默认 ~/.claude/skills)")
    ap.add_argument("--check", action="store_true", help="只报不改")
    ap.add_argument("--apply", action="store_true", help="钉死版本")
    args = ap.parse_args()

    if not args.check and not args.apply:
        ap.error("--check 与 --apply 至少给一个")

    root = pathlib.Path(args.root).expanduser()
    if not root.is_dir():
        print(f"✗ 目录不存在:{root}", file=sys.stderr)
        return 2

    registry = Registry()
    todo, pinned, major, skipped = scan(root, registry)

    if todo:
        print(f"未钉版本 {len(todo)} 处:")
        seen: dict[str, int] = {}
        for rec in todo:
            seen[rec["pkg"]] = seen.get(rec["pkg"], 0) + 1
        for pkg, cnt in sorted(seen.items(), key=lambda kv: -kv[1]):
            sample = next(r for r in todo if r["pkg"] == pkg)
            print(f"  {pkg:<28} ×{cnt:<4} → @{sample['target']:<12} 例:{sample['file']}:{sample['line']}")

    if major:
        print(f"\n只钉了 major(有意为之,不动) {len(major)} 处:")
        for rec in major[:10]:
            print(f"  {rec['pkg']}{rec['version']}  {rec['file']}:{rec['line']}")

    if skipped:
        by_why: dict[str, int] = {}
        for rec in skipped:
            by_why[rec["why"]] = by_why.get(rec["why"], 0) + 1
        print(f"\n跳过 {len(skipped)} 处:")
        for why, cnt in sorted(by_why.items(), key=lambda kv: -kv[1]):
            print(f"  {cnt:>4} × {why}")

    print(f"\n已钉 semver:{len(pinned)} 处")

    if args.check:
        return 1 if todo else 0
    if not todo:
        print("没有要改的")
        return 0
    nfiles, nrepl = apply(root, todo)
    print(f"✓ 改了 {nrepl} 处,{nfiles} 个文件")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
