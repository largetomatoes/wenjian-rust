use crate::store::{Result, Store};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub id: i64,
    pub start: usize,
    pub title: String,
}

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE pdf_chapters (
             id INTEGER PRIMARY KEY,
             book_id TEXT NOT NULL REFERENCES books(id),
             start_page INTEGER NOT NULL CHECK(start_page>=0),
             title TEXT NOT NULL CHECK(length(trim(title)) > 0),
             UNIQUE(book_id,start_page)
         );
         PRAGMA user_version=12;
         COMMIT;",
    )?;
    Ok(())
}

impl Store {
    pub fn pdf_chapters(&self, book: &str) -> Result<Vec<Chapter>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,start_page,title FROM pdf_chapters WHERE book_id=?1 ORDER BY start_page",
        )?;
        let rows = query.query_map([book], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pdf_chapter_at(&self, book: &str, page: usize) -> Result<Option<Chapter>> {
        Ok(self
            .db
            .query_row(
                "SELECT id,start_page,title FROM pdf_chapters WHERE book_id=?1 AND start_page<=?2
             ORDER BY start_page DESC LIMIT 1",
                params![book, page],
                read,
            )
            .optional()?)
    }

    pub fn save_pdf_chapter(
        &self,
        book: &str,
        id: Option<i64>,
        start: usize,
        title: &str,
    ) -> Result<()> {
        let title = checked_title(title)?;
        let changed = if let Some(id) = id {
            self.db.execute(
                "UPDATE pdf_chapters SET start_page=?3,title=?4 WHERE id=?1 AND book_id=?2
                 AND NOT EXISTS(SELECT 1 FROM pdf_chapters WHERE book_id=?2 AND start_page=?3 AND id!=?1)",
                params![id, book, start, title],
            )?
        } else {
            self.db.execute(
                "INSERT INTO pdf_chapters(book_id,start_page,title)
                 SELECT id,?2,?3 FROM books WHERE id=?1 AND format='pdf'
                 ON CONFLICT(book_id,start_page) DO NOTHING",
                params![book, start, title],
            )?
        };
        if changed == 0 {
            return Err("该起始页已有章节，或找不到这份 PDF。".into());
        }
        Ok(())
    }
}

pub fn checked_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 120 || title.chars().any(char::is_control) {
        return Err("请填写章名，最多 120 字。".into());
    }
    Ok(title)
}

pub fn at(chapters: &[Chapter], page: usize) -> Option<&Chapter> {
    let end = chapters.partition_point(|chapter| chapter.start <= page);
    end.checked_sub(1).and_then(|index| chapters.get(index))
}

fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Chapter> {
    Ok(Chapter {
        id: row.get(0)?,
        start: row.get(1)?,
        title: row.get(2)?,
    })
}
