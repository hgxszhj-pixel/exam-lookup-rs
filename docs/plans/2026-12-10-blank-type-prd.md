---
title: blank(填空)题型入库 PRD
type: prd
version: V1.0
date: 2026-12-10
status: development_done
summary: exam-lookup 两端(Python/Rust)新增 blank 题型全链路支持,归一化精确判分,多空逐空判全对才对,复用现有 QType 架构。Rust 端开发完成(engine + Practice),status 转 ready 前置条件见待确认项。
---

# blank(填空)题型入库 PRD

> 由 prd-go skill 产出(2026-12-10 安装验收跑)。意图门禁已对齐:Q1=1A(归一化精确匹配),Q2=2A(逐空判分,全对才整题对)。

## 1. 需求与范围

### 1.1 目标

题库中真实存在的填空题不再被解析丢弃:入库、查题、练习、错题本四条链路全通,Rust/Python 两端 parity 保持 0 diff。

### 1.2 本次改动

- exam-engine / exam-lookup(Python):`QType` 新增 `Blank`,bank JSON `"type": "blank"` 映射
- 判分:exam-engine 新增归一化精确匹配函数(纯函数),UI 只调用不重复实现
- Practice / Ask / 错题本:blank 题的展示与作答
- scripts/parity_check.py:blank 题纳入比对分母

### 1.3 本期范围与约束

- 硬约束:不改变现有 single/multiple/ordered 任何行为;存量 183 个测试保持全绿
- Non-goals(本期不做):模糊/近义词判分;自动挖空出题;图片型填空;Python 端 UI 改版(查题链/刷题页 Python 端**已实现**,本期零改动,见 exam-lookup-ops skill「题型建模」)

## 2. 功能与交互规则

### 2.1 核心规则

| 条件 | 行为 | 结果 |
|---|---|---|
| bank JSON 含 `"type": "blank"` 且答案字段非空 | 解析器导入该题为 `Blank` 题 | 入库,Ask/Practice/错题本可见 |
| 题干含多空(答案为字符串数组) | 按数组顺序逐空判分 | 全对整题对;任一空错整题错 |

### 2.2 默认值、条件与优先级

- 单空题答案为单字符串;多空题为字符串数组,顺序即判分顺序
- **同义写法用 `/` 分隔**(Python 同口径):标准答案 `核心密钥/主密钥` 任一写法判对
- 已知限制(Python 同口径,两端一致不单方面修):答案内容含 `/` 会与分隔符碰撞
- 归一化链固定为:trim → 全角转半角 → 英文转小写 → 连续空白折叠为单空格
- 错题本记录:逐空对错标记 + 用户每空原文(如 `空1✓ 空2✗ | 答:甲/丙`)

### 2.3 异常与边界

| 异常 | 系统响应 |
|---|---|
| `"type": "blank"` 但答案字段缺失/为空串 | 解析器计入 `errors`,跳过该题,错误信息含 bank 文件名与题号 |
| 用户提交空答案 | 该空判错,不报错,可继续提交其他空 |

## 3. 交付与验收

### 3.1 实现点

- exam-engine:parse/types(blank 映射 + Fill→"blank" 序列化口径)+ `blank` 判分模块 + `q.answer_parts` 新列(schema v4,存量库幂等补列)
- exam-app:Practice blank 模式(按空数渲染输入框、逐空判分、错题本逐空明细)
- Python 端:**已实现**(零改动)
- scripts/parity_check.py:题目级比较天然把 blank 计入分母,无需改动

### 3.2 验收标准

- **AC-1** 当 bank JSON 含 `"type": "blank"` 且答案字段非空时,解析器应当产出 `QType::Blank` 题,题数计入 BuildStats.questions。
- **AC-2** 当用户答案经归一化后与标准答案逐字符相等时,判分函数应当返回该空「对」,无论原始输入的大小写、全半角或首尾空白差异。
- **AC-3** 在多空题作答进行期间,用户应当能逐空独立提交;任一空错误时,整题应当判错并在错题本记录逐空布尔明细。
- **AC-4** 如果 blank 题的答案字段缺失或为空串,那么解析器应当跳过该题、`errors` 计数加一,且错误信息应当包含 bank 文件名与题号。
- **AC-5** 如果用户提交空答案,那么该空应当判错,界面应当保持输入框可用且不弹错误对话框。
- **AC-6** 当 dump_parity 在含 blank 题的真实题库上运行时,blank 题应当计入分母且 diff 为 0。
- **AC-7** 当仓库回归测试运行时,存量 183 个测试应当全部通过,blank 相关新增单测应当覆盖归一化链每一步(全半角/大小写/空白/多空/空答案)。

## 4. 待确认项

- 归一化宽容度 Q1 已按推荐项 1A 落定;若实际考试判分更严(如英文必须区分大小写),AC-2 需回调 —— 需要一次真实判分标准核对后把 status 从 draft 转 ready。
- **AC-6 真实数据 parity 暂缓**:Python 仓库 `~/x_videos-dowloads/exam-lookup` 已不在本机(2026-12-10 发现,与 video-doc 同款搬移),parity 门禁跑不了;当前激活 banks 本就无 blank 题(parked),`as_str` 口径改动由单测覆盖。仓库回归本机后必须补跑一次真实数据 parity。

## 实施记录(2026-12-10)

- engine `e4edb69`:blank 映射/判分/AC-4 跳过,tests 150→163
- engine + app(schema v4 `answer_parts` 列、Practice blank 模式、错题本逐空明细),tests→198(164/28/6)
- Ask 页零改动:SearchHit 走 answerText 展示串,blank 天然可用
