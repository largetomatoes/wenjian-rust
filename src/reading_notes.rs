use crate::store::{Anchor, Mark, MarkKind, Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE process_notes (
             mark_id INTEGER PRIMARY KEY REFERENCES marks(id),
             body TEXT NOT NULL CHECK(length(trim(body)) > 0),
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE question_reading_links (
             question_id INTEGER NOT NULL REFERENCES questions(id),
             mark_id INTEGER NOT NULL REFERENCES marks(id),
             linked_at INTEGER NOT NULL,
             PRIMARY KEY (question_id, mark_id)
         ) WITHOUT ROWID;
         CREATE INDEX reading_link_back ON question_reading_links(mark_id,question_id);
         PRAGMA user_version=7;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_versions(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE process_note_versions (
             id INTEGER PRIMARY KEY,
             mark_id INTEGER NOT NULL REFERENCES process_notes(mark_id) ON DELETE CASCADE,
             body TEXT NOT NULL,
             reason TEXT NOT NULL,
             prior_at INTEGER NOT NULL,
             revised_at INTEGER NOT NULL
         );
         CREATE INDEX process_note_versions_by_mark ON process_note_versions(mark_id,id);
         PRAGMA user_version=25;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_sources(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE process_note_sources (
             note_id INTEGER NOT NULL REFERENCES process_notes(mark_id) ON DELETE CASCADE,
             mark_id INTEGER PRIMARY KEY REFERENCES marks(id) ON DELETE CASCADE,
             UNIQUE(note_id,mark_id),
             CHECK(note_id<>mark_id)
         );
         CREATE INDEX process_note_sources_by_note ON process_note_sources(note_id,mark_id);
         CREATE VIEW process_note_at_mark AS
             SELECT mark_id,mark_id note_id,body,updated_at FROM process_notes
             UNION ALL
             SELECT s.mark_id,s.note_id,p.body,p.updated_at FROM process_note_sources s
             JOIN process_notes p ON p.mark_id=s.note_id;
         PRAGMA user_version=26;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub book: String,
    pub anchor: Anchor,
}

pub struct Note {
    pub body: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct NoteDraft {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Placement>,
    #[serde(default)]
    pub continuous_passage: bool,
    #[serde(default)]
    pub reason: String,
    pub source: String,
    pub anchor: Anchor,
    pub mark_id: Option<i64>,
    pub body: String,
}

pub fn migrate_drafts(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE process_note_draft (
             slot INTEGER PRIMARY KEY CHECK(slot=1),
             data TEXT NOT NULL
         );
         PRAGMA user_version=10;
         COMMIT;",
    )?;
    Ok(())
}

pub struct ReadingLink {
    pub id: i64,
    pub book: String,
    pub author: String,
    pub chapter: String,
    pub page: usize,
    pub epub: bool,
    pub label: &'static str,
    pub preview: String,
}

impl Store {
    pub fn process_draft(&self) -> Result<Option<NoteDraft>> {
        let data: Option<String> = self
            .db
            .query_row(
                "SELECT data FROM process_note_draft WHERE slot=1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(data.map(|data| serde_json::from_str(&data)).transpose()?)
    }

    pub fn save_process_draft(&self, draft: &NoteDraft) -> Result<()> {
        self.db.execute(
            "INSERT INTO process_note_draft VALUES (1,?1)
             ON CONFLICT(slot) DO UPDATE SET data=excluded.data",
            [serde_json::to_string(draft)?],
        )?;
        Ok(())
    }

    pub fn discard_process_draft(&self) -> Result<()> {
        self.db
            .execute("DELETE FROM process_note_draft WHERE slot=1", [])?;
        Ok(())
    }

    pub fn commit_process_draft(&mut self, draft: &NoteDraft) -> Result<i64> {
        if draft.body.trim().is_empty() {
            return Err("请先写下过程笔记。".into());
        }
        let tx = self.db.transaction()?;
        let id = match draft.mark_id {
            Some(id) => {
                let now = clock_ms();
                tx.execute(
                    "INSERT INTO process_note_versions(mark_id,body,reason,prior_at,revised_at)
                     SELECT p.mark_id,p.body,?3,p.updated_at,?4 FROM process_notes p JOIN marks m ON m.id=p.mark_id
                     WHERE p.mark_id=?1 AND p.body IS NOT ?2 AND m.book_id=?5",
                    params![id,draft.body,draft.reason.trim(),now,draft.source],
                )?;
                if tx.execute(
                    "UPDATE process_notes SET body=?2,
                     updated_at=CASE WHEN body IS ?2 THEN updated_at ELSE ?3 END
                     WHERE mark_id=?1 AND EXISTS
                     (SELECT 1 FROM marks WHERE id=?1 AND book_id=?4)",
                    params![id, draft.body, now, draft.source],
                )? == 0
                {
                    return Err("找不到要修改的过程笔记。".into());
                }
                id
            }
            None => {
                let first = insert_note(&tx, &draft.source, draft.anchor.clone(), &draft.body)?;
                if draft.extra.len() > 31 {
                    return Err("一条过程笔记最多引用 32 处原文。".into());
                }
                for (index, source) in draft.extra.iter().enumerate() {
                    if source.book == draft.source && source.anchor == draft.anchor
                        || draft.extra[..index]
                            .iter()
                            .any(|p| p.book == source.book && p.anchor == source.anchor)
                    {
                        continue;
                    }
                    let next = Store::insert_mark_with_color(
                        &tx,
                        &source.book,
                        MarkKind::Excerpt,
                        source.anchor.clone(),
                        first.color,
                    )?;
                    tx.execute(
                        "INSERT INTO process_note_sources VALUES(?1,?2)",
                        params![first.id, next.id],
                    )?;
                    if draft.continuous_passage && source.book == draft.source {
                        tx.execute(
                            "INSERT INTO mark_segments VALUES(?1,?2)",
                            params![next.id, first.id],
                        )?;
                    }
                }
                first.id
            }
        };
        tx.execute("DELETE FROM process_note_draft WHERE slot=1", [])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn create_process_note(
        &mut self,
        source: &str,
        anchor: Anchor,
        body: &str,
    ) -> Result<Mark> {
        if body.trim().is_empty() {
            return Err("请先写下过程笔记。".into());
        }
        let tx = self.db.transaction()?;
        let mark = insert_note(&tx, source, anchor, body)?;
        tx.commit()?;
        Ok(mark)
    }

    pub fn process_note(&self, id: i64) -> Result<Option<Note>> {
        Ok(self.db.query_row(
            "SELECT p.body,m.created_at,p.updated_at FROM process_note_at_mark p JOIN marks m ON m.id=p.note_id WHERE p.mark_id=?1",
            [id], |row| Ok(Note { body: row.get(0)?, created_at: row.get(1)?, updated_at: row.get(2)? }),
        ).optional()?)
    }

    pub fn process_notes(&self, book: &str) -> Result<Vec<ReadingLink>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,b.title,m.page,b.format,2,substr(p.body,1,100),b.author,''
             FROM marks m JOIN process_note_at_mark p ON p.mark_id=m.id JOIN books b ON b.id=m.book_id
             WHERE m.book_id=?1 AND m.kind=1 AND m.plugin_archived_at IS NULL ORDER BY m.id DESC LIMIT 250",
        )?;
        let rows = query.query_map([book], read_link)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn question_reading_links(&self, question: i64) -> Result<Vec<ReadingLink>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,b.title,m.page,b.format,CASE WHEN p.mark_id IS NOT NULL THEN 2 ELSE m.kind END,
             substr(COALESCE(p.body,m.quote),1,100),b.author,
             CASE WHEN b.format='epub' THEN COALESCE((SELECT title FROM epub_chapter_titles WHERE book_id=b.id AND section=m.page),'')
              ELSE COALESCE((SELECT c.title FROM pdf_chapters c WHERE c.book_id=b.id AND c.start_page<=m.page
             ORDER BY c.start_page DESC LIMIT 1),'') END
             FROM question_reading_links l JOIN marks m ON m.id=l.mark_id JOIN books b ON b.id=m.book_id
             LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
             WHERE l.question_id=?1 AND m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL ORDER BY l.linked_at DESC,m.id DESC",
        )?;
        let rows = query.query_map([question], read_link)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn process_note_root(&self, mark: i64) -> Result<i64> {
        Ok(self
            .db
            .query_row(
                "SELECT note_id FROM process_note_sources WHERE mark_id=?1",
                [mark],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(mark))
    }

    pub fn process_note_places(&self, mark: i64) -> Result<Vec<Mark>> {
        let root = self.process_note_root(mark)?;
        let mut sql = self.db.prepare_cached(
            "SELECT mark_id FROM process_note_sources WHERE note_id=?1 ORDER BY mark_id",
        )?;
        let ids = sql
            .query_map([root], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut places = Vec::with_capacity(ids.len() + 1);
        for id in std::iter::once(root).chain(ids) {
            if let Some(mark) = self.reading_mark(id)? {
                places.push(mark);
            }
        }
        Ok(places)
    }

    pub fn reading_questions(&self, mark: i64) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT question_id FROM question_reading_links WHERE mark_id=?1 ORDER BY linked_at,question_id",
        )?;
        let rows = query.query_map([self.process_note_root(mark)?], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn link_reading(&mut self, mark: i64, question: i64) -> Result<bool> {
        let mark = self.process_note_root(mark)?;
        Ok(self.db.execute(
            "INSERT INTO question_reading_links VALUES (?1,?2,?3) ON CONFLICT(question_id,mark_id) DO NOTHING",
            params![question,mark,clock_ms()],
        )? != 0)
    }
}

fn insert_note(db: &Connection, source: &str, anchor: Anchor, body: &str) -> Result<Mark> {
    let color = crate::mark_colors::preference(db, true)?;
    let mark = Store::insert_mark_with_color(db, source, MarkKind::Excerpt, anchor, color)?;
    db.execute(
        "INSERT INTO process_notes(mark_id,body,updated_at) SELECT id,?2,created_at FROM marks WHERE id=?1",
        params![mark.id, body],
    )?;
    Ok(mark)
}

fn read_link(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReadingLink> {
    let phrase: String = row.get(5)?;
    let format: String = row.get(3)?;
    Ok(ReadingLink {
        id: row.get(0)?,
        book: row.get(1)?,
        author: row.get(6)?,
        chapter: row.get(7)?,
        page: row.get(2)?,
        epub: format == "epub",
        label: match row.get::<_, i64>(4)? {
            2 => "过程笔记",
            1 => "摘录",
            _ => "高亮",
        },
        preview: phrase.split_whitespace().collect::<Vec<_>>().join(" "),
    })
}
