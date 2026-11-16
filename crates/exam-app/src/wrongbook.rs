//! 错题本:题目 ID 集合 + 答错详情 + JSON 导出。
//!
//! Phase E 简化:存题目 id + 题干 + 用户答案 + 正确答案 + 时间戳。
//! 按 question_id 去重(重复答错更新 my_answer + 时间)。
//!
//! 持久化:`~/Library/Application Support/exam-lookup-rs/wrong.json`(macOS)。
//!
//! 落盘契约(审计 H3,见 `docs/reports/R-024-wrongbook-durability.md`):
//! - **原子写**:同目录临时文件 → `fsync` → `rename` 覆盖。读方只会看到
//!   「旧内容」或「新内容」,**永远不会看到半截文件**。
//! - **损坏不静默**:主文件解析失败时,原始字节先被挪到 `<name>.corrupt`
//!   (已有备份则用 `.corrupt.N`),再以空错题本启动,并 `tracing::error!` 报警。
//!   写入前会再查一次 —— 万一文件在加载之后损坏,也不会被覆盖抹掉。

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WrongEntry {
    pub question_id: String,
    pub src: String,
    pub question: String,
    pub correct_answer: String,
    pub my_answer: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WrongBook {
    entries: Vec<WrongEntry>,
}

impl WrongBook {
    pub fn entries(&self) -> &[WrongEntry] {
        &self.entries
    }

    pub fn add(
        &mut self,
        question_id: impl Into<String>,
        src: impl Into<String>,
        question: impl Into<String>,
        my_answer: impl Into<String>,
    ) -> Result<(), String> {
        let qid = question_id.into();
        let my = my_answer.into();
        let now = crate::state::now_secs();
        if let Some(existing) = self.entries.iter_mut().find(|e| e.question_id == qid) {
            existing.my_answer = my;
            existing.timestamp = now;
            return Ok(());
        }
        let entry = WrongEntry {
            question_id: qid,
            src: src.into(),
            question: question.into(),
            correct_answer: String::new(), // 简化版:不在此层查 DB 拿
            my_answer: my,
            timestamp: now,
        };
        self.entries.push(entry);
        Ok(())
    }

    pub fn remove(&mut self, question_id: &str) {
        self.entries.retain(|e| e.question_id != question_id);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[allow(dead_code)] // 测试用 + 未来 GUI 内联预览
    pub fn export_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.entries).map_err(|e| e.to_string())
    }
}

/// 全局可共享的错题本(线程安全)。
#[derive(Clone)]
pub struct WrongBookStore {
    inner: Arc<RwLock<WrongBook>>,
    path: PathBuf,
    /// 加载时发现主文件损坏 —— 原始字节被挪到这里的路径。
    corrupt_backup: Option<PathBuf>,
}

impl WrongBookStore {
    pub fn load_or_default() -> Self {
        Self::load_from(wrong_book_path())
    }

    /// 从指定路径加载错题本(测试与显式路径场景用)。
    ///
    /// 文件损坏时**不静默变成空错题本**:原始字节先被挪到 `<name>.corrupt`
    /// 备份,再用 `tracing::error!` 报出来,并可通过
    /// [`Self::recovered_from_corrupt`] 查到备份路径。
    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let (book, corrupt_backup) = match load_book(&path) {
            LoadOutcome::Book(book) => (book, None),
            LoadOutcome::Missing => (WrongBook::default(), None),
            LoadOutcome::Corrupt => match park_corrupt(&path) {
                Ok(backup) => {
                    tracing::error!(
                        path = %path.display(),
                        backup = %backup.display(),
                        "错题本文件损坏(JSON 解析失败):原始字节已存到备份文件,\
                         本次以空错题本启动(历史条目需手动从备份恢复)"
                    );
                    (WrongBook::default(), Some(backup))
                }
                Err(e) => {
                    tracing::error!(
                        path = %path.display(),
                        error = %e,
                        "错题本文件损坏且无法备份:保留原文件不覆盖,以空错题本启动"
                    );
                    (WrongBook::default(), None)
                }
            },
            LoadOutcome::Unreadable(e) => {
                tracing::error!(
                    path = %path.display(),
                    error = %e,
                    "错题本文件读不出来:保留原文件不覆盖,以空错题本启动"
                );
                (WrongBook::default(), None)
            }
        };
        Self {
            inner: Arc::new(RwLock::new(book)),
            path,
            corrupt_backup,
        }
    }

    /// 若加载时发现主文件损坏,返回保存了原始字节的备份路径。
    #[allow(dead_code)] // UI 还没接线:先让「静默变空」这件事可观测
    pub fn recovered_from_corrupt(&self) -> Option<&Path> {
        self.corrupt_backup.as_deref()
    }

    pub fn entries(&self) -> Vec<WrongEntry> {
        self.inner
            .read()
            .map(|b| b.entries().to_vec())
            .unwrap_or_default()
    }

    #[allow(dead_code)] // 留作未来 GUI 进度条 / header 角标
    pub fn len(&self) -> usize {
        self.inner.read().map(|b| b.entries().len()).unwrap_or(0)
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn add(&self, qid: &str, src: &str, question: &str, my_answer: &str) -> Result<(), String> {
        let mut g = self.inner.write().map_err(|e| e.to_string())?;
        // 先算出「写盘后的样子」,写成功才改内存 —— 写失败时内存与磁盘保持一致。
        let mut next = (*g).clone();
        next.add(qid, src, question, my_answer)?;
        let json = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
        write_book_atomic(&self.path, &json).map_err(|e| e.to_string())?;
        *g = next;
        Ok(())
    }

    /// 删除一条并落盘。
    ///
    /// 签名保持 `()`(UI 侧 `ui/wrong.rs` 把它当语句调用),但写盘失败**不再
    /// 静默吞掉**:`tracing::error!` 会报到 stdout,且内存不会与磁盘脱节。
    pub fn remove(&self, qid: &str) {
        let Ok(mut g) = self.inner.write() else {
            tracing::error!("错题本锁获取失败:remove 未生效");
            return;
        };
        let mut next = (*g).clone();
        next.remove(qid);
        match self.persist(&next, "remove") {
            Ok(()) => *g = next,
            Err(e) => tracing::error!(error = %e, "错题本写盘失败:删除未持久化"),
        }
    }

    /// 清空并落盘。失败语义同 [`Self::remove`]。
    pub fn clear(&self) {
        let Ok(mut g) = self.inner.write() else {
            tracing::error!("错题本锁获取失败:clear 未生效");
            return;
        };
        let mut next = (*g).clone();
        next.clear();
        match self.persist(&next, "clear") {
            Ok(()) => *g = next,
            Err(e) => tracing::error!(error = %e, "错题本写盘失败:清空未持久化"),
        }
    }

    /// 导出到任意路径。
    ///
    /// 走同样的原子写(临时文件 + rename),避免导出到一半被杀留下半截文件。
    /// **不做**损坏备份:导出目标是用户自己指定的路径,把它挪成 `.corrupt`
    /// 反而会动到用户的其它文件。
    pub fn export_to(&self, path: &std::path::Path) -> Result<(), String> {
        let g = self.inner.read().map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(&*g).map_err(|e| e.to_string())?;
        write_atomic(path, &json).map_err(|e| e.to_string())
    }

    /// 把 `next` 落盘。`op` 只进错误信息,方便定位是哪个操作没持久化。
    fn persist(&self, next: &WrongBook, op: &str) -> Result<(), String> {
        let json = serde_json::to_string_pretty(next)
            .map_err(|e| format!("错题本序列化失败({op}): {e}"))?;
        write_book_atomic(&self.path, &json).map_err(|e| format!("错题本写盘失败({op}): {e}"))
    }
}

/// 加载结果分类。
enum LoadOutcome {
    /// 文件不存在。
    Missing,
    /// 文件完好且能解析成 `WrongBook`。
    Book(WrongBook),
    /// 文件存在但解析失败(截断 / 半截 JSON / 非法字符)。
    Corrupt,
    /// 文件读不出来(权限 / IO 错)。
    Unreadable(std::io::Error),
}

/// 读文件并解析。**只读一次**,不做任何修复。
fn load_book(path: &Path) -> LoadOutcome {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LoadOutcome::Missing,
        Err(e) => return LoadOutcome::Unreadable(e),
    };
    match serde_json::from_slice::<WrongBook>(&raw) {
        Ok(book) => LoadOutcome::Book(book),
        Err(_) => LoadOutcome::Corrupt,
    }
}

/// 判定错题本文件是否「完好」—— 用**与 loader 同一个**谓词:
/// 能被 `serde_json` 解析成 `WrongBook`。其它一切(截断 / 半截 JSON)都算损坏。
fn probe_intact(path: &Path) -> std::io::Result<bool> {
    let raw = std::fs::read(path)?;
    Ok(serde_json::from_slice::<WrongBook>(&raw).is_ok())
}

/// 把损坏的错题本文件**挪**到备份路径(`<name>.corrupt`,已存在则 `.corrupt.N`)。
///
/// 用 `rename` 而不是 copy:
/// - 已有备份**永远不会被覆盖**(先找空位再挪);
/// - rename 成功前原文件一直原封不动;
/// - 同目录 rename 是原子操作,不会出现「半个备份」。
fn park_corrupt(path: &Path) -> std::io::Result<PathBuf> {
    let dest = free_backup_path(path)?;
    std::fs::rename(path, &dest)?;
    Ok(dest)
}

/// 找一个**没被占用**的备份路径。宁可报错也不覆盖已有备份。
fn free_backup_path(path: &Path) -> std::io::Result<PathBuf> {
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| std::io::Error::other("错题本路径没有文件名"))?;
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    for i in 0..1000u32 {
        let name = if i == 0 {
            format!("{stem}.corrupt")
        } else {
            format!("{stem}.corrupt.{i}")
        };
        let cand = parent.join(name);
        if !cand.exists() {
            return Ok(cand);
        }
    }
    Err(std::io::Error::other("错题本备份文件过多,无法再新增"))
}

/// 写错题本主文件。
///
/// 顺序:**先确认不会毁掉唯一一份数据,再原子替换**。
/// - 目标不存在 → 直接写;
/// - 目标完好 → 正常替换(旧版本被新版本取代,这是预期行为);
/// - 目标损坏 → 先把原始字节挪到 `.corrupt` 备份,再替换;
/// - 目标读不出来 → **拒绝写入**(我们无法证明覆盖它不会丢数据)。
fn write_book_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if path.exists() {
        match probe_intact(path) {
            Ok(true) => {}
            Ok(false) => match park_corrupt(path) {
                Ok(backup) => tracing::error!(
                    path = %path.display(),
                    backup = %backup.display(),
                    "错题本文件已损坏:原始字节已存到备份文件,本次写入前先保留"
                ),
                Err(e) => {
                    return Err(std::io::Error::other(format!(
                        "错题本文件已损坏且无法备份({e}),拒绝覆盖"
                    )))
                }
            },
            Err(e) => {
                return Err(std::io::Error::other(format!(
                    "错题本文件读不出来({e}),拒绝覆盖"
                )))
            }
        }
    }
    write_atomic(path, content)
}

/// 原子写:同目录临时文件 → `fsync` → `rename` 覆盖目标。
///
/// `rename` 在同一文件系统内是原子操作(POSIX 与 Windows 都成立),
/// 所以读方只会看到「旧内容」或「新内容」,**永远不会看到半截文件**。
/// 这正是 `std::fs::write`(先截断再重写)做不到的 —— 后者一旦进程在
/// 写一半时被杀,目标文件就停在截断状态。
fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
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
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(content.as_bytes())?;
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

/// 临时文件名的唯一后缀:pid + 纳秒 + 进程内序号。
fn unique_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}-{seq}", std::process::id())
}

fn wrong_book_path() -> PathBuf {
    if let Some(dir) = dirs::data_dir() {
        dir.join("exam-lookup-rs").join("wrong.json")
    } else {
        PathBuf::from("exam-lookup-rs.wrong.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 目录里所有「错题本备份」文件的路径(排序后)。
    fn corrupt_backups(dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().starts_with("wrong.json.corrupt"))
                    .unwrap_or(false)
            })
            .collect();
        v.sort();
        v
    }

    /// 截断的 JSON —— 模拟「写一半进程被杀」。
    const TRUNCATED: &str = "{\"entries\":[{\"question_id\":\"q1\",\"src\":\"s\",\"quest";

    #[test]
    fn write_atomic_creates_missing_parent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a").join("b").join("wrong.json");
        write_atomic(&path, "content").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "content");
    }

    #[test]
    fn write_atomic_leaves_no_temp_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        write_atomic(&path, "content").unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["wrong.json".to_string()]);
    }

    /// 原子写的核心性质:写入**换掉目录项**,而不是原地截断重写。
    /// 原地截断(旧实现)在写一半被杀时会留下半截文件;换目录项则不会。
    #[cfg(unix)]
    #[test]
    fn write_atomic_replaces_target_instead_of_truncating_in_place() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        std::fs::write(&path, "OLD CONTENT").unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();

        write_atomic(&path, "NEW CONTENT").unwrap();

        let after = std::fs::metadata(&path).unwrap().ino();
        assert_ne!(
            before, after,
            "写入必须通过 rename 换掉目录项,而不是原地截断重写"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "NEW CONTENT");
    }

    #[test]
    fn intact_wrong_book_is_not_treated_as_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path.clone());
        store.add("q1", "src", "Q?", "A").unwrap();

        let reloaded = WrongBookStore::load_from(path);
        assert!(reloaded.recovered_from_corrupt().is_none());
        assert!(corrupt_backups(dir.path()).is_empty());
    }

    #[test]
    fn corrupt_wrong_book_is_preserved_instead_of_silently_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        std::fs::write(&path, TRUNCATED).unwrap();

        let store = WrongBookStore::load_from(path.clone());

        let backup = store
            .recovered_from_corrupt()
            .expect("损坏的错题本必须被报告,不能静默变成空错题本");
        assert_eq!(
            std::fs::read_to_string(backup).unwrap(),
            TRUNCATED,
            "损坏前的原始字节必须原样保留"
        );
        assert!(
            !path.exists(),
            "损坏的文件应被挪到备份路径,而不是留在主路径上"
        );
    }

    #[test]
    fn write_after_corruption_does_not_destroy_the_preserved_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        std::fs::write(&path, TRUNCATED).unwrap();

        let store = WrongBookStore::load_from(path.clone());
        let backup = store
            .recovered_from_corrupt()
            .expect("损坏的错题本必须被报告")
            .to_path_buf();

        store.add("q2", "src", "Q?", "B").unwrap();

        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            TRUNCATED,
            "后续写入不得破坏已保留的损坏字节"
        );
        let book: WrongBook =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(book.entries().len(), 1);
        assert_eq!(book.entries()[0].question_id, "q2");
    }

    /// 文件在**加载之后**才损坏(例如别处把文件截断了)——写入前也必须先存证。
    #[test]
    fn file_corrupted_after_load_is_preserved_on_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path.clone());
        store.add("q1", "src", "Q?", "A").unwrap();

        // 外部把文件弄坏(模拟崩溃截断)
        std::fs::write(&path, TRUNCATED).unwrap();

        store.add("q2", "src", "Q?", "B").unwrap();

        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1, "损坏的原始字节必须被保留成备份");
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), TRUNCATED);
    }

    #[test]
    fn second_corruption_does_not_clobber_the_first_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        std::fs::write(&path, "GARBAGE-ONE").unwrap();
        let store = WrongBookStore::load_from(path.clone());
        let first = store
            .recovered_from_corrupt()
            .expect("第一次损坏必须被记录");
        assert!(first.exists(), "第一次损坏的备份文件必须还在");

        std::fs::write(&path, "GARBAGE-TWO").unwrap();
        store.add("q1", "src", "Q?", "A").unwrap();

        let backups = corrupt_backups(dir.path());
        assert_eq!(
            backups.len(),
            2,
            "第二次损坏必须另存一份,不能覆盖第一份备份"
        );
        let contents: Vec<String> = backups
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        assert!(contents.contains(&"GARBAGE-ONE".to_string()));
        assert!(contents.contains(&"GARBAGE-TWO".to_string()));
    }

    #[test]
    fn add_persists_entry_and_reload_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path.clone());
        store.add("q1", "src", "Q?", "A").unwrap();
        assert!(path.exists());

        let reloaded = WrongBookStore::load_from(path);
        assert_eq!(reloaded.entries().len(), 1);
        assert_eq!(reloaded.entries()[0].question_id, "q1");
    }

    #[test]
    fn remove_and_clear_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path.clone());
        store.add("q1", "src", "Q?", "A").unwrap();
        store.add("q2", "src", "Q?", "B").unwrap();

        store.remove("q1");
        let after_remove = WrongBookStore::load_from(path.clone());
        assert_eq!(after_remove.entries().len(), 1);
        assert_eq!(after_remove.entries()[0].question_id, "q2");

        store.clear();
        assert!(WrongBookStore::load_from(path).entries().is_empty());
    }

    #[test]
    fn export_to_writes_the_book_as_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path);
        store.add("q1", "src", "Q?", "A").unwrap();

        let out = dir.path().join("export.json");
        store.export_to(&out).unwrap();
        let book: WrongBook =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(book.entries().len(), 1);
    }

    /// 导出同样是原子替换 —— 不能把用户已有的目标文件截断在半路。
    #[cfg(unix)]
    #[test]
    fn export_to_replaces_existing_target_atomically() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let store = WrongBookStore::load_from(path);
        store.add("q1", "src", "Q?", "A").unwrap();

        let out = dir.path().join("export.json");
        std::fs::write(&out, "PREVIOUS").unwrap();
        let before = std::fs::metadata(&out).unwrap().ino();
        store.export_to(&out).unwrap();
        let after = std::fs::metadata(&out).unwrap().ino();
        assert_ne!(before, after, "导出也应走 rename 原子替换");
    }

    #[test]
    fn wrong_book_persistence_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrong.json");
        let book = WrongBook::default();
        std::fs::write(&path, serde_json::to_string_pretty(&book).unwrap()).unwrap();
        let read: WrongBook =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(read.entries().is_empty());
    }

    #[test]
    fn wrong_entry_serde_roundtrip() {
        let e = WrongEntry {
            question_id: "q1".into(),
            src: "src".into(),
            question: "Q?".into(),
            correct_answer: "A".into(),
            my_answer: "B".into(),
            timestamp: 12345,
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: WrongEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(e, back);
    }
}
