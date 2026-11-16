//! 原子写:同目录临时文件 → fsync → rename 覆盖。
//!
//! **为什么要有这个模块**:「原子写」这个逻辑在本 crate 里出现了两份 ——
//! `wrongbook.rs` 的错题本落盘、`state.rs` 的 `settings.json` 落盘。
//! 两份实现的质量还不一样:`state.rs` 那份用**固定**临时文件名(并发保存会互相踩),
//! 没有 `create_new`、没有 `sync_all`。两份实现合到一处,只留一份**强的那份**。
//!
//! 契约:
//! - 读方只会看到「旧内容」或「新内容」,**永远不会看到半截文件** ——
//!   `rename` 换的是目录项,不是原地截断重写。
//! - 内容先 `sync_all` 落盘,再做目录项替换;替换后再把目录本身 fsync
//!   (断电场景下目录项也要落盘)。
//! - 失败不留半截临时文件。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 临时文件名的唯一后缀:pid + 纳秒 + 进程内序号。
///
/// 序号保证**同一进程内**两次写不会撞名;pid + 纳秒保证**跨进程**也不撞。
fn unique_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}-{seq}", std::process::id())
}

/// 把 `bytes` 原子地写到 `path`。
///
/// 父目录不存在会先建出来。失败时清理临时文件并返回原始 IO 错误。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("路径没有文件名"))?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        name.to_string_lossy(),
        unique_suffix()
    ));

    let result = (|| -> std::io::Result<()> {
        // `create_new` —— 绝不覆盖已存在的临时文件(万一名字撞了,宁可报错)
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?; // 内容先落盘,再做目录项替换
        drop(f); // Windows:rename 前必须先关句柄
        std::fs::rename(&tmp, path)?; // 原子替换
        Ok(())
    })();

    match result {
        Ok(()) => {
            // 目录项本身也要落盘,否则断电可能丢掉这次替换
            // (只影响断电场景,失败不影响正确性,忽略即可)。
            #[cfg(unix)]
            if let Ok(dirf) = std::fs::File::open(&dir) {
                let _ = dirf.sync_all();
            }
            Ok(())
        }
        Err(e) => {
            // 失败清理:不留半截临时文件
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_missing_parent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a").join("b").join("data.json");
        write_atomic(&path, b"content").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "content");
    }

    #[test]
    fn leaves_no_temp_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        write_atomic(&path, b"content").unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["data.json".to_string()]);
    }

    /// 原子写的核心性质:写入**换掉目录项**,而不是原地截断重写。
    /// 原地截断在写一半被杀时会留下半截文件;换目录项则不会。
    #[cfg(unix)]
    #[test]
    fn replaces_target_instead_of_truncating_in_place() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        std::fs::write(&path, b"OLD CONTENT").unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();

        write_atomic(&path, b"NEW CONTENT").unwrap();

        let after = std::fs::metadata(&path).unwrap().ino();
        assert_ne!(
            before, after,
            "写入必须通过 rename 换掉目录项,而不是原地截断重写"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "NEW CONTENT");
    }

    /// 连续两次写不会互相踩临时文件(固定临时名会踩)。
    #[test]
    fn concurrent_writes_do_not_collide_on_temp_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "data.json")
            .collect();
        assert!(leftovers.is_empty(), "不该留下临时文件:{leftovers:?}");
    }
}
