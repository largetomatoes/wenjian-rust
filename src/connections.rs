use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_SOURCES: usize = 32;

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE board_connections(
             id INTEGER PRIMARY KEY,
             book_id TEXT NOT NULL REFERENCES books(id),
             version INTEGER NOT NULL CHECK(version>=1)
         );
         CREATE TABLE board_connection_versions(
             connection_id INTEGER NOT NULL REFERENCES board_connections(id),
             version INTEGER NOT NULL,
             title TEXT NOT NULL,
             body TEXT NOT NULL,
             sources TEXT NOT NULL,
             reason TEXT NOT NULL,
             saved_at INTEGER NOT NULL,
             PRIMARY KEY(connection_id,version)
         ) WITHOUT ROWID;
         CREATE TABLE board_connection_draft(
             slot INTEGER PRIMARY KEY CHECK(slot=1), data TEXT NOT NULL
         );
         CREATE TABLE board_connection_questions(
             question_id INTEGER NOT NULL REFERENCES questions(id),
             connection_id INTEGER NOT NULL REFERENCES board_connections(id),
             PRIMARY KEY(question_id,connection_id)
         ) WITHOUT ROWID;
         PRAGMA user_version=13;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_instances(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE board_connection_context(
             connection_id INTEGER NOT NULL,
             version INTEGER NOT NULL,
             data TEXT NOT NULL,
             PRIMARY KEY(connection_id,version),
             FOREIGN KEY(connection_id,version) REFERENCES board_connection_versions(connection_id,version)
         ) WITHOUT ROWID;
         PRAGMA user_version=24;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Occurrence {
    pub instance: String,
    pub mark: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Context {
    location: Option<BoardLocation>,
    occurrences: Vec<Occurrence>,
}

/// The selected note within a book. A missing note ID identifies the default board.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoardLocation {
    pub note: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Draft {
    pub book: String,
    pub id: Option<i64>,
    pub version: usize,
    pub title: String,
    pub body: String,
    pub sources: Vec<i64>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<BoardLocation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<Occurrence>,
}

pub struct Revision {
    pub draft: Draft,
    pub saved_at: i64,
}

impl Draft {
    pub fn display_title(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() {
            "摘录联系"
        } else {
            title
        }
    }
}

impl Store {
    pub fn connection_draft(&self) -> Result<Option<Draft>> {
        let value: Option<String> = self
            .db
            .query_row(
                "SELECT data FROM board_connection_draft WHERE slot=1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub fn keep_connection_draft(&self, draft: &Draft) -> Result<()> {
        self.db.execute(
            "INSERT INTO board_connection_draft VALUES(1,?1)
             ON CONFLICT(slot) DO UPDATE SET data=excluded.data",
            [serde_json::to_string(draft)?],
        )?;
        Ok(())
    }

    pub fn discard_connection_draft(&self) -> Result<()> {
        clear_draft(&self.db)
    }

    pub fn connection(&self, id: i64, version: Option<usize>) -> Result<Revision> {
        self.db
            .query_row(
                "SELECT c.book_id,v.version,v.title,v.body,v.sources,v.reason,v.saved_at,x.data
             FROM board_connections c JOIN board_connection_versions v ON c.id=v.connection_id
             LEFT JOIN board_connection_context x ON x.connection_id=v.connection_id AND x.version=v.version
             WHERE c.id=?1 AND v.version=COALESCE(?2,c.version)",
                params![id, version],
                |row| {
                    let stored: String = row.get(4)?;
                    let sources = serde_json::from_str(&stored).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            4,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?;
                    let context: Option<String> = row.get(7)?;
                    let context: Option<Context> = context.as_deref().map(serde_json::from_str).transpose()
                        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(
                            7, rusqlite::types::Type::Text, Box::new(error)))?;
                    let (location, occurrences) = context.map_or((None, Vec::new()), |value| (value.location,value.occurrences));
                    Ok(Revision {
                        draft: Draft {
                            book: row.get(0)?,
                            id: Some(id),
                            version: row.get(1)?,
                            title: row.get(2)?,
                            body: row.get(3)?,
                            sources,
                            reason: row.get(5)?,
                            location,
                            occurrences,
                        },
                        saved_at: row.get(6)?,
                    })
                },
            )
            .map_err(Into::into)
    }

    pub fn connection_versions(&self, id: i64) -> Result<Vec<(usize, i64, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT version,saved_at,reason FROM board_connection_versions
             WHERE connection_id=?1 ORDER BY version DESC",
        )?;
        let rows = query.query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn connection_source_history(&self, id: i64) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT DISTINCT source.value FROM board_connection_versions version,json_each(version.sources) source
             WHERE version.connection_id=?1 ORDER BY source.value",
        )?;
        let rows = query.query_map([id], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_connection(
        &mut self,
        draft: &Draft,
        edited_board: impl FnOnce(i64) -> Result<String>,
    ) -> Result<i64> {
        let tx = self.db.transaction()?;
        check(&tx, draft)?;
        let id = tx.query_row(
            "INSERT INTO board_connections(book_id,version) VALUES(?1,1) RETURNING id",
            [&draft.book],
            |row| row.get(0),
        )?;
        insert_version(&tx, draft, id, 1)?;
        Store::write_draft(&tx, &draft.book, &edited_board(id)?)?;
        clear_draft(&tx)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn revise_connection(&mut self, draft: &Draft) -> Result<i64> {
        let id = draft.id.ok_or("请先保存这条摘录联系。")?;
        let old = self.connection(id, None)?.draft;
        if old.book != draft.book || old.version != draft.version {
            return Err("这条联系已有更新，请重新打开后再编辑。".into());
        }
        if old.title == draft.display_title()
            && old.body == draft.body
            && old.sources == draft.sources
            && old.occurrences == draft.occurrences
        {
            self.discard_connection_draft()?;
            return Ok(id);
        }
        if draft.reason.trim().is_empty() {
            return Err("请写下这次修改的原因。".into());
        }
        let tx = self.db.transaction()?;
        check(&tx, draft)?;
        if tx.execute(
            "UPDATE board_connections SET version=version+1 WHERE id=?1 AND version=?2",
            params![id, draft.version],
        )? == 0
        {
            return Err("这条联系已有更新，请重新打开后再编辑。".into());
        }
        insert_version(&tx, draft, id, draft.version + 1)?;
        clear_draft(&tx)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn connection_questions(&self, id: i64) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT question_id FROM board_connection_questions WHERE connection_id=?1 ORDER BY question_id",
        )?;
        let rows = query.query_map([id], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn link_connection(&self, id: i64, question: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO board_connection_questions VALUES(?1,?2)
             ON CONFLICT(question_id,connection_id) DO NOTHING",
            params![question, id],
        )?;
        Ok(())
    }

    pub fn question_connections(&self, question: i64) -> Result<Vec<(i64, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT c.id,v.title FROM board_connection_questions q
             JOIN board_connections c ON c.id=q.connection_id
             JOIN board_connection_versions v ON v.connection_id=c.id AND v.version=c.version
             WHERE q.question_id=?1 ORDER BY c.id DESC",
        )?;
        let rows = query.query_map([question], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn check(db: &Connection, draft: &Draft) -> Result<()> {
    if draft.body.trim().is_empty() {
        return Err("请先写下这些摘录之间的联系。".into());
    }
    if draft.title.chars().count() > 40 || draft.title.chars().any(char::is_control) {
        return Err("联系标题最多 40 字。".into());
    }
    if draft.occurrences.is_empty() {
        let count = draft.sources.len();
        if !(2..=MAX_SOURCES).contains(&count)
            || draft.sources.iter().copied().collect::<HashSet<_>>().len() != count
        {
            return Err(format!("请勾选 2 至 {MAX_SOURCES} 条不同的摘录。").into());
        }
    } else {
        let count = draft.occurrences.len();
        let instances = draft
            .occurrences
            .iter()
            .map(|source| &source.instance)
            .collect::<HashSet<_>>();
        let marks = draft
            .occurrences
            .iter()
            .map(|source| source.mark)
            .collect::<HashSet<_>>();
        if !(2..=MAX_SOURCES).contains(&count)
            || instances.len() != count
            || draft.location.is_none()
            || marks != draft.sources.iter().copied().collect()
        {
            return Err("请重新选择正文里的摘录。".into());
        }
    }
    let mut query = db.prepare_cached("SELECT 1 FROM marks WHERE id=?1")?;
    for id in &draft.sources {
        if !query.exists([id])? {
            return Err("有摘录已不存在，请重新选择。".into());
        }
    }
    Ok(())
}

fn insert_version(db: &Connection, draft: &Draft, id: i64, version: usize) -> Result<()> {
    db.execute(
        "INSERT INTO board_connection_versions VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            id,
            version,
            draft.display_title(),
            draft.body,
            serde_json::to_string(&draft.sources)?,
            draft.reason.trim(),
            clock_ms()
        ],
    )?;
    if draft.location.is_some() || !draft.occurrences.is_empty() {
        let context = Context {
            location: draft.location.clone(),
            occurrences: draft.occurrences.clone(),
        };
        db.execute(
            "INSERT INTO board_connection_context VALUES(?1,?2,?3)",
            params![id, version, serde_json::to_string(&context)?],
        )?;
    }
    Ok(())
}

fn clear_draft(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM board_connection_draft WHERE slot=1", [])?;
    Ok(())
}
