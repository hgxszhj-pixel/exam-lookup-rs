//! JSON 题库 → SQLite 一次性构建(Phase C)。
//!
//! Schema 对齐 Python `solve.py::db_init`:
//! - `q(id TEXT PK, num INT, type TEXT, question TEXT, nq TEXT, nqstem TEXT,`
//!   `answer TEXT, answerText TEXT, analysis TEXT, src TEXT, chapter TEXT)`
//! - 索引:`idx_nq` on `q(nq)`
//! - 全文:`q_fts`(FTS5 virtual,content=`q`、tokenize=`unicode61 remove_diacritics 2`)
//!
//! **R-001 降级**:本实现不启用 trigram tokenizer(CJK trigram 需 SQLite 扩展,
//! `rusqlite` 的 `bundled` feature 不含);改用 `unicode61` + 字符 n-gram LIKE 兜底
//! (见 `search.rs`)。文档化与 Python `kb.py::docs_fts` 的差异。

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, Transaction};

use crate::error::{EngineError, Result};
use crate::parse::{cjk_expand, join_answer_text, norm, stem_of};
use crate::source::{all_sources, LoadIssue, LoadResult};

/// 当前 schema 版本。
///
/// - v1/v2:初版 —— `q.id TEXT PRIMARY KEY` + 独立的 `q_fts(id UNINDEXED, …)` 表。
/// - **v3**:P1-1 —— `q` 改复合主键 `(src, id)`;`q_fts` 去掉 `id` 列,改为 **rowid 映射**
///   (`q_fts.rowid == q.rowid`),从结构上保证 FTS 与 `q` 一一对应。
/// - **v5**:`q` 增加 `options` 列(选项文本的 JSON)。此前 `Question.options`
///   **在索引这一步被丢掉** —— 语料里明明有每个选项的文本(「对涉密数据的管理作了原则规定」…),
///   但练习页只能渲染写死的 A/B/C/D 字母 ⇒ 多选题**没法答**(2026-11-21 用户截图)。
///
/// 迁移入口:`IndexBuilder::init_schema`。判定依据是**实际表结构**而不是版本号 ——
/// Python 侧 `kb_db.py::ensure_schema` 踩过这个坑(「旧脚本会把 user_version 写成 2,
/// 而 questions 表并不存在,纯按版本号就会漏建」)。
const SCHEMA_VERSION: i32 = 5;

/// 新写入的行,**怎么把它的 rowid 取回来**。
///
/// 两种做法产出的结果**完全一样**,只有速度不同:
///
/// | 策略 | 做法 | 实测(400 行 fixture) |
/// |---|---|---|
/// | [`RowidStrategy::Lookup`](Self::Lookup)(默认,生产用) | upsert 之后用主键索引 `SELECT rowid` 查回来(PK = `(src, id)` → 走 `sqlite_autoindex_q_1`) | 22.0 ms |
/// | [`RowidStrategy::Returning`](Self::Returning)(历史实现) | upsert 语句自己带 `RETURNING rowid` | 33.3 ms(慢 1.5 倍) |
///
/// **为什么生产路径不用 `RETURNING`**:它让 SQLite 每行多走一条「物化输出行」的路,
/// 贵的是 `RETURNING` 本身,不是 upsert(去掉 `RETURNING` 后 upsert 几乎免费)。
///
/// **为什么这个开关还在**:perf 门禁要能在**同一轮、同机**上量这两个变体,
/// 用**比值**判红 —— 绝对阈值是机器相关的数,换台机器就会放走回归(见 R-PERF / R-022)。
/// 这个变体**只给 bench 用**,生产路径永远是 `Lookup`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowidStrategy {
    /// upsert 之后用主键索引 SELECT 查回 rowid(默认;生产路径)。
    #[default]
    Lookup,
    /// upsert 语句写回 `RETURNING rowid`(历史实现;慢 ~1.5 倍)。**只给 bench 用**。
    Returning,
}

/// `q` 表 —— 主键 `(src, id)`。
///
/// **为什么是复合主键**:`id` 在跨 bank 时会重复(实测真实数据 1768 题里 129 个 id 撞车,
/// 如 `BM-a17e665c` 同时出现在多个 bank)。旧的 `id TEXT PRIMARY KEY` + `INSERT OR REPLACE`
/// 会**静默丢掉 129 题**。Python 侧契约同样是 `questions(bank, qid, PRIMARY KEY(bank, qid))`
/// (`kb_db.py:55-61`),这里对齐。
const CREATE_Q: &str = r#"
CREATE TABLE IF NOT EXISTS q (
    id          TEXT NOT NULL,
    num         INTEGER,
    type        TEXT,
    question    TEXT,
    nq          TEXT,
    nqstem      TEXT,
    answer      TEXT,
    answerText  TEXT,
    analysis    TEXT,
    src         TEXT NOT NULL,
    chapter     TEXT,
    -- 选项文本(JSON 数组:[{"key":"A","text":"…"}])。
    -- 此前这一列不存在 ⇒ `Question.options` 在建索引时被丢掉,练习页只能显示 A/B/C/D。
    options     TEXT,
    PRIMARY KEY (src, id)
)"#;

/// 迁移期间用的临时表(结构同 `q`,表名不同,迁移完 rename 回去)。
const CREATE_Q_MIGRATE: &str = r#"
CREATE TABLE IF NOT EXISTS q_migrate (
    id          TEXT NOT NULL,
    num         INTEGER,
    type        TEXT,
    question    TEXT,
    nq          TEXT,
    nqstem      TEXT,
    answer      TEXT,
    answerText  TEXT,
    analysis    TEXT,
    src         TEXT NOT NULL,
    chapter     TEXT,
    -- 选项文本(JSON 数组:[{"key":"A","text":"…"}])。
    -- 此前这一列不存在 ⇒ `Question.options` 在建索引时被丢掉,练习页只能显示 A/B/C/D。
    options     TEXT,
    PRIMARY KEY (src, id)
)"#;

const CREATE_IDX_NQ: &str = "CREATE INDEX IF NOT EXISTS idx_nq ON q(nq)";
/// `nqstem` 索引 —— 搜索第一步就是 `WHERE nqstem = ?`(对齐 Python `nqstem` 精确命中)。
/// 修复前这个查询每次都全表扫描(`EXPLAIN QUERY PLAN` → `SCAN q`),而 UI 每次按键都调。
const CREATE_IDX_NQSTEM: &str = "CREATE INDEX IF NOT EXISTS idx_nqstem ON q(nqstem)";
const CREATE_IDX_SRC: &str = "CREATE INDEX IF NOT EXISTS idx_src ON q(src)";

/// `q_fts` —— **只存被索引的文本**,不带 `id` 列。
///
/// `q_fts.rowid` 与 `q.rowid` 一一对应(写入时显式指定 rowid,见 `insert_load_result`),
/// 于是 `q_fts JOIN q ON q.rowid = q_fts.rowid` **结构上不可能扇出**。
///
/// 旧结构(`id UNINDEXED` + 普通 `INSERT`)有两个独立缺陷:
/// 1. `q` 用 `INSERT OR REPLACE` 去重、`q_fts` 用普通 `INSERT` 不去重 → 行数不等 →
///    join 一对多 → 同一条命中重复返回,`LIMIT 16` 实际只给 8 个不同问题。
/// 2. 同一个库调两次 `populate`(它是 public、注释写明「不清空,增量插入」)→ 同样重复。
const CREATE_Q_FTS: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS q_fts USING fts5(
    question,
    analysis,
    tokenize = 'unicode61 remove_diacritics 2'
)"#;

const CREATE_CARD: &str = r#"
CREATE TABLE IF NOT EXISTS card (
    id       TEXT NOT NULL,
    title    TEXT,
    body     TEXT,
    src      TEXT,
    tags     TEXT,
    -- 来源说明(crawl JSON 的 `_src`)。**不进 tags**:tags 是分类命名空间。
    -- **不进 card_fts**:它是归属元数据,不是检索内容。
    source_note TEXT,
    PRIMARY KEY (src, id)
)"#;

/// `card_fts` —— 同 `q_fts`:`card_fts.rowid == card.rowid`。
const CREATE_CARD_FTS: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS card_fts USING fts5(
    title,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
)"#;

const CREATE_META: &str = "CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT)";

/// 索引构建器 — `db_path` 一般落在 `~/Library/Application Support/exam-lookup-rs/questions.db`
/// (桌面端,Phase E 接入)。
pub struct IndexBuilder {
    conn: Connection,
    db_path: PathBuf,
}

impl IndexBuilder {
    pub fn open(db_path: impl Into<PathBuf>) -> Result<Self> {
        let db_path = db_path.into();
        let conn = Connection::open(&db_path)
            .map_err(|e| EngineError::from_source(format!("open {}", db_path.display()), e))?;
        // WAL 模式:并发读 + 单写;desktop GUI 多 Tab 友好
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| EngineError::from_source("PRAGMA journal_mode", e))?;
        Ok(Self { conn, db_path })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| EngineError::from_source("open_in_memory", e))?;
        Ok(Self {
            conn,
            db_path: PathBuf::from(":memory:"),
        })
    }

    /// 幂等创建表 / 索引 / FTS 虚拟表;必要时先把旧 schema 迁移到当前版本。
    ///
    /// P2-3:之前这里只有 `CREATE TABLE IF NOT EXISTS` —— 存量库永远停在旧结构,
    /// 代码里加了字段、库里没有,而且**没有任何升级手段**。现在:
    /// 1. 先建 `meta`(版本记录要用)
    /// 2. 按**实际表结构**判定要不要迁移(不是只看 `user_version`)
    /// 3. 幂等建表 / 建索引
    /// 4. 双写版本号:`PRAGMA user_version`(给 SQLite 工具看)+ `meta.schema_version`(给应用看)
    pub fn init_schema(&self) -> Result<()> {
        // 1. meta 表先建
        self.conn
            .execute_batch(CREATE_META)
            .map_err(|e| EngineError::from_source("create meta", e))?;

        // 2. 旧 schema → 当前 schema
        if self.needs_migration()? {
            self.migrate_to_current()?;
        }

        // 3. 幂等建表 / 建索引
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| EngineError::from_source("begin tx", e))?;
        tx.execute(CREATE_Q, [])
            .map_err(|e| EngineError::from_source("create q", e))?;
        tx.execute(CREATE_IDX_NQ, [])
            .map_err(|e| EngineError::from_source("idx_nq", e))?;
        tx.execute(CREATE_IDX_NQSTEM, [])
            .map_err(|e| EngineError::from_source("idx_nqstem", e))?;
        tx.execute(CREATE_IDX_SRC, [])
            .map_err(|e| EngineError::from_source("idx_src", e))?;
        tx.execute(CREATE_Q_FTS, [])
            .map_err(|e| EngineError::from_source("create q_fts", e))?;
        tx.execute(CREATE_CARD, [])
            .map_err(|e| EngineError::from_source("create card", e))?;
        tx.execute(CREATE_CARD_FTS, [])
            .map_err(|e| EngineError::from_source("create card_fts", e))?;
        upsert_meta(&tx, "schema_version", &SCHEMA_VERSION.to_string())?;
        tx.commit()
            .map_err(|e| EngineError::from_source("commit init", e))?;

        // 4. SQLite 原生版本标记
        self.conn
            .pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(|e| EngineError::from_source("set user_version", e))?;
        Ok(())
    }

    /// 存量库是否需要迁移到当前 schema。
    ///
    /// **判定依据是实际表结构,不是 `user_version`** —— Python 侧 `kb_db.py::ensure_schema`
    /// 的注释记着这个坑:「旧脚本会把 user_version 写成 2,而 questions 表并不存在,
    /// 纯按版本号就会漏建(踩过一次)」。所以这里每一项都直接看表结构。
    fn needs_migration(&self) -> Result<bool> {
        let conn = &self.conn;
        // q / card:主键必须是 (src, id)
        if table_exists(conn, "q")? && !pk_is(conn, "q", &["src", "id"])? {
            return Ok(true);
        }
        if table_exists(conn, "card")? && !pk_is(conn, "card", &["src", "id"])? {
            return Ok(true);
        }
        // card 缺 `source_note` 列(schema 4 起)→ 也要迁,
        // 否则旧库里那列永远补不上,`_src` 归属信息持续丢失。
        if table_exists(conn, "card")? && !has_column(conn, "card", "source_note")? {
            return Ok(true);
        }
        // q 缺 `options` 列(schema 5 起)→ 也要迁,
        // 否则旧库的选项文本永远补不上,练习页只能显示 A/B/C/D(多选题没法答)。
        if table_exists(conn, "q")? && !has_column(conn, "q", "options")? {
            return Ok(true);
        }
        // q_fts / card_fts:旧结构带 `id` 列,新结构只索引文本列
        if table_exists(conn, "q_fts")? && has_column(conn, "q_fts", "id")? {
            return Ok(true);
        }
        if table_exists(conn, "card_fts")? && has_column(conn, "card_fts", "id")? {
            return Ok(true);
        }
        Ok(false)
    }

    /// 把存量库迁移到当前 schema(单事务)。
    fn migrate_to_current(&self) -> Result<()> {
        let from = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap_or(0);
        tracing::info!(from, to = SCHEMA_VERSION, "检测到旧 schema,开始迁移");
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| EngineError::from_source("begin migrate tx", e))?;
        migrate_q_table(&tx)?;
        migrate_card_table(&tx)?;
        add_missing_q_options_column(&tx)?;
        rebuild_fts_tables(&tx)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(|e| EngineError::from_source("set user_version", e))?;
        upsert_meta(&tx, "schema_version", &SCHEMA_VERSION.to_string())?;
        tx.commit()
            .map_err(|e| EngineError::from_source("commit migrate", e))?;
        tracing::info!(to = SCHEMA_VERSION, "schema 迁移完成");
        Ok(())
    }

    /// 清空 `q` + `q_fts` + `card` + `card_fts`(幂等重建的常规步骤)。
    pub fn truncate(&self) -> Result<()> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| EngineError::from_source("begin tx", e))?;
        truncate_in_tx(&tx)?;
        tx.commit()
            .map_err(|e| EngineError::from_source("commit truncate", e))?;
        Ok(())
    }

    /// 从所有已注册 source 重建索引(自动 truncate + populate)。
    ///
    /// **H2(R-023)**:清空与填充在**同一个事务**里 —— 填充失败时整体回滚,
    /// 磁盘上的**旧索引原样保留**,而不是留下一个空库。
    ///
    /// 修复前是三段独立事务:`init_schema` → `truncate`(**已提交**)→ `populate`(可能失败)。
    /// truncate 一提交索引就空了;populate 随后失败 → 返回 Err,但磁盘上是个空库。
    /// GUI 的 watcher 在题库文件写到一半时触发 rebuild → 用户搜什么都搜不到。
    ///
    /// Step 1.1 (2026-10-12): instrument rebuild + emit single info log on completion
    /// (entry span emit is enough; outcome logged at the bottom of the fn).
    #[tracing::instrument(skip_all, fields(data_root = %data_root.display()))]
    /// 全量重建索引(生产路径:rowid 用主键索引查回来)。
    pub fn rebuild(&mut self, data_root: &Path) -> Result<BuildStats> {
        self.rebuild_with(data_root, RowidStrategy::Lookup)
    }

    /// 全量重建索引,并指定**怎么取 rowid**。
    ///
    /// `RowidStrategy::Returning` 是 2026-11-04 之前的实现(慢 ~1.5 倍),
    /// 现在只给 perf 门禁当**对照**用 —— 见 [`RowidStrategy`]。
    pub fn rebuild_with(
        &mut self,
        data_root: &Path,
        strategy: RowidStrategy,
    ) -> Result<BuildStats> {
        self.init_schema()?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| EngineError::from_source("begin rebuild tx", e))?;
        // 破坏段 + 填充段共用一个事务:任何一步失败 → 整体回滚 → 旧索引原样保留。
        truncate_in_tx(&tx)?;
        let stats = populate_in_tx(&tx, data_root, strategy)?;
        upsert_meta(&tx, "last_rebuild_at", &now_iso8601())?;
        tx.commit()
            .map_err(|e| EngineError::from_source("commit rebuild", e))?;
        tracing::info!(
            banks = stats.banks,
            questions = stats.questions,
            cards = stats.cards,
            "index rebuild complete"
        );
        Ok(stats)
    }

    /// 不清空,增量插入(如果重复 `id` 走 `INSERT OR REPLACE`)。
    ///
    /// 错误语义(P0-1):
    /// - **文件级**失败(某个 bank JSON 解析不了)→ 记 `issues` + `errors`,**继续**处理其余文件
    /// - **source 级**失败(缺 `banks/` 目录)→ 记 `issues`;只有**一个 bank 都没进来且至少一个
    ///   source 整体失败**才算整体失败(否则「空 data_root」会被当成成功,静默产出 0 题索引)
    #[tracing::instrument(skip_all, fields(data_root = %data_root.display()))]
    pub fn populate(&mut self, data_root: &Path) -> Result<BuildStats> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| EngineError::from_source("begin populate tx", e))?;
        let stats = populate_in_tx(&tx, data_root, RowidStrategy::Lookup)?;
        tx.commit()
            .map_err(|e| EngineError::from_source("commit populate", e))?;
        Ok(stats)
    }

    /// 读当前索引的统计摘要。
    ///
    /// **口径与 [`IndexBuilder::rebuild`] 返回的 [`BuildStats`] 完全一致**:
    /// `banks` = 索引里出现的不同来源数(见 [`count_index_sources`]),
    /// `questions` / `cards` = DB 里的实际行数。
    ///
    /// 注意 `rebuild()` 返回的 `questions` 是**输入计数**(处理了多少题),
    /// 与这里的**行数**可能不同(同 id 重复会被 upsert 合并);
    /// `banks` 则两边都是 DB 口径,永远一致。
    pub fn stats(&self) -> Result<BuildStats> {
        let mut s = BuildStats::default();
        let q_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .map_err(|e| EngineError::from_source("count q", e))?;
        s.questions = q_count as usize;
        let card_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM card", [], |r| r.get(0))
            .map_err(|e| EngineError::from_source("count card", e))?;
        s.cards = card_count as usize;
        s.banks = count_index_sources(&self.conn)?;
        Ok(s)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

/// 索引里出现的**不同来源**数量(题库 + 问答材料)。
///
/// `q` 与 `card` 两张表的 `src` 取并集 —— 问答材料 source 只产卡片、不产题,
/// 只数 `q` 会把它们整个漏掉(审计 E-04:3 个题库 + 2 个问答文件,
/// 只数 `q` 得 3,实际索引里有 5 个来源)。
///
/// `rebuild()` / `populate()` 与 [`IndexBuilder::stats`] 用的是**同一个查询**,
/// 所以两处报出的 `banks` 永远是同一个数字。
fn count_index_sources(conn: &Connection) -> Result<usize> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM (
                 SELECT src FROM q
                 UNION
                 SELECT src FROM card WHERE src IS NOT NULL
             )",
            [],
            |r| r.get(0),
        )
        .map_err(|e| EngineError::from_source("count index sources", e))?;
    Ok(n as usize)
}

/// 清空四张索引表 —— **复用调用方的事务**(不自行 commit)。
///
/// 拆出来是为了让 `rebuild` 能把「清空 + 填充」放进同一个事务(H2):
/// 清空一旦独立提交,后续填充失败就会在磁盘上留下一个空库。
fn truncate_in_tx(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("DELETE FROM q", [])
        .map_err(|e| EngineError::from_source("delete q", e))?;
    tx.execute("DELETE FROM q_fts", [])
        .map_err(|e| EngineError::from_source("delete q_fts", e))?;
    tx.execute("DELETE FROM card", [])
        .map_err(|e| EngineError::from_source("delete card", e))?;
    tx.execute("DELETE FROM card_fts", [])
        .map_err(|e| EngineError::from_source("delete card_fts", e))?;
    Ok(())
}

/// 填充索引内容 —— **复用调用方的事务**(不自行 commit)。
///
/// 「整体失败」的判定放在这里(而不是 commit 之后):`rebuild` 依赖它把
/// 「清空 + 填充」变成一个原子操作 —— 填充失败时事务回滚,旧索引原样保留(H2)。
///
/// 错误语义(P0-1,见 `IndexBuilder::populate`):
/// - **文件级**失败 → 记 issue,**继续**处理其余文件
/// - **source 级**失败 → 记 issue,继续下一个 source
/// - **一个 bank 都没进来且有错误** → 整体失败(返回 Err)
fn populate_in_tx(
    tx: &Transaction<'_>,
    data_root: &Path,
    strategy: RowidStrategy,
) -> Result<BuildStats> {
    let mut stats = BuildStats::default();
    let sources = all_sources();
    if sources.is_empty() {
        return Err(EngineError::Other("no source registered".into()));
    }
    let mut source_errors: Vec<EngineError> = Vec::new();
    let mut file_error_count: usize = 0;
    // 本次**加载成功**的来源数 —— 只用于「一个都没进来」的失败判定。
    // (对外报的 `stats.banks` 是 DB 口径,见下面 `count_index_sources`。)
    let mut loaded_banks = 0usize;
    for source in sources {
        match source.load(data_root) {
            Ok(outcome) => {
                for issue in outcome.issues {
                    tracing::warn!(
                        source = %issue.source_id,
                        path = %issue.path.display(),
                        error = %issue.message,
                        "source file load failed — 跳过该文件"
                    );
                    stats.errors += 1;
                    file_error_count += 1;
                    stats.issues.push(issue);
                }
                for r in outcome.results {
                    loaded_banks += 1;
                    insert_load_result(
                        tx,
                        &r,
                        &mut stats.questions,
                        &mut stats.cards,
                        &mut stats.errors,
                        strategy,
                    )?;
                }
            }
            Err(e) => {
                tracing::warn!(
                    source = source.id(),
                    path = %data_root.display(),
                    error = %e,
                    "source load failed — 跳过该 source"
                );
                source_errors.push(e);
                stats.errors += 1;
                stats.issues.push(LoadIssue {
                    source_id: source.id().to_string(),
                    path: data_root.to_path_buf(),
                    message: source_errors
                        .last()
                        .map(|e| e.to_string())
                        .unwrap_or_default(),
                });
            }
        }
    }
    // 一个 bank 都没进来 **且** 有错误 → 整体失败(不能静默产出 0 题索引)。
    // 失败原因优先级:文件级失败(用户看得见的现象)> source 级 schema 错误。
    if loaded_banks == 0 && stats.errors > 0 {
        if file_error_count > 0 {
            return Err(EngineError::other(format!(
                "0 个 bank 入库,{file_error_count} 个文件加载失败(首个:{})",
                stats
                    .issues
                    .iter()
                    .find(|i| !i.message.is_empty())
                    .map(|i| i.message.as_str())
                    .unwrap_or("(无详情)")
            )));
        }
        if let Some(first) = source_errors.into_iter().next() {
            return Err(first);
        }
    }
    // `banks` 口径:索引里出现的不同来源数(`q.src` ∪ `card.src`)。
    //
    // 与 [`IndexBuilder::stats`] 用**同一个查询** —— 这样 `rebuild()` 返回的
    // `banks` 与之后 `stats()?.banks` 永远是同一个数字(E-04)。
    // 旧实现这里数的是「加载了几个 `LoadResult`」,而 `stats()` 数的是
    // `COUNT(DISTINCT src) FROM q`(只数题库)→ 同一个库报出两个数字。
    stats.banks = count_index_sources(tx)?;
    Ok(stats)
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct BuildStats {
    /// 索引里出现的**不同来源**数(题库 + 问答材料)。
    ///
    /// 口径:`q.src` ∪ `card.src` 的 distinct 个数 —— 与
    /// [`IndexBuilder::stats`] 完全一致(同一查询),所以「rebuild 报了几个
    /// bank」与「stats 报了几个 bank」永远对得上(E-04)。
    pub banks: usize,
    /// 题目数。`rebuild()` / `populate()` 给的是**输入计数**(处理了多少题),
    /// [`IndexBuilder::stats`] 给的是 DB 里的**行数**(同 id 重复会被合并)。
    pub questions: usize,
    pub cards: usize,
    /// 加载错误总数(文件级 + source 级 + 行级)。
    ///
    /// P0-1 之前这是**死字段**:行级失败时计数 +1 就 `return Err`,
    /// 计数永远到不了调用方 —— 于是「0 错误」是假象。
    pub errors: usize,
    /// 加载错误明细(文件级 / source 级)。
    pub issues: Vec<LoadIssue>,
}

/// `q` 表的 upsert 语句(生产路径:不带 `RETURNING`)。
///
/// **为什么用 upsert 而不是 `INSERT OR REPLACE`**:`INSERT OR REPLACE` = 删旧行 + 插新行
/// → rowid 会变 → `q_fts.rowid` 映射就断了。upsert 只 UPDATE,rowid 不变,
/// FTS 的 1:1 映射才成立。
///
/// 提在函数外面是因为它要被**两个**变体共用(生产路径 / `RETURNING` 对照变体),
/// 而比值门禁要求两个变体**只差一个 `RETURNING rowid`** —— 语句写在循环里会让
/// 对照变体每行多一次 `format!` 分配,污染比值。
const Q_UPSERT_SQL: &str = "INSERT INTO q(id, num, type, question, nq, nqstem, answer, answerText, analysis, src, chapter, options) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
     ON CONFLICT(src, id) DO UPDATE SET \
        num = excluded.num, type = excluded.type, question = excluded.question, \
        nq = excluded.nq, nqstem = excluded.nqstem, answer = excluded.answer, \
        answerText = excluded.answerText, analysis = excluded.analysis, \
        chapter = excluded.chapter, options = excluded.options";

fn insert_load_result(
    tx: &Transaction<'_>,
    r: &LoadResult,
    q_counter: &mut usize,
    card_counter: &mut usize,
    err_counter: &mut usize,
    strategy: RowidStrategy,
) -> Result<()> {
    let src = r.bank_id.as_str();
    // upsert 语句在**循环外**拼好 —— 两条语句只差一个 `RETURNING rowid`。
    // 放循环里会让对照变体每行多一次 `format!` 分配,那会让「比值」失真
    // (比值是门禁的判据,不能被对照变体自身的额外开销污染)。
    let q_upsert_sql = Q_UPSERT_SQL;
    let q_upsert_returning_sql = format!("{q_upsert_sql} RETURNING rowid");
    for q in &r.questions {
        let nq = norm(&q.stem);
        let nqstem = norm(&stem_of(&q.stem));
        let answer = q.answer_keys.join("/");
        let answer_text = join_answer_text(&q.answer_text);
        let analysis = q.analysis.clone().unwrap_or_default();
        let chapter = q.topic.clone().unwrap_or_default();
        let qtype = q.qtype.as_str();

        // 写入 `q`:用 **upsert** 而不是 `INSERT OR REPLACE`。
        // `INSERT OR REPLACE` = 删旧行 + 插新行 → rowid 会变 → `q_fts.rowid` 映射就断了。
        // upsert 只 UPDATE,rowid 保持不变,FTS 的 1:1 映射才成立。
        //
        // **为什么不用 `... RETURNING rowid`**(2026-11-04 实测,别改回去):
        // 同样一条 upsert,加 `RETURNING rowid` 比不加慢 3~4 倍 ——
        // 400 行 fixture 实测 22.3 ms vs 7.0 ms,整表 build 因此慢 3 倍。
        // 贵的不是 upsert 本身(去掉 RETURNING 后 upsert 几乎免费),而是 RETURNING:
        // 它让 SQLite 每行多走一条「物化输出行」的路。
        // 代价不划算 —— rowid 用一次主键索引 SELECT 拿回来,几乎免费(实测 +2 ms/400 行)。
        // 选项文本(JSON)。**此前这一步完全没有** —— `Question.options` 到索引这儿
        // 就没了,练习页只能渲染写死的 A/B/C/D ⇒ 多选题没法答(schema 5 起补上)。
        let options_json = serde_json::to_string(&q.options).ok();
        let q_params = params![
            q.id.as_str(),
            q.number.map(|n| n as i64),
            qtype,
            q.stem,
            nq,
            nqstem,
            answer,
            answer_text,
            analysis,
            src,
            chapter,
            options_json,
        ];
        // **怎么把 rowid 拿回来** —— 两个策略,结果一样,速度不同(见 `RowidStrategy`)。
        let rowid = match strategy {
            RowidStrategy::Lookup => {
                let q_insert = tx.execute(q_upsert_sql, q_params);
                if let Err(e) = q_insert {
                    // 行级失败:计数 + 跳过该题,不中止整个 build(P0-1)
                    *err_counter += 1;
                    tracing::warn!(id = %q.id.as_str(), error = %e, "insert q failed — 跳过该题");
                    continue;
                }
                // upsert 不改 rowid → 无论这次是「插入」还是「更新」,rowid 都是同一条记录的。
                // 用主键索引查回来(PK = (src, id) → 走 `sqlite_autoindex_q_1`)。
                match tx.query_row(
                    "SELECT rowid FROM q WHERE src = ? AND id = ?",
                    params![src, q.id.as_str()],
                    |r| r.get::<_, i64>(0),
                ) {
                    Ok(rowid) => rowid,
                    Err(e) => {
                        *err_counter += 1;
                        tracing::warn!(id = %q.id.as_str(), error = %e, "lookup q rowid failed — 跳过该题");
                        continue;
                    }
                }
            }
            RowidStrategy::Returning => {
                // 已知回归版:让 upsert 语句自己把 rowid 吐出来。
                // 慢 ~1.5 倍 —— **perf 门禁要抓的就是它**(比值判据,见 benches/perf.rs)。
                match tx.query_row(&q_upsert_returning_sql, q_params, |r| r.get::<_, i64>(0)) {
                    Ok(rowid) => rowid,
                    Err(e) => {
                        *err_counter += 1;
                        tracing::warn!(id = %q.id.as_str(), error = %e, "insert q failed — 跳过该题");
                        continue;
                    }
                }
            }
        };
        // 同步插入 FTS — question 与 analysis 都做 CJK 字间加空格,
        // 让 unicode61 tokenizer 按字切分,与 build_fts_term 一致。
        // rowid 与 `q.rowid` 对齐 → `q_fts` 与 `q` 严格一一对应(P1-1)。
        let fts_question = cjk_expand(&q.stem);
        let fts_analysis = cjk_expand(&analysis);
        let fts = tx.execute(
            "INSERT OR REPLACE INTO q_fts(rowid, question, analysis) VALUES (?, ?, ?)",
            params![rowid, fts_question, fts_analysis],
        );
        if let Err(e) = fts {
            *err_counter += 1;
            tracing::warn!(id = %q.id.as_str(), error = %e, "insert q_fts failed — 跳过该题");
            continue;
        }
        *q_counter += 1;
    }
    // Phase G: 写入问答材料卡片到 card + card_fts
    for card in &r.cards {
        let tags = card.tags.join(",");
        // 同 `q`:upsert 不带 RETURNING(见上面的性能说明),rowid 走主键索引查回。
        let card_insert = tx.execute(
            "INSERT INTO card(id, title, body, src, tags, source_note) VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT(src, id) DO UPDATE SET \
                title = excluded.title, body = excluded.body, tags = excluded.tags, \
                source_note = excluded.source_note",
            params![card.id, card.title, card.body, src, tags, card.source_note],
        );
        if let Err(e) = card_insert {
            // 行级失败:计数 + 跳过该卡片,不中止整个 build(P0-1)
            *err_counter += 1;
            tracing::warn!(id = %card.id, error = %e, "insert card failed — 跳过该卡片");
            continue;
        }
        let card_rowid = match tx.query_row(
            "SELECT rowid FROM card WHERE src = ? AND id = ?",
            params![src, card.id],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(rowid) => rowid,
            Err(e) => {
                *err_counter += 1;
                tracing::warn!(id = %card.id, error = %e, "lookup card rowid failed — 跳过该卡片");
                continue;
            }
        };
        let fts_title = cjk_expand(&card.title);
        let fts_body = cjk_expand(&card.body);
        let fts = tx.execute(
            "INSERT OR REPLACE INTO card_fts(rowid, title, body) VALUES (?, ?, ?)",
            params![card_rowid, fts_title, fts_body],
        );
        if let Err(e) = fts {
            *err_counter += 1;
            tracing::warn!(id = %card.id, error = %e, "insert card_fts failed — 跳过该卡片");
            continue;
        }
        *card_counter += 1;
    }
    Ok(())
}

/// 表是否存在(含 view)。
fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name = ?1",
            params![name],
            |r| r.get(0),
        )
        .map_err(|e| EngineError::from_source(format!("table_exists({name})"), e))?;
    Ok(n > 0)
}

/// 表的主键列(按主键顺序)。
fn primary_key_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn
        .prepare("SELECT name FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk")
        .map_err(|e| EngineError::from_source(format!("prepare table_info({table})"), e))?;
    let rows = stmt
        .query_map(params![table], |r| r.get::<_, String>(0))
        .map_err(|e| EngineError::from_source(format!("query table_info({table})"), e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| EngineError::from_source("row table_info", e))?);
    }
    Ok(out)
}

/// 表的主键列是否恰好等于 `expected`(顺序也要求一致)。
fn pk_is(conn: &Connection, table: &str, expected: &[&str]) -> Result<bool> {
    let pk = primary_key_columns(conn, table)?;
    Ok(pk.len() == expected.len() && pk.iter().zip(expected).all(|(a, b)| a == b))
}

/// 表是否含某列。
fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |r| r.get(0),
        )
        .map_err(|e| EngineError::from_source(format!("has_column({table},{column})"), e))?;
    Ok(n > 0)
}

/// 旧 `q` 表的一行(只取迁移需要的列)。
struct LegacyQRow {
    id: String,
    num: Option<i64>,
    qtype: Option<String>,
    question: String,
    answer: Option<String>,
    answer_text: Option<String>,
    analysis: Option<String>,
    src: String,
    chapter: Option<String>,
}

/// 把旧 `q` 表(主键 `id`)迁到复合主键 `(src, id)`。
///
/// 旧表因为 `INSERT OR REPLACE` 已经丢了跨 bank 撞 id 的题(实测 129 题)——那部分
/// **救不回来**,只能靠下一次 `rebuild` 从源数据补齐。这里能救的是「还剩的行」:
/// 换主键、保留数据,并用当前语义重算 `nq` / `nqstem`
/// (旧值是 `norm` 折叠空格时代的产物,已与 Python 契约不符)。
/// 旧库补 `options` 列(schema 5)。
///
/// 用 `ALTER TABLE … ADD COLUMN` 而不是重建表 —— **加列不丢数据**,
/// 存量行这一列是 NULL(选项文本只能从源数据重建时才有)。
/// 「旧库缺 options 列」与「旧库主键不对」是两种情况,后者走 `migrate_q_table`。
fn add_missing_q_options_column(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "q")? || has_column(tx, "q", "options")? {
        return Ok(());
    }
    tx.execute("ALTER TABLE q ADD COLUMN options TEXT", [])
        .map_err(|e| EngineError::from_source("add q.options column", e))?;
    tracing::info!("q 表补上 options 列(选项文本;存量行为 NULL,重建索引后才有)");
    Ok(())
}

fn migrate_q_table(tx: &Transaction<'_>) -> Result<()> {
    if !table_exists(tx, "q")? || pk_is(tx, "q", &["src", "id"])? {
        return Ok(());
    }
    let rows = match read_legacy_q_rows(tx) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(
                error = %e,
                "旧 q 表读不出来 — 重建空表(下次 rebuild 会从源数据补齐)"
            );
            Vec::new()
        }
    };
    tx.execute_batch("DROP TABLE IF EXISTS q_migrate")
        .map_err(|e| EngineError::from_source("drop q_migrate", e))?;
    tx.execute_batch(CREATE_Q_MIGRATE)
        .map_err(|e| EngineError::from_source("create q_migrate", e))?;
    for r in rows {
        // nq / nqstem 用当前语义重算(question 是原题干,重算结果与 insert_load_result 一致)
        let nq = norm(&r.question);
        let nqstem = norm(&stem_of(&r.question));
        tx.execute(
            "INSERT OR REPLACE INTO q_migrate(id, num, type, question, nq, nqstem, answer, answerText, analysis, src, chapter) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                r.id,
                r.num,
                r.qtype,
                r.question,
                nq,
                nqstem,
                r.answer,
                r.answer_text,
                r.analysis,
                r.src,
                r.chapter,
            ],
        )
        .map_err(|e| EngineError::from_source("insert q_migrate", e))?;
    }
    tx.execute_batch("DROP TABLE q")
        .map_err(|e| EngineError::from_source("drop old q", e))?;
    tx.execute_batch("ALTER TABLE q_migrate RENAME TO q")
        .map_err(|e| EngineError::from_source("rename q_migrate", e))?;
    Ok(())
}

/// 旧 `card` 表的一行。
struct LegacyCardRow {
    id: String,
    title: Option<String>,
    body: Option<String>,
    src: String,
    tags: Option<String>,
}

/// 把旧 `card` 表(主键 `id`)迁到复合主键 `(src, id)`。
fn migrate_card_table(tx: &Transaction<'_>) -> Result<()> {
    // 触发条件有两种:主键不对(**旧结构**),或主键对但缺 `source_note` 列(schema 3 → 4)。
    // 后者以前会在这里直接 return —— 旧库的 source_note 列就永远补不上。
    if !table_exists(tx, "card")? {
        return Ok(());
    }
    if pk_is(tx, "card", &["src", "id"])? && has_column(tx, "card", "source_note")? {
        return Ok(());
    }
    let rows = match read_legacy_card_rows(tx) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(
                error = %e,
                "旧 card 表读不出来 — 重建空表(下次 rebuild 会从源数据补齐)"
            );
            Vec::new()
        }
    };
    tx.execute_batch("DROP TABLE IF EXISTS card_migrate")
        .map_err(|e| EngineError::from_source("drop card_migrate", e))?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS card_migrate (
            id       TEXT NOT NULL,
            title    TEXT,
            body     TEXT,
            src      TEXT,
            tags     TEXT,
            source_note TEXT,
            PRIMARY KEY (src, id)
        )",
    )
    .map_err(|e| EngineError::from_source("create card_migrate", e))?;
    for r in rows {
        tx.execute(
            "INSERT OR REPLACE INTO card_migrate(id, title, body, src, tags) VALUES (?, ?, ?, ?, ?)",
            params![r.id, r.title, r.body, r.src, r.tags],
        )
        .map_err(|e| EngineError::from_source("insert card_migrate", e))?;
    }
    tx.execute_batch("DROP TABLE card")
        .map_err(|e| EngineError::from_source("drop old card", e))?;
    tx.execute_batch("ALTER TABLE card_migrate RENAME TO card")
        .map_err(|e| EngineError::from_source("rename card_migrate", e))?;
    Ok(())
}

/// 重建 FTS 表并从 `q` / `card` 回填 —— `q_fts.rowid == q.rowid`、`card_fts.rowid == card.rowid`。
///
/// 旧 FTS 表带 `id` 列且是「平行维护」的(去重规则与 `q` 不一致 → 行数不等 → join 扇出),
/// 这里直接重建:结构上不可能再出现 `q` / `q_fts` 行数漂移。
fn rebuild_fts_tables(tx: &Transaction<'_>) -> Result<()> {
    // 旧 FTS 表一律先删(它是旧结构 —— 带 `id` 列、平行维护)。
    // 内容表不存在时只删不建 —— `init_schema` 后面会用 IF NOT EXISTS 建出空表,
    // 避免「表不存在」直接报错(存量库不一定同时有 q 和 card)。
    tx.execute_batch("DROP TABLE IF EXISTS q_fts")
        .map_err(|e| EngineError::from_source("drop q_fts", e))?;
    if table_exists(tx, "q")? {
        tx.execute_batch(CREATE_Q_FTS)
            .map_err(|e| EngineError::from_source("create q_fts", e))?;
    }
    {
        if table_exists(tx, "q")? {
            let mut stmt = tx
                .prepare("SELECT rowid, question, analysis FROM q")
                .map_err(|e| EngineError::from_source("prepare q for fts", e))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    ))
                })
                .map_err(|e| EngineError::from_source("query q for fts", e))?;
            for row in rows {
                let (rowid, question, analysis) =
                    row.map_err(|e| EngineError::from_source("row q for fts", e))?;
                tx.execute(
                    "INSERT OR REPLACE INTO q_fts(rowid, question, analysis) VALUES (?, ?, ?)",
                    params![rowid, cjk_expand(&question), cjk_expand(&analysis)],
                )
                .map_err(|e| EngineError::from_source("insert q_fts", e))?;
            }
        }
    }
    tx.execute_batch("DROP TABLE IF EXISTS card_fts")
        .map_err(|e| EngineError::from_source("drop card_fts", e))?;
    if table_exists(tx, "card")? {
        tx.execute_batch(CREATE_CARD_FTS)
            .map_err(|e| EngineError::from_source("create card_fts", e))?;
    }
    {
        if table_exists(tx, "card")? {
            let mut stmt = tx
                .prepare("SELECT rowid, title, body FROM card")
                .map_err(|e| EngineError::from_source("prepare card for fts", e))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    ))
                })
                .map_err(|e| EngineError::from_source("query card for fts", e))?;
            for row in rows {
                let (rowid, title, body) =
                    row.map_err(|e| EngineError::from_source("row card for fts", e))?;
                tx.execute(
                    "INSERT OR REPLACE INTO card_fts(rowid, title, body) VALUES (?, ?, ?)",
                    params![rowid, cjk_expand(&title), cjk_expand(&body)],
                )
                .map_err(|e| EngineError::from_source("insert card_fts", e))?;
            }
        }
    }
    Ok(())
}

fn read_legacy_q_rows(tx: &Transaction<'_>) -> Result<Vec<LegacyQRow>> {
    let mut stmt = tx
        .prepare(
            "SELECT id, num, type, question, answer, answerText, analysis, src, chapter FROM q",
        )
        .map_err(|e| EngineError::from_source("prepare legacy q", e))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LegacyQRow {
                id: r.get(0)?,
                num: r.get(1)?,
                qtype: r.get(2)?,
                question: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                answer: r.get(4)?,
                answer_text: r.get(5)?,
                analysis: r.get(6)?,
                src: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                chapter: r.get(8)?,
            })
        })
        .map_err(|e| EngineError::from_source("query legacy q", e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| EngineError::from_source("row legacy q", e))?);
    }
    Ok(out)
}

fn read_legacy_card_rows(tx: &Transaction<'_>) -> Result<Vec<LegacyCardRow>> {
    let mut stmt = tx
        .prepare("SELECT id, title, body, src, tags FROM card")
        .map_err(|e| EngineError::from_source("prepare legacy card", e))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LegacyCardRow {
                id: r.get(0)?,
                title: r.get(1)?,
                body: r.get(2)?,
                src: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                tags: r.get(4)?,
            })
        })
        .map_err(|e| EngineError::from_source("query legacy card", e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| EngineError::from_source("row legacy card", e))?);
    }
    Ok(out)
}

fn upsert_meta(conn: &Connection, k: &str, v: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(k, v) VALUES (?, ?) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
        params![k, v],
    )
    .map_err(|e| EngineError::from_source("upsert meta", e))?;
    Ok(())
}

/// 当前时刻的 ISO-8601 UTC 时间戳(`2026-11-20T04:35:12Z`)。
///
/// 写进 `meta.last_rebuild_at` —— **值必须与键名相符**:键叫 `last_rebuild_at`,
/// 值就该是一个「时刻」。旧实现函数名叫 `now_iso8601` 却返回 `unix:<secs>`:
/// 名字与实现直接矛盾,任何按 ISO-8601 解析的消费者(日志聚合、外部工具)都会失败。
///
/// 取当前秒数用引擎里**唯一**的 `cache::now_secs` —— 不在这里再抄一份
/// (两份拷贝各自演化,迟早有一份对不上;`index.rs` 自己的测试也是调
///  `crate::cache::now_secs()` 的)。
fn now_iso8601() -> String {
    format_iso8601(crate::cache::now_secs())
}

/// Unix 秒 → ISO-8601 UTC(`YYYY-MM-DDTHH:MM:SSZ`)。
///
/// 不引 `chrono` 依赖(仓库刻意保持依赖面小):Unix 秒 → 民用日期用
/// Howard Hinnant 的 `civil_from_days`(`days_from_civil` 的逆运算,公历)。
fn format_iso8601(secs: i64) -> String {
    const SECS_PER_DAY: u64 = 86_400;
    let secs = secs.max(0) as u64;
    let (y, m, d) = civil_from_days((secs / SECS_PER_DAY) as i64);
    let sod = secs % SECS_PER_DAY;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

/// 自 1970-01-01 起的天数 → `(年, 月, 日)`(公历,格里高利历)。
///
/// Hinnant 算法:把天数平移到「自 0000-03-01 起」,用 400 年 = 146097 天的
/// 循环拆出「年内的第几天」,再按 3 月起的月长表还原月/日。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468; // 平移到 0000-03-01
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11](3 月起算)
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m as u32, d)
}

/// 打开一个只读的查询连接(给 search 用)。
pub fn open_readonly(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| EngineError::from_source(format!("open {}", db_path.display()), e))?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn populate_isolates_bad_bank_file_and_keeps_healthy_ones() {
        // P0-1 回归:坏文件只记 issue,健康题库照常进索引。
        // 修复前:load_one_bank 的 `?` → 整个 source Err → rebuild 整体失败,健康题库全丢。
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        // crawl/ 也建出来 —— 模拟真实 data_root(缺 crawl/ 会让 crawl source 整体报错)
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("good.json"),
            r#"{
                "meta": {"title": "健康题库"},
                "questions": [
                    {"id": "g-1", "question": "健康题干?", "answerKeys": ["A"], "answerText": ["对"]}
                ]
            }"#,
        )
        .unwrap();
        std::fs::write(banks.join("bad.json"), "{ broken json").unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).expect("坏文件不应让整体失败");

        assert_eq!(stats.banks, 1, "健康题库应入库");
        assert_eq!(stats.questions, 1);
        assert_eq!(stats.errors, 1, "坏文件应记 1 个错误");
        assert_eq!(stats.issues.len(), 1);
        assert!(
            stats.issues[0].path.to_string_lossy().contains("bad.json"),
            "issue 应指向坏文件: {:?}",
            stats.issues[0]
        );
        // DB 行数确认真的写进去了
        assert_eq!(b.stats().unwrap().questions, 1);
    }

    #[test]
    fn populate_with_only_bad_banks_reports_errors_without_panicking() {
        // 锁住宽容语义:banks/ 存在但全部文件坏 → 不 panic、错误如实上报,
        // 不能静默变成「0 题成功」。
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(banks.join("bad1.json"), "{ broken").unwrap();
        std::fs::write(banks.join("bad2.json"), "also broken").unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        // 0 bank + 有错误 → 整体失败(而不是静默成功)
        let err = b.rebuild(dir.path()).expect_err("0 题入库必须报错");
        let msg = err.to_string();
        assert!(
            msg.contains("文件加载失败"),
            "错误信息应说明文件级失败,got: {msg}"
        );
    }

    #[test]
    fn open_in_memory_and_init_schema() {
        let b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        let s = b.stats().unwrap();
        assert_eq!(s.questions, 0);
        assert_eq!(s.banks, 0);
    }

    // ================ E-04:`rebuild().banks` 与 `stats().banks` 必须同口径 ================

    /// E-04:同一个库,`rebuild()` 与 `stats()` 报出的 `banks` 必须是**同一个数字**。
    ///
    /// 修复前:
    /// - `rebuild` 数的是「加载了几个来源」(`LoadResult` 个数)—— 题库 **+** 问答材料;
    /// - `stats` 数的是 `COUNT(DISTINCT src) FROM q` —— **只数题库**,
    ///   问答材料来源(只产卡片、不产题)被整个漏掉。
    ///
    /// 审计实测:3 个 json 题库 + 2 个 crawl 问答文件 → `rebuild` 报 5、`stats` 报 3。
    /// 两个公开 API 报同一个库的两个数字 → 调用方无法互相校验。
    ///
    /// 口径定为「**索引里出现的不同来源数**」(`q.src` ∪ `card.src`),
    /// 与 CLI / GUI 展示的「N bank」一致(它们展示的都是 rebuild 的口径)。
    #[test]
    fn rebuild_banks_agrees_with_stats_banks() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        let crawl = dir.path().join("crawl");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(&crawl).unwrap();
        for (name, qid) in [("a.json", "a-1"), ("b.json", "b-1")] {
            std::fs::write(
                banks.join(name),
                format!(
                    r#"{{"meta":{{"title":"T"}},"questions":[{{"id":"{qid}","question":"题干{qid}","answerKeys":["A"]}}]}}"#
                ),
            )
            .unwrap();
        }
        for name in ["甲-问答.json", "乙-问答.json"] {
            std::fs::write(
                crawl.join(name),
                r#"{"questions":[{"num":1,"q":"问答题干","a":"答案"}]}"#,
            )
            .unwrap();
        }

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let rebuilt = b.rebuild(dir.path()).expect("rebuild");
        let current = b.stats().expect("stats");

        assert_eq!(rebuilt.questions, 2, "2 个题库各 1 题");
        assert_eq!(rebuilt.cards, 2, "2 个问答材料各 1 张卡");
        assert_eq!(
            rebuilt.banks, current.banks,
            "rebuild 与 stats 报出的 bank 数必须一致(rebuild={} / stats={})",
            rebuilt.banks, current.banks
        );
        assert_eq!(
            current.banks, 4,
            "4 个来源(2 个题库 + 2 个问答材料)都要计入 —— 问答材料来源不产题,\
             但它是索引里的一等内容"
        );
    }

    // ================ E-05:`meta.last_rebuild_at` 必须是真正的时刻 ================

    /// Unix 秒 → ISO-8601 的换算必须精确(期望值是已知epoch,不是「跑出来就是这样」)。
    ///
    /// `1970-01-01T00:00:00Z` = epoch 0;`2023-11-14T22:13:20Z` = epoch 1700000000;
    /// `2026-01-01T00:00:00Z` = epoch 1767225600(2024 是闰年,+366 天)。
    #[test]
    fn format_iso8601_matches_known_epochs() {
        assert_eq!(format_iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_iso8601(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_iso8601(1_767_225_600), "2026-01-01T00:00:00Z");
        // 闰日 + 年末边界
        assert_eq!(format_iso8601(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(format_iso8601(1_735_689_599), "2024-12-31T23:59:59Z");
    }

    /// E-05:`meta.last_rebuild_at` 里存的必须是一个**像样的 ISO-8601 时刻**。
    ///
    /// 修复前:值是 `unix:<secs>` —— 键名说「时刻」,值却是自造格式,
    /// 任何按 ISO-8601 解析的消费者(日志聚合、外部工具)都会失败。
    /// 函数名 `now_iso8601` 也与实现直接矛盾。
    #[test]
    fn last_rebuild_at_meta_is_iso8601_timestamp() {
        let dir = small_tempdir();
        // banks/ 与 crawl/ 都要在,否则 source 级失败会让 rebuild 返回 Err
        std::fs::create_dir_all(dir.path().join("banks")).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.rebuild(dir.path()).expect("rebuild");

        let v: String = b
            .connection()
            .query_row("SELECT v FROM meta WHERE k = 'last_rebuild_at'", [], |r| {
                r.get(0)
            })
            .expect("meta.last_rebuild_at 必须存在");

        assert!(
            !v.contains("unix:"),
            "旧的 `unix:<secs>` 与键名 `last_rebuild_at` 不符(E-05):{v}"
        );
        assert_eq!(
            v.len(),
            20,
            "ISO-8601 UTC 形如 `2026-11-20T04:35:12Z`,实际:{v}"
        );
        assert!(v.ends_with('Z'), "必须是 UTC(Z 结尾):{v}");

        let (date, time_part) = v.split_once('T').expect("必须含 'T'");
        let dp: Vec<&str> = date.split('-').collect();
        assert_eq!(dp.len(), 3, "日期必须是 YYYY-MM-DD:{v}");
        let year: i64 = dp[0].parse().expect("年份必须是数字");
        let month: u32 = dp[1].parse().expect("月份必须是数字");
        let day: u32 = dp[2].parse().expect("日期必须是数字");
        assert!((1..=12).contains(&month), "月份不合理:{v}");
        assert!((1..=31).contains(&day), "日期不合理:{v}");

        let tp: Vec<&str> = time_part.trim_end_matches('Z').split(':').collect();
        assert_eq!(tp.len(), 3, "时间必须是 HH:MM:SS:{v}");
        let hh: u32 = tp[0].parse().expect("小时必须是数字");
        let mm: u32 = tp[1].parse().expect("分钟必须是数字");
        let ss: u32 = tp[2].parse().expect("秒必须是数字");
        assert!(hh < 24 && mm < 60 && ss < 60, "时间不合理:{v}");

        // 必须是**当下**的时刻,不是 1970 或别的垃圾值
        let now_year: i64 = format_iso8601(crate::cache::now_secs())[..4]
            .parse()
            .unwrap();
        assert!(
            (now_year - 1..=now_year + 1).contains(&year),
            "存的必须是当下的时刻(当前年份 {now_year}),实际:{v}"
        );
    }

    /// 选项文本必须**活到索引里**(schema 5)。
    ///
    /// 此前 `Question.options` 在建索引这一步被丢掉 —— 语料里明明有每个选项的文本,
    /// 练习页却只能渲染写死的 A/B/C/D ⇒ 多选题没法答(2026-11-21 用户截图)。
    #[test]
    fn options_survive_into_the_index() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("demo.json"),
            r#"{
                "meta": {"title": "示例题库"},
                "questions": [
                    {
                        "id": "demo-1", "number": 1, "type": "single", "typeLabel": "单选",
                        "question": "下列哪项不包括",
                        "options": [{"key": "A", "text": "选项一"}, {"key": "B", "text": "选项二"}],
                        "answerKeys": ["A"], "answerText": ["一"], "analysis": "", "topic": "",
                        "srcBank": "demo.json"
                    }
                ]
            }"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.rebuild(dir.path()).unwrap();
        let conn = b.connection();
        let raw: Option<String> = conn
            .query_row("SELECT options FROM q WHERE id = 'demo-1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let raw = raw.expect("options 列应当有值(选项文本不能在建索引时丢掉)");
        let parsed: Vec<crate::types::BankOption> = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.len(), 2, "两个选项都该在");
        assert_eq!(parsed[0].key, "A");
        assert_eq!(parsed[0].text, "选项一");
    }

    /// 旧库(没有 `options` 列)迁移后要**补上这一列** ——
    /// 否则已经在用旧索引的用户永远看不到选项文本。
    #[test]
    fn legacy_db_without_options_column_gets_it_added() {
        let dir = small_tempdir();
        let db_path = dir.path().join("legacy.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE q (
                    id TEXT NOT NULL, num INTEGER, type TEXT, question TEXT, nq TEXT, nqstem TEXT,
                    answer TEXT, answerText TEXT, analysis TEXT, src TEXT NOT NULL, chapter TEXT,
                    PRIMARY KEY (src, id));
                 INSERT INTO q VALUES('x1', 1, 'single', '旧题干', '旧nq', '旧nqstem', 'A', '答案', '', 'bankA', '');
                 PRAGMA user_version = 4;",
            )
            .unwrap();
        }
        let b = IndexBuilder::open(&db_path).unwrap();
        b.init_schema().expect("迁移必须成功");
        let conn = b.connection();
        let cols: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('q') WHERE name = 'options'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cols, 1, "迁移后 q 表必须有 options 列");
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "加列不许丢数据");
    }

    #[test]
    fn rebuild_indexes_json_banks_source_round_trip() {
        // 准备临时 banks 目录(只放 1 个最小题库 JSON)
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        // crawl/ 也要建:rebuild 走**全部**已注册 source,缺 crawl/ 会让
        // CrawlCardsSource 整体失败(记 1 个 error),与本测试的意图无关。
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("demo.json"),
            r#"{
                "meta": {"title": "示例题库", "external": false, "year": "2024", "sourceNote": ""},
                "questions": [
                    {
                        "id": "demo-1",
                        "number": 1,
                        "year": "2024",
                        "type": "single",
                        "typeLabel": "单选",
                        "question": "1. 这是题干?A. 选项一 B. 选项二",
                        "options": [{"key": "A", "text": "选项一"}, {"key": "B", "text": "选项二"}],
                        "answerKeys": ["A"],
                        "answerText": ["一"],
                        "analysis": "解析内容",
                        "topic": "章节一",
                        "srcBank": "demo.json"
                    },
                    {
                        "id": "demo-2",
                        "number": 2,
                        "year": "2024",
                        "type": "judge",
                        "typeLabel": "判断",
                        "question": "这是判断题题干",
                        "answerKeys": ["T"],
                        "answerText": ["对"],
                        "analysis": "",
                        "topic": "章节二",
                        "srcBank": "demo.json"
                    }
                ]
            }"#,
        )
        .unwrap();
        std::fs::write(
            banks.join("answers_demo.json"),
            r#"{"meta":{"title":"answers"},"questions":[]}"#,
        )
        .unwrap();
        std::fs::write(banks.join("ignored.json.bak"), "{}").unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).unwrap();
        assert_eq!(stats.banks, 1, "1 个主 bank,answers/bak 被跳");
        assert_eq!(stats.questions, 2);

        let conn = b.connection();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);

        let (nq, answer): (String, String) = conn
            .query_row("SELECT nq, answer FROM q WHERE id = 'demo-1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(answer, "A");
        assert!(nq.contains("题干"));
        assert!(nq.contains("选项一"));
    }

    #[test]
    fn synthetic_id_when_missing() {
        // 与 Python `solve.py::build` 形如 `<fn>-<number>` 一致;
        // 但 Rust BankId 约定不带 `.json` 后缀(规范化),所以合成 ID 也是 `<bank_id>-<idx>`
        // —— 见 types.rs::BankId 文档。Python 那边会拼出 `synth.json-7`,
        // 这是已知 < 1% 偏差(报告 R-009 留底)。
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("synth.json"),
            r#"{
                "meta": {"title": "synth"},
                "questions": [
                    {"number": 7, "type": "single", "question": "无 id 题", "answerKeys": ["A"]}
                ]
            }"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).unwrap();
        assert_eq!(stats.questions, 1);
        let id: String = b
            .connection()
            .query_row("SELECT id FROM q", [], |r| r.get(0))
            .unwrap();
        assert_eq!(id, "synth-0", "Rust 约定:<bank_id>-<idx>");
    }

    #[test]
    fn rebuild_is_idempotent() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        // CrawlCardsSource(Phase G 已注册)需要 crawl/ 目录,即便为空
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"a"},"questions":[{"id":"a-1","number":1,"type":"single","question":"q","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let db = dir.path().join("test.db");
        let mut b = IndexBuilder::open(&db).unwrap();
        b.rebuild(dir.path()).unwrap();
        b.rebuild(dir.path()).unwrap();
        let s = b.stats().unwrap();
        assert_eq!(s.questions, 1, "重复 rebuild 不应翻倍");
    }

    #[test]
    fn truncate_clears_data() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"a"},"questions":[{"id":"a-1","number":1,"type":"single","question":"q","answerKeys":["A"]}]}"#,
        )
        .unwrap();
        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.rebuild(dir.path()).unwrap();
        assert_eq!(b.stats().unwrap().questions, 1);
        b.truncate().unwrap();
        assert_eq!(b.stats().unwrap().questions, 0);
    }

    /// Quality-reviewer P1 #4 (2026-10-12):rebuild 在 data_root 存在但两个子目录都空时的行为
    /// - JsonBanksSource 看到空 banks/ → 返回 0 banks 不报错
    /// - CrawlCardsSource 同理
    /// - rebuild 应成功,stats 全 0,errors 0
    #[test]
    fn rebuild_succeeds_on_empty_subdirs() {
        let dir = small_tempdir();
        std::fs::create_dir_all(dir.path().join("banks")).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).expect("rebuild empty must succeed");
        assert_eq!(stats.banks, 0);
        assert_eq!(stats.questions, 0);
        assert_eq!(stats.cards, 0);
        assert_eq!(stats.errors, 0, "空目录不应产生 source error");
    }

    /// Quality-reviewer P1 #4:data_root 完全空(没有 banks/ 也没有 crawl/)→
    /// JsonBanksSource 因缺 banks/ 返回 schema Err。
    /// **当前行为**:`populate` 用 `?` 短路,rebuild 整体 fail-fast 返回 Err
    /// (`rebuild_succeeds_on_empty_subdirs` 测的是子目录存在但为空的情况,成功路径)。
    /// 这暴露一个潜在改进:rebuild 能否容错,逐 source 收集错误?
    /// 当前选择 fail-fast — 与 `load()` 错误透传语义一致(避免静默丢失)。
    #[test]
    fn rebuild_fails_fast_when_subdir_missing() {
        let dir = small_tempdir();
        // 不创建任何子目录

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let err = b
            .rebuild(dir.path())
            .expect_err("data_root 完全空 → populate 应 fail-fast");
        assert!(
            matches!(err, EngineError::Schema { .. }),
            "期望 schema 错误,got: {err:?}"
        );
    }

    /// Quality-reviewer P1 #4:JSON 文件内同 id 出现 2 次 → INSERT OR REPLACE 不应翻倍
    /// (与 `rebuild_is_idempotent` 互补:后者跨 rebuild,本测试单文件内 in-place)
    ///
    /// 注意:`stats.questions` 是**输入计数**(`insert_load_result` 里 +=1),
    /// 不是 DB 行数。DB 真实行数必须查 `b.stats().questions`。
    /// 本测试用后者验证 REPLACE 实际生效。
    #[test]
    fn rebuild_handles_duplicate_ids_in_same_json() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        // 同一 JSON 内 id="dup" 出现 2 次
        std::fs::write(
            banks.join("dup.json"),
            r#"{
                "meta":{"title":"dup"},
                "questions":[
                    {"id":"dup","number":1,"type":"single","question":"first","answerKeys":["A"]},
                    {"id":"dup","number":2,"type":"single","question":"second","answerKeys":["B"]}
                ]
            }"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).expect("rebuild must succeed");
        // stats.questions 是 input 计数(2),与 DB 行数不同
        assert_eq!(
            stats.questions, 2,
            "stats.questions 反映输入数,不是 DB 行数"
        );
        // DB 真实行数:同 id REPLACE → 1 行
        assert_eq!(
            b.stats().unwrap().questions,
            1,
            "同 id REPLACE 后 DB 只剩 1 行(后者覆盖后者)"
        );
    }

    // ================ P1-1:跨 bank 同 id 不该丢题 + FTS 1:1 ================

    /// 两个 bank 用同一批 question id —— 真实数据里 1768 题有 129 个 id 跨 bank 重复。
    ///
    /// 修复前:`q` 是单列主键 + `INSERT OR REPLACE` → 跨 bank 同 id **互相顶掉**,
    /// 129 题静默消失(Python 侧契约是 `PRIMARY KEY(bank, qid)`,这里对齐)。
    #[test]
    fn questions_with_same_id_in_different_banks_are_both_kept() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        for (bank, title) in [("a.json", "A"), ("b.json", "B")] {
            std::fs::write(
                banks.join(bank),
                format!(
                    r#"{{
                        "meta": {{"title": "{title}"}},
                        "questions": [
                            {{"id":"dup-1","number":1,"type":"single","question":"甲 bank 的第一题","answerKeys":["A"]}},
                            {{"id":"dup-2","number":2,"type":"single","question":"甲 bank 的第二题","answerKeys":["B"]}}
                        ]
                    }}"#
                ),
            )
            .unwrap();
        }

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.rebuild(dir.path()).expect("rebuild must succeed");

        let rows: i64 = b
            .connection()
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 4, "跨 bank 同 id 的题必须都保留(修复前只剩 2 行)");

        // 两个 bank 的同 id 题都在,且 src 不同
        let distinct: i64 = b
            .connection()
            .query_row("SELECT COUNT(DISTINCT src || '|' || id) FROM q", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(distinct, 4, "(src, id) 必须唯一");
    }

    /// `q_fts` 与 `q` 必须行数一致 —— 不一致就是 join 扇出的根。
    #[test]
    fn fts_row_count_tracks_q_row_count() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[
                {"id":"q1","question":"网络安全基础","answerKeys":["A"]},
                {"id":"q2","question":"防火墙部署","answerKeys":["B"]}
            ]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.rebuild(dir.path()).expect("rebuild must succeed");

        let (q_n, fts_n): (i64, i64) = {
            let conn = b.connection();
            (
                conn.query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
                    .unwrap(),
                conn.query_row("SELECT COUNT(*) FROM q_fts", [], |r| r.get(0))
                    .unwrap(),
            )
        };
        assert_eq!(q_n, fts_n, "q 与 q_fts 行数必须一致(不一致 → join 扇出)");
        assert_eq!(q_n, 2);
    }

    /// `populate` 是 public、注释写明「不清空,增量插入」→ 同一个库调两次不能产生重复。
    /// (修复前:`q` 用 REPLACE 去重、`q_fts` 用普通 INSERT 不去重 → 第二次 populate
    ///  让 `q_fts` 行数翻倍 → join 扇出。)
    #[test]
    fn populate_twice_does_not_duplicate_fts_rows() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[{"id":"q1","question":"网络安全基础","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        b.populate(dir.path()).expect("first populate");
        b.populate(dir.path()).expect("second populate");

        let (q_n, fts_n): (i64, i64) = {
            let conn = b.connection();
            (
                conn.query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
                    .unwrap(),
                conn.query_row("SELECT COUNT(*) FROM q_fts", [], |r| r.get(0))
                    .unwrap(),
            )
        };
        assert_eq!(q_n, 1, "q 应仍是 1 行");
        assert_eq!(fts_n, 1, "q_fts 增量写入不得重复(修复前会变 2 行)");
    }

    /// `q_fts.rowid` 必须与 `q.rowid` **严格 1:1** —— 这是 join 不扇出的结构保证。
    ///
    /// 2026-11-04:写入路径把 `... RETURNING rowid` 换成了「upsert + 主键索引 SELECT
    /// rowid」(RETURNING 让 SQLite 每行慢 3~4 倍,实测 400 行 22.3 ms → 7.0 ms)。
    /// 换掉取 rowid 的方式之后,这个不变量必须重新被钉死 —— 尤其**第二次 populate**
    /// 走的是 UPDATE 分支,最容易悄悄错位。
    #[test]
    fn fts_rowid_matches_q_rowid_one_to_one() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[
                {"id":"q1","question":"网络安全基础","answerKeys":["A"]},
                {"id":"q2","question":"防火墙部署","answerKeys":["B"]}
            ]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        b.populate(dir.path()).expect("first populate");

        let rowids = |b: &IndexBuilder| -> Vec<(String, i64)> {
            let conn = b.connection();
            let mut stmt = conn.prepare("SELECT id, rowid FROM q ORDER BY id").unwrap();
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .unwrap();
            rows.map(|r| r.unwrap()).collect()
        };

        let before = rowids(&b);
        assert_eq!(before.len(), 2, "应有 2 题");

        // 第二次 populate:走 upsert 的 UPDATE 分支 —— rowid 必须**保持不变**。
        b.populate(dir.path()).expect("second populate");
        let after = rowids(&b);
        assert_eq!(before, after, "upsert 不该改变 rowid(否则 q_fts 映射断裂)");

        // 每条 q 都必须有且只有一条同 rowid 的 q_fts。
        let conn = b.connection();
        let joined: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM q JOIN q_fts ON q.rowid = q_fts.rowid",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let q_n: i64 = conn
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .unwrap();
        let fts_n: i64 = conn
            .query_row("SELECT COUNT(*) FROM q_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(joined, q_n, "每条 q 都必须有对应的 q_fts 行");
        assert_eq!(fts_n, q_n, "q_fts 行数必须等于 q 行数");
    }

    /// upsert 的 UPDATE 分支必须真的改内容 —— 不能退化成「插不进去就跳过」。
    ///
    /// 这条守住 `INSERT OR IGNORE`(无 UPDATE)那类改写:它行数对、rowid 也对,
    /// 但题干改了之后索引里还是旧文本 → 搜新词搜不到,静默错。
    #[test]
    fn repopulate_updates_existing_row_content() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        let bank = banks.join("a.json");

        std::fs::write(
            &bank,
            r#"{"meta":{"title":"A"},"questions":[{"id":"q1","question":"网络安全基础","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        b.populate(dir.path()).expect("first populate");

        // 同一 id,题干改了 → 第二次 populate 必须更新 FTS 索引里的文本。
        std::fs::write(
            &bank,
            r#"{"meta":{"title":"A"},"questions":[{"id":"q1","question":"量子加密通信","answerKeys":["A"]}]}"#,
        )
        .unwrap();
        b.populate(dir.path()).expect("second populate");

        let conn = b.connection();
        let stem: String = conn
            .query_row("SELECT question FROM q WHERE id = 'q1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stem, "量子加密通信", "q 表内容必须被更新");

        // FTS 侧也必须换成新文本(查新词能命中、旧词查不到)。
        // 注意:CJK 在 FTS 里是**按字**存的(`cjk_expand`),所以查询也得按字 ——
        // 引擎侧 `build_fts_term` 就是把 CJK 拆成单字 token 再 OR-join。
        let new_hit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM q_fts WHERE q_fts MATCH '\"量\"'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let old_hit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM q_fts WHERE q_fts MATCH '\"网\"'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(new_hit, 1, "FTS 索引里应是新题干");
        assert_eq!(old_hit, 0, "旧题干不该还留在 FTS 索引里");
    }

    // ================ P2-3:DB 迁移路径 ================

    /// 旧库(单列主键 + 旧 FTS 结构)在 `init_schema` 时被就地升级,
    /// **行不能丢**,且 FTS 要按新结构(rowid 映射)重建。
    #[test]
    fn migration_upgrades_legacy_schema_in_place() {
        let dir = small_tempdir();
        let db_path = dir.path().join("legacy.db");
        {
            // 手工造一个 v2 旧库
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE q (id TEXT PRIMARY KEY, num INTEGER, type TEXT, question TEXT,
                    nq TEXT, nqstem TEXT, answer TEXT, answerText TEXT, analysis TEXT,
                    src TEXT, chapter TEXT);
                 CREATE TABLE card (id TEXT PRIMARY KEY, title TEXT, body TEXT, src TEXT, tags TEXT);
                 CREATE VIRTUAL TABLE q_fts USING fts5(id UNINDEXED, question, analysis,
                    tokenize='unicode61 remove_diacritics 2');
                 CREATE VIRTUAL TABLE card_fts USING fts5(id UNINDEXED, title, body,
                    tokenize='unicode61 remove_diacritics 2');
                 CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO q VALUES('x1', 1, 'single', '旧题干,带标点', '旧nq值', '旧nqstem值',
                    'A', '答案', '', 'bankA', '');
                 INSERT INTO q_fts(id, question, analysis) VALUES('x1', '旧 题干,带 标点', '');
                 INSERT INTO card VALUES('c1', '卡片标题', '卡片正文', 'bankA', 'tag');
                 INSERT INTO card_fts(id, title, body) VALUES('c1', '卡片 标题', '卡片 正文');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }

        let b = IndexBuilder::open(&db_path).unwrap();
        b.init_schema().expect("migration must succeed");
        let conn = b.connection();

        // 1. 行没丢
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM q", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "迁移不应丢行");
        let cards: i64 = conn
            .query_row("SELECT COUNT(*) FROM card", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cards, 1, "迁移不应丢卡片");

        // 2. 主键已是 (src, id)
        assert!(
            pk_is(conn, "q", &["src", "id"]).unwrap(),
            "q 主键应迁到 (src, id)"
        );

        // 3. nq / nqstem 用当前语义重算(旧值是 norm 折叠空格时代的产物)
        let (nq, nqstem): (String, String) = conn
            .query_row("SELECT nq, nqstem FROM q WHERE id = 'x1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(nq, "旧题干带标点", "nq 应按当前 norm 语义重算");
        assert_eq!(nqstem, "旧题干带标点", "nqstem 应按当前 stem_of 语义重算");

        // 4. FTS 按新结构重建,rowid 与 q.rowid 对齐
        let fts_cols = primary_key_columns(conn, "q_fts").unwrap();
        assert!(
            !fts_cols.iter().any(|c| c == "id"),
            "新 q_fts 不该再有 id 列(它就是旧的平行维护信号)"
        );
        let joined: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM q_fts JOIN q ON q.rowid = q_fts.rowid",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(joined, 1, "FTS rowid 必须与 q.rowid 一一对应");

        // 5. 版本号双写
        let user_version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(user_version, SCHEMA_VERSION as i64);
        let meta_version: String = conn
            .query_row("SELECT v FROM meta WHERE k = 'schema_version'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(meta_version, SCHEMA_VERSION.to_string());
    }

    /// E-07:建索引**必须**先迁移旧 schema —— 旧库上不能静默产出 0 题索引。
    ///
    /// 修复前:存在**第二条**建索引路径(`build_with_source`),它只跑
    /// `CREATE TABLE IF NOT EXISTS`(旧表存在就不动)、**不跑迁移**,
    /// 于是 `INSERT ... ON CONFLICT(src, id) DO UPDATE` 在旧主键(`id` 单列)上
    /// **每行都报错** → 每题被行级跳过 → `questions = 0`、`issues` 为空、
    /// 函数却返回 `Ok` —— 静默数据丢失
    /// (审计实测:`banks=1 questions=0 cards=0 errors=2 issues=[]`)。
    ///
    /// 现在建索引**只有一条路径**(`IndexBuilder::rebuild` → `init_schema` → 迁移),
    /// 这条测试钉住它的行为:旧库上 rebuild 必须真的把题建进索引。
    #[test]
    fn rebuild_on_legacy_db_migrates_then_indexes_questions() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("legacy.json"),
            r#"{"meta":{"title":"旧库"},"questions":[
                {"id":"L-1","number":1,"type":"single","question":"旧库题干","answerKeys":["A"]}
            ]}"#,
        )
        .unwrap();

        // 造一个旧 schema 的库:`q` 的主键是 `id`(单列),不是 `(src, id)`。
        let db_path = dir.path().join("legacy.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE q (id TEXT PRIMARY KEY, num INTEGER, type TEXT, question TEXT,
                    nq TEXT, nqstem TEXT, answer TEXT, answerText TEXT, analysis TEXT,
                    src TEXT, chapter TEXT);
                 CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO q VALUES('old-1', 1, 'single', '旧行', '旧nq', '旧nqstem',
                    'A', '答案', '', 'bankA', '');",
            )
            .unwrap();
        }

        let mut b = IndexBuilder::open(&db_path).unwrap();
        let stats = b.rebuild(dir.path()).expect("rebuild 必须成功");

        // (a) 题真的进了索引 —— 不是「0 题 + 空 issues」的静默失败
        assert_eq!(stats.questions, 1, "题必须真的进索引");
        assert!(
            stats.issues.is_empty(),
            "不该有加载 issue:{:?}",
            stats.issues
        );
        assert_eq!(b.stats().unwrap().questions, 1, "DB 里必须有这 1 题");
        let nq: String = b
            .connection()
            .query_row("SELECT nq FROM q WHERE id = 'L-1'", [], |r| r.get(0))
            .unwrap();
        assert!(nq.contains("旧库题干"), "入库的题内容不对:nq={nq}");

        // (b) 迁移发生了:主键已是 (src, id),版本号双写
        assert!(
            pk_is(b.connection(), "q", &["src", "id"]).unwrap(),
            "q 主键应迁到 (src, id)"
        );
        let meta_version: String = b
            .connection()
            .query_row("SELECT v FROM meta WHERE k = 'schema_version'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(meta_version, SCHEMA_VERSION.to_string());
    }

    /// schema 3 → 4:card 表主键**已经**是 `(src, id)`,但缺 `source_note` 列。
    ///
    /// 这一种以前会漏:`migrate_card_table` 看到主键对就直接 return,
    /// 旧库的 `source_note` 列永远补不上 → `_src` 归属信息持续丢失。
    #[test]
    fn migration_adds_missing_source_note_column_to_a_correct_pk_card_table() {
        let dir = small_tempdir();
        let db_path = dir.path().join("v3.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE q (id TEXT NOT NULL, num INTEGER, type TEXT, question TEXT,
                    nq TEXT, nqstem TEXT, answer TEXT, answerText TEXT, analysis TEXT,
                    src TEXT, chapter TEXT, PRIMARY KEY (src, id));
                 -- 主键已经是 (src, id),只是少了 source_note 列(schema 3 的形状)
                 CREATE TABLE card (id TEXT NOT NULL, title TEXT, body TEXT, src TEXT,
                    tags TEXT, PRIMARY KEY (src, id));
                 CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO card VALUES('c1', '卡片标题', '卡片正文', 'bankA', 'tag');
                 PRAGMA user_version = 3;",
            )
            .unwrap();
        }

        let b = IndexBuilder::open(&db_path).unwrap();
        b.init_schema().expect("migration must succeed");
        let conn = b.connection();

        // 1. 列补上了
        assert!(
            has_column(conn, "card", "source_note").unwrap(),
            "card 表必须补上 source_note 列"
        );

        // 2. 行没丢
        let cards: i64 = conn
            .query_row("SELECT COUNT(*) FROM card", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cards, 1, "迁移不应丢卡片");

        // 3. 版本号跟上
        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, SCHEMA_VERSION as i64, "user_version 应升到当前版本");
    }

    /// 迁移判定不能只看 `user_version` —— 库里结构是旧的,即使版本号写着新也要迁。
    /// (Python 侧 `kb_db.py::ensure_schema` 的注释记着这个坑。)
    #[test]
    fn migration_triggers_on_actual_shape_not_version_number() {
        let dir = small_tempdir();
        let db_path = dir.path().join("lying.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE q (id TEXT PRIMARY KEY, num INTEGER, type TEXT, question TEXT,
                    nq TEXT, nqstem TEXT, answer TEXT, answerText TEXT, analysis TEXT,
                    src TEXT, chapter TEXT);
                 PRAGMA user_version = 999;",
            )
            .unwrap();
        }
        let b = IndexBuilder::open(&db_path).unwrap();
        b.init_schema().expect("init must succeed");
        let conn = b.connection();
        assert!(
            pk_is(conn, "q", &["src", "id"]).unwrap(),
            "user_version 说 999 也得按实际结构迁移"
        );
        let user_version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(user_version, SCHEMA_VERSION as i64, "迁移后版本号要写回");
    }

    /// `nqstem` 精确命中是搜索的第一步 —— 必须走索引,不能全表扫描。
    #[test]
    fn nqstem_lookup_uses_index() {
        let b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        let plan: String = b
            .connection()
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id FROM q WHERE nqstem = ?",
                params!["x"],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan.contains("idx_nqstem"),
            "nqstem 查询应走索引,实际计划:{plan}"
        );
    }

    // ================ H2(R-023):rebuild 失败不得留下空索引 ================

    /// 磁盘上索引的现状 —— **新开一个连接**读,不依赖任何内存态。
    ///
    /// H2 的契约是关于**磁盘上的索引**的,所以验证必须从新连接读:
    /// builder 自己手里的连接看不到「另一个进程/上一次运行」写下的状态。
    fn on_disk_q_rows(db: &Path) -> Vec<(String, String)> {
        let b = IndexBuilder::open(db).unwrap();
        let conn = b.connection();
        let mut stmt = conn
            .prepare("SELECT id, question FROM q ORDER BY id")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap();
        rows.map(|r| r.unwrap()).collect()
    }

    /// 磁盘上 `q_fts` 的行数 —— 与 `q` 必须一一对应(P1-1 的不变量)。
    fn on_disk_fts_rows(db: &Path) -> i64 {
        let b = IndexBuilder::open(db).unwrap();
        b.connection()
            .query_row("SELECT COUNT(*) FROM q_fts", [], |r| r.get(0))
            .unwrap()
    }

    /// H2:`rebuild` 的破坏段(truncate)与填充段(populate)必须在**同一个事务**里。
    ///
    /// 修复前:`rebuild` = init_schema → truncate(**独立事务,已提交**)→ populate(可能失败)。
    /// truncate 一提交,索引就空了;populate 随后失败 → `rebuild` 返回 Err,
    /// 但磁盘上留下的是一个**空库**。GUI 的 watcher 在题库文件写到一半时触发 rebuild,
    /// 用户就得到一个「能搜 → 突然什么都搜不到」的索引。
    ///
    /// 契约:rebuild 失败 → **旧索引原样保留**(行数 + 内容都不变)。
    #[test]
    fn failed_rebuild_keeps_previous_index_intact() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        let crawl = dir.path().join("crawl");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(&crawl).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[{"id":"keep-1","number":1,"type":"single","question":"原有题干","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let db = dir.path().join("index.db");
        {
            let mut b = IndexBuilder::open(&db).unwrap();
            b.rebuild(dir.path()).expect("首次 rebuild 应成功");
            assert_eq!(b.stats().unwrap().questions, 1, "先建出 1 题的索引");
        }

        // data_root 坏掉:两个 source 的目录都没了 → source 级失败 → rebuild 整体失败。
        // (真实场景:watcher 在题库目录被搬走/重建时触发了 rebuild。)
        std::fs::remove_dir_all(&banks).unwrap();
        std::fs::remove_dir_all(&crawl).unwrap();

        {
            let mut b = IndexBuilder::open(&db).unwrap();
            b.rebuild(dir.path())
                .expect_err("data_root 不可用 → rebuild 必须失败");
        }

        // 关键断言:**新开一个连接**看磁盘上的库 —— 失败后旧索引必须原样还在。
        let rows = on_disk_q_rows(&db);
        assert_eq!(
            rows,
            vec![("keep-1".to_string(), "原有题干".to_string())],
            "失败的 rebuild 不得把磁盘上的索引清空"
        );
        assert_eq!(on_disk_fts_rows(&db), 1, "FTS 索引也必须原样保留");
    }

    /// H2 的第二条触发路径:**文件级**失败(题库 JSON 写到一半 / 格式坏了)。
    ///
    /// 这是 GUI watcher 最常见的场景 —— 它不知道文件是不是写完了。
    /// 修复前同样留下空库。
    #[test]
    fn failed_rebuild_with_malformed_bank_keeps_previous_index_intact() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[{"id":"keep-1","number":1,"type":"single","question":"原有题干","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let db = dir.path().join("index.db");
        {
            let mut b = IndexBuilder::open(&db).unwrap();
            b.rebuild(dir.path()).expect("首次 rebuild 应成功");
        }

        // 文件写坏了 → 文件级失败 → 0 bank + 有错误 → 整体失败
        std::fs::write(banks.join("a.json"), "{ broken json").unwrap();

        {
            let mut b = IndexBuilder::open(&db).unwrap();
            let err = b
                .rebuild(dir.path())
                .expect_err("文件级失败 → rebuild 必须失败");
            assert!(err.to_string().contains("文件加载失败"), "err: {err}");
        }

        let rows = on_disk_q_rows(&db);
        assert_eq!(
            rows,
            vec![("keep-1".to_string(), "原有题干".to_string())],
            "文件级失败同样不得把磁盘上的索引清空"
        );
        assert_eq!(on_disk_fts_rows(&db), 1, "FTS 索引也必须原样保留");
    }

    /// H2 的另一半契约:成功的 rebuild 必须**完全替换**内容 —— 上一版的题不能残留。
    ///
    /// 与 `failed_rebuild_*` 互补:一条钉住「失败不留空库」,一条钉住「成功不留旧行」。
    /// 两条合起来才完整描述 rebuild 的原子性。
    #[test]
    fn successful_rebuild_replaces_previous_content() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("old.json"),
            r#"{"meta":{"title":"旧"},"questions":[{"id":"old-1","number":1,"type":"single","question":"旧题干","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let db = dir.path().join("index.db");
        let mut b = IndexBuilder::open(&db).unwrap();
        b.rebuild(dir.path()).expect("首次 rebuild");
        assert_eq!(b.stats().unwrap().questions, 1);

        // 换成另一份题库:旧文件删掉,新文件加进来
        std::fs::remove_file(banks.join("old.json")).unwrap();
        std::fs::write(
            banks.join("new.json"),
            r#"{"meta":{"title":"新"},"questions":[{"id":"new-1","number":1,"type":"single","question":"新题干","answerKeys":["B"]}]}"#,
        )
        .unwrap();

        b.rebuild(dir.path()).expect("第二次 rebuild");

        let s = b.stats().unwrap();
        assert_eq!(s.questions, 1, "上一版的行不能残留(应为新库的 1 题)");
        assert_eq!(s.banks, 1);
        let rows = on_disk_q_rows(&db);
        assert_eq!(
            rows,
            vec![("new-1".to_string(), "新题干".to_string())],
            "成功的 rebuild 必须完全替换内容"
        );
        assert_eq!(on_disk_fts_rows(&db), 1, "FTS 也不能残留上一版的行");
    }

    /// `populate()` 的错误语义回归护栏:整体失败(0 bank + 有错误)时**不得**动既有行。
    ///
    /// `populate` 是 public、语义是「不清空,增量插入」—— 整体失败时既有的题必须还在。
    /// 这条守的是 H2 的修复没有顺手把 `populate` 改成「先清空再填」。
    #[test]
    fn populate_overall_failure_keeps_existing_rows() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[{"id":"keep-1","number":1,"type":"single","question":"原有题干","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        b.init_schema().unwrap();
        b.populate(dir.path()).expect("首次 populate");
        assert_eq!(b.stats().unwrap().questions, 1);

        // 把题库文件写坏 → 0 bank + 文件级错误 → 整体失败
        std::fs::write(banks.join("a.json"), "{ broken").unwrap();
        let err = b.populate(dir.path()).expect_err("0 题入库必须报错");
        assert!(err.to_string().contains("文件加载失败"), "err: {err}");

        // 既有行必须还在(populate 不清空,失败也不该清空)
        assert_eq!(
            b.stats().unwrap().questions,
            1,
            "populate 失败不得清掉既有行"
        );
    }

    /// `populate()` 的错误语义回归护栏:**source 级**失败要记成 issue,
    /// 且**不能**拖垮其他 source —— 有 bank 进来就算整体成功。
    ///
    /// 这里 `crawl/` 缺失 → CrawlCardsSource 整体失败(Schema);`banks/` 正常 → 题库照常入库。
    #[test]
    fn source_level_failure_is_recorded_and_other_sources_continue() {
        let dir = small_tempdir();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        // 故意不建 crawl/ → CrawlCardsSource 整体失败
        std::fs::write(
            banks.join("a.json"),
            r#"{"meta":{"title":"A"},"questions":[{"id":"q1","number":1,"type":"single","question":"题干","answerKeys":["A"]}]}"#,
        )
        .unwrap();

        let mut b = IndexBuilder::open_in_memory().unwrap();
        let stats = b.rebuild(dir.path()).expect("有 bank 进来就不算整体失败");

        assert_eq!(stats.banks, 1, "健康 source 的数据必须照常入库");
        assert_eq!(stats.questions, 1);
        assert_eq!(stats.errors, 1, "source 级失败要计 1 个错误");
        assert_eq!(stats.issues.len(), 1, "source 级失败要记 1 条 issue");
        assert_eq!(
            stats.issues[0].source_id, "crawl_cards",
            "issue 应指向整体失败的那个 source"
        );
        assert_eq!(
            b.stats().unwrap().questions,
            1,
            "DB 里应有健康 source 的 1 题"
        );
    }

    /// U4 / R-051:打开索引失败时,原始 `rusqlite::Error` 必须**保得住类型**。
    ///
    /// 缺陷(修复前):`IndexBuilder::open` 用
    /// `EngineError::other(format!("open {}: {e}", db_path.display()))`
    /// 把 SQLite 错误**拍平成字符串** —— 类型信息在 `format!` 那一步就没了:
    /// - `Error::source()` 返回 `None`
    /// - `downcast_ref::<rusqlite::Error>()` 永远返回 `None`
    ///
    /// 后果:调用方**无法按类型分支** —— 分不清「路径非法」「库被锁」「磁盘满」,
    /// 只能去字符串里猜。`EngineError::from_source` 保留原始错误作为 `source`,
    /// 这条测试就是钉住这个契约的。
    #[test]
    fn index_open_failure_preserves_rusqlite_error_type() {
        use std::error::Error as _;

        // 父路径是**普通文件** → SQLite 必然开不了库(SQLITE_CANTOPEN)
        let dir = small_tempdir();
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, b"x").unwrap();

        let err = match IndexBuilder::open(blocker.join("questions.db")) {
            Ok(_) => panic!("对着普通文件开库必须失败 —— 否则这条测试没咬住契约"),
            Err(e) => e,
        };

        let src = err
            .source()
            .expect("引擎错误必须把原始类型化错误保留为 `source`(拍平成字符串就找不回了)");

        assert!(
            src.downcast_ref::<rusqlite::Error>().is_some(),
            "source 必须能 downcast 回 `rusqlite::Error`,实际拿到的是: {src:?}"
        );
    }
}
