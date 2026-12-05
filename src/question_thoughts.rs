use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};

pub const ORIGINS: [&str; 3] = ["自己的思考", "材料触发的想法", "引用他人观点"];

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE questions ADD COLUMN kind TEXT NOT NULL DEFAULT 'question' CHECK(kind IN ('question','answer'));
         ALTER TABLE questions ADD COLUMN origin TEXT NOT NULL DEFAULT '自己的思考';
         ALTER TABLE questions ADD COLUMN source TEXT NOT NULL DEFAULT '';
         CREATE TABLE question_thoughts (
             id INTEGER PRIMARY KEY,
             question_id INTEGER NOT NULL REFERENCES questions(id),
             body TEXT NOT NULL, origin TEXT NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL
         );
         CREATE INDEX question_thoughts_owner ON question_thoughts(question_id,id);
         CREATE TABLE question_thought_replies (
             thought_id INTEGER PRIMARY KEY REFERENCES question_thoughts(id),
             body TEXT NOT NULL, created_at INTEGER NOT NULL
         );
         CREATE TABLE question_thought_drafts (
             question_id INTEGER PRIMARY KEY REFERENCES questions(id),
             body TEXT NOT NULL, origin TEXT NOT NULL, changed INTEGER NOT NULL CHECK(changed IN (0,1)),
             reason TEXT NOT NULL
         );
         CREATE TABLE question_excerpts (
             id INTEGER PRIMARY KEY,
             question_id INTEGER NOT NULL REFERENCES questions(id),
             book TEXT NOT NULL, author TEXT NOT NULL, chapter TEXT NOT NULL, locator TEXT NOT NULL,
             quote TEXT NOT NULL, interpretation TEXT NOT NULL, created_at INTEGER NOT NULL
         );
         CREATE INDEX question_excerpts_owner ON question_excerpts(question_id,id);
         PRAGMA user_version=16;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Draft {
    pub body: String,
    pub origin: String,
    pub changed: bool,
    pub reason: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            body: String::new(),
            origin: ORIGINS[0].to_owned(),
            changed: false,
            reason: String::new(),
        }
    }
}

pub struct Thought {
    pub id: i64,
    pub body: String,
    pub origin: String,
    pub reason: String,
    pub created_at: i64,
    pub reply: Option<(String, i64)>,
}

impl Store {
    pub fn question_thought_draft(&self, question: i64) -> Result<Draft> {
        Ok(self.db.query_row(
            "SELECT body,origin,changed,reason FROM question_thought_drafts WHERE question_id=?1",
            [question],
            |row| Ok(Draft { body: row.get(0)?, origin: row.get(1)?, changed: row.get(2)?, reason: row.get(3)? }),
        ).optional()?.unwrap_or_default())
    }

    pub fn keep_question_thought_draft(&self, question: i64, draft: &Draft) -> Result<()> {
        if draft == &Draft::default() {
            self.db.execute(
                "DELETE FROM question_thought_drafts WHERE question_id=?1",
                [question],
            )?;
        } else {
            self.db.execute(
                "INSERT INTO question_thought_drafts VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(question_id) DO UPDATE SET body=excluded.body,origin=excluded.origin,
                 changed=excluded.changed,reason=excluded.reason",
                params![
                    question,
                    draft.body,
                    draft.origin,
                    draft.changed,
                    draft.reason
                ],
            )?;
        }
        Ok(())
    }

    pub fn add_question_thought(&mut self, question: i64, draft: &Draft) -> Result<i64> {
        let body = draft.body.trim();
        if body.is_empty() {
            return Err("请先写下思考。".into());
        }
        let reason = if draft.changed {
            draft.reason.trim()
        } else {
            ""
        };
        if draft.changed && reason.is_empty() {
            return Err("请记下为什么改变了判断。".into());
        }
        if !ORIGINS.contains(&draft.origin.as_str()) {
            return Err("请选择思考来源。".into());
        }
        let tx = self.db.transaction()?;
        let id = tx.query_row(
            "INSERT INTO question_thoughts(question_id,body,origin,reason,created_at)
             VALUES(?1,?2,?3,?4,?5) RETURNING id",
            params![question, body, draft.origin, reason, clock_ms()],
            |row| row.get(0),
        )?;
        tx.execute(
            "DELETE FROM question_thought_drafts WHERE question_id=?1",
            [question],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn question_thoughts(&self, question: i64) -> Result<Vec<Thought>> {
        let mut query = self.db.prepare_cached(
            "SELECT t.id,t.body,t.origin,t.reason,t.created_at,r.body,r.created_at
             FROM question_thoughts t LEFT JOIN question_thought_replies r ON r.thought_id=t.id
             WHERE t.question_id=?1 ORDER BY t.id",
        )?;
        let rows = query.query_map([question], |row| {
            let reply: Option<String> = row.get(5)?;
            let at: Option<i64> = row.get(6)?;
            Ok(Thought {
                id: row.get(0)?,
                body: row.get(1)?,
                origin: row.get(2)?,
                reason: row.get(3)?,
                created_at: row.get(4)?,
                reply: reply.zip(at),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_question_thought_reply(
        &self,
        question: i64,
        thought: i64,
        body: &str,
    ) -> Result<()> {
        let body = body.trim();
        if body.is_empty() {
            return Err("请先写下回答。".into());
        }
        if self.db.execute(
            "INSERT INTO question_thought_replies(thought_id,body,created_at)
             SELECT id,?3,?4 FROM question_thoughts WHERE id=?1 AND question_id=?2
             ON CONFLICT(thought_id) DO NOTHING",
            params![thought, question, body, clock_ms()],
        )? != 1
        {
            return Err("找不到思考，或这条思考已经有回答。".into());
        }
        Ok(())
    }
}
