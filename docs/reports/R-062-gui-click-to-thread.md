# R-062 —— GUI 点击链路测试:「点击 → 线程 → 结果回 UI」(U5)

- **日期**:2026-11-25
- **ticket**:U5(计划 `docs/plans/2026-11-24-full-project-audit.md`)
- **状态**:🔶 **部分完成** —— 我们自己写的那一环(点击 → 后台线程 → 结果回 UI)已有
  **4 条自动化测试**;DOM 事件派发那一环**公开 API 走不到**,已如实记在 §4
- **改动文件**:
  `crates/exam-app/src/background.rs`(新)· `crates/exam-app/src/ui/settings.rs` ·
  `crates/exam-app/src/main.rs` · `crates/exam-app/Cargo.toml`

---

## 1. 缺口是什么

上一轮(R-048)只做了**首启动**的手工烟测。计划里 U5 写的是「DOM 点击 → 线程」
那一环 —— 具体指设置页那个「重建索引」按钮:

```rust
// crates/exam-app/src/ui/settings.rs(改之前的 onclick)
onclick: {
    rebuilding.set(true);
    rebuild_msg.set(Some("重建中…".into()));
    let (tx, rx) = oneshot::channel::<String>();
    std::thread::Builder::new().name("manual-rebuild".into()).spawn(move || {
        let msg = match state_bg.rebuild_index(&root, &dbp) { … };
        let _ = tx.send(msg);
    })?;
    dioxus::prelude::spawn(async move {
        let msg = rx.await.unwrap_or_else(|_| "重建线程异常退出".into());
        rebuild_msg.set(Some(msg));
        rebuilding.set(false);
    });
}
```

这段逻辑**一条测试都没有**。原因很具体:

- GUI 的测试方式是 `dioxus-ssr`:建 `VirtualDom` → `rebuild_in_place()` → `render(&dom)`
  → 断言 HTML 字符串。**SSR 只渲染 HTML,不派发 DOM 事件** —— 所以
  `onclick` 里的代码**在测试里根本不会执行**;
- 于是「点一下到底会不会起线程?结果回不回来?线程起不来怎么办?」全靠人肉。

## 2. 修法:把「起线程 → 干活 → 送回结果」抽成可测的函数

新模块 `crates/exam-app/src/background.rs`:

```rust
pub enum BackgroundResult {
    Done(String),          // 线程正常跑完
    SpawnFailed(String),   // 线程没能启动
    Lost,                  // 线程启动了,但没能把结果送回来(work panic 了)
}

pub async fn run_in_background<F>(thread_name: &str, work: F) -> BackgroundResult
where F: FnOnce() -> String + Send + 'static
```

`ui/settings.rs` 的 onclick 改成调它 —— **用户能看到的三条文案逐字不变**
(「重建完成:…」「重建线程启动失败:…」「重建线程异常退出」)。

## 3. 测试(4 条,`crates/exam-app/src/background.rs`)

| 测试 | 钉住什么 |
|---|---|
| `work_runs_on_another_thread` | **核心不变量(P1-4)**:工作必须跑在**另一个**线程上。谁把 `work` 挪回调用线程,谁就红。旧实现直接在 UI 线程同步重建 → 窗口全程无响应(拿不到事件、不重绘),而 `rebuilding.set(true)` 与 `set(false)` 在同一个同步回调里、中间没有让出点 → 「重建中…」永远渲染不出来 |
| `result_is_returned_verbatim` | 结果**原样**回来 —— 通道不能吞内容、不能改内容 |
| `a_panicking_worker_is_reported_as_lost` | `work` panic → 结果送不回来 → 必须报 `Lost`,**不能永远挂着**(UI 卡在「重建中…」= 界面死锁) |
| `an_unstartable_thread_is_reported_as_spawn_failed` | 线程**起不来** → 必须报 `SpawnFailed` + 给出人看得懂的原因,不能 panic |

### 顺带修掉的一个真问题

写第 4 条测试时才发现:**`std::thread::Builder::name` 对含内部 NUL 的名字是
**panic**,不是报错**(实测 panic 发生在 `std::thread::Builder::name` 里,连
spawn 都走不到)。

也就是说,如果线程名是运行期算出来的(现在写死成 `"manual-rebuild"` 侥幸没事),
这个函数会**直接把 UI 的事件回调炸掉**。现在 `run_in_background` 自己先查一遍
NUL,把它变成一条正常的失败路径 —— **这个函数永不 panic**(它跑在事件回调里,
panic 会把界面卡死)。

## 4. 仍然没覆盖的:**DOM 事件派发**那一环

「点一下按钮 → 事件回调被调用」这**半步**没法用单测覆盖,原因是**公开 API 走不到**:

- `dioxus_core::VirtualDom::handle_event(name, event, element: ElementId, bubbling)`
  是公开的,能派发事件 —— 但**拿不到元素的 `ElementId`**:
  - `dioxus-ssr` 的渲染结果**不带 `data-dioxus-id`**(grep 0 命中)⇒ 从 HTML 反查不出来;
  - `Runtime::elements` 是 `pub(crate)` ⇒ 没有公开的枚举接口;
  - `ElementNode::mounted_root()` 只给得出**动态根**的 id,而 rsx 里的
    `button` 是**静态模板节点**;
  - 事件是**向上冒泡**的(子 → 父),所以往根元素派发也够不到按钮上的监听器。
- 换句话说:单测能覆盖「回调体干了什么」,**覆盖不了「浏览器有没有把点击送到回调」**
  —— 后者是 Dioxus/blink 桌面运行时的事。

**这个仓库已有的做法**就是手工烟测:R-048 是用户开着 GUI 截图确认的。
所以 U5 这一格是 🔶 **部分** —— 自动化覆盖了我们自己写的那一环,DOM 派发那一环
留给手工烟测(见 §5)。

## 5. 建议的下一步(留给下轮)

1. **手工烟测**:开 app → Settings → 点「重建索引」→ 确认界面先出「重建中…」、
   再出「重建完成:banks=… questions=… cards=… errors=…」。(R-048 同款做法。)
2. 如果要**自动化** DOM 派发,可行路线是给「重建索引」按钮单独拆一个
   `#[component]`,让它成为父 scope 里的**动态根** —— 那样
   `ElementNode::mounted_root()` 就能拿到它的 `ElementId`。
   (代价:为可测性改 UI 结构。**没做** —— 收益不值那个复杂度。)
3. 其余几个 `onclick`(主题切换、保存、自动重建 toggle)不涉及结果回传,
   风险面小得多,暂时不单独抽。

## 6. 复现

```bash
/usr/local/bin/cargo test -p exam-app          # 91 passed(新增 4 条)
/usr/local/bin/cargo test -p exam-app background
```
