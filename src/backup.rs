use crate::store::{APP_ID, BookFormat, DATABASE, Result, SCHEMA_VERSION, digest_file, is_book_id};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const CHECKSUM: &str = "wenjian-backup-v1.sha256";
const STAGE_PREFIX: &str = ".wenjian-backup-";

pub fn export(source: &Path, destination: &Path) -> Result<usize> {
    transfer(source, destination, false)
}

pub fn restore_new(source: &Path, destination: &Path) -> Result<usize> {
    transfer(source, destination, true)
}

pub fn profile_path(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    if !path.is_dir() {
        return Err("请选择资料库文件夹。".into());
    }
    if is_stage(&path) {
        return Err("这份备份尚未完成，请重新导出或恢复。".into());
    }
    if path.join(CHECKSUM).symlink_metadata().is_ok() {
        return Err("请选择「恢复资料库…」来打开这个备份。".into());
    }
    let file = path.join(DATABASE);
    if !file.symlink_metadata().is_ok_and(|info| info.is_file()) {
        return Err("这个文件夹里没有问间 Rust 资料库。".into());
    }
    let db = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let app: i64 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if app != APP_ID || !(1..=SCHEMA_VERSION).contains(&version) {
        return Err("这个资料库的格式与当前版本不兼容。".into());
    }
    Ok(path)
}

fn checked_file(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_file() {
        return Err("备份要求普通文件，不能使用链接。".into());
    }
    Ok(())
}

pub(crate) fn db_book_files(path: &Path) -> Result<Vec<(String, BookFormat)>> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let app: i64 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let integrity: String = db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    let has_bad_relation = db.prepare("PRAGMA foreign_key_check")?.exists([])?;
    if app != APP_ID
        || !(1..=SCHEMA_VERSION).contains(&version)
        || integrity != "ok"
        || has_bad_relation
    {
        return Err("问间备份的数据库校验失败。".into());
    }
    let sql = if version >= 3 {
        "SELECT id,format FROM books ORDER BY id"
    } else {
        "SELECT id,'pdf' FROM books ORDER BY id"
    };
    let mut query = db.prepare(sql)?;
    let rows = query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut files = Vec::new();
    for row in rows {
        let (id, format) = row?;
        if !is_book_id(&id) {
            return Err("问间备份的书籍编号无效。".into());
        }
        let format = BookFormat::parse(&format).ok_or("备份包含未知书籍格式。")?;
        files.push((id, format));
    }
    Ok(files)
}

pub(crate) fn sqlite_snapshot(source: &Path, destination: &Path) -> Result<()> {
    checked_file(source)?;
    let source = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut destination = Connection::open(destination)?;
    {
        let snapshot = Backup::new(&source, &mut destination)?;
        let started = Instant::now();
        loop {
            if started.elapsed() > Duration::from_secs(120) {
                return Err("备份未能取得稳定的资料快照，请稍后重试。".into());
            }
            match snapshot.step(128)? {
                StepResult::Done => break,
                StepResult::More => std::thread::yield_now(),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    destination.execute_batch("PRAGMA journal_mode=DELETE;")?;
    Ok(())
}

fn copy_new(source: &Path, destination: &Path) -> Result<()> {
    checked_file(source)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut input = options.open(source)?;
    let mut output = crate::portable_fs::private_file(destination)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    Ok(())
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn transfer(source: &Path, destination: &Path, restoring: bool) -> Result<usize> {
    let source = source.canonicalize()?;
    if is_stage(&source) {
        return Err("这份备份尚未完成，请重新导出或恢复。".into());
    }
    let parent = destination.parent().ok_or("请选择备份保存位置。")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    }
    .canonicalize()?;
    let target = parent.join(destination.file_name().ok_or("请提供新目录名称。")?);
    if is_stage(&target) || target.starts_with(&source) || target.symlink_metadata().is_ok() {
        return Err("请选择现有资料与备份以外、尚不存在的新文件夹名称。".into());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let work = parent.join(format!("{STAGE_PREFIX}{}-{stamp}", std::process::id()));
    crate::portable_fs::private_dir(&work, false)?;
    let stage = Stage(work);
    let old_db = source.join(DATABASE);
    let new_db = stage.0.join(DATABASE);
    if restoring {
        let checksum = source.join(CHECKSUM);
        checked_file(&checksum)?;
        if checksum.metadata()?.len() != 65 {
            return Err("备份校验文件无效。".into());
        }
        copy_new(&old_db, &new_db)?;
        if fs::read_to_string(checksum)?.trim() != digest_file(&new_db)? {
            return Err("备份数据库与校验记录不一致。".into());
        }
    } else {
        sqlite_snapshot(&old_db, &new_db)?;
    }
    let files = db_book_files(&new_db)?;
    OpenOptions::new().write(true).open(&new_db)?.sync_all()?;
    let library = stage.0.join("library");
    crate::portable_fs::private_dir(&library, false)?;
    let source_library = source.join("library");
    if !files.is_empty() && !source_library.symlink_metadata()?.is_dir() {
        return Err("没有找到有效的书库原件。".into());
    }
    for (id, format) in &files {
        let name = format!("{id}.{}", format.extension());
        let to = library.join(&name);
        copy_new(&source_library.join(&name), &to)?;
        if digest_file(&to)? != *id {
            return Err("备份书籍未通过校验。".into());
        }
    }
    crate::portable_fs::sync_dir(&library)?;
    if !restoring {
        let mut checksum = crate::portable_fs::private_file(&stage.0.join(CHECKSUM))?;
        writeln!(checksum, "{}", digest_file(&new_db)?)?;
        checksum.sync_all()?;
    }
    crate::portable_fs::sync_dir(&stage.0)?;
    crate::portable_fs::publish_new(&stage.0, &target)?;
    crate::portable_fs::sync_dir(&parent)?;
    Ok(files.len())
}

fn is_stage(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(STAGE_PREFIX))
}
