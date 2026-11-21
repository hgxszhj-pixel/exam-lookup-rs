# R-048 — GUI 手工烟测:首启动报 `no such table: q`(2026-11-21)

**轮次**:2026-11-20/21 通读全项目轮
**集成分支**:`audit-2026-11-20`

> 这一轮是**用户截图触发的**:用户把 GUI 打开后截了图,问「怎么出现 db 读取错误呀?」
> 前面的 R-046 里记过「本轮没做 GUI 手工烟测」—— 那个缺口正好被这张截图补上了。

## 1. 用户看到的

顶栏一个红 badge「DB: 错误」,Settings 页里一行红字:

```
DB 错误:读取 DB 失败:no such table: q
```

## 2. 根因(两条,叠在一起)

### 2.1 默认 data_root 推导指向一个**哪儿都不存在**的目录

`crates/exam-app/src/state.rs::default_data_root_from` 推导出 `<home>/exam-lookup`,
而被移植的 Python 项目真实位置是 **`<home>/x_videos-dowloads/exam-lookup`**。

这一版推导是上一轮(2026-11-04,H4「路径不再硬编码」)引入的:它把写死的
`/Users/hgxszhj/x_videos-dowloads/exam-lookup` 换成了「从当前用户家目录推导」,
**但漏掉了 `x_videos-dowloads` 这一层** —— 于是推导出的路径不指向任何真实语料。

> 讽刺的是,当时那条测试断言的是「路径里**不得**出现 `x_videos-dowloads`」——
> 把 bug 本身钉成了「正确行为」。本轮把断言改成「必须从当前用户家目录推导出**真实存在**的位置」
> (`home.join("x_videos-dowloads").join("exam-lookup")`)。

### 2.2 首启动不建索引,只把原始 SQL 错误透给用户

`bootstrap_from` 的流程是:`Connection::open(db_path)`(**文件不存在就创建一个空的**)
→ `count_questions()` → `SELECT count(*) FROM q` → 空文件没有 schema ⇒ SQLite 报
`no such table: q` → 直接显示这句原始 SQL 错误。

机器上留下的证据:`~/Library/Application Support/exam-lookup-rs/questions.db` —— **0 字节**,
就是 `Connection::open` 建出来的空壳。

**注意:即使 data_root 是对的,首启动也会这样** —— 因为索引从来没被建过。
用户看到的是一句 SQL 错误,而不是「索引还没建,去点重建」。

## 3. 修法

| | 改动 |
|---|---|
| 2.1 | `default_data_root_from` → `<home>/x_videos-dowloads/exam-lookup`(与 engine/脚本侧的默认一致 —— 本轮已把 `smoke_realdata.rs` / `recall_diff.py` / `dump_parity.sh` 都统一到这一条) |
| 2.2 | bootstrap 先用 `index_table_exists()`(查 `sqlite_master` 有没有 `q` 表)判断:**没有题库表 = 索引尚未建立**,给出可执行提示 ——「索引尚未建立(<db> 里还没有题库表);题库目录也不存在:<data_root> —— 请在 Settings 里点『重建索引』」。**不再把 `no such table: q` 透给用户** |

## 4. 验收

**测试**(新增 1 条 + 改 1 条):
- `missing_index_reports_an_actionable_message_not_a_raw_sql_error` —— 断言消息里
  **不含** `no such table`、且含「索引尚未建立」「重建索引」「题库目录」三个要点
- `default_data_root_is_derived_from_the_current_user_home` —— 断言改成「等于
  `home/x_videos-dowloads/exam-lookup`」(原来断言的是 bug 本身)

**真机 GUI**(修完后重跑 app,截图确认):

```
DB 加载失败:索引尚未建立(/Users/hgxszhj/Library/Application Support/exam-lookup-rs/questions.db
里还没有题库表) —— 请在 Settings 里点『重建索引』 —— 请到 Settings 确认路径。
```

✅ 全量 276 tests 通过 · clippy 0 · fmt 0。

## 5. 这次 GUI 烟测**没做到**的部分(如实记)

- **没能点完整个流程**(Settings → 『重建索引』→ 状态变 Ready)。本会话里 Dioxus 的窗口
  在 WindowServer 上**不属于任何 Space**(WindowServer 只暴露了一个 500×500 的占位窗口),
  cua 的窗口级寻址(ax / px)都被拒,桌面级点击也落不到那个窗口上。
- 所以**「重建索引」按钮在真机上点得动、点完确实建出索引**这件事,本轮**没有**端到端验证过。
- **补法(无头)**:查代码时发现这条链路的**成功路径根本没有测试** —— 此前只测了「锁」(并发)
  与「分类器」(`classify_rebuild_result`),**「重建成功 → 索引可检索」这条主路径是空的**。
  于是补了 `state::tests::rebuild_success_makes_the_index_queryable_and_status_ready`:
  造一个最小合法题库 → bootstrap(此时状态应是「索引尚未建立」)→ 调 `rebuild_index`
  (按钮在后台线程里做的同一件事)→ 断言 `stats.questions == 1`、状态变 `Ready{n}`、
  且**检索真的查得到那道题**(换了连接 ≠ 换了数据,所以最后这条断言才是关键)。
  注入「索引建到了别的文件」⇒ 该测试转红 ⇒ 有牙齿。
  剩下没覆盖的只有「DOM 点击 → 线程」那一层。
- 留给下一轮的第一件事:在**能拿到窗口焦点**的会话里,把「Settings → 重建索引」点一遍。

## 6. 一条教训

这次能抓到它,靠的是**人看了一张截图**。前面 5 个分片的代码审计 + 2 个 code-review 轴
全都没发现「默认路径指向一个不存在的目录」和「首启动不建索引」——
因为这两个缺陷都**不违反任何契约**:类型对、测试全绿、clippy 干净、SSR 渲染正常。
它们只在**真机首次打开**时才现形,而真机是唯一能看见「用户第一眼看到什么」的地方。
