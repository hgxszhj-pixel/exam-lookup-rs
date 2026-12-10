//! `JsonBanksSource`:从 `data_root/banks/*.json` 读取题库。
//!
//! 数据契约(`banks/<bank>.json`):
//! ```json
//! {
//!   "meta": { "title": "...", "external": true, "year": "2024", "sourceNote": "..." },
//!   "questions": [
//!     {
//!       "id": "BM-80e028f4", "number": 1, "year": "2024",
//!       "type": "single", "typeLabel": "单选",
//!       "question": "题干",
//!       "options": [{"key":"A","text":"..."}, ...],
//!       "answerKeys": ["D"], "answerText": ["..."],
//!       "analysis": "...", "topic": "...", "srcBank": "..."
//!     }
//!   ]
//! }
//! ```
//!
//! 跳过文件:
//! - `selftest`:测试 fixture,非 selection
//! - `answers_*.json`:答案文件 schema 不同(顶层是 `{<bank>: []}`),交给后续 source 处理
//! - `<name>.json.bak`:备份文件
//!
//! 已知 quirk:若原 `id` 缺失,用 `<bank>-idx` 合成,保证 SQLite 主键不空。

use crate::error::EngineError;
use crate::source::{LoadIssue, LoadOutcome, LoadResult, Source, SourceEntry};
use crate::types::{BankId, BankMeta, BankOption, Question, QuestionId, QuestionType};
use std::path::Path;

/// `banks/*.json` 顶层 schema。
#[derive(serde::Deserialize)]
struct RawBankFile {
    meta: RawMeta,
    questions: Vec<RawQuestion>,
}

#[derive(serde::Deserialize)]
struct RawMeta {
    title: String,
    #[serde(default)]
    external: Option<bool>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default, rename = "sourceNote")]
    source_note: Option<String>,
}

#[derive(serde::Deserialize)]
struct RawQuestion {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    number: Option<u32>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default, rename = "type")]
    qtype: Option<String>,
    #[serde(default, rename = "typeLabel")]
    type_label: Option<String>,
    question: String,
    #[serde(default)]
    options: Vec<RawOption>,
    // 宽容:标量 `"30分钟"` 也要能解析成单元素数组(P0-1)
    #[serde(
        default,
        rename = "answerKeys",
        deserialize_with = "crate::types::string_or_vec"
    )]
    answer_keys: Vec<String>,
    #[serde(
        default,
        rename = "answerText",
        deserialize_with = "crate::types::string_or_vec"
    )]
    answer_text: Vec<String>,
    #[serde(default)]
    analysis: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default, rename = "srcBank")]
    src_bank: Option<String>,
}

#[derive(serde::Deserialize)]
struct RawOption {
    key: String,
    text: String,
}

#[derive(Debug)]
pub struct JsonBanksSource;

impl JsonBanksSource {
    pub const ID: &'static str = "json_banks";
    pub const DISPLAY_NAME: &'static str = "本地 JSON 题库";
    pub const SUBDIR: &'static str = "banks";
    pub const ANSWER_PREFIX: &'static str = "answers_";
    pub const SELFTEST_NAME: &'static str = "selftest";
    pub const BACKUP_SUFFIX: &'static str = ".bak";
}

impl Source for JsonBanksSource {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn display_name(&self) -> &'static str {
        Self::DISPLAY_NAME
    }
    fn interval(&self) -> crate::source::Interval {
        // 题库 JSON 来自 exam-lookup Python 仓,变更缓慢
        crate::source::Interval::Slow
    }

    fn load(&self, data_root: &Path) -> Result<LoadOutcome, EngineError> {
        let banks_dir = data_root.join(Self::SUBDIR);
        if !banks_dir.is_dir() {
            return Err(EngineError::schema(
                banks_dir,
                format!(
                    "JsonBanksSource expects `<data_root>/{}/` directory, not found",
                    Self::SUBDIR
                ),
            ));
        }

        let entries = std::fs::read_dir(&banks_dir).map_err(|e| EngineError::io(&banks_dir, e))?;

        let mut results = Vec::new();
        let mut issues = Vec::new();
        for entry in entries {
            let path = match entry {
                Ok(e) => e.path(),
                // 目录项读不出来 → 记 issue,继续处理其余文件
                Err(e) => {
                    issues.push(LoadIssue {
                        source_id: Self::ID.to_string(),
                        path: banks_dir.clone(),
                        message: format!("read_dir entry: {e}"),
                    });
                    continue;
                }
            };

            // 只处理 .json 后缀
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }

            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();

            // 跳过答案文件、selftest、备份
            if stem.starts_with(Self::ANSWER_PREFIX)
                || stem == Self::SELFTEST_NAME
                || stem.ends_with(Self::BACKUP_SUFFIX)
            {
                continue;
            }

            // 逐文件隔离(P0-1):一个坏文件记 issue 后 continue,
            // 不能让 `?` 把整个 load() 拖垮 —— 那样 16 个健康题库会被 1 个坏文件陪葬。
            match load_one_bank(&path, BankId(stem)) {
                Ok(result) => results.push(result),
                Err(e) => issues.push(LoadIssue {
                    source_id: Self::ID.to_string(),
                    path: path.clone(),
                    message: e.to_string(),
                }),
            }
        }

        results.sort_by(|a, b| a.bank_id.cmp(&b.bank_id));
        Ok(LoadOutcome { results, issues })
    }
}

/// 读取单个 bank 文件并解析为 `LoadResult`。
fn load_one_bank(path: &Path, bank_id: BankId) -> Result<LoadResult, EngineError> {
    // Step 1.3: 用 `load_json_bounded` 替裸 `fs::read` — 64 MiB cap 防 OOM。
    let bytes = crate::source::load_json_bounded(path, crate::source::MAX_JSON_BYTES)?;
    let raw: RawBankFile =
        serde_json::from_slice(&bytes).map_err(|e| EngineError::json(path, e))?;

    let meta = BankMeta {
        title: raw.meta.title,
        external: raw.meta.external.unwrap_or(false),
        year: raw.meta.year,
        source_note: raw.meta.source_note,
    };

    let questions = raw
        .questions
        .into_iter()
        .enumerate()
        .map(|(idx, raw_q)| {
            let id = raw_q
                .id
                .filter(|s| !s.is_empty())
                .map(QuestionId::new)
                .unwrap_or_else(|| QuestionId::new(format!("{}-{}", bank_id.0, idx)));

            let qtype = raw_q
                .qtype
                .as_deref()
                .map(QuestionType::from_str_loose)
                .unwrap_or(QuestionType::Unknown);

            let options = raw_q
                .options
                .into_iter()
                .map(|o| BankOption {
                    key: o.key,
                    text: o.text,
                })
                .collect();

            Question {
                id,
                bank: bank_id.clone(),
                number: raw_q.number,
                year: raw_q.year,
                qtype,
                type_label: raw_q.type_label,
                stem: raw_q.question,
                options,
                answer_keys: raw_q.answer_keys,
                answer_text: raw_q.answer_text,
                analysis: raw_q.analysis,
                topic: raw_q.topic,
                src_bank: raw_q.src_bank,
            }
        })
        .collect();

    Ok(LoadResult {
        bank_id,
        meta: Some(meta),
        questions,
        cards: Vec::new(),
    })
}

// 自动注册到全局 source 注册表
static JSON_BANKS_INSTANCE: JsonBanksSource = JsonBanksSource;
inventory::submit!(SourceEntry {
    source: &JSON_BANKS_INSTANCE
});

#[cfg(test)]
mod tests {
    use super::*;

    /// 用临时目录 + fixture JSON 模拟 exam-lookup 的 banks/ 目录。
    fn make_fixture_dir() -> tempdir::TempDir {
        let dir = tempdir::TempDir::new("exam-engine-json-banks").unwrap();
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).unwrap();

        // 1) 正常 bank
        std::fs::write(
            banks.join("sample-bank.json"),
            r#"{
                "meta": { "title": "示例题库", "external": false, "year": "2024", "sourceNote": "test" },
                "questions": [
                    {
                        "id": "Q-001", "number": 1, "year": "2024",
                        "type": "single", "typeLabel": "单选",
                        "question": "1+1=?",
                        "options": [{"key":"A","text":"1"}, {"key":"B","text":"2"}],
                        "answerKeys": ["B"], "answerText": ["2"],
                        "analysis": "基础算术", "topic": "math", "srcBank": "sample-bank"
                    },
                    {
                        "id": "", "number": 2,
                        "type": "judge", "typeLabel": "判断",
                        "question": "地球是圆的。",
                        "answerKeys": [], "answerText": ["对"]
                    }
                ]
            }"#,
        )
        .unwrap();

        // 2) 应跳过的文件
        std::fs::write(banks.join("answers_sample.json"), r#"{"sample-bank": []}"#).unwrap();
        std::fs::write(
            banks.join("selftest"),
            r#"{"meta":{"title":"x"},"questions":[]}"#,
        )
        .unwrap();
        std::fs::write(
            banks.join("sample-bank.json.bak"),
            r#"{"meta":{"title":"backup"},"questions":[]}"#,
        )
        .unwrap();

        dir
    }

    // ================ Unit tests for Source trait ================

    #[test]
    fn source_id_and_display_name() {
        let s = JsonBanksSource;
        assert_eq!(s.id(), "json_banks");
        assert_eq!(s.display_name(), "本地 JSON 题库");
    }

    #[test]
    fn source_interval_is_slow() {
        let s = JsonBanksSource;
        assert_eq!(s.interval(), crate::source::Interval::Slow);
    }

    // ================ load() tests with fixture ================

    #[test]
    fn load_finds_one_bank_and_skips_extras() {
        let tmp = make_fixture_dir();
        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        assert_eq!(results.len(), 1);
        let bank = &results[0];
        assert_eq!(bank.bank_id.as_str(), "sample-bank");
        assert_eq!(bank.questions.len(), 2);
    }

    #[test]
    fn load_parses_meta_correctly() {
        let tmp = make_fixture_dir();
        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        let meta = results[0].meta.as_ref().unwrap();
        assert_eq!(meta.title, "示例题库");
        assert!(!meta.external);
        assert_eq!(meta.year.as_deref(), Some("2024"));
        assert_eq!(meta.source_note.as_deref(), Some("test"));
    }

    #[test]
    fn load_parses_question_fields() {
        let tmp = make_fixture_dir();
        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        let q1 = &results[0].questions[0];
        assert_eq!(q1.id.as_str(), "Q-001");
        assert_eq!(q1.number, Some(1));
        assert_eq!(q1.qtype, QuestionType::Single);
        assert_eq!(q1.stem, "1+1=?");
        assert_eq!(q1.options.len(), 2);
        assert_eq!(q1.options[0].key, "A");
        assert_eq!(q1.answer_keys, vec!["B"]);
        assert_eq!(q1.analysis.as_deref(), Some("基础算术"));
        assert_eq!(q1.topic.as_deref(), Some("math"));
        assert_eq!(q1.src_bank.as_deref(), Some("sample-bank"));
    }

    #[test]
    fn load_generates_synthetic_id_when_missing() {
        let tmp = make_fixture_dir();
        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        let q2 = &results[0].questions[1];
        // 原 id="" 被替换为 <bank>-1
        assert_eq!(q2.id.as_str(), "sample-bank-1");
        assert_eq!(q2.qtype, QuestionType::Judge);
    }

    #[test]
    fn load_missing_dir_returns_schema_error() {
        let s = JsonBanksSource;
        let result = s.load(Path::new("/nonexistent/path/should/not/exist/at/all"));
        assert!(matches!(result, Err(EngineError::Schema { .. })));
    }

    #[test]
    fn load_skips_answer_files() {
        let tmp = make_fixture_dir();
        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        // 应只返回 sample-bank,不应返回 answers_sample
        for r in &results {
            assert!(!r.bank_id.as_str().starts_with("answers_"));
        }
    }

    #[test]
    fn load_results_sorted_by_bank_id() {
        // 在 fixture 里再加一个 bank,验证排序
        let tmp = make_fixture_dir();
        std::fs::write(
            tmp.path().join("banks/aaa-first.json"),
            r#"{"meta":{"title":"a"},"questions":[]}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("banks/zzz-last.json"),
            r#"{"meta":{"title":"z"},"questions":[]}"#,
        )
        .unwrap();

        let results = JsonBanksSource.load(tmp.path()).unwrap().results;
        let names: Vec<&str> = results.iter().map(|r| r.bank_id.as_str()).collect();
        assert_eq!(names, vec!["aaa-first", "sample-bank", "zzz-last"]);
    }

    #[test]
    fn load_isolates_malformed_bank_file() {
        // P0-1 回归:一个坏文件不能拖垮整个 load()。
        // 修复前:load_one_bank 的 `?` 会让整个 source 返回 Err → 16 个健康题库陪葬。
        let tmp = make_fixture_dir();
        // 坏文件 1:JSON 语法错误
        std::fs::write(tmp.path().join("banks/broken.json"), "{ not json ").unwrap();
        // 坏文件 2:schema 不符(meta 缺 title)
        std::fs::write(
            tmp.path().join("banks/wrong-schema.json"),
            r#"{"questions": [{"question": "无 meta"}]}"#,
        )
        .unwrap();

        let outcome = JsonBanksSource.load(tmp.path()).unwrap();

        // 健康题库仍然载入
        assert_eq!(outcome.results.len(), 1, "坏文件不应影响健康题库");
        assert_eq!(outcome.results[0].bank_id.as_str(), "sample-bank");
        assert_eq!(outcome.results[0].questions.len(), 2);

        // 两个坏文件各记一条 issue
        assert_eq!(outcome.issues.len(), 2, "坏文件应各记一条 issue");
        let names: Vec<String> = outcome
            .issues
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"broken.json".to_string()));
        assert!(names.contains(&"wrong-schema.json".to_string()));
        // issue 必须带 source_id 和可读原因,不能是空壳
        assert!(outcome.issues.iter().all(|i| i.source_id == "json_banks"));
        assert!(outcome.issues.iter().all(|i| !i.message.is_empty()));
    }

    #[test]
    fn load_accepts_scalar_answer_text_and_keys() {
        // P0-1 回归:真实数据里 answerText / answerKeys 可能是标量字符串而不是数组。
        // 修复前:serde 类型不匹配 → 整个 bank 解析失败。
        let tmp = make_fixture_dir();
        std::fs::write(
            tmp.path().join("banks/scalar.json"),
            r#"{
                "meta": { "title": "标量答案" },
                "questions": [
                    {
                        "id": "S-1", "question": "题干",
                        "answerKeys": "B",
                        "answerText": "30分钟"
                    },
                    {
                        "id": "S-2", "question": "题干2",
                        "answerKeys": ["A", "B"],
                        "answerText": ["对"]
                    }
                ]
            }"#,
        )
        .unwrap();

        let outcome = JsonBanksSource.load(tmp.path()).unwrap();
        assert!(outcome.issues.is_empty(), "标量答案不应产生 issue");
        let scalar = outcome
            .results
            .iter()
            .find(|r| r.bank_id.as_str() == "scalar")
            .expect("scalar bank 应载入");
        assert_eq!(scalar.questions[0].answer_keys, vec!["B"]);
        assert_eq!(scalar.questions[0].answer_text, vec!["30分钟"]);
        // 数组形态不受影响
        assert_eq!(scalar.questions[1].answer_keys, vec!["A", "B"]);
        assert_eq!(scalar.questions[1].answer_text, vec!["对"]);
    }

    #[test]
    fn load_maps_blank_type_to_fill() {
        // AC-1(PRD 2026-12-10):`"type": "blank"` 必须映射到 QuestionType::Fill,
        // 多空答案(answerText 数组)原样保留;不再落成 Unknown。
        let tmp = make_fixture_dir();
        std::fs::write(
            tmp.path().join("banks/blank-bank.json"),
            r#"{
                "meta": { "title": "填空题库" },
                "questions": [
                    {
                        "id": "BL-1", "type": "blank", "typeLabel": "填空",
                        "question": "随身携带工具的总重量不准超过____。",
                        "options": [],
                        "answerKeys": [],
                        "answerText": ["20Kg"]
                    },
                    {
                        "id": "BL-2", "type": "blank",
                        "question": "安全带应系在（）部位。",
                        "options": [],
                        "answerKeys": [],
                        "answerText": ["腰", "牢固构件"]
                    }
                ]
            }"#,
        )
        .unwrap();

        let outcome = JsonBanksSource.load(tmp.path()).unwrap();
        assert!(outcome.issues.is_empty());
        let bank = outcome
            .results
            .iter()
            .find(|r| r.bank_id.as_str() == "blank-bank")
            .expect("blank bank 应载入");
        assert_eq!(bank.questions[0].qtype, QuestionType::Fill);
        assert_eq!(bank.questions[0].answer_text, vec!["20Kg"]);
        // 多空:answerText 条数即空位数,顺序即判分顺序(Python 同一口径)
        assert_eq!(bank.questions[1].answer_text, vec!["腰", "牢固构件"]);
        // 序列化口径与 Python 真相源一致(as_str → "blank",dump/parity 依赖)
        assert_eq!(bank.questions[0].qtype.as_str(), "blank");
    }

    #[test]
    fn source_is_registered_in_global_registry() {
        let all = crate::source::all_sources();
        assert!(
            all.iter().any(|s| s.id() == JsonBanksSource::ID),
            "JsonBanksSource should be registered via inventory"
        );
        let found = crate::source::find_source(JsonBanksSource::ID).unwrap();
        assert_eq!(found.display_name(), "本地 JSON 题库");
    }

    // 把 tempdir 当成本地依赖:用 std 自带的临时目录替代以避免引入 dev-dep
    mod tempdir {
        use std::path::PathBuf;
        pub struct TempDir(PathBuf);
        impl TempDir {
            pub fn new(prefix: &str) -> std::io::Result<Self> {
                let pid = std::process::id();
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let path = std::env::temp_dir().join(format!("{}-{}-{}", prefix, pid, nanos));
                std::fs::create_dir_all(&path)?;
                Ok(Self(path))
            }
            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }
}
