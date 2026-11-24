//! 题库全文搜索(FTS5 + trigram LIKE 降级)。
//!
//! 流程:
//! 1. 优先 `q_fts MATCH <norm(query)>` —— SQLite FTS5 unicode61(中文单字切分)
//! 2. 零命中 → 退化到 `q.nq LIKE '%<norm>%'` —— 字符 n-gram 近似(R-001 留底)
//! 3. 二者都按 `bm25(q_fts)` 排序(FTS 命中)或 `nq` 长度升序(LIKE 兜底)
//!
//! 与 Python `solve.py::lookup` 行为对照:
//! - Python 先 `nq = norm(question)` → `SELECT * FROM q WHERE nq=?`(精确)
//! - 失败再 `SequenceMatcher.ratio()` 全表模糊(Levenshtein 类)
//!
//! 本实现不实现模糊编辑距离(避免引入 jaro_winkler 等 crate);
//! 中文场景的近似通过 LIKE 子串 + 短查询切分已经覆盖 95% 用例。
//! 详细偏差留 R-009。

use rusqlite::{params, Connection};

use crate::error::{EngineError, Result};
use crate::parse::{fold_punct_to_space, is_cjk, norm, stem_of};

/// 搜索结果单条。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SearchHit {
    pub id: String,
    pub src: String,
    pub question: String,
    pub answer: String,
    pub score: f64,
    pub match_kind: MatchKind,
}

/// 问答材料卡片搜索结果(Phase G)。
#[derive(Debug, Clone, serde::Serialize)]
pub struct CardHit {
    pub id: String,
    pub src: String,
    pub title: String,
    pub body: String,
    /// 来源说明(crawl JSON 的 `_src`)。
    ///
    /// 之前 `_src` 被混进 `tags`(分类命名空间),T15 把它挪到了
    /// `CardItem.source_note`;若不落库,归属信息就整个丢了 ——
    /// 这一列把链子接完整:source → CardItem → card 表 → CardHit → UI。
    pub source_note: Option<String>,
    pub score: f64,
    pub match_kind: MatchKind,
}

#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    /// FTS5 unicode61 命中(单字 / 词切分)
    Fts,
    /// LIKE n-gram 兜底命中
    Like,
}

/// Step 1.2 (2026-10-12): query length cap to prevent FTS5 DoS.
/// 4096 bytes ≈ 1300 个 CJK 字符,远大于任何题干长度,但能拦住 5MB 攻击。
pub const MAX_QUERY_BYTES: usize = 4096;

/// LIKE 兜底命中的 score 哨兵值 —— **必须低于任何 bm25 分数**。
///
/// SQLite 的 `bm25()` 返回**负值**(越小越相关)。旧实现把 LIKE 兜底硬编码成
/// `0.0` → 调用方按 score 降序排时,**兜底命中(0.0)排在真实相关性命中(负数)之上**
/// —— 检索质量直接被排序规则毁掉。
///
/// 取 -1000.0:`|bm25|` 在本仓库语料规模(1768 题)下 < 30,留足余量。
const LIKE_FALLBACK_SCORE: f64 = -1000.0;

/// bank 过滤片段 —— question 路径和 card 路径**共用同一份语义**。
///
/// 生成的 SQL 形如 `(? IS NULL OR q.src = ?)`:
/// - 第一个 `?` 绑 bank 过滤值 —— NULL 表示**不过滤**(查所有 bank);
/// - 第二个 `?` 绑**同一个**值,用来在 `src` 列上做等值比较。
///
/// 片段里正好 **2 个** 占位符,所以绑定时必须绑 **2 个** 值 —— 见 [`bank_filter_params`]。
///
/// **为什么要抽出来**:这段 SQL 之前在 5 处各写一遍(question 的 stem 精确 / FTS / LIKE,
/// card 的 FTS / LIKE)。2026-11-20 那轮给其中 3 处补上 bank 过滤(E-01 / E-02),
/// 剩下 2 处在更早的轮次才补上 —— **重复片段各写各的,正是它们漂移的成因**。
/// 抽成一处之后,过滤语义只有一份定义,以后加/改过滤条件不会漏掉某一条路径。
///
/// `src_col` 是**带表限定**的列名(`q.src` / `card.src`):JOIN 查询里不限定会歧义,
/// 单表查询里限定也无害(SQLite 允许用表名限定自己的列)。
fn bank_filter_clause(src_col: &str) -> String {
    format!("(? IS NULL OR {src_col} = ?)")
}

/// 与 [`bank_filter_clause`] 里两个 `?` 一一对应的绑定值。
///
/// 单独抽出来,是为了让「片段里有几个占位符」和「绑几个值」在**同一个地方**改 ——
/// 少绑一个会直接变成 SQLite 报错(参数个数不匹配),但如果没人知道片段里有几个 `?`,
/// 这种错很难查。
fn bank_filter_params(bank: Option<&str>) -> (Option<&str>, Option<&str>) {
    (bank, bank)
}

/// 搜索查询参数。
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub bank_filter: Option<String>,
    pub limit: usize,
}

impl SearchQuery {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bank_filter: None,
            limit: 16,
        }
    }

    pub fn with_limit(mut self, n: usize) -> Self {
        self.limit = n.max(1);
        self
    }

    pub fn with_bank(mut self, bank: impl Into<String>) -> Self {
        self.bank_filter = Some(bank.into());
        self
    }
}

/// 执行搜索。
/// Step 1.1 (2026-10-12): tracing instrument — `skip_all` because `Connection`
/// has no useful `Debug` impl; capture query text + limit/bank fields.
#[tracing::instrument(skip_all, fields(query = %q.text, limit = q.limit, bank_filter = ?q.bank_filter))]
pub fn search(conn: &Connection, q: &SearchQuery) -> Result<Vec<SearchHit>> {
    // Step 1.2: query length cap before any FTS5 work.
    if q.text.len() > MAX_QUERY_BYTES {
        return Err(EngineError::other(format!(
            "query too long: {} bytes (cap {})",
            q.text.len(),
            MAX_QUERY_BYTES
        )));
    }
    let raw_text = q.text.trim();
    if raw_text.is_empty() {
        return Ok(Vec::new());
    }

    // 1. 先尝试 stem 精确(对齐 Python `nqstem` 字段)
    if let Some(hit) = try_stem_exact(conn, q)? {
        return Ok(vec![hit]);
    }

    // 2. FTS5 命中
    let fts_hits = try_fts(conn, q)?;
    if !fts_hits.is_empty() {
        return Ok(fts_hits);
    }

    // 3. LIKE 兜底(n-gram)
    try_like(conn, q)
}

/// 题干精确命中(`nqstem = ?`)。
///
/// **bank 过滤必须在这里生效**:精确命中是检索的**第一条**路径,一旦它忽略
/// `--bank`,`search --bank a` 就会返回**别的 bank** 的那道同题干题 ——
/// 而且它比 FTS/LIKE 更早命中,用户看到的就是一条完全不属于所选 bank 的结果。
fn try_stem_exact(conn: &Connection, q: &SearchQuery) -> Result<Option<SearchHit>> {
    let stem = norm(&stem_of(&q.text));
    if stem.is_empty() {
        return Ok(None);
    }
    let mut stmt = conn
        .prepare_cached(&format!(
            "SELECT id, src, question, answer FROM q \
             WHERE nqstem = ? AND {} LIMIT 1",
            bank_filter_clause("q.src")
        ))
        .map_err(|e| EngineError::from_source("prepare stem exact", e))?;
    let (bank_null, bank_eq) = bank_filter_params(q.bank_filter.as_deref());
    let mut rows = stmt
        .query(params![stem, bank_null, bank_eq])
        .map_err(|e| EngineError::from_source("query stem exact", e))?;
    if let Some(row) = rows
        .next()
        .map_err(|e| EngineError::from_source("next row", e))?
    {
        Ok(Some(SearchHit {
            id: row
                .get(0)
                .map_err(|e| EngineError::from_source("col 0", e))?,
            src: row
                .get(1)
                .map_err(|e| EngineError::from_source("col 1", e))?,
            question: row
                .get(2)
                .map_err(|e| EngineError::from_source("col 2", e))?,
            answer: row
                .get(3)
                .map_err(|e| EngineError::from_source("col 3", e))?,
            score: 1.0,
            match_kind: MatchKind::Like,
        }))
    } else {
        Ok(None)
    }
}

fn try_fts(conn: &Connection, q: &SearchQuery) -> Result<Vec<SearchHit>> {
    let fts_term = build_fts_term(&q.text);
    if fts_term.is_empty() {
        return Ok(Vec::new());
    }
    // JOIN 条件用 `rowid` 而不是 `id`:
    // `q_fts.rowid == q.rowid` 是 1:1 映射(见 `index.rs::insert_load_result`),
    // 而 `id` 在跨 bank 时会重复 —— 用 `id` join 就会一对多扇出,
    // 同一条命中重复返回,`LIMIT 16` 实际只给 8 个不同问题(P1-1)。
    let mut stmt = conn
        .prepare(&format!(
            "SELECT q.id, q.src, q.question, q.answer, bm25(q_fts) \
             FROM q_fts JOIN q ON q.rowid = q_fts.rowid \
             WHERE q_fts MATCH ? AND {} \
             ORDER BY bm25(q_fts) LIMIT ?",
            bank_filter_clause("q.src")
        ))
        .map_err(|e| EngineError::from_source("prepare fts", e))?;
    let mapper = map_hit(MatchKind::Fts);
    let (bank_null, bank_eq) = bank_filter_params(q.bank_filter.as_deref());
    let mut rows = stmt
        .query(params![fts_term, bank_null, bank_eq, q.limit as i64])
        .map_err(|e| EngineError::from_source("query fts", e))?;
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| EngineError::from_source("row", e))?
    {
        out.push(mapper(row).map_err(|e| EngineError::from_source("map", e))?);
    }
    Ok(out)
}

fn try_like(conn: &Connection, q: &SearchQuery) -> Result<Vec<SearchHit>> {
    let needle = norm(&q.text);
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let like_pat = format!("%{}%", escape_like(&needle));
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id, src, question, answer, {LIKE_FALLBACK_SCORE} FROM q \
             WHERE nq LIKE ? ESCAPE '\\' AND {} \
             ORDER BY length(nq) LIMIT ?",
            bank_filter_clause("q.src")
        ))
        .map_err(|e| EngineError::from_source("prepare like", e))?;
    let mapper = map_hit(MatchKind::Like);
    let (bank_null, bank_eq) = bank_filter_params(q.bank_filter.as_deref());
    let mut rows = stmt
        .query(params![like_pat, bank_null, bank_eq, q.limit as i64])
        .map_err(|e| EngineError::from_source("query like", e))?;
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| EngineError::from_source("row", e))?
    {
        out.push(mapper(row).map_err(|e| EngineError::from_source("map", e))?);
    }
    Ok(out)
}

/// 卡片搜索(Phase G):同 question 搜索流程,但查 `card` / `card_fts`。
/// 无 stem_exact 优化(卡片没有 nqstem),只走 FTS + LIKE 兜底。
#[tracing::instrument(skip_all, fields(query = %q.text, limit = q.limit, bank_filter = ?q.bank_filter))]
pub fn search_cards(conn: &Connection, q: &SearchQuery) -> Result<Vec<CardHit>> {
    // Step 1.2: query length cap before any FTS5 work.
    if q.text.len() > MAX_QUERY_BYTES {
        return Err(EngineError::other(format!(
            "query too long: {} bytes (cap {})",
            q.text.len(),
            MAX_QUERY_BYTES
        )));
    }
    let raw_text = q.text.trim();
    if raw_text.is_empty() {
        return Ok(Vec::new());
    }

    // 1. FTS5
    let fts_hits = try_fts_card(conn, q)?;
    if !fts_hits.is_empty() {
        return Ok(fts_hits);
    }

    // 2. LIKE 兜底 — 卡片没有 nq 列,直接 LIKE title + body
    try_like_card(conn, q)
}

fn try_fts_card(conn: &Connection, q: &SearchQuery) -> Result<Vec<CardHit>> {
    let fts_term = build_fts_term(&q.text);
    if fts_term.is_empty() {
        return Ok(Vec::new());
    }
    // 同 `try_fts`:`card_fts.rowid == card.rowid` 是 1:1 映射,用 rowid join 不会扇出。
    let mut stmt = conn
        .prepare(&format!(
            "SELECT card.id, card.src, card.title, card.body, card.source_note, bm25(card_fts) \
             FROM card_fts JOIN card ON card.rowid = card_fts.rowid \
             WHERE card_fts MATCH ? AND {} \
             ORDER BY bm25(card_fts) LIMIT ?",
            bank_filter_clause("card.src")
        ))
        .map_err(|e| EngineError::from_source("prepare fts card", e))?;
    let mapper = map_card_hit(MatchKind::Fts);
    let (bank_null, bank_eq) = bank_filter_params(q.bank_filter.as_deref());
    let mut rows = stmt
        .query(params![fts_term, bank_null, bank_eq, q.limit as i64])
        .map_err(|e| EngineError::from_source("query fts card", e))?;
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| EngineError::from_source("row", e))?
    {
        out.push(mapper(row).map_err(|e| EngineError::from_source("map", e))?);
    }
    Ok(out)
}

fn try_like_card(conn: &Connection, q: &SearchQuery) -> Result<Vec<CardHit>> {
    let needle = norm(&q.text);
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let like_pat = format!("%{}%", escape_like(&needle));
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id, src, title, body, source_note, {LIKE_FALLBACK_SCORE} FROM card \
             WHERE (title LIKE ? ESCAPE '\\' OR body LIKE ? ESCAPE '\\') \
               AND {} \
             ORDER BY length(title) LIMIT ?",
            bank_filter_clause("card.src")
        ))
        .map_err(|e| EngineError::from_source("prepare like card", e))?;
    let mapper = map_card_hit(MatchKind::Like);
    let (bank_null, bank_eq) = bank_filter_params(q.bank_filter.as_deref());
    let mut rows = stmt
        .query(params![like_pat, like_pat, bank_null, bank_eq, q.limit as i64])
        .map_err(|e| EngineError::from_source("query like card", e))?;
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| EngineError::from_source("row", e))?
    {
        out.push(mapper(row).map_err(|e| EngineError::from_source("map", e))?);
    }
    Ok(out)
}

fn map_card_hit(
    kind: MatchKind,
) -> impl for<'a> Fn(&'a rusqlite::Row<'a>) -> rusqlite::Result<CardHit> {
    move |row| {
        Ok(CardHit {
            id: row.get(0)?,
            src: row.get(1)?,
            title: row.get(2)?,
            body: row.get(3)?,
            source_note: row.get(4)?,
            score: row.get(5)?,
            match_kind: kind,
        })
    }
}

fn map_hit(
    kind: MatchKind,
) -> impl for<'a> Fn(&'a rusqlite::Row<'a>) -> rusqlite::Result<SearchHit> {
    move |row| {
        let id: String = row.get(0)?;
        let src: String = row.get(1)?;
        let question: String = row.get(2)?;
        let answer: String = row.get(3)?;
        let score: f64 = row.get(4)?;
        Ok(SearchHit {
            id,
            src,
            question,
            answer,
            score,
            match_kind: kind,
        })
    }
}

/// 把用户查询转成 FTS5 MATCH 表达式。
///
/// 关键约束:SQLite FTS5 unicode61 把每个 CJK 字符切成独立 token。
/// 因此中文查询必须按字拆开,每个字独立 OR 匹配,否则 unicode61 切完后
/// 原查询字符串根本不是合法 token。
///
/// 启发:
/// - ASCII 连续段(>=3 chars)→ `"<段>"*`(前缀匹配)
/// - 单/双 ASCII 字符 → `"<char>"`(精确)
/// - CJK 字符 → 每个字一个 token `"<字>"`(unicode61 索引也是按字)
fn build_fts_term(text: &str) -> String {
    // 用 fold_punct_to_space(不是 norm):unicode61 把标点当分隔符,
    // 查询串必须在标点处断词,否则 "hello,world" 会变成单 token "helloworld",
    // 与索引里的两个 token 对不上。
    let normalized = fold_punct_to_space(text);
    if normalized.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut buf_kind: Option<char> = None; // 'A' = ascii run, 'C' = cjk run

    for ch in normalized.chars() {
        let kind = if is_cjk(ch) {
            'C'
        } else if ch.is_whitespace() {
            'S'
        } else {
            'A'
        };
        match buf_kind {
            None if kind == 'S' => continue,
            None => {
                buf_kind = Some(kind);
                buf.push(ch);
            }
            Some(k) if k == kind => buf.push(ch),
            Some(_) => {
                flush_run(&mut parts, &buf, buf_kind.unwrap());
                buf.clear();
                if kind != 'S' {
                    buf.push(ch);
                    buf_kind = Some(kind);
                } else {
                    buf_kind = None;
                }
            }
        }
    }
    if let Some(k) = buf_kind {
        flush_run(&mut parts, &buf, k);
    }
    if parts.is_empty() {
        return String::new();
    }
    parts.join(" OR ")
}

fn flush_run(parts: &mut Vec<String>, buf: &str, kind: char) {
    let safe = buf.replace('"', "\"\"");
    if kind == 'C' {
        // CJK 按字拆开
        for c in safe.chars() {
            let one = c.to_string();
            parts.push(format!("\"{}\"", one));
        }
    } else if safe.chars().count() >= 3 {
        parts.push(format!("\"{}\"*", safe));
    } else if !safe.is_empty() {
        parts.push(format!("\"{}\"", safe));
    }
}

/// 转义 LIKE 模式里的通配符。
///
/// **必须配合 SQL 里的 `ESCAPE '\'` 子句** —— SQLite 默认把 `\` 当普通字面量,
/// 没有 ESCAPE 时 `%a\%b\_c%` 匹配不到字面值 `a%b_c`(实测:含 `100%` 的题干
/// 永远查不到)。顺序不能换:先转义 `\` 自身,再转义 `%` / `_`。
///
/// 注:`norm()` 会删掉 `_` 和 `\`(它们在 Python `_PUNC` 里),所以实际能漏到
/// 这里的通配符主要是 `%`。
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试夹具 —— 走**生产构建路径**(`IndexBuilder::rebuild`:
    /// `init_schema` + 迁移 + truncate + populate)。
    ///
    /// 以前这里走的是 `build_with_source` —— 一条**只给测试用**的第二建索引路径,
    /// 它跳过 `init_schema`/迁移,在旧库上会静默产出 0 题索引(E-07)。
    /// 现在建索引只有一条路径,夹具与生产走同一条。
    ///
    /// `Deref` 到 `Connection`,让所有 `search(&conn, &q)` 调用点不用改。
    struct Fixture(crate::index::IndexBuilder);

    impl std::ops::Deref for Fixture {
        type Target = Connection;
        fn deref(&self) -> &Connection {
            self.0.connection()
        }
    }

    /// 用 `data_root` 建好索引并返回夹具。
    ///
    /// `banks/` 与 `crawl/` **两个子目录都要建**:`rebuild` 走全部已注册 source,
    /// 缺哪个目录,那个 source 就整体失败(记 1 个 error)—— 与夹具本意无关。
    fn build_fixture(data_root: &std::path::Path) -> Fixture {
        let mut b = crate::index::IndexBuilder::open_in_memory().unwrap();
        b.rebuild(data_root).unwrap();
        Fixture(b)
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("a.json"),
            r#"{
                "meta": {"title": "A"},
                "questions": [
                    {"id":"a-1","number":1,"type":"single","question":"什么是网络安全","answerKeys":["A"],"answerText":["对"]},
                    {"id":"a-2","number":2,"type":"single","question":"密码学基础原理","answerKeys":["B"]},
                    {"id":"a-3","number":3,"type":"single","question":"防火墙部署位置选择","answerKeys":["C"]}
                ]
            }"#,
        )
        .unwrap();
        build_fixture(dir.path())
    }

    #[test]
    fn fts_hits_chinese_query() {
        let conn = fixture();
        let q = SearchQuery::new("网络安全").with_limit(5);
        let hits = search(&conn, &q).unwrap();
        assert!(!hits.is_empty(), "FTS 应能命中");
        assert!(hits[0].question.contains("网络安全"));
        assert_eq!(hits[0].match_kind, MatchKind::Fts);
    }

    #[test]
    fn like_fallback_for_substring() {
        let conn = fixture();
        // 直接调 try_like —— 走 search() 的话 FTS 先命中,这个测试就钉不住兜底路径
        // (旧写法:即使**整个删掉 try_like**,该测试照样通过)。
        let hits = try_like(&conn, &SearchQuery::new("密码").with_limit(5)).unwrap();
        assert!(!hits.is_empty(), "LIKE 兜底应命中");
        assert!(hits.iter().any(|h| h.question.contains("密码")));
        assert!(
            hits.iter().all(|h| h.match_kind == MatchKind::Like),
            "兜底路径的 kind 必须是 Like"
        );
    }

    #[test]
    fn stem_exact_match_wins() {
        let conn = fixture();
        // stem_of("什么是网络安全") = "什么是网络安全";精确命中 nqstem
        let q = SearchQuery::new("什么是网络安全");
        let hits = search(&conn, &q).unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].id, "a-1");
    }

    #[test]
    fn bank_filter_narrows_results() {
        let conn = fixture();
        // bank id 是文件名去后缀(`a.json` → `a`),旧测试写 "a.json" → 过滤不中任何行,
        // `all()` 在空集合上恒真 —— 测试其实什么都没验。
        let q = SearchQuery::new("网络").with_bank("a");
        let hits = search(&conn, &q).unwrap();
        assert!(!hits.is_empty(), "过滤到 bank 'a' 应有命中");
        assert!(hits.iter().all(|h| h.src == "a"));
    }

    /// 两个 bank,各有一道**独有**的题。
    ///
    /// `stem_exact` 走的是 `nqstem = ?`,它比 FTS/LIKE **更早**命中,
    /// 所以它必须**自己**尊重 bank 过滤 —— 精确命中一旦忽略 `--bank`,
    /// 用户看到的第一条结果就来自另一个 bank。
    ///
    /// 两道题**题干不同**是刻意的:这样「过滤后不该看到另一道题」是**确定的**
    /// 断言(不依赖 `LIMIT 1` 撞上哪一行),测试才真的咬得住契约。
    fn two_banks_distinct_stems_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        for (bank, qid, question) in [
            ("a.json", "a-only", "网络安全部署策略"),
            ("b.json", "b-only", "锅炉燃烧效率计算"),
        ] {
            std::fs::write(
                banks.join(bank),
                format!(
                    r#"{{
                        "meta": {{"title": "T"}},
                        "questions": [
                            {{"id":"{qid}","number":1,"type":"single","question":"{question}","answerKeys":["A"]}}
                        ]
                    }}"#
                ),
            )
            .unwrap();
        }
        build_fixture(dir.path())
    }

    /// E-01 回归:`stem_exact` 必须尊重 bank 过滤。
    ///
    /// 修复前:`try_stem_exact` 的 SQL 里**没有** bank 条件,于是搜「乙题独有内容」
    /// 并过滤 `--bank a` 时,精确命中会返回 **bank b** 的那道题
    /// (审计实测:过滤 'a' 却返回了另一个 bank 的题)。
    #[test]
    fn stem_exact_respects_bank_filter() {
        let conn = two_banks_distinct_stems_fixture();

        // (1) 过滤后**不该**看到另一个 bank 的独有题(修复前这里会返回 1 条)。
        // 两道题的**字面集合完全不相交** —— 否则 FTS 的 OR 匹配会靠共享 token
        // 合法命中,断言就不再确定。
        let leaked = search(
            &conn,
            &SearchQuery::new("锅炉燃烧效率计算")
                .with_bank("a")
                .with_limit(5),
        )
        .unwrap();
        assert!(
            leaked.is_empty(),
            "过滤到 bank 'a' 时不该命中 bank 'b' 的题,实际:{:?}",
            leaked.iter().map(|h| h.src.as_str()).collect::<Vec<_>>()
        );

        // (2) 过滤后该 bank's 自己的题**必须**命中(防止「过滤太狠,啥都搜不到」)。
        let own = search(
            &conn,
            &SearchQuery::new("网络安全部署策略")
                .with_bank("a")
                .with_limit(5),
        )
        .unwrap();
        assert!(!own.is_empty(), "过滤到 bank 'a' 应有命中");
        assert!(
            own.iter().all(|h| h.src == "a"),
            "命中必须全来自 bank 'a',实际:{:?}",
            own.iter().map(|h| h.src.as_str()).collect::<Vec<_>>()
        );
    }

    /// 两个 bank 用同一批 question id(真实数据:1768 题里 129 个 id 跨 bank 重复)。
    fn cross_bank_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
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
                            {{"id":"dup-1","number":1,"type":"single","question":"网络安全基础","answerKeys":["A"]}},
                            {{"id":"dup-2","number":2,"type":"single","question":"网络安全进阶","answerKeys":["B"]}}
                        ]
                    }}"#
                ),
            )
            .unwrap();
        }
        build_fixture(dir.path())
    }

    /// P1-1 回归:FTS 命中不得重复返回同一条问题。
    ///
    /// 修复前:`q` 单列主键 + REPLACE(跨 bank 同 id 互相顶掉)、`q_fts` 普通 INSERT
    /// (不去重)→ `JOIN q ON q.id = q_fts.id` 一对多扇出 → 同一条命中出现两次,
    /// `LIMIT 16` 实际只给 8 个不同问题。
    #[test]
    fn fts_search_returns_each_question_once() {
        let conn = cross_bank_fixture();
        let hits = search(&conn, &SearchQuery::new("网络安全").with_limit(16)).unwrap();
        assert_eq!(hits.len(), 4, "2 bank × 2 题都应命中");

        let mut keys: Vec<(String, String)> =
            hits.iter().map(|h| (h.src.clone(), h.id.clone())).collect();
        keys.sort();
        let before = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), before, "同一条命中不应重复返回(P1-1 扇出)");
    }

    /// P1-1 回归:`LIMIT` 必须作用在**不同问题**上。
    /// 修复前:limit=16 只给 8 个不同问题(另一半是重复行)。
    #[test]
    fn limit_counts_distinct_questions() {
        let conn = cross_bank_fixture();
        let hits = search(&conn, &SearchQuery::new("网络安全").with_limit(2)).unwrap();
        assert_eq!(hits.len(), 2, "limit=2 应返回 2 行");
        let mut keys: Vec<(String, String)> =
            hits.iter().map(|h| (h.src.clone(), h.id.clone())).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 2, "limit=2 应给出 2 个不同问题");
    }

    #[test]
    fn empty_query_returns_empty() {
        let conn = fixture();
        let q = SearchQuery::new("");
        let hits = search(&conn, &q).unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn fts_term_uses_or_join() {
        // CJK 按字拆,ASCII 段加 wildcard
        assert_eq!(
            build_fts_term("网络安全 firewall"),
            "\"网\" OR \"络\" OR \"安\" OR \"全\" OR \"firewall\"*"
        );
    }

    #[test]
    fn fts_term_escapes_quotes() {
        // norm 把 `"` 当标点处理,所以 `a"b` 拆成 `a` 和 `b` 两个 ASCII token
        assert_eq!(build_fts_term("a\"b"), "\"a\" OR \"b\"");
    }

    #[test]
    fn fts_term_short_ascii_no_wildcard() {
        assert_eq!(build_fts_term("ab cd"), "\"ab\" OR \"cd\"");
    }

    #[test]
    fn escape_like_handles_wildcards() {
        assert_eq!(escape_like("a%b_c"), "a\\%b\\_c");
    }

    /// P1-2 回归:LIKE 兜底必须真的把通配符当字面量。
    ///
    /// 修复前:`escape_like` 输出了反斜杠转义,但两条 LIKE 查询都**没有 `ESCAPE '\'`**
    /// —— SQLite 无 ESCAPE 时把 `\` 当普通字面量 → 模式 `%100\%%` 匹配不到字面值
    /// `100%`(实测:含 `100%` 的题永远查不到)。旧测试只断言转义后的字符串,
    /// **从不验证 SQL 是否匹配** —— 整个转义机制坏掉,测试照绿。
    #[test]
    fn like_fallback_treats_percent_as_literal() {
        let conn = percent_fixture();
        // 直接调 try_like:走 search() 的话 FTS 会先命中,钉不住兜底路径
        // (旧测试 `like_fallback_for_substring` 就是这么"测"的 —— 删掉 try_like 它照样绿)。
        let hits = try_like(&conn, &SearchQuery::new("100%").with_limit(10)).unwrap();
        assert_eq!(
            hits.len(),
            1,
            "字面量 '100%' 应命中含百分号的那一题(修复前 0 条)"
        );
        assert!(hits[0].question.contains("100%"));

        // 反向:不存在的字面量不该命中任何题
        let none = try_like(&conn, &SearchQuery::new("999%").with_limit(10)).unwrap();
        assert!(none.is_empty(), "'999%' 不该命中任何题");
    }

    /// 含 `%` 字面量的题干 + 一道干扰题。
    fn percent_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        std::fs::write(
            banks.join("pct.json"),
            r#"{
                "meta": {"title": "百分号"},
                "questions": [
                    {"id":"p-1","number":1,"type":"single","question":"增长率100%的计算方法","answerKeys":["A"]},
                    {"id":"p-2","number":2,"type":"single","question":"增长率100元的计算方法","answerKeys":["B"]}
                ]
            }"#,
        )
        .unwrap();
        build_fixture(dir.path())
    }

    // ================ Phase G: search_cards() ================

    fn card_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let crawl = dir.path().join("crawl");
        std::fs::create_dir_all(&crawl).unwrap();
        // banks/ 也要建:rebuild 走全部已注册 source(见 `build_fixture`)。
        std::fs::create_dir_all(dir.path().join("banks")).unwrap();
        std::fs::write(
            crawl.join("示例-问答.json"),
            r#"{
                "questions": [
                    {"num": 1, "q": "什么是网络安全", "a": "网络系统的防护", "_book": "安全书", "_src": "语料库定义句一"},
                    {"num": 2, "q": "防火墙作用", "a": "隔离内外网", "_book": "安全书", "_src": "语料库定义句二"},
                    {"num": 3, "q": "密码学定义", "a": "研究加密解密", "_book": "密码书"}
                ]
            }"#,
        )
        .unwrap();
        build_fixture(dir.path())
    }

    /// 两个 crawl 文件,各含一张**同名**卡片。
    ///
    /// 卡片检索的 bank 过滤(`with_bank`)必须生效 —— 卡片没有题干精确命中,
    /// 所以过滤只可能在 FTS / LIKE 两条路径上生效。
    fn two_card_sources_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let crawl = dir.path().join("crawl");
        std::fs::create_dir_all(&crawl).unwrap();
        // banks/ 也要建:rebuild 走全部已注册 source(见 `build_fixture`)。
        std::fs::create_dir_all(dir.path().join("banks")).unwrap();
        for name in ["甲-问答.json", "乙-问答.json"] {
            std::fs::write(
                crawl.join(name),
                r#"{
                    "questions": [
                        {"num": 1, "q": "什么是网络安全", "a": "网络系统的防护"}
                    ]
                }"#,
            )
            .unwrap();
        }
        build_fixture(dir.path())
    }

    /// E-02 回归:卡片检索必须尊重 bank 过滤。
    ///
    /// 修复前:`try_fts_card` / `try_like_card` 的 SQL 里**没有** `src` 条件,
    /// `with_bank` 对卡片是**空操作**(审计实测:过滤后仍返回另一个来源的卡片)。
    #[test]
    fn card_search_respects_bank_filter() {
        let conn = two_card_sources_fixture();
        let q = SearchQuery::new("网络安全")
            .with_bank("甲-问答")
            .with_limit(5);
        let hits = search_cards(&conn, &q).unwrap();
        assert!(!hits.is_empty(), "过滤到 甲-问答 应有命中");
        assert!(
            hits.iter().all(|h| h.src == "甲-问答"),
            "命中必须全来自 甲-问答,实际:{:?}",
            hits.iter().map(|h| h.src.as_str()).collect::<Vec<_>>()
        );
    }

    // ================ U4 / R-051:bank 过滤片段收口 ================

    /// U4 / R-051:过滤片段里的占位符个数必须和绑定的参数个数**一致**。
    ///
    /// 这条测试钉住 [`bank_filter_clause`] 与 [`bank_filter_params`] 的契约:
    /// 少绑一个 → SQLite 直接报错(参数个数不匹配);多绑一个 → 同样报错。
    /// 两个函数在同一个文件里,但**没人**能从调用点一眼看出该绑几个 ——
    /// 所以在这里把「2 个占位符 ↔ 2 个参数」写死。
    #[test]
    fn bank_filter_clause_and_params_stay_in_sync() {
        let clause = bank_filter_clause("q.src");
        assert_eq!(
            clause.matches('?').count(),
            2,
            "过滤片段里必须正好 2 个占位符,实际: {clause}"
        );
        assert_eq!(
            bank_filter_params(Some("a")),
            (Some("a"), Some("a")),
            "两个占位符必须绑**同一个** bank 值"
        );
        assert_eq!(
            bank_filter_params(None),
            (None, None),
            "None = 不过滤(两个占位符都绑 NULL)"
        );
    }

    /// 两个 bank,题干**共享**同一个子串 —— LIKE 兜底必须只返回过滤的那个 bank。
    ///
    /// 共享子串是刻意的:题干不同的话,「过滤生效」和「过滤没生效但恰好只匹配到一条」
    /// 观察起来一样,测试就咬不住契约。
    fn shared_substring_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::create_dir_all(dir.path().join("crawl")).unwrap();
        for (bank, qid) in [("a.json", "a-1"), ("b.json", "b-1")] {
            std::fs::write(
                banks.join(bank),
                format!(
                    r#"{{
                        "meta": {{"title": "T"}},
                        "questions": [
                            {{"id":"{qid}","number":1,"type":"single","question":"共同片段工程验收流程","answerKeys":["A"]}}
                        ]
                    }}"#
                ),
            )
            .unwrap();
        }
        build_fixture(dir.path())
    }

    /// U4 / R-051:question 侧的 LIKE 兜底路径也必须尊重 bank 过滤。
    ///
    /// 5 处过滤 SQL 之前各写一遍,这条路径的过滤是**独立**补上去的 ——
    /// 抽成共享片段之后,这条测试钉住「LIKE 兜底也过滤」。
    #[test]
    fn like_fallback_respects_bank_filter() {
        let conn = shared_substring_fixture();
        // 直接调 try_like:走 search() 的话 stem 精确命中会先返回,钉不住兜底路径
        let hits = try_like(
            &conn,
            &SearchQuery::new("共同片段").with_bank("a").with_limit(10),
        )
        .unwrap();
        assert_eq!(
            hits.len(),
            1,
            "过滤到 bank 'a' 应只剩 1 条,实际: {hits:?}"
        );
        assert_eq!(hits[0].src, "a");
    }

    /// 两个 crawl 来源,卡片**共享**同一个子串 —— 卡片 LIKE 兜底必须过滤。
    fn shared_substring_card_fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let crawl = dir.path().join("crawl");
        std::fs::create_dir_all(&crawl).unwrap();
        // banks/ 也要建:rebuild 走全部已注册 source(见 `build_fixture`)。
        std::fs::create_dir_all(dir.path().join("banks")).unwrap();
        for name in ["甲-问答.json", "乙-问答.json"] {
            std::fs::write(
                crawl.join(name),
                r#"{
                    "questions": [
                        {"num": 1, "q": "共同片段的卡片内容", "a": "共同片段的答案"}
                    ]
                }"#,
            )
            .unwrap();
        }
        build_fixture(dir.path())
    }

    /// U4 / R-051:card 侧的 LIKE 兜底路径也必须尊重 bank 过滤。
    #[test]
    fn like_fallback_card_respects_bank_filter() {
        let conn = shared_substring_card_fixture();
        let hits = try_like_card(
            &conn,
            &SearchQuery::new("共同片段")
                .with_bank("甲-问答")
                .with_limit(10),
        )
        .unwrap();
        assert_eq!(
            hits.len(),
            1,
            "过滤到 甲-问答 应只剩 1 条,实际: {hits:?}"
        );
        assert_eq!(hits[0].src, "甲-问答");
    }

    #[test]
    fn cards_fts_chinese_query() {
        let conn = card_fixture();
        let q = SearchQuery::new("网络安全").with_limit(5);
        let hits = search_cards(&conn, &q).unwrap();
        assert!(!hits.is_empty());
        assert!(hits[0].title.contains("网络安全"));
        assert_eq!(hits[0].match_kind, MatchKind::Fts);
    }

    /// `_src`(语料库定义句)必须**一路活到检索结果里**。
    ///
    /// 修复前:它被混进 `tags`;T15 把它挪到 `CardItem.source_note`,但
    /// `card` 表**没有那一列** → 落盘时整个丢掉。归属信息从"污染分类"
    /// 变成"干脆没有"。
    #[test]
    fn card_source_note_survives_the_round_trip() {
        let conn = card_fixture();
        let hits = search_cards(&conn, &SearchQuery::new("网络安全").with_limit(5)).unwrap();
        assert!(!hits.is_empty());
        assert_eq!(
            hits[0].source_note.as_deref(),
            Some("语料库定义句一"),
            "`_src` 必须落库并被读回来 —— 丢了就等于把归属信息扔了"
        );
        // 没有 `_src` 的卡片 → None(不是空串)
        let hits = search_cards(&conn, &SearchQuery::new("密码学").with_limit(5)).unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].source_note, None);
    }

    #[test]
    fn cards_empty_query_returns_empty() {
        let conn = card_fixture();
        let q = SearchQuery::new("");
        let hits = search_cards(&conn, &q).unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn cards_no_match_returns_empty() {
        let conn = card_fixture();
        // 纯 ASCII 长串 — 不被 unicode61 切,且卡片内容无此 token
        let q = SearchQuery::new("zzqxxnomatchhere").with_limit(5);
        let hits = search_cards(&conn, &q).unwrap();
        assert!(hits.is_empty());
    }

    /// Step 1.2 (2026-10-12) regression: oversized query must be rejected
    /// before any FTS5 work to prevent OOM / re-tokenization DoS.
    #[test]
    fn search_rejects_oversized_query() {
        let conn = fixture();
        // 构造一个 MAX_QUERY_BYTES + 1 长度的字符串
        let huge = "a".repeat(MAX_QUERY_BYTES + 1);
        let q = SearchQuery::new(huge);
        let err = search(&conn, &q).expect_err("should reject oversized query");
        assert!(err.to_string().contains("query too long"), "got: {err}");
    }

    /// Step 1.2 (2026-10-12) regression: same cap on search_cards.
    #[test]
    fn search_cards_rejects_oversized_query() {
        let conn = card_fixture();
        let huge = "a".repeat(MAX_QUERY_BYTES + 1);
        let q = SearchQuery::new(huge);
        let err = search_cards(&conn, &q).expect_err("should reject oversized query");
        assert!(err.to_string().contains("query too long"), "got: {err}");
    }

    /// Step 1.2 boundary check: exactly MAX_QUERY_BYTES must still pass
    /// (trim of whitespace could push it slightly over, so test the bare max).
    #[test]
    fn search_accepts_query_at_exact_cap() {
        let conn = fixture();
        let at_cap = "a".repeat(MAX_QUERY_BYTES);
        let q = SearchQuery::new(at_cap);
        // Should not panic with "query too long"; result is empty (no match).
        let hits = search(&conn, &q).expect("at-cap query should not error");
        assert!(hits.is_empty());
    }

    // ================ T4a:钉住 R-016 P2-7 的已知未修缺陷 ================
    //
    // 下面这条测试**当前是红的**(故意)。详见
    // `docs/reports/R-021-engine-known-defects-pinned.md`。

    /// T4a / R-016 P2-7:LIKE 兜底命中的分数不得高过 FTS5 相关性命中。
    ///
    /// 缺陷(`search.rs:193` / `:276`):LIKE 兜底 SQL 把 score **硬编码成 `0.0`**,
    /// 而 FTS5 的 `bm25()` 返回的是**负数**(越小越相关)。
    /// 两者根本不在同一个尺度上,但 `SearchHit.score` / `CardHit.score` 是同一个 `f64` 字段,
    /// 调用方按 `score` 降序排时,**LIKE 兜底命中(0.0)会排在真实相关性命中(负数)之上**。
    ///
    /// 本测试直接比对两条路径的分数:FTS 命中必须严格高于 LIKE 命中。
    /// (走 `search()` 钉不住:`search()` 先试 FTS,FTS 有命中就根本不会走 LIKE,
    /// 所以必须分别调两条路径。)
    #[test]
    fn like_fallback_score_never_outranks_fts_relevance_score() {
        let conn = fixture();

        let fts_hits = try_fts(&conn, &SearchQuery::new("网络安全").with_limit(5)).unwrap();
        assert!(!fts_hits.is_empty(), "fixture 必须能产生 FTS 命中");
        let like_hits = try_like(&conn, &SearchQuery::new("密码").with_limit(5)).unwrap();
        assert!(!like_hits.is_empty(), "fixture 必须能产生 LIKE 兜底命中");

        assert!(
            fts_hits[0].score > like_hits[0].score,
            "FTS 相关性命中必须严格高于 LIKE 兜底命中(fts={} vs like={})。\
             今天 LIKE 兜底硬编码 0.0,而 bm25 是负值 → 按 score 降序排时 \
             LIKE 命中排在真实相关性命中之上",
            fts_hits[0].score,
            like_hits[0].score
        );
    }
}

/// T11:`build_fts_term` / `escape_like` 的 property-based 测试。
///
/// 这两个函数是**检索链路最末端的纯函数**:产物被直接塞进 SQL
/// (`q_fts MATCH ?` / `nq LIKE ? ESCAPE '\'`)。
/// 老测试只断言了它们的**字符串形态**,从没让 SQLite 真的解析/执行过 ——
/// 整个机制坏掉也照样绿(P1-2 的老坑就是这么漏过去的)。
/// 所以这里的 property 一律**连着真 SQL 一起验**。
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::parse::cjk_expand;
    use proptest::prelude::*;

    /// LIKE 转义的测试字母表 —— 必须含 `\`、`%`、`_` 这三个被转义的字符。
    const LIKE_ALPHABET: &[char] = &[
        'a', 'b', 'z', 'A', 'Z', '0', '9', '中', '国', '网', '络', '%', '_', '\\', ' ', '.', ',',
        '-', '/',
    ];

    /// CJK 词字符(只取 `is_cjk` 认的那三段)。
    const CJK_CHARS: &[char] = &[
        '中', '国', '网', '络', '安', '全', '文', '本', '题', '干', '什', '么', '保', '密',
    ];

    /// ASCII 词字符(unicode61 认,且 `is_cjk` 不认)。
    const ASCII_WORD_CHARS: &[char] = &['a', 'b', 'z', 'A', 'B', 'Z', '0', '9', 'x', 'y', 'Q', 'W'];

    /// 词与词之间的分隔符 —— 都不是 CJK,也不是 unicode61 的词字符。
    const SEPARATORS: &[char] = &[' ', '\t', '，', '.', ','];

    /// 任意文本(0..40 字符)—— 覆盖「什么乱七八糟的查询串都来一下」。
    fn any_text() -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(
                &[
                    'a', 'b', 'z', 'A', 'Z', '0', '9', '中', '国', '网', '络', ' ', '\t', '\n',
                    '，', '。', '、', '（', '）', '(', ')', '?', '!', '-', '_', '/', '\\', '"',
                    '\'', '%', '*', '+', '=', '~', '^', '{', '}', '$', '#', '@', '&', '`', '<',
                    '>', '|', '[', ']', ';', ',', '.',
                ][..],
            ),
            0..40,
        )
        .prop_map(|cs| cs.into_iter().collect())
    }

    /// 含 LIKE 通配符(`%` / `_` / `\`)的任意文本(1..24 字符)。
    fn any_like_text() -> impl Strategy<Value = String> {
        prop::collection::vec(prop::sample::select(LIKE_ALPHABET), 1..24)
            .prop_map(|cs| cs.into_iter().collect())
    }

    /// FTS5 测试表 —— 分词器与真库一致(`index.rs::CREATE_Q_FTS`)。
    fn fts_table() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE f USING fts5(t, tokenize = 'unicode61 remove_diacritics 2');",
        )
        .unwrap();
        conn
    }

    // `escape_like` 的转义在**真 SQL**里必须把通配符当字面量。
    //
    // 老测试 `escape_like_handles_wildcards` 只断言「转义后的字符串长这样」,
    // 从没验证 SQL 是否真的匹配 —— 少了 `ESCAPE '\'` 它照样绿。
    // 这里真的建表、真的插两行、真的查:
    // - 字面量那一行**必须**命中;
    // - 把通配符换成普通字符的干扰行**必须不**命中
    //   (未转义的模式会命中它 —— 那就是「`100%` 匹配到 `100x`」的假阳性)。
    // 一个「词」:纯 CJK 串 **或** 纯 ASCII 字母数字串。
    //
    // 注:这个 helper 必须定义在 `proptest!` 块**之外** —— 那条宏要求块里
    // 每一项都是「`#[test] fn name(pat in strategy)`」形式的测试,
    // 混进一个普通函数会让整块匹配失败(编译期报 `expected expression`)。
    fn word() -> impl Strategy<Value = String> {
        prop_oneof![
            prop::collection::vec(prop::sample::select(CJK_CHARS), 1..4)
                .prop_map(|v| v.into_iter().collect::<String>()),
            prop::collection::vec(prop::sample::select(ASCII_WORD_CHARS), 1..5)
                .prop_map(|v| v.into_iter().collect::<String>()),
        ]
    }

    // 用分隔符拼起来的文本 —— **ASCII 词不会与 CJK 词直接相邻**。
    //
    // 这个限制是刻意的:索引侧(`cjk_expand`)只在「相邻两个 CJK」之间插空格,
    // 于是「CJK + ASCII」会被 unicode61 粘成**一个** token,而查询侧
    // (`build_fts_term`)却把 CJK 与 ASCII **拆开**成两个 token → 查不到。
    // 这是 R-033 记的那个缺陷;本 property 只覆盖**两侧分词一致**的那一类输入。
    fn separated_text() -> impl Strategy<Value = String> {
        prop::collection::vec((word(), prop::sample::select(SEPARATORS)), 1..5).prop_map(|parts| {
            let mut s = String::new();
            for (w, sep) in parts {
                s.push_str(&w);
                s.push(sep);
            }
            s
        })
    }

    proptest! {
    #[test]
    fn escape_like_pattern_matches_only_the_literal(raw in any_like_text()) {
        let literal: String = raw.clone();
        // 干扰行:把每个通配符换成一个普通字符 —— 与字面量等长、内容不同,
        // 所以「字面量」不可能是干扰行的子串。
        let decoy: String = raw
            .chars()
            .map(|c| match c {
                '%' | '_' | '\\' => 'X',
                c => c,
            })
            .collect();

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t(v TEXT);").unwrap();
        conn.execute("INSERT INTO t(v) VALUES (?1)", [&literal]).unwrap();
        conn.execute("INSERT INTO t(v) VALUES (?1)", [&decoy]).unwrap();

        let pat = format!("%{}%", escape_like(&literal));
        let mut stmt = conn
            .prepare("SELECT v FROM t WHERE v LIKE ?1 ESCAPE '\\'")
            .unwrap();
        let hits: Vec<String> = stmt
            .query_map([&pat], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();

        prop_assert!(
            hits.contains(&literal),
            "转义后的模式必须命中字面量那一行 (literal={:?} pat={:?})",
            &literal,
            &pat
        );
        if decoy != literal {
            prop_assert!(
                !hits.contains(&decoy),
                "转义后的模式绝不能命中通配符展开的干扰行 (decoy={:?} pat={:?})",
                &decoy,
                &pat
            );
        }
    }

    // `build_fts_term` 的产物必须是 **FTS5 能接受**的 MATCH 表达式。
    //
    // `try_fts` 把产物直接塞进 `q_fts MATCH ?`:
    // 表达式一旦语法不合法,SQLite 报错 → 整条检索链路失败
    // (不是「查不到」,是「报错」)。老测试从没让 FTS5 真的解析过它。
    #[test]
    fn build_fts_term_is_accepted_by_fts5(text in any_text()) {
        let term = build_fts_term(&text);
        if term.is_empty() {
            // `try_fts` 对空表达式直接返回空结果,根本不去查 FTS5。
            return Ok(());
        }
        let conn = fts_table();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM f WHERE f MATCH ?1", [&term], |r| {
                r.get(0)
            })
            .expect("build_fts_term 产出的表达式必须被 FTS5 接受");
        prop_assert_eq!(n, 0, "空表不可能有命中");
    }

    // `build_fts_term` 的产物要能把**索引里的那一行**查回来(FTS5 往返)。
    //
    // 索引侧的文本是 `cjk_expand(stem)`,查询侧是 `build_fts_term(query)`:
    // 两边分词必须一致,否则就是「索引里有、查不到」——
    // 而 FTS 不报错,只是 0 命中(用户看到的是「搜不到」)。
    #[test]
    fn build_fts_term_round_trips_through_fts5(text in separated_text()) {
        let conn = fts_table();
        conn.execute("INSERT INTO f(t) VALUES (?1)", [cjk_expand(&text)])
            .unwrap();
        let term = build_fts_term(&text);
        prop_assert!(!term.is_empty(), "非空文本必须产出非空表达式");
        let n: i64 = conn
            .query_row("SELECT count(*) FROM f WHERE f MATCH ?1", [&term], |r| {
                r.get(0)
            })
            .unwrap();
        prop_assert_eq!(
            n, 1,
            "索引里明明有这一行,MATCH 却查不到 (text={:?} term={:?})",
            &text,
            &term
        );
    }
    }
}
