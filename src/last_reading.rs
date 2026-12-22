use crate::store::{Result, is_book_id};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const FILE: &str = ".wenjian-last-reading";

pub fn load(root: &Path) -> Option<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(root.join(FILE)).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut value = String::new();
    file.take(66).read_to_string(&mut value).ok()?;
    let id = value.strip_suffix('\n').unwrap_or(&value);
    is_book_id(id).then(|| id.to_owned())
}

pub fn save(root: &Path, id: &str) -> Result<()> {
    if !is_book_id(id) {
        return Err("最近阅读的书籍编号无效。".into());
    }
    if load(root).as_deref() == Some(id) {
        return Ok(());
    }
    let stage = root.join(format!("{FILE}.{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut output = crate::portable_fs::private_file(&stage)?;
        writeln!(output, "{id}")?;
        output.sync_all()?;
        drop(output);
        fs::rename(&stage, root.join(FILE))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}
