use crate::portable_fs::{private_dir, private_file};
use crate::store::{BookFormat, Result, is_book_id};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const MAGIC: &[u8] = b"WENJIAN_BACKUP_V1\n";
const MAX_MANIFEST: u64 = 10 * 1024 * 1024;
const MAX_NOTEBOOK: u64 = 256 * 1024 * 1024;
const MAX_DRAFT: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct Item {
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Book {
    stored_file: String,
    #[serde(flatten)]
    bytes: Item,
}

#[derive(Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    notebook: Item,
    drafts: Option<Item>,
    books: Vec<Book>,
}

impl Item {
    fn check(&self, limit: u64) -> Result<()> {
        if self.size == 0 || self.size > limit || !is_book_id(&self.sha256) {
            return Err("旧版备份的大小或校验记录无效。".into());
        }
        Ok(())
    }

    fn read(&self, from: &mut impl Read, output: &mut impl Write) -> Result<()> {
        let mut digest = Sha256::new();
        let mut remaining = self.size;
        let mut buffer = vec![0; 128 * 1024];
        while remaining != 0 {
            let count = remaining.min(buffer.len() as u64) as usize;
            from.read_exact(&mut buffer[..count])
                .map_err(|_| "旧版备份文件不完整。")?;
            digest.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
            remaining -= count as u64;
        }
        if format!("{:x}", digest.finalize()) != self.sha256 {
            return Err("旧版备份的内容未通过 SHA256 校验。".into());
        }
        Ok(())
    }

    fn json(&self, from: &mut impl Read) -> Result<Value> {
        let mut bytes = Vec::new();
        self.read(from, &mut bytes)?;
        decode_json(&bytes)
    }
}

fn decode_json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    Ok(serde_json::from_slice(bytes)?)
}

fn book_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && BookFormat::from_path(Path::new(name)).is_some()
}

pub(super) fn unpack(archive: &Path, stage: &Path) -> Result<Value> {
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(archive)?;
    let metadata = source.metadata()?;
    if !metadata.is_file() {
        return Err("请选择普通的旧版问间备份文件。".into());
    }
    let bytes = metadata.len();
    let mut reader = BufReader::new(source);
    let mut header = [0; MAGIC.len()];
    reader.read_exact(&mut header)?;
    if header != MAGIC {
        return Err("此文件不是旧版问间完整备份。".into());
    }
    let mut length = [0; 8];
    reader.read_exact(&mut length)?;
    let length = u64::from_be_bytes(length);
    if !(1..=MAX_MANIFEST).contains(&length) {
        return Err("旧版备份的清单大小无效。".into());
    }
    let mut body = vec![0; length as usize];
    reader.read_exact(&mut body)?;
    let manifest: Manifest = decode_json(&body)?;
    if manifest.format != "wenjian-complete-backup"
        || !matches!(manifest.version, 1 | 2)
        || manifest.books.len() > 100_000
    {
        return Err("旧版备份格式不受支持。".into());
    }
    manifest.notebook.check(MAX_NOTEBOOK)?;
    if let Some(draft) = &manifest.drafts {
        draft.check(MAX_DRAFT)?;
    }
    let mut size = (MAGIC.len() + 8) as u64 + length + manifest.notebook.size;
    size += manifest.drafts.as_ref().map_or(0, |draft| draft.size);
    let mut names = HashSet::new();
    for book in &manifest.books {
        if !book_name(&book.stored_file) || !names.insert(book.stored_file.as_str()) {
            return Err("旧版备份中有无效或重复的书籍名称。".into());
        }
        book.bytes.check(bytes)?;
        size = size.checked_add(book.bytes.size).ok_or("旧版备份过大。")?;
    }
    if size != bytes {
        return Err("旧版备份的文件大小与清单不符。".into());
    }
    let mut notebook = manifest.notebook.json(&mut reader)?;
    let data = notebook
        .get_mut("data")
        .filter(|data| data.get("notes").is_some_and(Value::is_array))
        .map(Value::take)
        .ok_or("旧版备份的笔记格式不正确。")?;
    let books = data["libraryBooks"]
        .as_array()
        .ok_or("旧版备份缺少书目记录。")?;
    let mut referenced = HashSet::new();
    for book in books {
        let name = book["storedFile"].as_str().ok_or("旧版书目缺少文件名。")?;
        if name.is_empty() && book["format"] == "reference" {
            continue;
        }
        if !book_name(name) {
            return Err("旧版备份的书目文件名不正确。".into());
        }
        referenced.insert(name);
    }
    if names != referenced {
        return Err("旧版备份的书目与原件清单不符。".into());
    }
    let drafts = manifest
        .drafts
        .map_or_else(|| Ok(json!({})), |draft| draft.json(&mut reader))?;
    if !drafts.is_object() {
        return Err("旧版备份中的草稿记录不正确。".into());
    }
    let library = stage.join("library");
    private_dir(&library, false)?;
    for book in &manifest.books {
        let mut file = private_file(&library.join(&book.stored_file))?;
        book.bytes.read(&mut reader, &mut file)?;
        file.sync_all()?;
    }
    if reader.read(&mut [0])? != 0 {
        return Err("旧版备份包含清单之外的内容。".into());
    }
    Ok(Value::Object(serde_json::Map::from_iter([
        ("data".into(), data),
        ("drafts".into(), drafts),
    ])))
}
