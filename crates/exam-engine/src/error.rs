//! 统一错误类型。所有 exam-engine 内部错误用 `EngineError`,
//! 顶层入口可用 `anyhow::Error` 包装。

use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    /// 文件 IO 错误(读题库 JSON、写 SQLite cache 等)
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// JSON 解析错误
    #[error("json parse error at {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    /// 数据 schema 校验失败
    #[error("schema invalid at {path}: {reason}")]
    Schema { path: PathBuf, reason: String },

    /// 注册表查询失败
    #[error("source not registered: {0}")]
    SourceNotFound(String),

    /// 间隔调度 / 缓存 / 索引的更广义错误
    ///
    /// ⚠ **这个变体是有损的**:传入的字符串已经把原始类型化错误拍平了,
    /// `source()` 永远是 `None`,`downcast_ref` 找不回原类型。
    /// 能拿到原始错误时**请用 [`EngineError::from_source`]**。
    #[error("engine error: {0}")]
    Other(String),

    /// 带原始类型化错误的泛化错误 —— `source()` 能把原类型 downcast 回来。
    ///
    /// 用来替代 `other(format!("...: {e}"))` 那种**拍平**写法。
    #[error("engine error: {msg}")]
    WithSource {
        /// 上下文说明(不含原始错误本身 —— 那是 `source` 的事)。
        msg: String,
        /// 原始类型化错误。
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    /// 文件系统 watcher 启动失败(路径非目录 / OS 资源耗尽 / 等)
    #[error("watcher init failed: {0}")]
    WatcherInit(String),
}

impl EngineError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn json(path: impl Into<PathBuf>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.into(),
            source,
        }
    }

    pub fn schema(path: impl Into<PathBuf>, reason: impl Into<String>) -> Self {
        Self::Schema {
            path: path.into(),
            reason: reason.into(),
        }
    }

    /// 通用的「其他引擎错误」构造器 — 主要给 SQLite / FTS5 等 wrap 用。
    /// 保留原始类型化错误为 `source` —— `downcast_ref` 能把它找回来。
    ///
    /// 拍平成字符串就找不回了(`EngineError::other(format!("{e}"))` 就是这种写法):
    /// 类型信息在 `format!` 那一步就丢了,后面再怎么包都回不来。
    pub fn from_source<E>(msg: impl Into<String>, source: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::WithSource {
            msg: msg.into(),
            source: Box::new(source),
        }
    }

    pub fn other(msg: impl Into<String>) -> Self {
        Self::Other(msg.into())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

// `anyhow::Error` 已经 blanket impl<E: StdError> From<E>,所以无需手写 impl。
// 注意:不要手写 `impl From<EngineError> for anyhow::Error { anyhow::anyhow!("{}", e) }`,
// 那种写法会 strip 掉 typed error,导致 downcast_ref::<EngineError>() 永远返回 None。

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;

    /// 假的"类型化错误",用来模拟 `rusqlite::Error` 这类可 downcast 的错误。
    #[derive(Debug, thiserror::Error)]
    #[error("sqlite failure: {0}")]
    struct FakeSqliteError(String);

    /// T4a / R-016 P2-7:`EngineError::other` 必须保住类型化错误。
    ///
    /// 缺陷(`error.rs:35`):`Other(String)` 只存一个字符串。
    /// 调用点(`index.rs:79` 等)习惯写成 `EngineError::other(e.to_string())`,
    /// 于是 **SQLite 错误的类型信息被彻底摧毁**:
    /// - `downcast_ref::<rusqlite::Error>()` 永远返回 `None`;
    /// - `Error::source()` 也返回 `None`(该变体没有 `#[source]` 字段);
    /// - 错误只剩一句文本,调用方无法按类型分支处理。
    ///
    /// `error.rs` 末尾的注释已经写明了正确做法(anyhow 的 blanket impl 不该被手写覆盖),
    /// 但 `EngineError` 自己没有提供"保留类型"的通道。
    ///
    /// 本测试断言:`other()` 造出来的错误必须仍然带着原始类型化错误作为 `source`,
    /// 使得 `downcast_ref` 能把它找回来。
    #[test]
    fn engine_error_from_source_keeps_typed_source_so_downcast_can_recover_it() {
        // 能保住类型的写法:把原始错误**作为 source** 交进去。
        let err = EngineError::from_source(
            "读 cache 表失败",
            FakeSqliteError("no such table: cache_meta".into()),
        );

        assert!(
            err.source().is_some(),
            "EngineError::from_source() 必须把原始类型化错误保留为 `source`,\
             否则 SQLite 错误类型被摧毁,`downcast_ref::<FakeSqliteError>()` 永远返回 None"
        );

        let src = err.source().expect("checked above");
        assert!(
            src.downcast_ref::<FakeSqliteError>().is_some(),
            "source 必须能 downcast 回原始错误类型"
        );
    }

    /// `EngineError::other(String)` 是**有损**的 —— 类型在 `format!` 那一步就丢了。
    ///
    /// 这条测试把"有损"这件事钉住:免得有人以为 `other()` 也能保住类型,
    /// 于是继续写 `other(format!("{e}"))`。要保类型就用 `from_source`。
    #[test]
    fn engine_error_other_is_lossy_by_design() {
        let err = EngineError::other(FakeSqliteError("boom".into()).to_string());
        assert!(
            err.source().is_none(),
            "`other(String)` 本来就保不住类型 —— 想保住就用 `from_source`"
        );
    }

    /// `from_source` 必须装得下**真实的** `rusqlite::Error`。
    ///
    /// 上面那条测试用的是 `FakeSqliteError` —— 它证明的是 `from_source` 这个
    /// **机制**能工作,没能证明「真的 SQLite 错误能装进去」。这里补一条真的:
    /// `rusqlite::Error` 内部有 `Box<dyn Error + Send + Sync>` 变体,
    /// 如果它不满足 `Send + Sync`,`from_source` 的 bound 会在**编译期**挡住
    /// 调用方 —— 这正是想要的:类型保不住就在编译期暴露,而不是运行时悄悄丢掉。
    #[test]
    fn engine_error_from_source_accepts_real_rusqlite_error() {
        let err = EngineError::from_source("open db", rusqlite::Error::InvalidColumnIndex(3));

        let src = err.source().expect("source 必须存在");
        assert!(
            src.downcast_ref::<rusqlite::Error>().is_some(),
            "source 必须能 downcast 回 `rusqlite::Error`"
        );
    }
}
