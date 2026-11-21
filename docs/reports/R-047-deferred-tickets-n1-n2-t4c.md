# R-047 — 上一轮遗留的三项(T4c / N1 / N2)收口

**轮次**:2026-11-20 通读全项目轮
**集成分支**:`audit-2026-11-20`

上一轮(2026-11-13/16)以「**未能证伪**」或「**依赖跨文件 API 变更**」为由把这三项挂在
§8「未完成项(诚实清单)」里,本轮把它们**逐一查清并修掉** —— 查清的意思是:要么给出可复现的
失败场景(那就修),要么说明它到底为什么无害(那就正式关掉)。

## 1. T4c —— 主题下拉框会**显示旧主题**(真缺陷,已修)

**位置**:`crates/exam-app/src/ui/settings.rs` 的主题 `<select>`

**机制**:原来只给每个 `<option>` 打 `selected:` 属性。按 HTML 规范,`selected` 属性改的是
**defaultSelected**(默认选中项),**不是**当前的选中项 —— 用户点过一次之后,浏览器就不再跟随
它变化。而这个 `<select>` 旁边正好有一个「↻」按钮(`theme()` 直接改 signal),于是:

> 点「↻」→ 主题真的变了 → **下拉框还显示旧的那一项** ⇒ 下拉框在说谎。

**修法**:给 `<select>` 加上 `value: theme().as_str()`(受控写法),让下拉框的当前值**绑到状态上**;
`option` 上的 `selected:` 保留(首屏 SSR 用)。

**测试**:`theme_select_reflects_the_current_theme` —— 断言的是 **`<select>` 自己的开标签**
带 `value="dark"`,不是断言整段 HTML 里出现过 `value="dark"`。

> 这条断言第一版写错了:整段 HTML 里 `value="dark"` **本来就有**(`<option value="dark">`),
> 于是断言恒绿 —— 空断言。改成只看 select 开标签后才有牙齿。
> 去掉绑定的实测输出:
> `select 开标签 = style="flex:1;" value=""` → FAILED ✓

## 2. N1 —— `use_navigator()` 在 onclick 里调(已修,行为不变)

**位置**:`crates/exam-app/src/ui/shell.rs`

**机制**:hook 必须在**渲染期**调用。在事件回调里调它,依赖「事件处理时恰好还在该元素的 scope 上」
这个隐含前提(Dioxus 0.7 成立,但不是契约)。仓库自己的写法(`router.rs`)就是在渲染期取。

**修法**:渲染期取一次 `let nav = use_navigator();`,闭包捕获它。**行为不变**,但不再依赖那个隐含前提。

**测试**:`shell_renders_navigation_with_navigator_taken_at_render_scope` —— 用 `dioxus-ssr` 把
`Router::<Route>` 渲染出来,断言导航按钮在。这条测试在旧实现下**也会绿**(旧实现渲染期根本不调这个 hook),
它证明的是「挪完之后 Shell 仍渲染得出来」=「App 起得来」。

## 3. N2 —— 「全部清空」一次误点就抹掉整本错题(真缺陷,已修)

**位置**:`crates/exam-app/src/ui/wrong.rs` + `crates/exam-app/src/wrongbook.rs`

**两个问题**:

1. **没有二次确认**。按钮一按,`state.wrong_book.clear()` 直接执行 —— 不可撤销的批量删除,
   一次误点就没了。仓库自己的规矩:「不许偷懒的地方:……防止数据丢失的错误处理」。
2. **写盘失败被吞掉**。旧的 `WrongBookStore::clear()` 在 `persist` 失败时只 `tracing::error!`
   记一笔就返回 —— 界面完全看不见「没清掉」,用户以为清空了,重启后错题又全回来了。

**修法**:

- `WrongBookStore::clear()` 改返回 `Result<(), String>`(这正是上一轮记下的「跨文件 API 变更」)。
  写盘失败时**内存保持原样**(磁盘与内存一致),并且**必须返回 Err**。
- UI 分两步:第一次点「全部清空」只**亮出确认条**;「确认清空」才真清;失败时把错误显示出来。

**测试**:`clear_reports_write_failure_and_keeps_memory_intact` —— 把所在目录置为只读(原子写要在
同目录建临时文件,建不了 ⇒ 写盘失败),断言 `clear()` 返回 `Err` **且**内存里的条目还在。

## 4. 验收

```bash
cargo test --locked --workspace     # 275 passed(engine 195 / app 67 / cli 13),0 failed
cargo clippy --workspace --all-targets -- -D warnings   # exit 0
cargo fmt --all -- --check                              # exit 0
bash scripts/dump_parity.sh <root> /tmp/x               # rc=0(题库 0/1768 · 卡片 0/1278 · 答案 0/193)
```

测试数 272 → **275**(+3:Shell SSR · 主题下拉框 · 清空写盘失败)。

## 5. 一条方法论

这三项里,有**两项**(T4c、N2)上一轮判为「未能证伪」,本轮却都证伪成功了 —— 差别在于**这次有人
真的去操作了那条路径**,而不是从代码上推断。N2 的第二个问题(写盘失败被吞)甚至在上一轮的记述里
都没有出现过:它是顺着 N2 的 API 变更往下读时**顺带发现的**。
