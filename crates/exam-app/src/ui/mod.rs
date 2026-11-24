//! UI 模块导出。

pub mod ask;
pub mod cards;
pub mod common;
pub mod practice;
pub mod settings;
pub mod shell;
pub mod wrong;

#[cfg(test)]
pub(crate) mod ssr_dump;

/// UI 去重的回归守卫(R-051)—— 只在测试构建里存在。
#[cfg(test)]
pub(crate) mod dedup_guard;
/// 共享测试支撑(fixture / 渲染助手)—— 只在测试构建里存在。
#[cfg(test)]
pub(crate) mod test_support;

pub use ask::AskPage;
pub use cards::CardsPage;
pub use practice::PracticePage;
pub use settings::SettingsPage;
pub use shell::{HelpBar, Shell};
pub use wrong::WrongBookPage;
