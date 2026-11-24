//! 检索结果黄金快照 —— 用来证明「改了检索实现,结果集没变」。
//!
//! 用法:
//! ```text
//! cargo run -p exam-engine --example search_golden -- <data_root> <db_path>
//! ```
//!
//! 产出:建索引 + 跑一组「查询 × bank 过滤」的矩阵,打印**确定性**的
//! 结果集快照。改检索 SQL 前后各跑一次,`diff` 必须为空 —— 这就是
//! 「result set 没变」的证据。
//!
//! 为什么要留成正式工具:2026-11-16 那轮把 bank 过滤 SQL 从 5 处同款片段
//! 抽成一个 helper,当时就是靠它证明「11,295 行快照逐字节一致」。
//! 下次再动检索实现,同样的证明方式现成可用。

use exam_engine::index::IndexBuilder;
use exam_engine::search::{search, search_cards, SearchQuery};
use rusqlite::Connection;

const QUERIES: &[&str] = &[
    "高空作业",
    "安全",
    "特种作业",
    "密闭空间",
    "消防",
    "电气",
    "登高",
    "作业",
    "管理规定",
    "许可证",
    "事故",
    "隐患",
    "动火",
    "有限空间",
    "考试",
];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data_root = std::path::PathBuf::from(&args[1]);
    let db_path = std::path::PathBuf::from(&args[2]);

    if !db_path.exists() {
        let mut b = IndexBuilder::open(&db_path).expect("open index");
        let stats = b.rebuild(&data_root).expect("rebuild");
        println!(
            "# build: banks={} questions={} errors={}",
            stats.banks, stats.questions, stats.errors
        );
    }

    let conn = Connection::open(&db_path).expect("open db");

    // 全部 bank(题目 + 卡片)
    let mut banks: Vec<String> = {
        let mut st = conn
            .prepare("SELECT DISTINCT src FROM q UNION SELECT DISTINCT src FROM card ORDER BY src")
            .expect("prepare banks");
        let rows = st
            .query_map([], |r| r.get::<_, String>(0))
            .expect("query banks");
        rows.map(|r| r.expect("row")).collect()
    };
    banks.sort();

    for q in QUERIES {
        // 无过滤
        let mut filters: Vec<Option<&str>> = vec![None];
        for b in &banks {
            filters.push(Some(b.as_str()));
        }
        // 一个一定不存在的 bank —— 验证过滤确实生效(必须 0 命中)
        filters.push(Some("__no_such_bank__"));

        for bank in filters {
            let base = SearchQuery::new(*q).with_limit(50);
            let qy = match bank {
                Some(b) => base.with_bank(b),
                None => base,
            };
            let tag = bank.unwrap_or("-");

            let hits = search(&conn, &qy).expect("search");
            println!("Q\t{q}\t{tag}\t{}", hits.len());
            for h in &hits {
                println!(
                    "  {}\t{}\t{:.6}\t{:?}\t{}",
                    h.src, h.id, h.score, h.match_kind, h.question
                );
            }

            let cards = search_cards(&conn, &qy).expect("search_cards");
            println!("C\t{q}\t{tag}\t{}", cards.len());
            for c in &cards {
                println!(
                    "  {}\t{}\t{:.6}\t{:?}\t{}",
                    c.src, c.id, c.score, c.match_kind, c.title
                );
            }
        }
    }
}
