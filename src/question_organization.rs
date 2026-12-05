use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};

pub const RELATIONS: [&str; 4] = ["相关", "支持", "反驳", "启发"];

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE archived_questions (
             id INTEGER PRIMARY KEY REFERENCES questions(id),
             archive_root INTEGER NOT NULL REFERENCES questions(id),
             archived_at INTEGER NOT NULL
         );
         CREATE INDEX archived_question_groups ON archived_questions(archive_root,id);
         CREATE TABLE question_manual_links (
             id INTEGER PRIMARY KEY,
             source INTEGER NOT NULL REFERENCES questions(id),
             destination INTEGER NOT NULL REFERENCES questions(id),
             relation TEXT NOT NULL,
             UNIQUE(source,destination,relation),
             CHECK(source<>destination)
         );
         CREATE INDEX question_manual_links_target ON question_manual_links(destination,id);
         PRAGMA user_version=21;
         COMMIT;",
    )?;
    Ok(())
}

pub struct Link {
    pub id: i64,
    pub other: i64,
    pub outgoing: bool,
    pub relation: String,
    pub title: String,
}

impl Store {
    pub fn is_question_archived(&self, id: i64) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM archived_questions WHERE id=?1")?
            .exists([id])?)
    }

    pub fn archive_question_branch(&self, question: i64) -> Result<()> {
        if self.question_parent(question)?.is_none() {
            return Err("核心问题不能在问题窗口归档。".into());
        }
        archive_branch(&self.db, question)
    }

    pub(crate) fn archive_for_plugin(&self, question: i64) -> Result<Option<i64>> {
        let tx = self.db.unchecked_transaction()?;
        let was_root: bool = tx.query_row(
            "SELECT parent_id IS NULL FROM questions WHERE id=?1",
            [question],
            |row| row.get(0),
        )?;
        archive_branch(&tx, question)?;
        let next = if was_root {
            let next: Option<i64> = tx.query_row(
                "SELECT q.id FROM questions q WHERE q.parent_id IS NULL AND NOT EXISTS
                 (SELECT 1 FROM archived_questions a WHERE a.id=q.id) ORDER BY q.ordinal,q.id LIMIT 1",
                [], |row| row.get(0),
            ).optional()?;
            let next = match next {
                Some(id) => id,
                None => crate::questions::insert_question(&tx, None, "新问题", "", "创建问题页")?,
            };
            tx.execute(
                "UPDATE question_page_selection SET question_id=?1 WHERE question_id=?2",
                params![next, question],
            )?;
            Some(next)
        } else {
            None
        };
        tx.commit()?;
        Ok(next)
    }

    pub fn archived_questions(&self) -> Result<Vec<(i64, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT q.id,v.title FROM archived_questions a JOIN questions q ON q.id=a.id
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             WHERE a.id=a.archive_root ORDER BY a.archived_at DESC,a.id DESC",
        )?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn restore_question_branch(&self, question: i64) -> Result<()> {
        if let Some((parent, _)) = self.question_parent(question)?
            && self.is_question_archived(parent)?
        {
            return Err("请先恢复这个问题所属的上层分支。".into());
        }
        self.db.execute(
            "DELETE FROM archived_questions WHERE archive_root=?1",
            [question],
        )?;
        Ok(())
    }
}

fn archive_branch(db: &Connection, question: i64) -> Result<()> {
    db.execute(
        "WITH RECURSIVE branch(id) AS (
                SELECT id FROM questions WHERE id=?1
                UNION ALL SELECT q.id FROM questions q JOIN branch b ON q.parent_id=b.id
             )
             INSERT OR IGNORE INTO archived_questions(id,archive_root,archived_at)
             SELECT id,?1,?2 FROM branch",
        params![question, clock_ms()],
    )?;
    Ok(())
}

impl Store {
    pub fn manual_question_links(&self, question: i64) -> Result<Vec<Link>> {
        let mut query = self.db.prepare_cached(
            "WITH outgoing AS (
                  SELECT id,destination other,1 outgoing,relation FROM question_manual_links WHERE source=?1
                  UNION ALL SELECT id,source other,0 outgoing,relation FROM question_manual_links WHERE destination=?1
             )
             SELECT l.id,l.other,l.outgoing,l.relation,v.title
             FROM outgoing l JOIN questions q ON q.id=l.other
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             WHERE NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=l.other)
             ORDER BY l.id",
        )?;
        let rows = query.query_map([question], |row| {
            Ok(Link {
                id: row.get(0)?,
                other: row.get(1)?,
                outgoing: row.get(2)?,
                relation: row.get(3)?,
                title: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn link_questions(&self, from: i64, to: i64, relation: &str) -> Result<()> {
        if from == to || !RELATIONS.contains(&relation) || self.is_question_archived(to)? {
            return Err("请选择另一个问题及其关系。".into());
        }
        if self.db.execute(
            "INSERT INTO question_manual_links(source,destination,relation) VALUES(?1,?2,?3)
             ON CONFLICT(source,destination,relation) DO NOTHING",
            params![from, to, relation],
        )? == 0
        {
            return Err("这条联系已经存在。".into());
        }
        Ok(())
    }

    pub fn unlink_questions(&self, owner: i64, link: i64) -> Result<()> {
        self.db.execute(
            "DELETE FROM question_manual_links WHERE id=?2 AND (source=?1 OR destination=?1)",
            params![owner, link],
        )?;
        Ok(())
    }
}
