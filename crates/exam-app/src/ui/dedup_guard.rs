//! R-051(U2):UI 去重的**回归守卫**。
//!
//! 这些用例读的是**源码文本**(`include_str!`),不是运行时行为。
//!
//! 为什么必须读源码:要防的是「有人把抽出去的那段又抄回来」——
//! 抄回来的代码**运行时行为完全正常**,四份都能跑通、能变绿,
//! 只有「同一段实现出现在几个文件里」这件事变了。
//! 纯行为的断言看不见这件事,只有源码计数看得见。
//!
//! **红的方式**(已实跑,见 `docs/reports/R-051-ui-dedup.md`):
//! 把共享实现里的搜索框那一段抄回 `ui/ask.rs`,
//! `search_input_markup_is_written_once` 立刻变红(rc = 101)。

use crate::ui::common::HitView;

const ASK: &str = include_str!("ask.rs");
const CARDS: &str = include_str!("cards.rs");
const COMMON: &str = include_str!("common.rs");
const DEDUP_GUARD: &str = include_str!("dedup_guard.rs");
const PRACTICE: &str = include_str!("practice.rs");
const SETTINGS: &str = include_str!("settings.rs");
const SHELL: &str = include_str!("shell.rs");
const TEST_SUPPORT: &str = include_str!("test_support.rs");

/// 被盯着的 UI 源码文件。
///
/// **不含 `dedup_guard.rs` 本身** —— 守卫文件里写着这些「关键词」字面量,
/// 把自己算进去会永远红。
const WATCHED: [(&str, &str); 7] = [
    ("ask.rs", ASK),
    ("cards.rs", CARDS),
    ("common.rs", COMMON),
    ("practice.rs", PRACTICE),
    ("settings.rs", SETTINGS),
    ("shell.rs", SHELL),
    ("test_support.rs", TEST_SUPPORT),
];

/// 某个文件里 `needle` 出现的次数。
fn occurrences_in(file: &str, needle: &str) -> usize {
    WATCHED
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, src)| src.matches(needle).count())
        .unwrap_or_else(|| panic!("没在盯着 {file}"))
}

/// 所有被盯着的文件里 `needle` 出现的总次数。
fn occurrences(needle: &str) -> usize {
    WATCHED
        .iter()
        .map(|(_, src)| src.matches(needle).count())
        .sum()
}

/// 搜索框那一段(输入框 + 防抖 + 代际号 + 空态 + 命中外壳)必须**只写一次**。
///
/// 以前 ask.rs 与 cards.rs 各写了一份(两份加起来 81% 重复)。
/// 抄回任意一份 → 计数变成 2 → 本用例变红。
#[test]
fn search_input_markup_is_written_once() {
    assert_eq!(
        occurrences_in("common.rs", "id: \"search-input\""),
        1,
        "共享实现里必须有且只有一份搜索框"
    );
    for file in ["ask.rs", "cards.rs"] {
        assert_eq!(
            occurrences_in(file, "id: \"search-input\""),
            0,
            "{file} 里又抄了一份搜索框 —— 应改用 ui::common::SearchPage"
        );
    }
}

/// 空态文案也必须只写一次(ask / cards 以前各写一份)。
#[test]
fn empty_state_copy_is_written_once() {
    assert_eq!(
        occurrences("无命中(尝试缩短关键词)"),
        1,
        "「无命中」空态文案只写一份(共享实现里)"
    );
    assert_eq!(occurrences("搜索中…"), 1, "「搜索中…」提示只写一份");
}

/// 测试夹具必须只有一份 —— 以前四个测试模块各抄了一份。
#[test]
fn test_fixtures_are_defined_once() {
    for file in ["ask.rs", "cards.rs", "practice.rs", "settings.rs"] {
        assert_eq!(
            occurrences_in(file, "fn fixture_state"),
            0,
            "{file} 里又抄了一份 fixture —— 应改用 ui::test_support"
        );
        assert_eq!(
            occurrences_in(file, "fn render_with_state"),
            0,
            "{file} 里又抄了一份渲染助手 —— 应改用 ui::test_support::render_page"
        );
    }
    assert_eq!(
        occurrences_in("test_support.rs", "fn fixture_state("),
        1,
        "fixture_state 只能在 ui::test_support 里定义一次"
    );
    assert_eq!(
        occurrences_in("test_support.rs", "fn fixture_state_with_auto_rebuild("),
        1,
        "fixture_state_with_auto_rebuild 只能在 ui::test_support 里定义一次"
    );
    assert_eq!(
        occurrences_in("test_support.rs", "fn render_page("),
        1,
        "渲染助手只能在 ui::test_support 里定义一次"
    );
}

/// DB 状态指示器只保留**一个**实现 —— 以前顶栏徽章和页面横幅各有一个。
#[test]
fn db_status_indicator_is_the_single_implementation() {
    assert_eq!(
        occurrences("fn DbStatusBadge"),
        0,
        "顶栏徽章不再单独实现 —— 改用 ui::common::DbStatusIndicator"
    );
    assert_eq!(
        occurrences("fn DbStatusBanner"),
        0,
        "页面横幅不再单独实现 —— 改用 ui::common::DbStatusIndicator"
    );
    assert_eq!(
        occurrences("fn DbStatusIndicator"),
        1,
        "DB 状态指示器只能有一个实现"
    );
}

/// 两页的差异必须**显式**写在各自的 spec 里 —— 不能悄悄被共享实现抹平。
#[test]
fn both_pages_declare_their_own_spec() {
    for (file, needle) in [
        ("ask.rs", "fn search_spec()"),
        ("cards.rs", "fn search_spec()"),
    ] {
        assert_eq!(
            occurrences_in(file, needle),
            1,
            "{file} 必须自己声明搜索页规格(差异要显式)"
        );
    }
}

/// 守卫文件本身不能被算进「被盯着的文件」——否则它会永远红。
#[test]
fn guard_does_not_watch_itself() {
    assert!(
        !WATCHED.iter().any(|(name, _)| *name == "dedup_guard.rs"),
        "守卫文件不能盯着自己"
    );
    // 自证:守卫自己的源码里就写着这些关键词(这里是**转义后**的写法 ——
    // 源码里存的是 `id: \"search-input\"`)。所以「不盯着自己」这条规则
    // 是必要的,不是多余的装饰。
    assert!(
        DEDUP_GUARD.contains(r#"id: \"search-input\""#),
        "守卫源码应当包含搜索框关键词(转义形式)"
    );
}

/// 命中视图模型:题库命中与卡片命中的字段映射不能错位。
///
/// 这是共享实现的地基 —— 两页的「外壳」共用一份,正文按类型分叉。
#[test]
fn hit_view_maps_both_hit_kinds() {
    use exam_engine::{CardHit, MatchKind, SearchHit};

    let q = HitView::from(SearchHit {
        id: "q1".into(),
        src: "bank.json".into(),
        question: "题干".into(),
        answer: "答案".into(),
        score: 0.5,
        match_kind: MatchKind::Fts,
    });
    assert_eq!(q.id, "q1");
    assert_eq!(q.src, "bank.json");
    assert_eq!(q.score, 0.5);
    assert_eq!(q.match_kind, MatchKind::Fts);
    assert_eq!(
        q.body,
        crate::ui::common::HitBody::Question {
            question: "题干".into(),
            answer: "答案".into(),
        }
    );

    let c = HitView::from(CardHit {
        id: "c1".into(),
        src: "crawl.json".into(),
        title: "标题".into(),
        body: "正文".into(),
        source_note: Some("来源".into()),
        score: 0.25,
        match_kind: MatchKind::Like,
    });
    assert_eq!(c.id, "c1");
    assert_eq!(c.src, "crawl.json");
    assert_eq!(c.score, 0.25);
    assert_eq!(c.match_kind, MatchKind::Like);
    assert_eq!(
        c.body,
        crate::ui::common::HitBody::Card {
            title: "标题".into(),
            body: "正文".into(),
            source_note: Some("来源".into()),
        }
    );
}
