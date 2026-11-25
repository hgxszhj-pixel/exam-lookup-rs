# R-061 — exam-app crate 逐文件通读审计(第二轮)

**轮次**:2026-11-24 通读全项目轮(U1)
**分支**:`audit/u1-app-crate-audit`(基于 `bd1e0d2`)
**范围**:`crates/exam-app/**` 全部 17 个 `.rs` 文件,5669 行
**性质**:只读审计 —— **审计 agent 本身没有改任何生产代码**,唯一的临时改动是两条用于验证的探针测试,
跑完已 `git checkout` 还原(工作树干净)。

---

## 0.0 集成方的修复状态(2026-11-25)

审计 agent 只出报告;**集成方**在合入后当场修了 4 条,其余 9 条列在
`docs/plans/2026-11-24-full-project-audit.md` §5.2 待用户审核。

| 编号 | 状态 | 修法 |
|---|---|---|
| **F1**(高) | ✅ **已修** | `submit_page` 里造 marks 的逻辑抽成纯函数 `page_marks(questions, picked, wrong_ids)` —— 一轮算完,**结构上**不再有「两轮互相覆盖」。配 3 条回归测试(答错 / 答对 / 没作答)。**反证**:把 `page_marks` 改回旧的两轮写法,`a_wrong_answer_is_not_marked_as_correct` 实测 rc≠0(断言 `Some(&false)` 拿到 `Some(&true)`) |
| **F2**(高) | ✅ **已修** | `ui/ssr_dump.rs` 不再自己抄夹具,改用共享的 `ui/test_support::{fixture_state, render_page}` —— 抄漏 `wrong_book_path` 的那份删掉 |
| **F5**(中) | ✅ **已修** | 勾选「自动重建」改用 `sync_watcher(next)`(停旧起新)而不是 `ensure_watcher()`(不跟改过的 data_root 走) |
| **F9 / F10**(低) | ✅ **已修** | 夹具的 TempDir 改成 `Box::leak`(不再提前 drop);`ssr_dump` 的重复夹具删除(同 F2) |
| F3 / F4 / F6 / F7 / F8 / F11 / F12 / F13 | ⏳ **待审核** | 见计划文件 §5.2 —— 每条都写了「为什么本轮没修」和「建议怎么修」 |

---

## 0. 这一轮是怎么做的(诚实说明)

上一轮(R-046)对 `exam-app` 的覆盖是**模式扫描**(grep `unwrap`/`expect`/吞错)+ 重点区域抽读,
`ui/{ask,shell,settings,cards,wrong}.rs` 明确「只做了模式扫描」(`docs/reports/R-046-app-crate-audit.md` §3)。
这一轮**逐文件读完**了 17 个文件,并对其中两条最可疑的结论做了**可执行的验证**:

| 手段 | 目的 | 结果 |
|---|---|---|
| 在 `ui/practice.rs` 临时加一条测试,直接调 `submit_page()` 后断言 `graded` map | 验证「答错的题被标成答对」 | **红**:`left: Some(true), right: Some(false)` ⇒ **F1 成立** |
| 在 `ui/wrong.rs` 临时加一条探针,对比「渲染期读过的 signal」与「只写不读的 signal」 | 验证「删除按钮不触发重渲染」 | 探针**不成立**:SSR 的 `rebuild_in_place()` 每次都无条件重渲染(用「完全不含 signal」的组件做对照组确认了),因此 SSR 虚拟 DOM **无法**复现桌面端「只重渲染 dirty scope」的行为 ⇒ F8 只能靠源码推导 + 框架文档,**未能实跑复现** |

除此之外全部是逐行阅读 + 与 `exam-engine` 的接口对照。
下面每条发现都标了「位置 / 触发条件 / 后果 / 证据 / 建议修法」,以及**证据等级**
(🟢 实跑验证过 · 🟡 源码推导 + 框架行为可查证 · 🔵 纯代码走查)。

---

## 1. 高危

### F1 [严重度: 高] 练习页把**每一道已作答的题**都标成「✓ 答对」

- **位置**:`crates/exam-app/src/ui/practice.rs:268-285`(标记构造)、`crates/exam-app/src/ui/practice.rs:457-472`(渲染)
- **触发条件**:在 Practice 页答任意一题(哪怕答错)后点「提交本页 (Enter)」。**不需要任何特殊条件 —— 每一次提交都会踩到。**
- **后果**:题号旁的判定角标**永远是「✓ 答对」**,答错的题也显示答对。
  用户看不出哪题错了 → 练习/复习的价值归零。(得分数字 `本页 r/t` 是对的,因为它来自 `grade_page` 的返回值,不受影响 —— 所以「分数对、每题判定全错」这种自相矛盾的画面正是这个 bug 的现场。)
- **证据**:🟢 **实跑验证过**。临时测试直接调 `submit_page()` 后断言 `graded.get("q1")`:

  ```
  assertion `left == right` failed: 答错的题必须标成 false(UI 才显示『✗ 答错』)
    left: Some(true)
   right: Some(false)
  ```

  根因是 `marks` 这个 `HashMap` 被**第二个循环覆盖**:

  ```rust
  // crates/exam-app/src/ui/practice.rs:268-284
  let mut marks: HashMap<String, bool> = HashMap::new();
  for (q, pick) in wrong {
      marks.insert(q.id.clone(), false);        // ← 答错的题:false
      let wb = state.wrong_book.add(&q.id, &q.src, &q.stem, &pick);
      msg.push_str(&format!("; {}", wrong_answer_message(&q.correct, &pick, wb)));
  }
  for q in &qs[start..end] {
      if ui.picked.read().contains_key(&q.id) {
          marks.insert(q.id.clone(), true);     // ← 同一个 id 又被写成 true
      }
  }
  ui.graded.write().extend(marks);             // ← extend 也会覆盖同名键
  ```

  第二个循环对**所有已作答的题**(包括刚才判错的)无条件写 `true`,把 `false` 盖掉了。
  渲染端 `let verdict = graded.read().get(&q.id).copied();`(practice.rs:458)拿到的因此恒为 `Some(true)`。
- **建议修法**:第二个循环改成按真实判定写标记 —— `marks.insert(q.id.clone(), is_correct(&q.correct, pick, &q.qtype));`
  (或者干脆只保留第一个循环的 `false`,把「已答且判对」的题用 `is_correct` 补上)。
  **同时补一条测试**:断言 `submit_page` 之后 `graded` 里答错的题是 `false` —— 现在 `grade_page` 有测试(883 行),
  但 `submit_page` 里的 `marks` 构造**完全没有被测到**,这就是它能活到现在的原因。

### F2 [严重度: 高] `ui/ssr_dump.rs` 的夹具仍然指向**用户的真实错题本**

- **位置**:`crates/exam-app/src/ui/ssr_dump.rs:13-21`(夹具)、`crates/exam-app/src/state.rs:256-259`(回落到默认路径)、
  `crates/exam-app/src/wrongbook.rs:101-124`(损坏即改名)
- **触发条件**:`SSR_DUMP_DIR=/tmp/x cargo test -p exam-app ui::ssr_dump`
  —— **这个用法就写在 `ui/ssr_dump.rs` 的模块注释里**(第 3 行),是官方推荐的跑法。
  此时 `fixture_state()` 造出的 `AppSettings` **没有 `wrong_book_path`**,
  于是 `bootstrap_from` 走 `None => WrongBookStore::load_or_default()`,
  加载 `~/Library/Application Support/exam-lookup-rs/wrong.json`。
  **如果那个文件恰好损坏,`load_from` 会把它 `rename` 成 `wrong.json.corrupt`** —— 用户的真实文件被挪走。
- **后果**:动用户的真实数据(与 R-056 同款事故)。今天没出事,**只因为这台机器的 `wrong.json`
  恰好是合法的**(`{"entries": []}`,19 字节,已实测)—— **那是运气,不是设计**。
  危险恰好显形在「用户最需要保住错题历史」的时刻。
- **证据**:🔵 代码走查(链路是确定的,不需要跑):

  ```rust
  // ui/ssr_dump.rs:13-21 —— 注意没有 wrong_book_path
  fn fixture_state() -> AppState {
      let dir = tempfile::tempdir().expect("tempdir");
      let settings = AppSettings {
          data_root: dir.path().to_path_buf(),
          db_path: dir.path().join("test.db"),
          ..Default::default()          // ← wrong_book_path = None
      };
      AppState::bootstrap_from(settings)
  }
  // state.rs:256-259 → None => WrongBookStore::load_or_default()
  // wrongbook.rs:92-94  → load_from(dirs::data_dir()/exam-lookup-rs/wrong.json)
  // wrongbook.rs:106-124 → LoadOutcome::Corrupt => park_corrupt(&path) => fs::rename
  ```

  R-056 修的时候把 `state.rs` / `wrongbook.rs` / `ui/{wrong,test_support}.rs` / `app.rs` / `ui/settings.rs` 全都改了,
  **唯独漏了 `ui/ssr_dump.rs`** —— 它自己又抄了一份夹具(见 F10)。
- **建议修法**:`ssr_dump.rs` 的 `fixture_state()` 补上 `wrong_book_path: Some(dir.path().join("wrong.json"))`;
  更好的做法是直接删掉它那份夹具,改用 `ui::test_support::fixture_state()`(见 F10)。

---

## 2. 中危

### F3 [严重度: 中] 错题本「单条删除」写盘失败时,用户看不到任何提示

- **位置**:`crates/exam-app/src/wrongbook.rs:174-185`、`crates/exam-app/src/ui/wrong.rs:126-134`
- **触发条件**:错题本所在目录/文件不可写(只读目录、磁盘满、权限被改),用户点某一条右侧的「删除」。
- **后果**:删除**没有持久化**,但界面里也**一个字都不说** —— 用户以为删掉了,重启后条目又回来。
  (`tracing::error!` 只进 stdout,GUI 里看不见。)
- **证据**:🟡 代码走查。`clear()` 已经被 R-028/N2 改成返回 `Result` 并在 UI 上报错,
  **但同一条链路上的 `remove()` 没跟上**:

  ```rust
  // wrongbook.rs:174-185 —— 返回 (),失败只记日志
  pub fn remove(&self, qid: &str) {
      let Ok(mut g) = self.inner.write() else { tracing::error!(...); return; };
      let mut next = (*g).clone();
      next.remove(qid);
      match self.persist(&next, "remove") {
          Ok(()) => *g = next,
          Err(e) => tracing::error!(error = %e, "错题本写盘失败:删除未持久化"),  // ← 用户看不见
      }
  }
  // ui/wrong.rs:130 —— 返回值被整个丢掉
  state.wrong_book.remove(&qid);
  ```

  对照 `clear()`(wrongbook.rs:194-201)返回 `Result<(), String>`,`ui/wrong.rs:77` 把错误塞进 `error_msg` 显示出来。
- **建议修法**:把 `WrongBookStore::remove` 改成 `-> Result<(), String>`(与 `clear` 对齐),
  `ui/wrong.rs` 在 `Err` 时写 `error_msg`,和「清空」走同一套提示。

### F4 [严重度: 中] 勾上「自动重建」后 watcher 起不来,界面照样说「已启用」

- **位置**:`crates/exam-app/src/ui/settings.rs:142-169`
- **触发条件**:勾选「data_root 变化时自动重建索引」,而此时 `settings.data_root` 指向的目录**不存在**
  (或监听初始化失败)。这是很常见的场景:用户改了题库目录还没建好。
- **后果**:checkbox 显示为已勾选,副标题写着「已启用 — 监听 data_root 文件变化(300ms debounce)」,
  **但 watcher 从来没跑起来**;文件变化不会触发任何重建。用户以为在自动同步,其实索引永远是旧的。
- **证据**:🟡 代码走查。错误被 `let _ =` 整个丢掉:

  ```rust
  // ui/settings.rs:150-156
  std::thread::spawn(move || {
      if next {
          let _ = state_bg.ensure_watcher();   // ← Err 被丢掉,连日志都没有
      } else {
          state_bg.stop_watcher();
      }
  });
  ```

  而 `AppState::is_watcher_enabled()`(`state.rs:568-571`)带着
  `#[allow(dead_code)] // 目前只有 state.rs 自己的测试在用;ui/ 未接入` —— **UI 从来不查真实状态**,
  副标题用的是本地 signal `auto_rebuild()`(settings.rs:164)。
- **建议修法**:后台线程里 `if let Err(e) = ensure_watcher() { /* 记日志 + 把失败回报给 UI */ }`,
  并让副标题显示 `state.is_watcher_enabled()` 的真实值(需要把 `is_watcher_enabled` 接到 UI 上,顺带去掉那个 `#[allow(dead_code)]`)。

### F5 [严重度: 中] 勾选「自动重建」监听的是**已保存的旧** data_root;`ensure_watcher` 与 `sync_watcher` 语义不一致

- **位置**:`crates/exam-app/src/ui/settings.rs:142-158`(checkbox 路径)、`crates/exam-app/src/ui/settings.rs:198-202`(保存路径)、
  `crates/exam-app/src/state.rs:497-533`(`ensure_watcher`)、`crates/exam-app/src/state.rs:583-592`(`sync_watcher`)
- **触发条件**:在 Settings 里把 `data_root` 改成新目录,**不点「保存」**,只勾上「自动重建」。
- **后果**:watcher 起来后监听的是 **settings 里那个旧的、已保存的 data_root**
  (`ensure_watcher` 在 `state.rs:508-511` 读的是 `self.settings.data_root`,不是输入框里的值),
  而界面上写的是新路径。用户以为在盯新目录,实际在盯旧目录 —— 新目录里的题库变化**不会**触发重建。
- **证据**:🟡 代码走查。两条路径语义不同:

  ```rust
  // ui/settings.rs:152 —— checkbox 路径:ensure_watcher(幂等;已在跑就直接 no-op)
  let _ = state_bg.ensure_watcher();

  // ui/settings.rs:202 —— 保存路径:sync_watcher(总是 stop + 重新起,路径会跟着变)
  std::thread::spawn(move || watcher_state.sync_watcher(auto));
  ```

  `ensure_watcher` 的幂等检查在 `state.rs:502-505`(`if slot.is_some() { return Ok(()) }`),
  所以「checkbox 从关到开」这条路径**不会**把 watcher 挪到新路径。
  `sync_watcher`(`state.rs:583-592`)才是「路径可能变了 → 强制重启」的那条路。
- **建议修法**:checkbox 路径改用 `sync_watcher(next)`(语义与保存路径一致);或者让 `ensure_watcher`
  显式接受目标路径,不要隐式读全局 settings。

### F6 [严重度: 中] 错题本里的 `correct_answer` **永远是空字符串**(导出 JSON 里也是)

- **位置**:`crates/exam-app/src/wrongbook.rs:56-63`(唯一写入点)、`crates/exam-app/src/wrongbook.rs:21-29`(字段定义)
- **触发条件**:答错任意一题 → 进错题本 → 点「导出 JSON」写 `~/Desktop/exam-wrong.json`。
- **后果**:导出文件里每条目的 `"correct_answer": ""` —— **用户拿到手的是一份没有正确答案的错题本**,
  而「正确答案」恰恰是复习时最需要的那一栏。(GUI 列表页也没显示它,所以在界面上看不出来。)
- **证据**:🟡 代码走查。全仓只有一处给 `correct_answer` 赋值,永远是空串:

  ```rust
  // wrongbook.rs:56-63
  let entry = WrongEntry {
      question_id: qid,
      src: src.into(),
      question: question.into(),
      correct_answer: String::new(),   // ← 简化版:不在此层查 DB 拿
      my_answer: my,
      timestamp: now,
  };
  ```

  调用方 `ui/practice.rs:274` 手里**有**正确答案(`q.correct`),却没传进来:
  `state.wrong_book.add(&q.id, &q.src, &q.stem, &pick)` —— `WrongBookStore::add` 的签名里压根没有这一项。
- **建议修法**:给 `WrongBook::add` / `WrongBookStore::add` 加一个 `correct: &str` 参数,
  `ui/practice.rs:274` 把 `&q.correct` 传进去;老文件缺该字段时用 `#[serde(default)]` 兼容。

### F7 [严重度: 中] 带 `fsync` 的写盘在 **UI 线程**上做

- **位置**:`crates/exam-app/src/ui/practice.rs:274`(判分入库)、`crates/exam-app/src/ui/wrong.rs:33`(导出)、
  `crates/exam-app/src/ui/settings.rs:192`(保存设置)
- **触发条件**:练习页一页提交里有 2~5 道错题(每道错题一次写盘);或点「导出 JSON」;或点「保存」。
- **后果**:窗口卡住。`atomic_write::write_atomic` 的契约是 `write_all` → **`sync_all`** → `rename` → **目录 `sync_all`**,
  一次写至少 2 次 fsync;错题本写入还要先 `probe_intact` 把整个文件读一遍、
  并把整个错题本**克隆 + 序列化**一遍。一页 5 道错题 = 5 次「读全文件 + 序列化全量 + 2 次 fsync」。
  这与本仓自己的规矩冲突:搜索(M4)和索引重建(P1-4)当初就是因为「在 UI 线程同步做 IO」才被搬到后台线程的。
- **证据**:🟡 代码走查。`ui/practice.rs:274` 在 onclick 回调里同步调用:

  ```rust
  // ui/practice.rs:270-279(在 onclick → submit_page 的同步栈上)
  for (q, pick) in wrong {
      marks.insert(q.id.clone(), false);
      let wb = state.wrong_book.add(&q.id, &q.src, &q.stem, &pick);  // ← 同步 fsync 写盘
      ...
  }
  // wrongbook.rs:159-168 → write_book_atomic → probe_intact(读全文件)+ write_atomic(2×fsync)
  ```

  对照:`ui/settings.rs:234-251` 的「重建索引」就明确放到了后台 OS 线程,
  `ui/common.rs` 的搜索也在后台线程 —— 这三处是漏网的。
- **建议修法**:判分入库改成「先在内存里算好,再由后台线程落盘」,或至少把 `WrongBookStore::add/remove/clear`
  的写盘部分挪到后台线程(UI 侧立刻更新内存视图,写盘失败再回报)。

### F8 [严重度: 中] 错题本「删除」按钮大概率**不触发重渲染**(条目留在列表里)

- **位置**:`crates/exam-app/src/ui/wrong.rs:12`(signal 声明)、`crates/exam-app/src/ui/wrong.rs:126-134`(删除按钮)
- **触发条件**:错题本里有条目时,点某一条右侧的「删除」。
- **后果**:条目**确实从磁盘上删掉了**,但**列表里还显示着它**(直到切到别的页再切回来)。
  用户连续点几次「删除」都像没反应。
- **证据**:🟡 **源码推导 + 框架行为可查证(未实跑复现,见 §0 的探针说明)**。

  `refresh` 这个 signal **只被写、从来没在渲染期被读过**:

  ```rust
  // ui/wrong.rs:12
  let mut refresh = use_signal(|| 0usize);
  // ui/wrong.rs:88 / 131 —— 只在事件回调里写
  refresh.set(refresh() + 1);
  ```

  Dioxus 0.7 的响应式是**订阅制**:组件只有在**渲染期读过**某个 signal 时才成为它的订阅者
  (`dioxus-hooks/src/use_signal.rs` 的注释原文:*"any calls to .read() in the body will re-subscribe the component to the signal"*;
  `dioxus-signals` 的 `Signal::set` → `update_subscribers()` → **只**把订阅者标脏)。
  事件回调里 `refresh()` 的那次读发生在 ReactiveContext 之外(`ReactiveContext::current()` 只在渲染期非空),
  因此**不会**建立订阅 ⇒ `set` 标脏了 0 个 scope ⇒
  `VirtualDom::render_immediate` 只重渲染 dirty scope(`dioxus-core/src/virtual_dom.rs:599-622`)⇒ 组件不重渲染。

  内部一致性佐证:**「全部清空」反而会刷新**,因为那条路径顺带写了 `error_msg`(渲染期读过的 signal,settings 见 wrong.rs:106/79),
  顺带把组件标脏了;「删除」这条路径不碰任何被订阅的 signal ⇒ 不刷新。
  这个「清空有效、删除无效」的不对称,正是本条预测的行为。
- **建议修法**:不要用「只写不读的 signal」当刷新开关。两个都行:
  (a) 渲染期读一次 `refresh()`(哪怕 `let _ = refresh();`)以建立订阅;
  (b) 更稳的做法:把错题本条目本身放进一个 `Signal<Vec<WrongEntry>>`,
  删除/清空时更新它,列表直接渲染这个 signal(顺带解决 F3 的提示问题)。

---

## 3. 低危

### F9 [严重度: 低] `ui/test_support.rs` 的夹具在**返回之前**就把临时目录删掉了

- **位置**:`crates/exam-app/src/ui/test_support.rs:24-34`
- **触发条件**:任何一条将来会**写**错题本的测试(现在还没有)调用 `fixture_state()`。
- **后果**:`fixture_with` 里的 `tempfile::tempdir()` 在函数返回时就被 drop ⇒ **临时目录连同里面的
  `test.db` 一起被删掉**,但返回的 `AppState` 里的 `db_path` / `wrong_book_path` 仍指向那个已删除的路径。
  之后任何一次写(比如 `wrong_book.add`)会 `create_dir_all` **把目录重新建出来**,
  而那个 TempDir 已经不存在 ⇒ **没人会再清理它** ⇒ 系统临时目录里留下垃圾。
  现在没出问题,只是因为还没有测试去写它。
- **证据**:🔵 代码走查。

  ```rust
  // ui/test_support.rs:24-34
  fn fixture_with(tweak: impl FnOnce(AppSettings) -> AppSettings) -> AppState {
      let dir = tempfile::tempdir().expect("tempdir");   // ← dir 在函数结束时被 drop
      let settings = tweak(AppSettings { data_root: dir.path().to_path_buf(), ... });
      AppState::bootstrap_from(settings)                  // ← 返回后 dir 就没了
  }
  ```

  (对照组:`state.rs:851-861` 的 `test_state(&dir)` 收的是 `&TempDir`,由调用方持有,生命周期是对的。)
- **建议修法**:让夹具把 `TempDir` 一起返回(或存在 `AppState` 的一个字段里),保证它活到测试结束。

### F10 [严重度: 低] `ui/ssr_dump.rs` 又抄了一份 `fixture_state` / `render_page`,而且去重守卫没盯它

- **位置**:`crates/exam-app/src/ui/ssr_dump.rs:13-32`、`crates/exam-app/src/ui/test_support.rs:14-53`、
  `crates/exam-app/src/ui/dedup_guard.rs:29-37`
- **触发条件**:任何人改动 `ui/test_support.rs` 的夹具/渲染助手时。
- **后果**:`ssr_dump.rs` 的那份副本**就是 F2 的来源**(它少写了 `wrong_book_path`),
  而 R-051 建的 `dedup_guard` 盯着 `WATCHED` 里的 7 个文件,**`ssr_dump.rs` 不在其中** ⇒
  「又抄了一份」这件事守卫看不见。
- **证据**:🔵 代码走查。`dedup_guard.rs:29-37`:

  ```rust
  const WATCHED: [(&str, &str); 7] = [
      ("ask.rs", ASK), ("cards.rs", CARDS), ("common.rs", COMMON),
      ("practice.rs", PRACTICE), ("settings.rs", SETTINGS), ("shell.rs", SHELL),
      ("test_support.rs", TEST_SUPPORT),
  ];   // ← 没有 ssr_dump.rs / wrong.rs / app.rs
  ```

  `ssr_dump.rs:13-32` 的 `fixture_state` / `render_page` 与 `test_support.rs:14-53` 几乎逐字相同。
- **建议修法**:`ssr_dump.rs` 删掉自己那份,改 `use crate::ui::test_support::{fixture_state, render_page};`;
  同时把 `ssr_dump.rs` 加进 `WATCHED`(它自己也得防着别人抄回去)。

### F11 [严重度: 低] 代码注释 / CLAUDE.md 与代码对不上(五处)

- **位置与内容**:
  1. `state.rs:156-162`:注释说「`ui/{ask,shell,settings}.rs` 对本枚举做**穷尽匹配**(无 `_` 兜底臂),
     加变体 = 那三个文件编译不过」。实际上:穷尽匹配现在只存在于 **`ui/common.rs` 的 `DbStatusIndicator`**,
     `ui/ask.rs` 根本不匹配 `DbStatus`。按注释去加变体,会漏掉 `common.rs`。
  2. `state.rs:100-107`:`app_data_dir()` 的注释说「错题本、设置、索引库都放这儿」,
     但设置文件走的是 `default_settings_path()` → **`dirs::config_dir()`**(`state.rs:148-154`),
     跟 `data_dir()` 不是同一个地方。
  3. `wrongbook.rs:1-13`:文件头写「存题目 id + 题干 + 用户答案 + **正确答案** + 时间戳」,
     但正确答案从来不存(见 F6)。
  4. `wrongbook.rs:141-144`:`#[allow(dead_code)] // UI 还没接线:先让「静默变空」这件事可观测`
     —— UI **已经**接线了(`ui/wrong.rs:59-64` 会显示损坏通知,R-024/R-056 补的);
     而且它上面那两段 doc comment 明显是两次编辑叠在一起,读起来像胡话。
  5. `CLAUDE.md`(关于 exam-app 的两段):
     - 「`exam-app` has tests only in `state.rs`, `wrongbook.rs`, and `ui/settings.rs`(`mod ssr_tests`)」
       —— 实际 87 条测试分布在 **10 个文件**里(state / wrongbook / atomic_write / app / ui::{common,ask,cards,practice,wrong,settings,dedup_guard,ssr_dump})。
     - 「`watcher: Arc<Mutex<Option<JoinHandle<()>>>>`」—— 实际是 `Arc<Mutex<Option<WatcherSlot>>>`,
       `WatcherSlot` 带**每代私有**的停止标志(H4 的修复)。按 CLAUDE.md 写代码会以为可以直接 join。
     (注:`CLAUDE.md` 本身有另一个 agent 在刷新,以那边的版本为准;这里只标出「与代码不符」的两处事实。)
- **触发条件**:照注释/文档改代码,或按文档判断某个文件「没有测试」。
- **后果**:照着过期说明改代码会改错文件 / 漏掉真正的耦合点。
- **证据**:🔵 代码走查(逐条比对文件内容)。
- **建议修法**:按上面的清单订正注释;注释只描述**当前**事实,不要留「还没接线」这类会过期的时态。

### F12 [严重度: 低] DB 锁中毒被静默忽略 → 表现为「DB 未就绪」且没有任何原因

- **位置**:`crates/exam-app/src/state.rs:299-301`
- **触发条件**:某个线程在持有 `db` 锁时 panic(锁被 poison)。
- **后果**:`if let Ok(mut g) = db.lock()` 的 `Err` 分支被丢掉 ⇒ `self.db` 永远是 `None` ⇒
  之后所有搜索都返回「DB 未就绪」,**用户和日志都看不到真正的原因**(锁中毒)。
- **证据**:🔵 代码走查。

  ```rust
  // state.rs:299-301
  if let Ok(mut g) = db.lock() {
      *g = Some(c);
  }   // ← Err(Poisoned) 被静默丢弃
  ```

  对照:`db_status_snapshot()`(`state.rs:366-371`)至少回落成 `Unloaded`。
- **建议修法**:`Err(e)` 分支记 `tracing::error!`,并把 `DbStatus::Error("DB 锁中毒:…")` 写进 `db_status`。

### F13 [严重度: 低] 练习页的「✗ 答错」提示不是红色(样式判断永远落空)

- **位置**:`crates/exam-app/src/ui/practice.rs:534-545`
- **触发条件**:提交一页里有错题。
- **后果**:提示语被渲染成**灰色**(`var(--muted)`)而不是红色,「答错」这件事在视觉上不突出。
- **证据**:🔵 代码走查。`last_action` 的文案以「本页 r/t 正确」开头(`practice.rs:269`),
  所以三个分支里的 `msg.starts_with("✓")` / `msg.starts_with("✗")` **永远不成立**,
  只有 `msg.contains("失败")` 那一条能命中(而且它命中的是「错题本写入失败」,不是「答错」)。

  ```rust
  // ui/practice.rs:536-542
  style: if msg.starts_with("✓") { …success… }
         else if msg.starts_with("✗") || msg.contains("失败") { …danger… }
         else { …muted… },     // ← 实际落在这里
  ```

- **建议修法**:用 `msg.contains("✗")`(而不是 `starts_with`)判断,或把「有错」这件事单独用一个 signal 表达。

---

## 4. 逐文件结论

| 文件 | 行数 | 结论 |
|---|---|---|
| `main.rs` | 24 | **干净**。tracing 初始化 + `dioxus::launch`,没有可挑的。 |
| `app.rs` | 134 | **干净**。`AppState::bootstrap` + 全局 CSS + 1 条 SSR 测试;主题 JS 的 `let _ = eval(...)` 已在 R-046 §2 记录,不再重复报。 |
| `router.rs` | 84 | **干净**。5 个路由 + `/:..segments` 404 + `?`/`/` 全局快捷键;`use_navigator` 在渲染期取(符合本仓约定)。 |
| `state.rs` | 1601 | **有问题**:F11(注释漂移 ×2)、F12(锁中毒静默);F4/F5 的根因也在这个文件(`ensure_watcher` 语义、`is_watcher_enabled` 未接 UI)。其余(锁顺序、watcher 代际隔离、原子换连接)**是干净的**,R-046 的结论经复核仍成立。 |
| `atomic_write.rs` | 145 | **干净**。全仓唯一的原子写实现,4 条测试(含 inode 变化的强断言);`state.rs` 与 `wrongbook.rs` 都已归一到它。 |
| `wrongbook.rs` | 578 | **有问题**:F3(`remove` 无用户可见错误)、F6(`correct_answer` 恒空)、F11(注释漂移 ×2)。落盘契约(原子写 + 损坏存证 + 写前复检)本身**是干净的**。 |
| `ui/mod.rs` | 26 | **干净**。只是模块导出与 `#[cfg(test)]` 门控。 |
| `ui/ask.rs` | 77 | **干净**。R-051 之后只是 `SearchPage` 的薄包装,3 条结构断言。 |
| `ui/cards.rs` | 102 | **干净**。同上;浏览模式的 32 条上限与提示文案都在 spec 里。 |
| `ui/common.rs` | 640 | **有问题**:F7(判分写盘在 UI 线程)。`SearchExecutor`(防抖 + 后台线程 + 代际号)与 `DbStatusIndicator` 这两块**是本仓质量最高的部分**,3 条可执行测试分别钉住「不在 UI 线程跑」「连击 5 次只查 1 次」「被取代的请求作废」。 |
| `ui/dedup_guard.rs` | 218 | **有问题**:F10(`WATCHED` 没盯 `ssr_dump.rs`)。守卫本身的思路(读源码文本而不是行为)是对的。 |
| `ui/practice.rs` | 1207 | **有问题**:F1(**高**)、F7、F13。判题纯函数 `is_correct` 的 46 条表驱动 + 5 条 property 测试**很扎实**;问题全在「判完之后怎么把结果显示出来」这一层。 |
| `ui/settings.rs` | 369 | **有问题**:F4、F5、F7。「重建索引」放后台线程那部分是对的(P1-4 的注释把「为什么」写清楚了)。 |
| `ui/shell.rs` | 75 | **干净**。顶栏 + 徽章 + 帮助栏;`use_navigator` 在渲染期取。 |
| `ui/ssr_dump.rs` | 116 | **有问题**:F2(**高**)、F10。这个文件是本轮**最危险的一处**:它是测试代码,但会动用户的真实数据。 |
| `ui/test_support.rs` | 101 | **有问题**:F9(夹具的 TempDir 提前 drop)。R-051 把夹具收到一处是对的。 |
| `ui/wrong.rs` | 172 | **有问题**:F3、F7、F8。损坏通知(R-024/R-056)与两步确认(N2)已经做对了;「单条删除」这条路还差一个重渲染和一个错误提示。 |

---

## 5. 这一轮没做到的 / 说明

1. **没有开窗口做手工烟测**。F8(删除不刷新)靠源码推导 + 框架订阅模型,**没能构造可执行复现**:
   SSR 的 `rebuild_in_place()` 每次都无条件重渲染(已用「完全不含 signal」的对照组确认),
   与桌面端「只重渲染 dirty scope」的行为不同 ⇒ SSR 测不出来。
   **需要一次 GUI 手测确认**:错题本里点「删除」,看条目是否立刻消失;再点「全部清空」,看是否立刻清空
   (按本报告的推导:清空会刷新、删除不会)。
2. **F1 是唯一被实跑验证过的高危项**;验证用的临时测试已删除,工作树干净
   (`git status` 无输出,`cargo test -p exam-app` = 87 passed / 0 failed)。
3. **`exam-engine` 侧只做了接口对照**(schema、索引、`watch()`、`now_secs`),没有重复审 engine 本身。
4. **本报告只列了能说出具体触发场景的条目**。像「`atomic_write` 在 Windows 上 `rename` 不能覆盖已存在文件」
   这类只在非目标平台成立的现象,按「宁可少报」没有列入。
