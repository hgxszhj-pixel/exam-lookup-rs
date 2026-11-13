# Issue tracker — exam-lookup-rs

本仓库**不使用 GitHub Issues**(仓库虽托管在 GitHub、Issues 功能已启用且有标准 labels,但历史上从未开过 issue)。工作项一律以**本地 markdown** 记录,这是仓库自 2026-10 起就在用的约定。

## 工作项在哪

| 类型 | 位置 | 命名 | 含义 |
|---|---|---|---|
| 计划 / 工作项(ticket) | `docs/plans/<YYYY-MM-DD>-<topic>.md` | 文件内用 `T<n>` 编号(如 `T1`、`T4a`) | 一份计划内的可独立领取/验收的工作项 |
| 发现 / 缺陷条目 | `docs/reports/R-<NNN>-<slug>.md` | `R-001` … `R-016` | 一次审计或修复轮次的结果,含复现步骤与 file:line |
| 阶段交接 | `HANDOFF.md` | 按阶段字母命名(A/B/C…Q/S) | 当前封盘状态、已落档阶段、已知阻塞 |

## 编号规则

- **Ticket ID**:`T<n>`,需要拆分时用字母后缀(`T4a`、`T4b`、`T4c`)
- **审计发现 ID**:`P<严重度>-<序号>`,严重度为 `0` / `1` / `2`(`P0-1` = 阻塞级,`P1-3` = 高,`P2-8` = 中)。见 `docs/reports/R-016-code-audit-2026-11-04.md`
- **报告 ID**:`R-<NNN>`,三位递增,不复用

## 怎么算"关闭"

一个 ticket 关闭需**同时**满足:

1. 该 ticket 在计划文件里被标为完成(状态字面量写在计划文件对应条目上)
2. 对应的验收标准**已实跑验证**;凡涉及门禁/判定脚本的改动,必须有一条「能让它红」的用例被实跑确认 rc≠0
3. 涉及缺陷的,在 `docs/reports/` 里有对应条目(含复现步骤与 `file:line`)
4. 代码变更已合入集成分支,且 `cargo test --locked --workspace` 全绿

**不通过**用 PR 自动关闭 —— 本仓库没有用 issue tracker 做这件事,PR 关联靠分支名与 commit message。

## 与 GitHub 的关系

- 远端:`git@github.com:hgxszhj-pixel/exam-lookup-rs.git`(注意是 **pixel** 账号)
- PR 用来合分支,但**不用它来关闭 ticket**
- 推送带 `.github/workflows/` 改动的分支会被 token 的 `workflow` scope 拒绝;根因修复需用户执行 `gh auth refresh -h github.com -s workflow`

## 给 agent 的提示

- 领取工作项前先读 `HANDOFF.md` 的"当前状态"表和 `docs/reports/R-016-*.md`,确认该项**尚未被修**
- 不要在 `docs/plans/` 里新增 tracker 约定文件;本文件就是唯一入口
