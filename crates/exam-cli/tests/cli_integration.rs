//! `exam-cli` 集成测试 —— 通过**真实二进制**调用 CLI,断言用户可见的行为。
//!
//! 为什么必须是集成测试(而不是 `main.rs` 里的 `#[cfg(test)]` unit test)
//! ---------------------------------------------------------------------
//! `run_dump` 是 parity 门禁的 **Rust 侧参照产物生产者**
//! (`scripts/dump_parity.sh` → `parity_check.py` 拿它跟 Python `dump_banks.py` 比)。
//! 如果它**静默丢字段 / 丢 bank**,而 Python 侧又被重新生成去对齐 →
//! **门禁绿在一个坏移植上**。这正是本文件要钉死的东西。
//!
//! 测试的 seam 是**用户能看见的输出**:CLI 的 stdout / stderr / 落盘 JSON。
//! 不去断言内部数据结构,因此 engine 内部重构不会误伤这些测试;
//! 反过来,任何让 dump 少字段 / 少题目的改动都会让它们变红。
//!
//! 机制:`std::process::Command` + `env!("CARGO_BIN_EXE_exam-cli")`
//! —— 不引入 `assert_cmd` / `escargot` 等新依赖(Cargo.lock 必须保持 `--locked` 可用)。

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use exam_engine::source::all_sources;
use serde_json::Value;
use tempfile::TempDir;

/// Cargo 为 integration test 注入的二进制绝对路径。
const BIN: &str = env!("CARGO_BIN_EXE_exam-cli");

/// 一个 dump 出来的题目对象的字段全集。
///
/// 这条断言直接对应「`run_dump` 静默丢字段」的风险:少一个 key 就是回归。
/// 字段名与 `scripts/dump_banks.py` 的 Python 侧一一对应(parity 的比较单位)。
const QUESTION_FIELDS: [&str; 14] = [
    "id",
    "number",
    "year",
    "type",
    "typeLabel",
    "question",
    "nq",
    "nqstem",
    "options",
    "answerKeys",
    "answerText",
    "analysis",
    "topic",
    "srcBank",
];

/// 一个 dump 出来的 bank 条目的字段全集。
const BANK_FIELDS: [&str; 2] = ["meta", "questions"];

/// bank `meta` 块的字段全集。
const META_FIELDS: [&str; 4] = ["external", "sourceNote", "title", "year"];

/// 一个健康的 bank(2 题)。
const GOOD_BANK: &str = r#"{
    "meta": {
        "title": "good bank",
        "external": false,
        "year": "2024",
        "sourceNote": "fixture"
    },
    "questions": [
        {
            "id": "Q-1",
            "number": 1,
            "year": "2024",
            "type": "single",
            "typeLabel": "single",
            "question": "1+1=?",
            "options": [{"key": "A", "text": "1"}, {"key": "B", "text": "2"}],
            "answerKeys": ["B"],
            "answerText": ["2"],
            "analysis": "basic arithmetic",
            "topic": "math",
            "srcBank": "good"
        },
        {
            "id": "Q-2",
            "number": 2,
            "type": "judge",
            "typeLabel": "judge",
            "question": "earth is round",
            "answerKeys": [],
            "answerText": ["yes"]
        }
    ]
}"#;

// ================ fixture ================

/// 一个 hermetic 的 data_root:`banks/` + `crawl/` + 若干 bank 文件。
///
/// `crawl/` 必须存在:`dump` 会遍历**所有**已注册 source,
/// `CrawlCardsSource::load` 在 `crawl/` 缺失时返回 source 级错误 → 整个 dump 失败。
struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        fs::create_dir_all(dir.path().join("banks")).expect("mkdir banks");
        fs::create_dir_all(dir.path().join("crawl")).expect("mkdir crawl");
        Fixture { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// 往 `banks/` 里写一个文件。
    fn write_bank(&self, name: &str, content: &str) {
        fs::write(self.root().join("banks").join(name), content).expect("write bank");
    }

    fn write_good_bank(&self) {
        self.write_bank("good.json", GOOD_BANK);
    }

    /// 跑 CLI,返回 `Output`。
    fn run(&self, args: &[&str]) -> Output {
        run_cli(args, None)
    }

    /// 跑 `dump`,返回 (落盘的 JSON, stdout, stderr)。
    ///
    /// 断言 dump 成功 —— 失败时把 stderr 打出来,免得只看到一个空 assert。
    fn dump(&self) -> (Value, String, String) {
        let out = self.root().join("dump.json");
        let output = self.run(&[
            "--data-root",
            self.root().to_str().expect("utf8 path"),
            "dump",
            out.to_str().expect("utf8 path"),
        ]);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            output.status.success(),
            "dump 应成功,却退出 {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status.code()
        );
        let json: Value = serde_json::from_str(&fs::read_to_string(&out).expect("read dump"))
            .expect("parse dump json");
        (json, stdout, stderr)
    }
}

/// 跑 CLI 二进制。
///
/// `RUST_LOG=off` —— `tracing_subscriber::fmt()` 默认写 **stdout**,
/// 开发者本地的 `RUST_LOG=debug` 会把日志混进 stdout,让断言变得脆弱。
fn run_cli(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.args(args).env("RUST_LOG", "off");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.output().expect("spawn exam-cli")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// 从 `load` 的 stdout 里取出**归一化后的** data_root。
///
/// `load` 的首行格式固定为 `{source}: 加载 {n} 个 bank(来自 {data_root})`。
/// 这是 `resolve_data_root` 唯一对外可见的输出。
fn loaded_data_root(stdout: &str) -> &str {
    let line = stdout
        .lines()
        .find(|l| l.contains("(来自 "))
        .unwrap_or_else(|| panic!("load 输出里找不到 data_root:\n{stdout}"));
    let rest = line
        .split_once("(来自 ")
        .unwrap_or_else(|| panic!("load 输出格式变了:\n{stdout}"))
        .1;
    rest.strip_suffix(')')
        .unwrap_or_else(|| panic!("load 输出格式变了:\n{stdout}"))
}

fn sorted_keys(map: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut keys: Vec<String> = map.keys().cloned().collect();
    keys.sort();
    keys
}

// ================ dump 契约 ================

/// `dump` 的顶层 key 集合 == 已注册 source 的 id 集合 + `_meta`。
///
/// 少一个 source 的 key ⇒ `run_dump` 漏了一个 source ⇒ parity 会拿它跟
/// Python 侧「不存在」比 → **bank 整段丢失**。这条断言直接钉住那个风险。
#[test]
fn dump_top_level_keys_are_registered_sources_plus_meta() {
    let fx = Fixture::new();
    fx.write_good_bank();

    let (json, _stdout, _stderr) = fx.dump();
    let map = json.as_object().expect("dump 应是 JSON 对象");

    let mut expected: Vec<String> = all_sources().iter().map(|s| s.id().to_string()).collect();
    expected.push("_meta".to_string());
    expected.sort();

    assert_eq!(
        sorted_keys(map),
        expected,
        "dump 顶层 key 集合应等于已注册 source + _meta"
    );

    // 具体点名:registry 变了也要有人看见。
    assert!(map.contains_key("json_banks"), "dump 应含 json_banks");
    assert!(map.contains_key("crawl_cards"), "dump 应含 crawl_cards");
    assert!(map.contains_key("_meta"), "dump 应含 _meta");
}

/// `_meta.total_questions` == 所有 bank 的 `questions` 长度之和。
///
/// 这条等式是 dump 自洽性的核心:**少导出一个 bank 或少导出一道题,
/// 两侧就对不上**,而 parity 只看题级 diff、不看 `_meta` ⇒ 少题会被静默吞掉。
#[test]
fn dump_meta_total_questions_equals_sum_of_all_bank_questions() {
    let fx = Fixture::new();
    fx.write_good_bank();
    // 第二个健康 bank,确保求和跨 bank 生效。
    fx.write_bank(
        "second.json",
        r#"{
            "meta": {"title": "second"},
            "questions": [
                {"id": "S-1", "question": "third question"},
                {"id": "S-2", "question": "fourth question"},
                {"id": "S-3", "question": "fifth question"}
            ]
        }"#,
    );

    let (json, _stdout, _stderr) = fx.dump();
    let map = json.as_object().expect("dump 应是 JSON 对象");

    let mut summed = 0usize;
    for (source, banks) in map {
        if source == "_meta" {
            continue;
        }
        for (_bank, entry) in banks.as_object().expect("source 下应是 bank map") {
            summed += entry["questions"]
                .as_array()
                .expect("questions 应是数组")
                .len();
        }
    }

    let total = json["_meta"]["total_questions"]
        .as_u64()
        .expect("total_questions 应是数字");
    assert_eq!(
        total as usize, summed,
        "_meta.total_questions 应等于各 bank 题数之和"
    );
    assert_eq!(summed, 5, "fixture 里一共 5 题");
}

/// dump 出的题目对象字段全集固定 —— 防「静默丢字段」。
#[test]
fn dump_question_objects_keep_the_full_field_set() {
    let fx = Fixture::new();
    fx.write_good_bank();

    let (json, _stdout, _stderr) = fx.dump();
    let questions = json["json_banks"]["good"]["questions"]
        .as_array()
        .expect("good bank 的 questions");
    assert_eq!(questions.len(), 2, "good bank 有 2 题");

    for (i, q) in questions.iter().enumerate() {
        let obj = q.as_object().expect("题目应是对象");
        let mut expected: Vec<String> = QUESTION_FIELDS.iter().map(|s| s.to_string()).collect();
        expected.sort();
        assert_eq!(
            sorted_keys(obj),
            expected,
            "第 {i} 题的字段集合应完整(少字段 = dump 回归)"
        );
    }

    // 具体值也钉一下:`nq` / `nqstem` 是 Rust 侧独有的归一化字段,
    // parity 依赖它们,静默变空串同样是回归。
    assert_eq!(json["json_banks"]["good"]["questions"][0]["nq"], "1+1=");
    assert_eq!(
        json["json_banks"]["good"]["questions"][0]["answerText"],
        "2"
    );
}

/// dump 出的 bank 条目 + meta 块字段全集固定。
#[test]
fn dump_bank_entries_keep_meta_and_questions_shape() {
    let fx = Fixture::new();
    fx.write_good_bank();

    let (json, _stdout, _stderr) = fx.dump();
    let entry = json["json_banks"]["good"]
        .as_object()
        .expect("bank 条目应是对象");

    let mut expected: Vec<String> = BANK_FIELDS.iter().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(sorted_keys(entry), expected);

    let meta = entry["meta"].as_object().expect("meta 应是对象");
    let mut expected_meta: Vec<String> = META_FIELDS.iter().map(|s| s.to_string()).collect();
    expected_meta.sort();
    assert_eq!(sorted_keys(meta), expected_meta);
    assert_eq!(meta["title"], "good bank");
    assert_eq!(meta["external"], false);
}

/// `_meta` 的字段全集固定(schema 版本号不能悄悄变)。
#[test]
fn dump_meta_has_exactly_total_questions_and_schema() {
    let fx = Fixture::new();
    fx.write_good_bank();

    let (json, _stdout, _stderr) = fx.dump();
    let meta = json["_meta"].as_object().expect("_meta 应是对象");

    let mut expected: Vec<String> = vec!["schema".to_string(), "total_questions".to_string()];
    expected.sort();
    assert_eq!(sorted_keys(meta), expected);
    assert_eq!(meta["schema"], "v1");
}

// ================ P0-1 逐文件隔离(端到端) ================

/// 一个坏 bank 文件**不能**带走健康 bank。
///
/// P0-1 的隔离是**逐文件**的(`JsonBanksSource::load` 里坏文件记 issue 后 `continue`),
/// 但逐文件隔离完全可能在一个**新的** loader 里被回退成整体 `?`。
/// 这里从 CLI 外部观察:健康 bank 必须仍然出现在 dump JSON 里,
/// 坏文件必须被**报告出来**(stderr),且退出码仍是 0。
#[test]
fn malformed_bank_file_does_not_hide_healthy_banks() {
    let fx = Fixture::new();
    fx.write_good_bank();
    // 坏文件 1:JSON 语法错误。
    fx.write_bank("broken.json", "{ not json ");
    // 坏文件 2:schema 不符(缺 meta.title)。
    fx.write_bank(
        "wrong-schema.json",
        r#"{"questions": [{"question": "no meta"}]}"#,
    );

    let (json, stdout, stderr) = fx.dump();

    // 健康 bank 还在。
    let banks = json["json_banks"].as_object().expect("json_banks 应是对象");
    assert_eq!(
        sorted_keys(banks),
        vec!["good".to_string()],
        "只有坏 bank 应被剔除,健康 bank 必须保留"
    );
    assert_eq!(
        json["json_banks"]["good"]["questions"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "健康 bank 的题目必须完整"
    );
    assert_eq!(json["_meta"]["total_questions"], 2, "total 只统计健康题");

    // 坏文件被报告出来(两个都要)。
    assert!(
        stderr.contains("broken.json"),
        "stderr 应报告 broken.json:\n{stderr}"
    );
    assert!(
        stderr.contains("wrong-schema.json"),
        "stderr 应报告 wrong-schema.json:\n{stderr}"
    );

    // 报告里要带上「跳过了哪个文件」和原因,不是一句空壳。
    assert!(stderr.contains("跳过"), "报告应说明是跳过:\n{stderr}");

    // 坏文件不能进 JSON(否则 parity 会拿它当正常题库比)。
    assert!(banks.get("broken").is_none(), "坏 bank 不应进 dump");
    assert!(banks.get("wrong-schema").is_none(), "坏 bank 不应进 dump");

    // 成功路径的 stdout 也要自洽。
    assert!(stdout.contains("2 题"), "stdout 应报告 2 题:\n{stdout}");
}

// ================ sources 子命令 ================

/// `sources` 列出**全部**已注册 source,数量与 registry 一致。
#[test]
fn sources_lists_every_registered_source() {
    let output = run_cli(&["sources"], None);
    assert!(output.status.success(), "sources 应成功退出");
    let stdout = stdout_of(&output);

    let registry: Vec<String> = all_sources().iter().map(|s| s.id().to_string()).collect();
    assert!(!registry.is_empty(), "registry 不应为空");

    // 列表项数量 == registry 数量(少列一个 = 漏注册)。
    let listed = stdout
        .lines()
        .filter(|l| l.trim_start().starts_with("- "))
        .count();
    assert_eq!(
        listed,
        registry.len(),
        "sources 应列出全部 {} 个 source:\n{stdout}",
        registry.len()
    );

    for id in &registry {
        assert!(
            stdout.contains(id.as_str()),
            "sources 输出应含 {id}:\n{stdout}"
        );
    }

    // 头部计数也要一致。
    assert!(
        stdout.contains(&format!("已注册 source ({})", registry.len())),
        "sources 头部计数应与 registry 一致:\n{stdout}"
    );

    // 每个 source 行都带 interval。
    for line in stdout.lines().filter(|l| l.trim_start().starts_with("- ")) {
        assert!(
            line.contains("interval="),
            "source 行应带 interval:\n{line}"
        );
    }
}

// ================ --data-root 路径归一化 ================

/// `--data-root` 的各种写法都归一化到**同一个绝对路径**。
///
/// 覆盖 `.` / `..` / 相对路径 / 绝对路径 / 带尾部分隔符。
/// 归一化是 `std::fs::canonicalize` 做的:绝对化 + 解析 symlink + 消掉 `.`/`..`。
#[test]
fn data_root_spellings_normalize_to_the_same_absolute_path() {
    let fx = Fixture::new();
    fx.write_good_bank();
    let root = fx.root();
    let root_sub = root.join("sub");
    fs::create_dir_all(&root_sub).expect("mkdir sub");

    // 期望值 = 真实路径的 canonical 形式(macOS 上 `/var` → `/private/var`)。
    let expected = fs::canonicalize(root).expect("canonicalize root");
    let expected_str = expected.to_str().expect("utf8 path").to_string();

    // 变体 1:绝对路径。
    let abs = run_cli(
        &[
            "--data-root",
            root.to_str().unwrap(),
            "load",
            "--source",
            "json_banks",
        ],
        None,
    );
    assert!(abs.status.success(), "绝对路径应可用");
    let abs_root = loaded_data_root(&stdout_of(&abs)).to_string();

    // 变体 2:绝对路径 + 尾部分隔符。
    let with_sep = format!("{}/", root.to_str().unwrap());
    let trailing = run_cli(
        &["--data-root", &with_sep, "load", "--source", "json_banks"],
        None,
    );
    assert!(trailing.status.success(), "尾部分隔符路径应可用");
    let trailing_root = loaded_data_root(&stdout_of(&trailing)).to_string();

    // 变体 3:相对路径(cwd = root)。
    let rel = run_cli(
        &["--data-root", ".", "load", "--source", "json_banks"],
        Some(root),
    );
    assert!(rel.status.success(), "相对路径应可用");
    let rel_root = loaded_data_root(&stdout_of(&rel)).to_string();

    // 变体 4:`..`(cwd = root/sub → 父目录 = root)。
    let parent = run_cli(
        &["--data-root", "..", "load", "--source", "json_banks"],
        Some(&root_sub),
    );
    assert!(parent.status.success(), "`..` 应可用");
    let parent_root = loaded_data_root(&stdout_of(&parent)).to_string();

    // 变体 5:`./sub/..`(纯路径语法,不含 symlink)。
    let dotted = run_cli(
        &["--data-root", "./sub/..", "load", "--source", "json_banks"],
        Some(root),
    );
    assert!(dotted.status.success(), "`./sub/..` 应可用");
    let dotted_root = loaded_data_root(&stdout_of(&dotted)).to_string();

    for (label, got) in [
        ("绝对路径", &abs_root),
        ("尾部分隔符", &trailing_root),
        ("相对路径 `.`", &rel_root),
        ("父目录 `..`", &parent_root),
        ("`./sub/..`", &dotted_root),
    ] {
        assert_eq!(got, &expected_str, "{label} 应归一化到同一绝对路径");
        assert!(
            Path::new(got).is_absolute(),
            "{label} 归一化后应是绝对路径,得到 {got}"
        );
        assert!(
            !got.ends_with('/'),
            "{label} 归一化后不应保留尾部分隔符,得到 {got}"
        );
    }
}

/// `--data-root` 指向不存在的目录 ⇒ 明确报错、非零退出。
#[test]
fn data_root_missing_directory_fails_loudly() {
    let fx = Fixture::new();
    let missing = fx.root().join("does-not-exist");

    let output = run_cli(
        &[
            "--data-root",
            missing.to_str().unwrap(),
            "load",
            "--source",
            "json_banks",
        ],
        None,
    );
    assert!(!output.status.success(), "不存在的 --data-root 应非零退出");
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("不可访问"),
        "报错应说明路径不可访问:\n{stderr}"
    );
    assert!(
        stderr.contains("does-not-exist"),
        "报错应带上出问题的路径:\n{stderr}"
    );
}

/// 漏掉 `--data-root` ⇒ 明确报错、非零退出(而不是 panic 或静默用错目录)。
#[test]
fn missing_data_root_flag_fails_loudly() {
    let output = run_cli(&["dump", "/tmp/should-not-be-written.json"], None);
    assert!(!output.status.success(), "缺 --data-root 应非零退出");
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("--data-root"),
        "报错应点名 --data-root:\n{stderr}"
    );
    assert!(
        stderr.contains("dump"),
        "报错应点名出问题的子命令:\n{stderr}"
    );
}

// ================ 退出码:命令没干成活就不许说成功 ================

/// `index` 在「索引里一道题都没有」时必须**非零退出**。
///
/// 修复前:它打印「已构建索引:… (N bank, 0 题, 1 错误)」然后返回 Ok ⇒ 退出码 0。
/// 于是 `exam-cli index … && exam-cli search …` 这种串联会在**空索引**上判成功
/// (审计实测:源全炸时退出码仍是 0,后面那次 search「0 命中」也退出 0)。
#[test]
fn index_fails_loudly_when_nothing_was_indexed() {
    let fx = Fixture::new();
    // banks/ 与 crawl/ 都在,但里面一个文件都没有 ⇒ 两个 source 都「加载成功但零结果」。
    let db = fx.root().join("q.db");
    let output = fx.run(&[
        "--data-root",
        fx.root().to_str().expect("utf8 path"),
        "index",
        "--out",
        db.to_str().expect("utf8 path"),
        "--rebuild",
    ]);
    assert!(
        !output.status.success(),
        "索引为空时必须非零退出;stdout={}",
        stdout_of(&output)
    );
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("索引为空"),
        "报错应说明索引是空的:\n{stderr}"
    );
}

/// 正常情况下 `index` 必须仍然是 0 退出(别把上面的修复做成「永远失败」)。
#[test]
fn index_succeeds_on_a_real_bank() {
    let fx = Fixture::new();
    fx.write_good_bank();
    let db = fx.root().join("q.db");
    let output = fx.run(&[
        "--data-root",
        fx.root().to_str().expect("utf8 path"),
        "index",
        "--out",
        db.to_str().expect("utf8 path"),
        "--rebuild",
    ]);
    assert!(
        output.status.success(),
        "有正常题库时应成功退出;stderr={}",
        stderr_of(&output)
    );
    assert!(
        stdout_of(&output).contains("2 题"),
        "stdout 应报告题数:\n{}",
        stdout_of(&output)
    );
}

/// `tick` 在 source 刷新失败时必须**非零退出**。
///
/// 修复前:`TickOutcome.error` 只被打印进表格,函数照样返回 Ok ⇒
/// 两个 source 全炸时退出码仍是 0(R-027 刚把这条通道从「静默」改成「可上报」,
/// 到 CLI 边界又退化成了「只打印」)。
#[test]
fn tick_fails_loudly_when_a_source_fails() {
    let dir = TempDir::new().expect("tempdir");
    // 空目录:没有 banks/ 也没有 crawl/ ⇒ 两个 source 都是 source 级失败。
    let cache = dir.path().join("cache.db");
    let output = run_cli(
        &[
            "--data-root",
            dir.path().to_str().expect("utf8 path"),
            "tick",
            "--cache",
            cache.to_str().expect("utf8 path"),
        ],
        None,
    );
    assert!(
        !output.status.success(),
        "source 全炸时 tick 必须非零退出;stdout={}",
        stdout_of(&output)
    );
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("刷新失败"),
        "报错应说明有 source 刷新失败:\n{stderr}"
    );
}
