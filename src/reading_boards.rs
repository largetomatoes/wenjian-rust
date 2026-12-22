use crate::store::{Board, Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE reading_boards (
             id INTEGER PRIMARY KEY, book_id TEXT NOT NULL REFERENCES books(id),
             title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', draft TEXT,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX reading_boards_book ON reading_boards(book_id,id);
         CREATE TABLE reading_board_history (
             id INTEGER PRIMARY KEY, board_id INTEGER NOT NULL REFERENCES reading_boards(id),
             body TEXT NOT NULL, saved_at INTEGER NOT NULL
         );
         CREATE TABLE active_reading_boards (
             book_id TEXT PRIMARY KEY REFERENCES books(id),
             board_id INTEGER NOT NULL REFERENCES reading_boards(id)
         );
         PRAGMA user_version=15;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_titles(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE books ADD COLUMN reading_note_title TEXT NOT NULL DEFAULT '';
         PRAGMA user_version=18;
         COMMIT;",
    )?;
    Ok(())
}

pub struct Choice {
    pub id: Option<i64>,
    pub title: String,
}

pub fn active(db: &Connection, book: &str) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT a.board_id FROM active_reading_boards a
         JOIN reading_boards n ON n.id=a.board_id AND n.book_id=a.book_id
         WHERE a.book_id=?1 AND n.plugin_archived_at IS NULL",
        [book],
        |row| row.get(0),
    )
    .optional()
}

pub fn read(db: &Connection, id: i64) -> Result<(String, String, Board)> {
    Ok(db.query_row(
        "SELECT book_id,title,COALESCE(draft,body),draft IS NOT NULL FROM reading_boards WHERE id=?1 AND plugin_archived_at IS NULL",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, Board { body: row.get(2)?, is_draft: row.get(3)? })),
    )?)
}

pub fn save_draft(db: &Connection, id: i64, body: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE reading_boards SET draft=?2,updated_at=?3 WHERE id=?1 AND draft IS NOT ?2",
        params![id, body, clock_ms()],
    )?;
    Ok(())
}

pub fn commit(db: &Connection, id: i64, body: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO reading_board_history(board_id,body,saved_at)
         SELECT id,body,updated_at FROM reading_boards WHERE id=?1 AND body<>'' AND body IS NOT ?2",
        params![id, body],
    )?;
    db.execute(
        "UPDATE reading_boards SET body=?2,draft=NULL,updated_at=?3
         WHERE id=?1 AND (body IS NOT ?2 OR draft IS NOT NULL)",
        params![id, body, clock_ms()],
    )?;
    Ok(())
}

impl Store {
    pub fn reading_boards(&self, book: &str) -> Result<Vec<Choice>> {
        let mut result = vec![Choice {
            id: None,
            title: self.db.query_row(
                "SELECT reading_note_title FROM books WHERE id=?1",
                [book],
                |row| row.get(0),
            )?,
        }];
        let mut query = self
            .db
            .prepare_cached("SELECT id,title FROM reading_boards WHERE book_id=?1 AND plugin_archived_at IS NULL ORDER BY id")?;
        let rows = query.query_map([book], |row| {
            Ok(Choice {
                id: Some(row.get(0)?),
                title: row.get(1)?,
            })
        })?;
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn create_reading_board(&self, book: &str, title: &str) -> Result<i64> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 180 || title.chars().any(char::is_control) {
            return Err("请输入一行笔记标题（最多 180 字）。".into());
        }
        Ok(self.db.query_row(
            "INSERT INTO reading_boards(book_id,title,updated_at) VALUES (?1,?2,?3) RETURNING id",
            params![book, title, clock_ms()],
            |row| row.get(0),
        )?)
    }

    pub fn blank_reading_board(&self, book: &str) -> Result<i64> {
        Ok(self.db.query_row(
            "INSERT INTO reading_boards(book_id,title,updated_at) VALUES (?1,'',?2) RETURNING id",
            params![book, clock_ms()],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn write_board_title(db: &Connection, book: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.chars().count() > 180 || title.chars().any(char::is_control) {
            return Err("请输入一行笔记标题（最多 180 字）。".into());
        }
        if let Some(id) = active(db, book)? {
            db.execute(
                "UPDATE reading_boards SET title=?2,updated_at=?3 WHERE id=?1 AND title IS NOT ?2",
                params![id, title, clock_ms()],
            )?;
        } else {
            db.execute(
                "UPDATE books SET reading_note_title=?2 WHERE id=?1 AND plugin_archived_at IS NULL AND reading_note_title IS NOT ?2",
                params![book,title],
            )?;
        }
        Ok(())
    }

    pub fn save_reading_note_draft(
        &mut self,
        book: &str,
        id: Option<i64>,
        title: &str,
        body: &str,
    ) -> Result<()> {
        let title = title.trim();
        if title.chars().count() > 180 || title.chars().any(char::is_control) {
            return Err("请输入一行笔记标题（最多 180 字）。".into());
        }
        let tx = self.db.transaction()?;
        if let Some(id) = id {
            if !tx
                .prepare_cached("SELECT 1 FROM reading_boards WHERE id=?1 AND book_id=?2 AND plugin_archived_at IS NULL AND EXISTS(SELECT 1 FROM books WHERE id=?2 AND plugin_archived_at IS NULL)")?
                .exists(params![id, book])?
            {
                return Err("这篇笔记不属于当前书目。".into());
            }
            tx.execute(
                "UPDATE reading_boards SET title=?2,draft=CASE WHEN body=?3 THEN NULL ELSE ?3 END,updated_at=?4
                 WHERE id=?1 AND (title IS NOT ?2 OR COALESCE(draft,body) IS NOT ?3)",
                params![id,title,body,clock_ms()],
            )?;
        } else {
            if tx.execute(
                "UPDATE books SET reading_note_title=?2 WHERE id=?1 AND plugin_archived_at IS NULL",
                params![book, title],
            )? != 1
            {
                return Err("这本书已不在资料库中。".into());
            }
            let current: Option<String> = tx
                .query_row("SELECT body FROM boards WHERE book_id=?1", [book], |row| {
                    row.get(0)
                })
                .optional()?;
            if current.as_deref().unwrap_or_default() == body {
                tx.execute("DELETE FROM drafts WHERE book_id=?1", [book])?;
            } else {
                tx.execute(
                    "INSERT INTO drafts(book_id,body,updated_at) VALUES (?1,?2,?3)
                     ON CONFLICT(book_id) DO UPDATE SET body=excluded.body,updated_at=excluded.updated_at
                     WHERE drafts.body IS NOT excluded.body",
                    params![book,body,clock_ms()],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn select_reading_board(&self, book: &str, id: Option<i64>) -> Result<()> {
        if let Some(id) = id {
            if !self
                .db
                .prepare_cached("SELECT 1 FROM reading_boards WHERE id=?2 AND book_id=?1 AND plugin_archived_at IS NULL")?
                .exists(params![book, id])?
            {
                return Err("这篇笔记不属于当前书目。".into());
            }
            self.db.execute(
                "INSERT INTO active_reading_boards VALUES (?1,?2)
                 ON CONFLICT(book_id) DO UPDATE SET board_id=excluded.board_id WHERE active_reading_boards.board_id IS NOT excluded.board_id",
                params![book, id],
            )?;
        } else {
            self.db
                .execute("DELETE FROM active_reading_boards WHERE book_id=?1", [book])?;
        }
        Ok(())
    }
}
