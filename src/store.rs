use crate::ocr::{CACHE_REVISION, OcrPage, PageRect};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(crate) const APP_ID: i64 = 0x574A5231;
pub(crate) const DATABASE: &str = "wenjian-local.sqlite3";
pub(crate) const SCHEMA_VERSION: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookFormat {
    Pdf,
    Epub,
}

impl BookFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pdf" => Some(Self::Pdf),
            "epub" => Some(Self::Epub),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        Self::parse(&path.extension()?.to_str()?.to_ascii_lowercase())
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Epub => "epub",
        }
    }
}

#[derive(Clone)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub author: String,
    pub folder: Option<i64>,
    pub finished: bool,
    pub page: usize,
    pub offset: usize,
    pub format: BookFormat,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    pub page: usize,
    pub start: usize,
    pub len: usize,
    pub quote: String,
    pub rects: Vec<PageRect>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Highlight = 0,
    Excerpt = 1,
}

#[derive(Clone)]
pub struct Mark {
    pub id: i64,
    pub book_id: String,
    pub anchor: Anchor,
    pub color: usize,
}

pub struct Board {
    pub body: String,
    pub is_draft: bool,
}

pub struct Store {
    pub(crate) db: Connection,
    root: PathBuf,
    #[cfg(target_os = "macos")]
    page_cache: std::cell::OnceCell<Connection>,
}

pub(crate) fn clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl Store {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub fn open(root: &Path) -> Result<Self> {
        crate::portable_fs::private_dir(root, true)?;
        // Use our own database name and refuse unrelated or future schemas.
        let database = root.join(DATABASE);
        let db = Connection::open(&database)?;
        db.busy_timeout(Duration::from_secs(2))?;
        let app_id: i64 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
        let schema: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if app_id == 0 && schema == 0 {
            let tables: i64 = db.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )?;
            if tables != 0 {
                return Err("资料目录已有其他数据库，请选择独立目录。".into());
            }
            db.execute_batch(&format!(
                "BEGIN IMMEDIATE;
                 PRAGMA application_id={APP_ID};
                 CREATE TABLE books (
                     id TEXT PRIMARY KEY, title TEXT NOT NULL, page INTEGER NOT NULL DEFAULT 0,
                     imported_at INTEGER NOT NULL
                 );
                 CREATE INDEX books_title ON books(title, id);
                 CREATE TABLE boards (
                     book_id TEXT PRIMARY KEY REFERENCES books(id),
                     body TEXT NOT NULL, saved_at INTEGER NOT NULL
                 );
                 CREATE TABLE drafts (
                     book_id TEXT PRIMARY KEY REFERENCES books(id),
                     body TEXT NOT NULL, updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE board_versions (
                     id INTEGER PRIMARY KEY, book_id TEXT NOT NULL REFERENCES books(id),
                     body TEXT NOT NULL, saved_at INTEGER NOT NULL
                 );
                 CREATE INDEX history_by_book ON board_versions(book_id, id);
                 CREATE TABLE marks (
                     id INTEGER PRIMARY KEY, book_id TEXT NOT NULL REFERENCES books(id),
                     kind INTEGER NOT NULL CHECK (kind IN (0, 1)),
                     page INTEGER NOT NULL CHECK (page >= 0),
                     start INTEGER NOT NULL CHECK (start >= 0),
                     length INTEGER NOT NULL CHECK (length > 0),
                     quote TEXT NOT NULL, created_at INTEGER NOT NULL
                 );
                 CREATE INDEX marks_by_page ON marks(book_id, page, id);
                 CREATE INDEX excerpts_by_book ON marks(book_id, kind, id);
                 PRAGMA user_version=1;
                 COMMIT;"
            ))?;
        } else if app_id != APP_ID || !(1..=SCHEMA_VERSION).contains(&schema) {
            return Err("资料格式与此版本不兼容。".into());
        }
        if schema < 2 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE marks ADD COLUMN rectangles TEXT;
                 CREATE TABLE ocr_pages (
                     book_id TEXT NOT NULL REFERENCES books(id),
                     page INTEGER NOT NULL CHECK (page >= 0),
                     revision INTEGER NOT NULL, content TEXT NOT NULL,
                     PRIMARY KEY (book_id,page)
                 ) WITHOUT ROWID;
                 PRAGMA user_version=2;
                 COMMIT;",
            )?;
        }
        if schema < 3 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE books ADD COLUMN format TEXT NOT NULL DEFAULT 'pdf' CHECK (format IN ('pdf', 'epub'));
                 ALTER TABLE books ADD COLUMN reading_offset INTEGER NOT NULL DEFAULT 0 CHECK (reading_offset >= 0);
                 PRAGMA user_version=3;
                 COMMIT;"
            )?;
        }
        if schema < 4 {
            crate::questions::migrate(&db)?;
        }
        if schema < 5 {
            crate::cards::migrate(&db)?;
        }
        if schema < 6 {
            crate::cross::migrate(&db)?;
        }
        if schema < 7 {
            crate::reading_notes::migrate(&db)?;
        }
        if schema < 8 {
            crate::articles::migrate(&db)?;
        }
        if schema < 9 {
            crate::bookshelf::migrate(&db)?;
        }
        if schema < 10 {
            crate::reading_notes::migrate_drafts(&db)?;
        }
        if schema < 11 {
            crate::zotero::migrate(&db)?;
        }
        if schema < 12 {
            crate::pdf_chapters::migrate(&db)?;
        }
        if schema < 13 {
            crate::connections::migrate(&db)?;
        }
        if schema < 14 {
            crate::questions::migrate_pages(&db)?;
        }
        if schema < 15 {
            crate::reading_boards::migrate(&db)?;
        }
        if schema < 16 {
            crate::question_thoughts::migrate(&db)?;
        }
        if schema < 17 {
            crate::mark_colors::migrate(&db)?;
        }
        if schema < 18 {
            crate::reading_boards::migrate_titles(&db)?;
        }
        if schema < 19 {
            crate::first_run::migrate(&db)?;
        }
        if schema < 20 {
            crate::reading_note_metadata::migrate(&db)?;
        }
        if schema < 21 {
            crate::question_organization::migrate(&db)?;
        }
        if schema < 22 {
            crate::question_collections::migrate(&db)?;
        }
        if schema < 23 {
            crate::zotero::migrate_book_sources(&db)?;
        }
        if schema < 24 {
            crate::connections::migrate_instances(&db)?;
        }
        if schema < 25 {
            crate::reading_notes::migrate_versions(&db)?;
        }
        if schema < 26 {
            crate::reading_notes::migrate_sources(&db)?;
        }
        if schema < 27 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE mark_segments (
                     mark_id INTEGER PRIMARY KEY REFERENCES marks(id) ON DELETE CASCADE,
                     root_id INTEGER NOT NULL REFERENCES marks(id) ON DELETE CASCADE,
                     CHECK(mark_id<>root_id)
                 );
                 CREATE INDEX mark_segments_by_root ON mark_segments(root_id,mark_id);
                 PRAGMA user_version=27;
                 COMMIT;",
            )?;
        }
        if schema < 28 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE epub_chapter_titles (
                     book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
                     section INTEGER NOT NULL,
                     title TEXT NOT NULL,
                     PRIMARY KEY(book_id,section)
                 ) WITHOUT ROWID;
                 PRAGMA user_version=28;
                 COMMIT;",
            )?;
        }
        if schema < 29 {
            crate::articles::migrate_versions(&db)?;
        }
        if schema < 30 {
            crate::plugin_archive::migrate(&db)?;
        }
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
        )?;
        Ok(Self {
            db,
            root: root.to_owned(),
            #[cfg(target_os = "macos")]
            page_cache: Default::default(),
        })
    }

    pub fn remember_epub_chapters(
        &self,
        book: &str,
        publication: &crate::epub::Publication,
    ) -> Result<()> {
        if self
            .db
            .prepare_cached("SELECT 1 FROM epub_chapter_titles WHERE book_id=?1")
            .and_then(|mut q| q.exists([book]))?
        {
            return Ok(());
        }
        let tx = self.db.unchecked_transaction()?;
        {
            let mut insert =
                tx.prepare_cached("INSERT OR IGNORE INTO epub_chapter_titles VALUES(?1,?2,?3)")?;
            for (index, chapter) in publication.chapters.iter().enumerate() {
                insert.execute(params![book, index, chapter.title])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn open_existing_read_only(root: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            root.join(DATABASE),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        Ok(Self {
            db,
            root: root.to_owned(),
            #[cfg(target_os = "macos")]
            page_cache: Default::default(),
        })
    }

    pub fn books(&self) -> Result<Vec<Book>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,title,page,reading_offset,format,author,
                 CASE WHEN EXISTS(SELECT 1 FROM book_folders f WHERE f.id=books.folder_id AND f.plugin_archived_at IS NOT NULL)
                      THEN NULL ELSE folder_id END,finished
             FROM books WHERE plugin_archived_at IS NULL ORDER BY title,id",
        )?;
        let rows = query.query_map([], |row| {
            let format = BookFormat::parse(&row.get::<_, String>(4)?)
                .ok_or(rusqlite::Error::InvalidQuery)?;
            Ok(Book {
                id: row.get(0)?,
                title: row.get(1)?,
                author: row.get(5)?,
                folder: row.get(6)?,
                finished: row.get(7)?,
                page: row.get(2)?,
                offset: row.get(3)?,
                format,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pdf_path(&self, id: &str) -> Result<PathBuf> {
        self.book_path(id, BookFormat::Pdf)
    }

    pub fn book_path(&self, id: &str, format: BookFormat) -> Result<PathBuf> {
        if !is_book_id(id) {
            return Err("书籍编号无效。".into());
        }
        Ok(self
            .root
            .join("library")
            .join(format!("{id}.{}", format.extension())))
    }

    pub fn import_book(&self, path: &Path) -> Result<String> {
        self.import_book_in(path, None)
    }

    pub fn import_book_in(&self, path: &Path, folder: Option<i64>) -> Result<String> {
        self.import_with_metadata(path, folder, None)
    }

    pub(crate) fn import_with_metadata(
        &self,
        path: &Path,
        folder: Option<i64>,
        metadata: Option<(&str, &str)>,
    ) -> Result<String> {
        let format = BookFormat::from_path(path).ok_or("请选择 PDF 或 EPUB 文件。")?;
        let mut original = File::open(path)?;
        let before = original.metadata()?;
        if !before.is_file() {
            return Err("请选择普通书籍文件。".into());
        }
        let mut prefix = [0; 1024];
        let len = original.read(&mut prefix)?;
        if format == BookFormat::Pdf && !prefix[..len].windows(5).any(|part| part == b"%PDF-") {
            return Err("这个文件没有可识别的 PDF 文件头。".into());
        }
        let dir = self.root.join("library");
        fs::create_dir_all(&dir)?;
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let temporary = dir.join(format!(
            ".import-{}-{}-{}",
            std::process::id(),
            clock_ms(),
            SERIAL.fetch_add(1, Ordering::Relaxed),
        ));
        let mut staged = crate::portable_fs::private_file(&temporary)?;
        let result = (|| -> Result<String> {
            let mut hash = Sha256::new();
            let mut size = len as u64;
            staged.write_all(&prefix[..len])?;
            hash.update(&prefix[..len]);
            let mut buffer = vec![0; 128 * 1024];
            loop {
                let read = original.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                staged.write_all(&buffer[..read])?;
                hash.update(&buffer[..read]);
                size += read as u64;
            }
            let after = original.metadata()?;
            if size != before.len()
                || before.len() != after.len()
                || before.modified()? != after.modified()?
            {
                return Err("书籍在复制过程中发生变化，请重新导入。".into());
            }
            staged.sync_all()?;
            let id = format!("{:x}", hash.finalize());
            let (epub_title, author) = if format == BookFormat::Epub {
                let publication = crate::epub::Publication::open(&temporary)?;
                (publication.title, publication.author.unwrap_or_default())
            } else {
                (None, String::new())
            };
            let destination = self.book_path(&id, format)?;
            // Android can deny hard links even inside the application's private
            // directory. Both files are on the same volume. Keep the no-replace
            // guarantee, including when another import won the race.
            #[cfg(target_os = "android")]
            let installed = crate::portable_fs::publish_new(&temporary, &destination);
            #[cfg(not(target_os = "android"))]
            let installed = fs::hard_link(&temporary, &destination);
            if let Err(error) = installed {
                if error.kind() != io::ErrorKind::AlreadyExists {
                    #[cfg(target_os = "android")]
                    return Err(format!("无法写入应用书库，请检查设备存储空间。{error}").into());
                    #[cfg(not(target_os = "android"))]
                    return Err(error.into());
                }
                let info = destination.symlink_metadata()?;
                if !info.is_file() || info.len() != size || digest_file(&destination)? != id {
                    return Err("同名书籍文件未通过校验，请保留文件并检查资料目录。".into());
                }
            }
            crate::portable_fs::sync_dir(&dir)?;
            let title = metadata
                .map(|(title, _)| title)
                .filter(|title| !title.trim().is_empty())
                .or(epub_title.as_deref())
                .or_else(|| path.file_stem().and_then(|part| part.to_str()))
                .unwrap_or("未命名书籍");
            let author = metadata.map_or(author.as_str(), |(_, author)| author);
            self.db.execute(
                "INSERT INTO books(id,title,imported_at,format,author,folder_id)
                 VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO NOTHING",
                params![id, title, clock_ms(), format.extension(), author, folder],
            )?;
            Ok(id)
        })();
        drop(staged);
        let _ = fs::remove_file(&temporary);
        result
    }

    pub fn position(&self, book: &str, page: usize, offset: usize) -> Result<()> {
        self.db.execute(
            "UPDATE books SET page=?2,reading_offset=?3 WHERE id=?1 AND (page!=?2 OR reading_offset!=?3)",
            params![book, page, offset],
        )?;
        Ok(())
    }

    pub fn reading_position(&self, book: &str) -> Result<(usize, usize)> {
        Ok(self.db.query_row(
            "SELECT page,reading_offset FROM books WHERE id=?1",
            [book],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    pub fn board(&self, book: &str) -> Result<Board> {
        if let Some(id) = crate::reading_boards::active(&self.db, book)? {
            return Ok(crate::reading_boards::read(&self.db, id)?.2);
        }
        self.default_board(book)
    }

    pub fn default_board(&self, book: &str) -> Result<Board> {
        let read = |table: &str| -> rusqlite::Result<Option<String>> {
            self.db
                .query_row(
                    &format!("SELECT body FROM {table} WHERE book_id=?1"),
                    [book],
                    |row| row.get(0),
                )
                .optional()
        };
        if let Some(body) = read("drafts")? {
            return Ok(Board {
                body,
                is_draft: true,
            });
        }
        Ok(Board {
            body: read("boards")?.unwrap_or_default(),
            is_draft: false,
        })
    }

    pub fn draft(&self, book: &str, body: &str) -> Result<()> {
        Self::write_draft(&self.db, book, body)
    }

    pub(crate) fn write_draft(db: &Connection, book: &str, body: &str) -> Result<()> {
        if let Some(id) = crate::reading_boards::active(db, book)? {
            return Ok(crate::reading_boards::save_draft(db, id, body)?);
        }
        db.execute(
            "INSERT INTO drafts(book_id,body,updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(book_id) DO UPDATE SET body=excluded.body,updated_at=excluded.updated_at
             WHERE drafts.body IS NOT excluded.body",
            params![book, body, clock_ms()],
        )?;
        Ok(())
    }

    #[cfg(any(test, not(target_os = "macos")))]
    pub fn save_board(&mut self, book: &str, body: &str) -> Result<()> {
        self.commit_board(book, None, body)
    }
    pub fn commit_board(&mut self, book: &str, title: Option<&str>, body: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        if let Some(title) = title {
            if !tx
                .prepare_cached("SELECT 1 FROM books WHERE id=?1 AND plugin_archived_at IS NULL")?
                .exists([book])?
            {
                return Err("本书已归档或不存在。".into());
            }
            Self::write_board_title(&tx, book, title)?;
        }
        if let Some(id) = crate::reading_boards::active(&tx, book)? {
            crate::reading_boards::commit(&tx, id, body)?;
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "INSERT INTO board_versions(book_id,body,saved_at)
             SELECT book_id,body,saved_at FROM boards WHERE book_id=?1 AND body IS NOT ?2",
            params![book, body],
        )?;
        tx.execute(
            "INSERT INTO boards(book_id,body,saved_at) VALUES (?1,?2,?3)
             ON CONFLICT(book_id) DO UPDATE SET body=excluded.body,saved_at=excluded.saved_at
             WHERE boards.body IS NOT excluded.body",
            params![book, body, clock_ms()],
        )?;
        tx.execute("DELETE FROM drafts WHERE book_id=?1", [book])?;
        tx.commit()?;
        Ok(())
    }

    pub fn add_mark(&self, book: &str, kind: MarkKind, anchor: Anchor) -> Result<Mark> {
        let color = crate::mark_colors::preference(&self.db, false)?;
        Self::insert_mark_with_color(&self.db, book, kind, anchor, color)
    }

    pub fn add_highlight_segments(
        &mut self,
        book: &str,
        anchor: Anchor,
        extra: Vec<Anchor>,
    ) -> Result<Vec<Mark>> {
        let tx = self.db.transaction()?;
        let color = crate::mark_colors::preference(&tx, false)?;
        let first = Self::insert_mark_with_color(&tx, book, MarkKind::Highlight, anchor, color)?;
        let mut result = vec![first.clone()];
        for part in extra {
            let mark = Self::insert_mark_with_color(&tx, book, MarkKind::Highlight, part, color)?;
            tx.execute(
                "INSERT INTO mark_segments VALUES(?1,?2)",
                params![mark.id, first.id],
            )?;
            result.push(mark);
        }
        tx.commit()?;
        Ok(result)
    }

    pub fn same_passage(&self, id: i64) -> Result<Option<Vec<Mark>>> {
        let root = self
            .db
            .query_row(
                "SELECT root_id FROM mark_segments WHERE mark_id=?1",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(id);
        let mut statement = self.db.prepare_cached(
            "SELECT mark_id FROM mark_segments WHERE root_id=?1 ORDER BY mark_id",
        )?;
        let ids = statement
            .query_map([root], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ids.is_empty() {
            return Ok(None);
        }
        let mut parts = Vec::with_capacity(ids.len() + 1);
        for part in std::iter::once(root).chain(ids) {
            if let Some(mark) = self.reading_mark(part)? {
                parts.push(mark);
            }
        }
        Ok(Some(parts))
    }

    pub fn add_excerpt(
        &mut self,
        board: &str,
        source: &str,
        anchor: Anchor,
        extra: Vec<Anchor>,
        draft: impl FnOnce(i64) -> Result<String>,
    ) -> Result<Mark> {
        let tx = self.db.transaction()?;
        let mark = Self::insert_mark(&tx, source, MarkKind::Excerpt, anchor)?;
        for part in extra {
            let segment = Self::insert_mark(&tx, source, MarkKind::Excerpt, part)?;
            tx.execute(
                "INSERT INTO mark_segments VALUES(?1,?2)",
                params![segment.id, mark.id],
            )?;
        }
        Self::write_draft(&tx, board, &draft(mark.id)?)?;
        tx.commit()?;
        Ok(mark)
    }

    pub(crate) fn insert_mark(
        db: &Connection,
        book: &str,
        kind: MarkKind,
        anchor: Anchor,
    ) -> Result<Mark> {
        Self::insert_mark_with_color(db, book, kind, anchor, 0)
    }

    pub(crate) fn insert_mark_with_color(
        db: &Connection,
        book: &str,
        kind: MarkKind,
        anchor: Anchor,
        color: usize,
    ) -> Result<Mark> {
        if anchor.len == 0
            || anchor.quote.trim().is_empty()
            || anchor.start.checked_add(anchor.len).is_none()
            || anchor.rects.len() > 180
            || anchor.rects.iter().any(|rect| !rect.valid())
        {
            return Err("没有可保存的原文选区。".into());
        }
        let rectangles = (!anchor.rects.is_empty())
            .then(|| serde_json::to_string(&anchor.rects))
            .transpose()?;
        let id = db.query_row(
            "INSERT INTO marks(book_id,kind,page,start,length,quote,created_at,rectangles,color) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             RETURNING id",
            params![book, kind as i64, anchor.page, anchor.start, anchor.len, anchor.quote, clock_ms(), rectangles,color],
            |row| row.get(0),
        )?;
        Ok(Mark {
            id,
            book_id: book.to_owned(),
            anchor,
            color,
        })
    }

    pub fn marks(&self, book: &str, page: usize) -> Result<Vec<Mark>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,page,start,length,quote,rectangles,book_id,color FROM marks WHERE book_id=?1 AND page=?2 AND kind=0 AND plugin_archived_at IS NULL ORDER BY id"
        )?;
        let rows = query.query_map(params![book, page], Self::mark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn page_highlights(&self, book: &str, page: usize) -> Result<Vec<Mark>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,page,start,length,quote,rectangles,book_id,color FROM marks m
             WHERE book_id=?1 AND page=?2 AND plugin_archived_at IS NULL AND (kind=0 OR EXISTS(
                 SELECT 1 FROM process_note_at_mark p WHERE p.mark_id=m.id
             )) ORDER BY id",
        )?;
        let rows = query.query_map(params![book, page], Self::mark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Fetch complete bodies for the open column in one query per visible page.
    /// Both ends of an EPUB screen interval are inclusive. Include a passage
    /// crossing a page boundary on either page, but only once per spread.
    #[cfg(target_os = "macos")]
    pub fn column_notes(&self, book: &str, page: usize, bounds: Option<(usize,usize)>) -> Result<Vec<(Mark, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,m.page,m.start,m.length,m.quote,m.rectangles,m.book_id,m.color,COALESCE(p.body,z.comment)
             FROM marks m LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
             LEFT JOIN zotero_annotations z ON z.mark_id=m.id
             WHERE m.book_id=?1 AND m.page=?2 AND m.plugin_archived_at IS NULL
             AND (p.mark_id IS NOT NULL OR trim(z.comment)<>'')
             AND (?3 IS NULL OR (m.start<=?4 AND m.start+max(m.length,1)>?3))
             ORDER BY m.start,m.id",
        )?;
        let rows = query.query_map(params![book,page,bounds.map(|b| b.0),bounds.map(|b| b.1)], |row| {
            Ok((Self::mark_row(row)?, row.get(8)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn margin_notes(&self, book: &str, page: usize) -> Result<Vec<(Mark, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,m.page,m.start,m.length,m.quote,m.rectangles,m.book_id,m.color,
                 substr(COALESCE(p.body,z.comment),1,240)
             FROM marks m LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
             LEFT JOIN zotero_annotations z ON z.mark_id=m.id
             WHERE m.book_id=?1 AND m.page=?2 AND m.plugin_archived_at IS NULL AND (p.mark_id IS NOT NULL OR trim(z.comment)<>'')
             ORDER BY m.id",
        )?;
        let rows = query.query_map(params![book, page], |row| {
            Ok((Self::mark_row(row)?, row.get(8)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn excerpts(&self, book: &str) -> Result<Vec<Mark>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,page,start,length,quote,rectangles,book_id,color FROM marks m WHERE book_id=?1 AND kind=1 AND plugin_archived_at IS NULL
             AND NOT EXISTS(SELECT 1 FROM process_note_at_mark p WHERE p.mark_id=m.id)
             AND NOT EXISTS(SELECT 1 FROM zotero_annotations z WHERE z.mark_id=m.id) ORDER BY id",
        )?;
        let rows = query.query_map([book], Self::mark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn excerpt(&self, id: i64) -> Result<Option<Mark>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,page,start,length,quote,rectangles,book_id,color FROM marks WHERE id=?1 AND kind=1",
        )?;
        Ok(query.query_row([id], Self::mark_row).optional()?)
    }

    pub fn reading_mark(&self, id: i64) -> Result<Option<Mark>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,page,start,length,quote,rectangles,book_id,color FROM marks WHERE id=?1",
        )?;
        Ok(query.query_row([id], Self::mark_row).optional()?)
    }

    // Retain original OCR rows for older profiles and backups. New derived
    // pages never dirty the authoritative database or the cloud snapshot.
    #[cfg(target_os = "macos")]
    pub(crate) fn page_cache(&self, write: bool) -> Result<Option<&Connection>> {
        if let Some(cache) = self.page_cache.get() { return Ok(Some(cache)); }
        let file = self.root.canonicalize()?.join(".wenjian-ocr-v1.sqlite3");
        match file.symlink_metadata() {
            Ok(meta) if !meta.is_file() => return Err("识别缓存路径无效。".into()),
            Ok(_) => (),
            Err(e) if e.kind()==io::ErrorKind::NotFound => {
                if !write {return Ok(None)}
                if let Err(e) = crate::portable_fs::private_file(&file)
                    && e.kind()!=io::ErrorKind::AlreadyExists {
                    return Err(e.into());
                }
            }
            Err(e) => return Err(e.into()),
        }
        use rusqlite::OpenFlags as F;
        let read_only = self.db.is_readonly(rusqlite::MAIN_DB)?;
        let mode = if read_only {F::SQLITE_OPEN_READ_ONLY} else {F::SQLITE_OPEN_READ_WRITE};
        let cache=Connection::open_with_flags(file, mode | F::SQLITE_OPEN_NOFOLLOW)?;
        cache.busy_timeout(Duration::from_millis(80))?;
        if !read_only {
            cache.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
                CREATE TABLE IF NOT EXISTS ocr_pages(
                book_id TEXT NOT NULL, page INTEGER NOT NULL CHECK(page>=0),
                revision INTEGER NOT NULL, content TEXT NOT NULL,
                PRIMARY KEY(book_id,page)) WITHOUT ROWID;")?;
        }
        let _ = self.page_cache.set(cache);
        Ok(self.page_cache.get())
    }

    pub fn cached_ocr(&self, book: &str, page: usize) -> Result<Option<OcrPage>> {
        #[cfg(target_os = "macos")]
        if let Some(page) = self.corrected_page(book,page)? { return Ok(Some(page)); }
        #[cfg(target_os = "macos")]
        if let Ok(Some(db))=self.page_cache(false)
            && let Ok(Some(ocr))=Self::read_cached_ocr(db,book,page)
            && ocr.revision==CACHE_REVISION {
            return Ok(Some(ocr));
        }
        Self::read_cached_ocr(&self.db, book, page)
    }

    pub(crate) fn read_cached_ocr(
        db: &Connection,
        book: &str,
        page: usize,
    ) -> Result<Option<OcrPage>> {
        let value: Option<String> = db
            .query_row(
                "SELECT content FROM ocr_pages WHERE book_id=?1 AND page=?2 AND revision=?3",
                params![book, page, CACHE_REVISION],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub fn cache_ocr(&self, book: &str, page: usize, result: &OcrPage) -> Result<()> {
        self.write_ocr(book, page, result, true)
    }

    pub(crate) fn cache_scanned_page(
        &self,
        book: &str,
        page: usize,
        result: &OcrPage,
    ) -> Result<()> {
        self.write_ocr(book, page, result, false)
    }

    fn write_ocr(&self, book: &str, page: usize, result: &OcrPage, replace: bool) -> Result<()> {
        let content = serde_json::to_string(result)?;
        if content.len() > 4 * 1024 * 1024 {
            return Err("这一页识别结果超出存储范围。".into());
        }
        #[cfg(target_os = "macos")]
        let db = self.page_cache(true)?.ok_or("无法打开本机识别缓存。")?;
        #[cfg(not(target_os = "macos"))]
        let db = &self.db;
        db.execute(
            "INSERT INTO ocr_pages(book_id,page,revision,content) VALUES (?1,?2,?3,?4)
             ON CONFLICT(book_id,page) DO UPDATE SET revision=excluded.revision, content=excluded.content
             WHERE ?5 OR ocr_pages.revision!=excluded.revision",
            params![book, page, CACHE_REVISION, content, replace],
        )?;
        Ok(())
    }

    pub(crate) fn mark_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Mark> {
        let json = row.get::<_, Option<String>>(5)?;
        let rects = json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    5,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?
            .unwrap_or_default();
        Ok(Mark {
            id: row.get(0)?,
            book_id: row.get(6)?,
            color: row.get(7)?,
            anchor: Anchor {
                page: row.get(1)?,
                start: row.get(2)?,
                len: row.get(3)?,
                quote: row.get(4)?,
                rects,
            },
        })
    }
}

pub(crate) fn is_book_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn digest_file(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut input = File::open(path)?;
    io::copy(&mut input, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct TestRoot(PathBuf);
    impl TestRoot {
        fn new() -> Result<Self> {
            static ID: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "wenjian-local-storage-{}-{}-{}",
                std::process::id(),
                clock_ms(),
                ID.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }
    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> Anchor {
        Anchor {
            page: 23,
            start: 15,
            len: 7,
            quote: "问间的笔记。".into(),
            rects: Vec::new(),
        }
    }

    #[test]
    fn imported_book_draft_history_and_marks_survive_reopening() -> Result<()> {
        let root = TestRoot::new()?;
        let original = root.0.join("样书.pdf");
        let bytes = include_bytes!("../tests/fixtures/reading.pdf");
        fs::write(&original, bytes)?;
        let mut store = Store::open(&root.0)?;
        let id = store.import_book(&original)?;
        assert_eq!(store.import_book(&original)?, id);
        assert_eq!(fs::read(store.pdf_path(&id)?)?, bytes);
        assert_eq!(fs::read(&original)?, bytes);
        assert_eq!(store.books()?.len(), 1);
        store.save_board(&id, "原笔记")?;
        store.save_board(&id, "更新后的笔记")?;
        assert!(
            store
                .add_excerpt(&id, &id, sample(), Vec::new(), |_| Err(
                    "拒绝修改范围".into()
                ))
                .is_err()
        );
        assert!(store.excerpts(&id)?.is_empty());
        assert!(!store.board(&id)?.is_draft);
        let excerpt = store.add_excerpt(&id, &id, sample(), Vec::new(), |mark| {
            Ok(format!("草稿〔摘录{mark}〕"))
        })?;
        store.add_mark(&id, MarkKind::Highlight, sample())?;
        store.position(&id, 23, 0)?;
        drop(store);
        let store = Store::open(&root.0)?;
        assert_eq!(store.books()?[0].page, 23);
        assert_eq!(
            store.board(&id)?.body,
            format!("草稿〔摘录{}〕", excerpt.id)
        );
        assert_eq!(store.excerpts(&id)?[0].anchor, sample());
        assert_eq!(store.marks(&id, 23)?.len(), 1);
        let old: String = store.db.query_row(
            "SELECT body FROM board_versions WHERE book_id=?1",
            [&id],
            |row| row.get(0),
        )?;
        assert_eq!(old, "原笔记");
        Ok(())
    }

    #[test]
    fn upgrading_a_reading_library_preserves_existing_records() -> Result<()> {
        let root = TestRoot::new()?;
        let sample_file = root.0.join("legacy.pdf");
        fs::write(
            &sample_file,
            include_bytes!("../tests/fixtures/reading.pdf"),
        )?;
        let mut store = Store::open(&root.0)?;
        let book = store.import_book(&sample_file)?;
        store.save_board(&book, "旧版本保存的内容")?;
        store.draft(&book, "旧版本草稿")?;
        store.add_mark(&book, MarkKind::Highlight, sample())?;
        store.position(&book, 3, 0)?;
        store.db.execute_batch(
            "ALTER TABLE marks DROP COLUMN plugin_archived_at;
             ALTER TABLE books DROP COLUMN plugin_archived_at;
             DROP TABLE article_versions;
             DROP TABLE epub_chapter_titles;
             DROP TABLE mark_segments;
             DROP VIEW process_note_at_mark;
             DROP TABLE process_note_sources;
             DROP TABLE process_note_versions;
             DROP TABLE board_connection_context;
             DROP TABLE board_connection_questions;
             DROP TABLE board_connection_draft;
             DROP TABLE board_connection_versions;
             DROP TABLE board_connections;
             DROP TABLE pdf_chapters;
             DROP TABLE zotero_annotations;
             DROP TABLE process_note_draft;
             ALTER TABLE books DROP COLUMN reading_note_title;
             ALTER TABLE books DROP COLUMN folder_id;
             ALTER TABLE books DROP COLUMN finished;
             ALTER TABLE books DROP COLUMN author;
             DROP TABLE active_reading_boards;
             DROP TABLE reading_board_history;
             DROP TABLE reading_boards;
             DROP TABLE question_page_selection;
             DROP TABLE book_folders;
             DROP TABLE articles;
             DROP TABLE question_reading_links;
             DROP TABLE process_notes;
             DROP TABLE cross_source_versions;
             DROP TABLE cross_sources;
             DROP TABLE cross_questions;
             DROP TABLE question_card_links;
             DROP TABLE card_history;
             DROP TABLE card_drafts;
             DROP TABLE cards;
             DROP TABLE zotero_book_sources;
             DROP TABLE question_collection_positions;
             DROP TABLE question_collection_sources;
             DROP TABLE question_collections;
             DROP TABLE question_manual_links;
             DROP TABLE archived_questions;
             DROP TABLE reading_note_questions;
             DROP TABLE reading_note_topics;
             DROP TABLE local_interface_flags;
             DROP TABLE mark_color_preferences;
             ALTER TABLE marks DROP COLUMN color;
             DROP TABLE question_excerpts;
             DROP TABLE question_thought_replies;
             DROP TABLE question_thought_drafts;
             DROP TABLE question_thoughts;
             DROP TABLE question_drafts;
             DROP TABLE question_versions;
             DROP TABLE questions;
             PRAGMA user_version=3;",
        )?;
        drop(store);
        let mut store = Store::open(&root.0)?;
        assert_eq!(store.reading_position(&book)?, (3, 0));
        assert_eq!(store.board(&book)?.body, "旧版本草稿");
        assert_eq!(store.marks(&book, 23)?[0].anchor, sample());
        let migrated = store.books()?.pop().ok_or("missing migrated book")?;
        assert_eq!(migrated.title, "legacy");
        assert!(migrated.author.is_empty() && migrated.folder.is_none() && !migrated.finished);
        let question = store.create_question(None, "核心问题")?;
        assert_eq!(store.question_history(question)?.len(), 1);
        let second = store.create_question(None, "第二张问题页")?;
        assert_ne!(question, second);
        assert_eq!(store.question_root(second)?, second);
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
            SCHEMA_VERSION
        );
        Ok(())
    }

    #[test]
    fn card_filters_and_keyset_use_the_id_when_timestamps_match() -> Result<()> {
        use crate::cards::{Content, Filter, Kind, PAGE_SIZE};
        let root = TestRoot::new()?;
        let store = Store::open(&root.0)?;
        for index in 0..PAGE_SIZE + 7 {
            store.create_card(&Content {
                kind: Kind::Question,
                thought: format!("札记 {index}"),
                tags: vec!["阅读".into()],
                ..Content::default()
            })?;
        }
        store.db.execute("UPDATE cards SET updated_at=100", [])?;
        let filter = Filter {
            kind: Some(Kind::Question),
            tag: Some("阅读".into()),
            text: "札记".into(),
            linked: None,
        };
        let first = store.card_list(&filter, None)?;
        assert_eq!(first.len(), PAGE_SIZE + 1);
        let last = &first[PAGE_SIZE - 1];
        let rest = store.card_list(&filter, Some((last.updated_at, last.id)))?;
        assert_eq!(rest.len(), 7);
        assert_eq!(rest[0].id, first[PAGE_SIZE].id);
        assert!(rest.iter().all(|card| card.id < last.id));
        Ok(())
    }

    #[test]
    fn highlight_insert_uses_only_the_target_record_even_in_a_large_library() -> Result<()> {
        let root = TestRoot::new()?;
        let store = Store::open(&root.0)?;
        store.db.execute_batch(
            "INSERT INTO books(id,title,imported_at) VALUES ('test','测量用书',0);",
        )?;
        fn measure(store: &Store) -> Result<f64> {
            // Drop end-to-end preparation from the measurement. It includes
            // SQLite's synchronous commit on the local drive.
            let mut times = Vec::new();
            for _ in 0..100 {
                let before = Instant::now();
                store.add_mark("test", MarkKind::Highlight, sample())?;
                times.push(before.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            Ok(times[94])
        }
        let small = measure(&store)?;
        store.db.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20000)
             INSERT INTO marks(book_id,kind,page,start,length,quote,created_at)
             SELECT 'test',0,i+100,0,1,'无关记录',0 FROM n;",
        )?;
        let large = measure(&store)?;
        assert_eq!(store.marks("test", 23)?.len(), 200);
        eprintln!(
            "100 durable writes each: p95 small library {small:.2} ms; with 20,000 unrelated marks {large:.2} ms"
        );
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn following_notes_only_include_visible_utf16_ranges() -> Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut store = Store::open(&root)?;
    let id = store.import_book(Path::new("tests/fixtures/reading.epub"))?;
    let text = "长批注".repeat(120);
    for (start,len,body) in [(0,10,"before"),(9,2,"overlap"),(19,1,text.as_str()),(20,1,"after")] {
        store.create_process_note(&id, Anchor{page:0,start,len,quote:"引用".into(),rects:vec![]},body)?;
    }
    let notes = store.column_notes(&id,0,Some((10,19)))?;
    assert_eq!(notes.len(),2);
    assert_eq!(notes[0].1,"overlap");
    assert_eq!(notes[1].1,text);
    assert_eq!(store.column_notes(&id,0,None)?.len(),4);
    drop(store);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(all(test, target_os="macos"))]
#[test]
fn separate_ocr_cache_does_not_change_snapshot_or_hide_legacy_data() -> Result<()> {
    let root=std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let store=Store::open(&root)?;
    let id=store.import_book(Path::new("tests/fixtures/reading.pdf"))?;
    let page=OcrPage{revision:CACHE_REVISION,lines:vec![]};
    store.db.execute("INSERT INTO ocr_pages VALUES(?1,0,?2,?3)", params![id,CACHE_REVISION,serde_json::to_string(&page)?])?;
    let before=store.db.total_changes();
    store.cache_ocr(&id,1,&page)?;
    assert_eq!(store.db.total_changes(),before);
    let reader=Store::open_existing_read_only(&root)?;
    assert!(reader.cached_ocr(&id,0)?.is_some());
    assert!(reader.cached_ocr(&id,1)?.is_some());
    assert!(Store::read_cached_ocr(&reader.db,&id,1)?.is_none());
    drop(reader); drop(store);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
