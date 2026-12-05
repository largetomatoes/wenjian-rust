use crate::ocr::PageRect;
use crate::store::{Anchor, BookFormat, MarkKind, Result, Store};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LIMIT: usize = 4 * 1024 * 1024;
const PAGE: usize = 80;

#[derive(Clone, Copy)]
pub struct Client {
    port: u16,
}

impl Default for Client {
    fn default() -> Self {
        Self { port: 23119 }
    }
}

#[derive(Deserialize)]
struct ItemEnvelope<T> {
    data: T,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub key: String,
    item_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    creators: Vec<Creator>,
    #[serde(default)]
    annotation_type: String,
    #[serde(default)]
    annotation_text: String,
    #[serde(default)]
    annotation_comment: String,
    #[serde(default)]
    annotation_color: String,
    #[serde(default)]
    annotation_position: Option<serde_json::Value>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Creator {
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    #[serde(default)]
    name: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collection {
    key: String,
    name: String,
    #[serde(default)]
    parent_collection: serde_json::Value,
}

pub struct Folder {
    pub key: String,
    pub title: String,
}

pub struct Items {
    pub rows: Vec<Item>,
    pub offset: usize,
    pub more: bool,
}

pub struct Imported {
    pub id: String,
    pub annotations: usize,
    pub skipped: usize,
    pub annotation_error: Option<String>,
}

struct Response {
    bytes: Vec<u8>,
    status: u16,
    server: Option<String>,
    total: Option<usize>,
}

impl Item {
    pub fn author(&self) -> String {
        self.creators
            .iter()
            .take(8)
            .map(|creator| {
                if creator.name.is_empty() {
                    format!("{} {}", creator.first_name, creator.last_name)
                        .trim()
                        .to_owned()
                } else {
                    creator.name.clone()
                }
            })
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join("、")
    }

    pub fn display(&self) -> &str {
        if !self.title.trim().is_empty() {
            &self.title
        } else if !self.filename.trim().is_empty() {
            &self.filename
        } else {
            "未命名文献"
        }
    }

    pub fn is_pdf(&self) -> bool {
        self.item_type == "attachment"
            && (self.content_type == "application/pdf"
                || self.filename.to_ascii_lowercase().ends_with(".pdf"))
    }
}

impl Client {
    pub fn fixture(port: u16) -> Self {
        Self { port }
    }

    fn get(self, path: &str) -> Result<Response> {
        #[cfg(windows)]
        let mut command = {
            use std::os::windows::process::CommandExt;
            let system = std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录。")?;
            let mut command = Command::new(PathBuf::from(system).join("System32/curl.exe"));
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            command
        };
        #[cfg(not(windows))]
        let mut command = Command::new("/usr/bin/curl");
        let mut child = command.args([
                "-q",
                "--noproxy",
                "*",
                "--proto",
                "=http",
                "--max-time",
                "8",
                "--connect-timeout",
                "2",
                "--max-filesize",
                "4194304",
                "--include",
                "--silent",
                "--show-error",
                "--header",
                "Zotero-API-Version: 3",
                "--user-agent",
                "WenjianLocal/0.17",
                "--url",
            ])
            .arg(format!("http://127.0.0.1:{}/api/{path}", self.port))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut bytes = Vec::new();
        let read = child
            .stdout
            .take()
            .expect("piped Zotero response")
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes);
        if read.is_err() || bytes.len() > LIMIT {
            let _ = child.kill();
        }
        let exit = child.wait()?;
        read?;
        if bytes.len() > LIMIT || exit.code() == Some(63) {
            return Err("Zotero 返回的数据过大，请缩小查找范围。".into());
        }
        if !exit.success() {
            return Err("无法连接 Zotero。请打开 Zotero 后重试。".into());
        }
        let end = bytes
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .ok_or("Zotero 返回的响应不完整。")?;
        let header = std::str::from_utf8(&bytes[..end])?;
        let status: u16 = header
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or("无法读取 Zotero 响应。")?;
        let field = |name| {
            header
                .lines()
                .skip(1)
                .filter_map(|line| line.split_once(':'))
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim())
        };
        if status == 403 {
            return Err(
                "请在 Zotero「设置 → 高级」开启允许本机其他应用与 Zotero 通信，再点刷新。".into(),
            );
        }
        let server = field("Zotero-Server-ID").map(str::to_owned);
        let total = field("Total-Results").and_then(|value| value.parse().ok());
        Ok(Response {
            bytes: bytes.split_off(end + 4),
            status,
            server,
            total,
        })
    }

    fn rows<T: for<'de> Deserialize<'de>>(self, path: &str) -> Result<(Vec<T>, Response)> {
        let response = self.get(path)?;
        if response.status != 200 {
            return Err(format!("Zotero 未能读取资料（HTTP {}）。", response.status).into());
        }
        let rows: Vec<ItemEnvelope<T>> = serde_json::from_slice(&response.bytes)?;
        Ok((rows.into_iter().map(|entry| entry.data).collect(), response))
    }

    pub fn folders(self) -> Result<Vec<Folder>> {
        let mut rows = Vec::new();
        loop {
            let (chunk, response): (Vec<Collection>, _) = self.rows(&format!(
                "users/0/collections?limit={PAGE}&start={}&include=data",
                rows.len()
            ))?;
            let old_count = rows.len();
            let more = chunk.len() == PAGE
                && response
                    .total
                    .is_none_or(|total| old_count + chunk.len() < total);
            rows.extend(chunk);
            if rows.len() > 10_000 {
                return Err("Zotero 分类数量超出当前版本的加载范围。".into());
            }
            if !more {
                break;
            }
        }
        let map: std::collections::HashMap<&str, &Collection> =
            rows.iter().map(|row| (row.key.as_str(), row)).collect();
        let mut folders: Vec<_> = rows
            .iter()
            .filter(|row| valid_key(&row.key))
            .map(|row| {
                let mut parts = vec![row.name.as_str()];
                let mut parent = row.parent_collection.as_str();
                while let Some(ancestor) = parent.and_then(|key| map.get(key)) {
                    parts.push(&ancestor.name);
                    if parts.len() >= 24 {
                        break;
                    }
                    parent = ancestor.parent_collection.as_str();
                }
                parts.reverse();
                Folder {
                    key: row.key.clone(),
                    title: parts.join(" / "),
                }
            })
            .collect();
        folders.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(folders)
    }

    pub fn items(self, folder: Option<&str>, query: &str, offset: usize) -> Result<Items> {
        let location = match folder {
            Some(key) if valid_key(key) => format!("collections/{key}/items/top"),
            Some(_) => return Err("无效的 Zotero 分类。".into()),
            None => "items/top".into(),
        };
        let query: String = query.trim().chars().take(160).collect();
        let query = utf8_percent_encode(&query, NON_ALPHANUMERIC);
        let (rows, response): (Vec<Item>, _) = self.rows(&format!(
            "users/0/{location}?limit={PAGE}&start={offset}&include=data&sort=title&direction=asc&q={query}&qmode=titleCreatorYear"))?;
        let more = rows.len() == PAGE
            && response
                .total
                .is_none_or(|total| offset + rows.len() < total);
        Ok(Items { rows, offset, more })
    }

    pub fn children(self, key: &str) -> Result<(Vec<Item>, Option<String>)> {
        if !valid_key(key) {
            return Err("无效的 Zotero 条目。".into());
        }
        let mut list = Vec::new();
        let mut server = None;
        loop {
            let (chunk, response): (Vec<Item>, _) = self.rows(&format!(
                "users/0/items/{key}/children?limit={PAGE}&start={}&include=data",
                list.len()
            ))?;
            if server.is_none() {
                server = response.server;
            }
            let more = chunk.len() == PAGE
                && response
                    .total
                    .is_none_or(|total| list.len() + chunk.len() < total);
            list.extend(chunk);
            if list.len() > 10_000 {
                return Err("此文献的附件或批注数量超出加载范围。".into());
            }
            if !more {
                return Ok((list, server));
            }
        }
    }

    #[cfg(windows)]
    pub fn item(self, key: &str) -> Result<Item> {
        if !valid_key(key) {
            return Err("无效的 Zotero 条目。".into());
        }
        let response = self.get(&format!("users/0/items/{key}?include=data"))?;
        if response.status != 200 {
            return Err(format!("Zotero 未能读取文献（HTTP {}）。", response.status).into());
        }
        let item: ItemEnvelope<Item> = serde_json::from_slice(&response.bytes)?;
        if item.data.key != key {
            return Err("Zotero 返回的文献与选择不一致。".into());
        }
        Ok(item.data)
    }

    pub fn import(
        self,
        root: &Path,
        attachment: &Item,
        item_key: &str,
        title: &str,
        author: &str,
    ) -> Result<Imported> {
        if !valid_key(&attachment.key) || !attachment.is_pdf() {
            return Err("请选择 Zotero 中的 PDF。".into());
        }
        let file = self.get(&format!("users/0/items/{}/file/view/url", attachment.key))?;
        if file.status != 200 {
            return Err("Zotero 找不到这份 PDF。请先在 Zotero 里打开该附件。".into());
        }
        let path = file_path(std::str::from_utf8(&file.bytes)?.trim())?;
        if BookFormat::from_path(&path) != Some(BookFormat::Pdf) || !path.is_file() {
            return Err("Zotero 的 PDF 文件尚未保存在这台电脑。".into());
        }
        let mut store = Store::open(root)?;
        let (title, author) = (short(title, 300), short(author, 300));
        let id = store.import_with_metadata(&path, None, Some((&title, &author)))?;
        store.db.execute(
            "INSERT INTO zotero_book_sources(book_id,item_key,attachment_key) VALUES(?1,?2,?3)
             ON CONFLICT(item_key,attachment_key) DO UPDATE SET book_id=excluded.book_id",
            rusqlite::params![id, item_key, attachment.key],
        )?;
        let mut result = Imported {
            id,
            annotations: 0,
            skipped: 0,
            annotation_error: None,
        };
        match self.children(&attachment.key) {
            Ok((rows, server)) => {
                if file.server.is_some() && server.is_some() && file.server != server {
                    result.annotation_error =
                        Some("Zotero 资料库在读取中切换了，请重新打开文献。".into());
                    return Ok(result);
                }
                let scope = format!("{}:{}", server.unwrap_or_default(), attachment.key);
                (result.annotations, result.skipped) =
                    store.save_zotero_annotations(&result.id, &scope, rows)?;
            }
            Err(error) => result.annotation_error = Some(error.to_string()),
        }
        Ok(result)
    }
}

fn valid_key(key: &str) -> bool {
    key.len() == 8
        && key
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn file_path(value: &str) -> Result<PathBuf> {
    let local = value
        .strip_prefix("file://localhost")
        .or_else(|| value.strip_prefix("file://"))
        .filter(|path| path.starts_with('/'))
        .ok_or("只能读取 Zotero 提供的本机文件。")?;
    let decoded = percent_decode_str(local).decode_utf8()?;
    #[cfg(windows)]
    {
        // Local Zotero attachments use file:///C:/..., never UNC paths.
        let drive_path = decoded.trim_start_matches('/');
        let prefix = drive_path.as_bytes();
        if decoded.starts_with("//") || prefix.len() < 3
            || !prefix[0].is_ascii_alphabetic() || prefix[1] != b':' || prefix[2] != b'/'
        {
            return Err("只能读取 Zotero 提供的本机文件。".into());
        }
        return Ok(PathBuf::from(drive_path));
    }
    #[cfg(not(windows))]
    Ok(PathBuf::from(decoded.as_ref()))
}

fn short(value: &str, length: usize) -> String {
    value.trim().chars().take(length).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    page_index: usize,
    #[serde(default)]
    rects: Vec<[f64; 4]>,
}

impl Item {
    fn anchor(&self) -> Option<Anchor> {
        let raw = self.annotation_position.as_ref()?;
        let pos: Position = if let Some(json) = raw.as_str() {
            serde_json::from_str(json).ok()?
        } else {
            serde_json::from_value(raw.clone()).ok()?
        };
        let rects: Vec<_> = pos
            .rects
            .into_iter()
            .take(180)
            .map(|[x1, y1, x2, y2]| {
                PageRect::new(x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs())
            })
            .filter(|rect| rect.valid())
            .collect();
        let quote = short(&self.annotation_text, 16_000);
        let quote = if quote.is_empty() {
            if self.annotation_type == "note" {
                "Zotero 批注".into()
            } else {
                "Zotero 划线".into()
            }
        } else {
            quote
        };
        if quote.is_empty() || rects.is_empty() || pos.page_index > 250_000 {
            return None;
        }
        Some(Anchor {
            page: pos.page_index,
            start: 0,
            len: quote.encode_utf16().count(),
            quote,
            rects,
        })
    }
}

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE zotero_annotations (
           mark_id INTEGER PRIMARY KEY REFERENCES marks(id),
           book_id TEXT NOT NULL REFERENCES books(id),
           source TEXT NOT NULL, source_key TEXT NOT NULL,
           kind TEXT NOT NULL, comment TEXT NOT NULL, color TEXT NOT NULL,
           UNIQUE(book_id,source,source_key)
         );
         PRAGMA user_version=11;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_book_sources(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE zotero_book_sources (
             book_id TEXT NOT NULL REFERENCES books(id),
             item_key TEXT NOT NULL,
             attachment_key TEXT NOT NULL,
             PRIMARY KEY(item_key,attachment_key)
         ) WITHOUT ROWID;
         CREATE INDEX zotero_book_sources_book ON zotero_book_sources(book_id);
         PRAGMA user_version=23;
         COMMIT;",
    )?;
    Ok(())
}

impl Store {
    pub fn finished_zotero_items(&self) -> Result<std::collections::HashSet<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT item_key FROM zotero_book_sources z JOIN books b ON b.id=z.book_id WHERE finished=1
             UNION SELECT attachment_key FROM zotero_book_sources z JOIN books b ON b.id=z.book_id WHERE finished=1",
        )?;
        let rows = query.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub struct Reading {
    pub id: i64,
    pub page: usize,
    pub comment: String,
}

impl Store {
    fn save_zotero_annotations(
        &mut self,
        book: &str,
        source: &str,
        rows: Vec<Item>,
    ) -> Result<(usize, usize)> {
        let tx = self.db.transaction()?;
        let (mut saved, mut skipped) = (0, 0);
        for item in rows
            .into_iter()
            .filter(|item| item.item_type == "annotation")
        {
            let kind = match item.annotation_type.as_str() {
                "highlight" | "underline" => MarkKind::Highlight,
                "note" => MarkKind::Excerpt,
                _ => {
                    skipped += 1;
                    continue;
                }
            };
            let Some(anchor) = item.anchor().filter(|_| valid_key(&item.key)) else {
                skipped += 1;
                continue;
            };
            let known: Option<i64> = tx.query_row(
                "SELECT mark_id FROM zotero_annotations WHERE book_id=?1 AND source=?2 AND source_key=?3",
                params![book,source,item.key], |row| row.get(0),
            ).optional()?;
            let comment = short(&item.annotation_comment, 32_000);
            if let Some(id) = known {
                tx.execute(
                    "UPDATE marks SET kind=?2,page=?3,length=?4,quote=?5,rectangles=?6 WHERE id=?1",
                    params![
                        id,
                        kind as i64,
                        anchor.page,
                        anchor.len,
                        anchor.quote,
                        serde_json::to_string(&anchor.rects)?
                    ],
                )?;
                tx.execute(
                    "UPDATE zotero_annotations SET kind=?2,comment=?3,color=?4 WHERE mark_id=?1",
                    params![id, item.annotation_type, comment, item.annotation_color],
                )?;
            } else {
                let mark = Store::insert_mark(&tx, book, kind, anchor)?;
                tx.execute(
                    "INSERT INTO zotero_annotations(mark_id,book_id,source,source_key,kind,comment,color)
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![mark.id,book,source,item.key,item.annotation_type,comment,item.annotation_color])?;
            }
            saved += 1;
        }
        tx.commit()?;
        Ok((saved, skipped))
    }

    pub fn zotero_annotations(&self, book: &str) -> Result<Vec<Reading>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,m.page,z.comment FROM zotero_annotations z JOIN marks m ON m.id=z.mark_id
             WHERE z.book_id=?1 AND m.plugin_archived_at IS NULL ORDER BY m.page,m.id",
        )?;
        let rows = query.query_map([book], read_annotation)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn zotero_annotation(&self, id: i64) -> Result<Option<Reading>> {
        Ok(self.db.query_row(
            "SELECT m.id,m.page,z.comment FROM zotero_annotations z JOIN marks m ON m.id=z.mark_id
             WHERE z.mark_id=?1", [id], read_annotation
        ).optional()?)
    }
}

fn read_annotation(row: &rusqlite::Row<'_>) -> rusqlite::Result<Reading> {
    Ok(Reading {
        id: row.get(0)?,
        page: row.get(1)?,
        comment: row.get(2)?,
    })
}
