use crate::store::{Result, Store};
use rusqlite::{Connection, params};

pub struct Link {
    pub book: String,
    pub id: Option<i64>,
    pub title: String,
    pub book_title: String,
}

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE reading_note_topics (
             book_id TEXT NOT NULL REFERENCES books(id), board_id INTEGER NOT NULL,
             topic TEXT NOT NULL COLLATE NOCASE, PRIMARY KEY(book_id,board_id,topic)
         ) WITHOUT ROWID;
         CREATE TABLE reading_note_questions (
             book_id TEXT NOT NULL REFERENCES books(id), board_id INTEGER NOT NULL,
             question_id INTEGER NOT NULL REFERENCES questions(id),
             PRIMARY KEY(book_id,board_id,question_id)
         ) WITHOUT ROWID;
         CREATE INDEX reading_note_questions_reverse ON reading_note_questions(question_id,book_id,board_id);
         PRAGMA user_version=20;
         COMMIT;",
    )?;
    Ok(())
}

impl Store {
    pub fn reading_note_topics(&self, book: &str, note: Option<i64>) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT topic FROM reading_note_topics WHERE book_id=?1 AND board_id=?2 ORDER BY topic",
        )?;
        let rows = query.query_map(params![book, note.unwrap_or(0)], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_reading_note_topic(&self, book: &str, note: Option<i64>, topic: &str) -> Result<()> {
        let topic = topic.trim();
        if topic.is_empty() || topic.chars().count() > 70 || topic.chars().any(char::is_control) {
            return Err("请输入一行主题（最多 70 字）。".into());
        }
        self.ensure_note(book, note)?;
        self.db.execute(
            "INSERT INTO reading_note_topics VALUES(?1,?2,?3) ON CONFLICT DO NOTHING",
            params![book, note.unwrap_or(0), topic],
        )?;
        Ok(())
    }

    pub fn remove_reading_note_topic(
        &self,
        book: &str,
        note: Option<i64>,
        topic: &str,
    ) -> Result<()> {
        self.db.execute(
            "DELETE FROM reading_note_topics WHERE book_id=?1 AND board_id=?2 AND topic=?3",
            params![book, note.unwrap_or(0), topic],
        )?;
        Ok(())
    }

    pub fn reading_note_questions(&self, book: &str, note: Option<i64>) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT question_id FROM reading_note_questions WHERE book_id=?1 AND board_id=?2 ORDER BY question_id",
        )?;
        let rows = query.query_map(params![book, note.unwrap_or(0)], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn link_reading_note(&self, book: &str, note: Option<i64>, question: i64) -> Result<()> {
        self.ensure_note(book, note)?;
        self.db.execute(
            "INSERT INTO reading_note_questions VALUES(?1,?2,?3) ON CONFLICT DO NOTHING",
            params![book, note.unwrap_or(0), question],
        )?;
        Ok(())
    }

    pub fn unlink_reading_note(&self, book: &str, note: Option<i64>, question: i64) -> Result<()> {
        self.db.execute("DELETE FROM reading_note_questions WHERE book_id=?1 AND board_id=?2 AND question_id=?3",
            params![book,note.unwrap_or(0),question])?;
        Ok(())
    }

    pub fn linked_reading_notes(&self, question: i64) -> Result<Vec<Link>> {
        let mut query = self.db.prepare_cached(
            "SELECT l.book_id,NULLIF(l.board_id,0),COALESCE(r.title,b.reading_note_title),b.title
             FROM reading_note_questions l JOIN books b ON b.id=l.book_id
             LEFT JOIN reading_boards r ON r.id=l.board_id AND r.book_id=l.book_id
             WHERE question_id=?1 AND b.plugin_archived_at IS NULL
                 AND (l.board_id=0 OR (r.id IS NOT NULL AND r.plugin_archived_at IS NULL))
             ORDER BY b.title,l.board_id",
        )?;
        let rows = query.query_map([question], |row| {
            Ok(Link {
                book: row.get(0)?,
                id: row.get(1)?,
                title: row.get(2)?,
                book_title: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn ensure_note(&self, book: &str, note: Option<i64>) -> Result<()> {
        let found = if let Some(id) = note {
            self.db
                .prepare_cached("SELECT 1 FROM reading_boards WHERE book_id=?1 AND id=?2 AND plugin_archived_at IS NULL")?
                .exists(params![book, id])?
        } else {
            self.db
                .prepare_cached("SELECT 1 FROM books WHERE id=?1")?
                .exists([book])?
        };
        if !found {
            return Err("找不到当前阅读笔记。".into());
        }
        Ok(())
    }
}
