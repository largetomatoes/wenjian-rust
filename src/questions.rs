use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE questions (
             id INTEGER PRIMARY KEY,
             parent_id INTEGER REFERENCES questions(id),
             ordinal INTEGER NOT NULL CHECK (ordinal > 0),
             version INTEGER NOT NULL CHECK (version > 0),
             created_at INTEGER NOT NULL,
             UNIQUE(parent_id, ordinal)
         );
         CREATE UNIQUE INDEX one_core_question ON questions((1)) WHERE parent_id IS NULL;
         CREATE TABLE question_versions (
             question_id INTEGER NOT NULL REFERENCES questions(id),
             version INTEGER NOT NULL CHECK (version > 0),
             title TEXT NOT NULL CHECK (length(trim(title)) > 0),
             body TEXT NOT NULL,
             reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
             saved_at INTEGER NOT NULL,
             PRIMARY KEY (question_id, version)
         ) WITHOUT ROWID;
         CREATE TABLE question_drafts (
             question_id INTEGER PRIMARY KEY REFERENCES questions(id),
             title TEXT NOT NULL,
             body TEXT NOT NULL,
             reason TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         PRAGMA user_version=4;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_pages(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         DROP INDEX one_core_question;
         ALTER TABLE cross_questions ADD COLUMN page_ordinal INTEGER CHECK (page_ordinal > 0);
         UPDATE cross_questions SET page_ordinal=ordinal;
         CREATE TABLE question_page_selection (
             slot INTEGER PRIMARY KEY CHECK (slot=1),
             question_id INTEGER NOT NULL REFERENCES questions(id)
         );
         PRAGMA user_version=14;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone)]
pub struct Question {
    pub id: i64,
    pub parent: Option<i64>,
    pub ordinal: usize,
    pub title: String,
    pub cross_number: Option<usize>,
    pub is_answer: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuestionDraft {
    pub title: String,
    pub body: String,
    pub reason: String,
}

pub struct QuestionVersion {
    pub version: i64,
    pub reason: String,
    pub saved_at: i64,
}

pub struct QuestionDetail {
    pub draft: QuestionDraft,
    pub unsaved: bool,
}

pub struct NewRecord {
    pub title: String,
    pub body: String,
    pub origin: String,
    pub source: String,
    pub is_answer: bool,
}

impl Store {
    pub fn questions(&self) -> Result<Vec<Question>> {
        let mut query = self.db.prepare_cached(
            "SELECT q.id,q.parent_id,q.ordinal,v.title,x.page_ordinal,q.kind='answer' FROM questions q
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             LEFT JOIN cross_questions x ON x.question_id=q.id
             WHERE NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)
             ORDER BY q.parent_id,q.ordinal",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Question {
                id: row.get(0)?,
                parent: row.get(1)?,
                ordinal: row.get(2)?,
                title: row.get(3)?,
                cross_number: row.get(4)?,
                is_answer: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_question(&mut self, parent: Option<i64>, title: &str) -> Result<i64> {
        let tx = self.db.transaction()?;
        let id = insert_question(&tx, parent, title, "", "创建问题")?;
        tx.commit()?;
        Ok(id)
    }

    pub fn create_question_record(&mut self, parent: i64, record: &NewRecord) -> Result<i64> {
        let tx = self.db.transaction()?;
        let id = insert_question_record(&tx, parent, record)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn question_source(&self, id: i64) -> Result<(bool, String, String)> {
        Ok(self.db.query_row(
            "SELECT kind='answer',origin,source FROM questions WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?)
    }

    pub fn question_root(&self, id: i64) -> Result<i64> {
        root_for_question(&self.db, id)
    }

    pub fn question_parent(&self, id: i64) -> Result<Option<(i64, String)>> {
        Ok(self
            .db
            .query_row(
                "SELECT parent.id, v.title FROM questions child
             JOIN questions parent ON parent.id=child.parent_id
             JOIN question_versions v ON v.question_id=parent.id AND v.version=parent.version
             WHERE child.id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub fn question_children(&self, id: i64) -> Result<Vec<(i64, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT q.id,v.title FROM questions q
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             LEFT JOIN cross_questions x ON x.question_id=q.id
             WHERE q.parent_id=?1 AND x.question_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)
             ORDER BY q.ordinal",
        )?;
        let children = query.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(children.collect::<rusqlite::Result<_>>()?)
    }

    pub fn active_question_page(&self) -> Result<Option<i64>> {
        Ok(self
            .db
            .query_row(
                "SELECT q.id FROM question_page_selection s JOIN questions q ON q.id=s.question_id
             WHERE s.slot=1 AND q.parent_id IS NULL AND NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)",
                [],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_active_question_page(&self, id: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO question_page_selection VALUES (1,?1)
             ON CONFLICT(slot) DO UPDATE SET question_id=excluded.question_id",
            [id],
        )?;
        Ok(())
    }

    pub fn question_detail(&self, id: i64) -> Result<QuestionDetail> {
        let draft = self
            .db
            .query_row(
                "SELECT title,body,reason FROM question_drafts WHERE question_id=?1",
                [id],
                read_draft,
            )
            .optional()?;
        if let Some(draft) = draft {
            return Ok(QuestionDetail {
                draft,
                unsaved: true,
            });
        }
        let mut draft = self.question_revision(id, None)?;
        draft.reason.clear();
        Ok(QuestionDetail {
            draft,
            unsaved: false,
        })
    }
}

pub(crate) fn insert_question(
    tx: &Connection,
    parent: Option<i64>,
    title: &str,
    body: &str,
    reason: &str,
) -> Result<i64> {
    let title = valid_title(title)?;
    if let Some(parent) = parent {
        if !tx
            .prepare_cached("SELECT 1 FROM questions WHERE id=?1 AND kind='question'")?
            .exists([parent])?
        {
            return Err("找不到要添加子问题的上级问题。".into());
        }
    }
    let time = clock_ms();
    let id: i64 = tx.query_row(
        "INSERT INTO questions(parent_id,ordinal,version,created_at)
             SELECT ?1,COALESCE(MAX(ordinal),0)+1,1,?2 FROM questions WHERE parent_id IS ?1
             RETURNING id",
        params![parent, time],
        |row| row.get(0),
    )?;
    tx.execute(
        "INSERT INTO question_versions VALUES (?1,1,?2,?3,?4,?5)",
        params![id, title, body, reason, time],
    )?;
    Ok(id)
}

pub(crate) fn root_for_question(db: &Connection, id: i64) -> Result<i64> {
    db.query_row(
        "WITH RECURSIVE ancestors(id,parent_id) AS (
             SELECT id,parent_id FROM questions WHERE id=?1
             UNION SELECT q.id,q.parent_id FROM questions q
             JOIN ancestors a ON q.id=a.parent_id
         ) SELECT id FROM ancestors WHERE parent_id IS NULL",
        [id],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| "找不到这个问题所属的问题页。".into())
}

impl Store {
    pub fn question_revision(&self, id: i64, version: Option<i64>) -> Result<QuestionDraft> {
        Ok(self.db.query_row(
            "SELECT v.title,v.body,v.reason FROM questions q JOIN question_versions v
             ON v.question_id=q.id AND v.version=COALESCE(?2,q.version)
             WHERE q.id=?1",
            params![id, version],
            read_draft,
        )?)
    }

    pub fn question_draft(&self, id: i64, draft: &QuestionDraft) -> Result<bool> {
        let saved = self.question_revision(id, None)?;
        let changed = (draft.title.as_str(), draft.body.as_str())
            != (saved.title.as_str(), saved.body.as_str())
            || !draft.reason.is_empty();
        if !changed {
            self.db
                .execute("DELETE FROM question_drafts WHERE question_id=?1", [id])?;
            return Ok(false);
        }
        self.db.execute(
            "INSERT INTO question_drafts VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(question_id) DO UPDATE SET title=excluded.title,body=excluded.body,
             reason=excluded.reason,updated_at=excluded.updated_at
             WHERE title IS NOT excluded.title OR body IS NOT excluded.body OR reason IS NOT excluded.reason",
            params![id, draft.title, draft.body, draft.reason, clock_ms()],
        )?;
        Ok(true)
    }

    pub fn save_question(&mut self, id: i64, draft: &QuestionDraft) -> Result<bool> {
        let title = valid_title(&draft.title)?;
        let saved = self.question_revision(id, None)?;
        if (title, draft.body.as_str()) == (saved.title.as_str(), saved.body.as_str()) {
            return Ok(false);
        }
        let reason = draft.reason.trim();
        if reason.is_empty() {
            return Err("写下修改原因后即可保存版本。".into());
        }
        let tx = self.db.transaction()?;
        let version: i64 = tx.query_row(
            "UPDATE questions SET version=version+1 WHERE id=?1 RETURNING version",
            [id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO question_versions VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, version, title, draft.body, reason, clock_ms()],
        )?;
        tx.execute("DELETE FROM question_drafts WHERE question_id=?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn question_history(&self, id: i64) -> Result<Vec<QuestionVersion>> {
        let mut query = self.db.prepare_cached(
            "SELECT version,reason,saved_at FROM question_versions
             WHERE question_id=?1 ORDER BY version DESC",
        )?;
        let versions = query.query_map([id], |row| {
            Ok(QuestionVersion {
                version: row.get(0)?,
                reason: row.get(1)?,
                saved_at: row.get(2)?,
            })
        })?;
        Ok(versions.collect::<rusqlite::Result<_>>()?)
    }
}

pub(crate) fn insert_question_record(
    db: &Connection,
    parent: i64,
    record: &NewRecord,
) -> Result<i64> {
    if !crate::question_thoughts::ORIGINS.contains(&record.origin.as_str()) {
        return Err("请选择记录来源。".into());
    }
    let reason = if record.is_answer {
        "创建回答"
    } else {
        "创建问题"
    };
    let id = insert_question(db, Some(parent), &record.title, record.body.trim(), reason)?;
    db.execute(
        "UPDATE questions SET kind=?2,origin=?3,source=?4 WHERE id=?1",
        params![
            id,
            if record.is_answer {
                "answer"
            } else {
                "question"
            },
            record.origin,
            record.source.trim()
        ],
    )?;
    Ok(id)
}

fn valid_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 180 || title.chars().any(char::is_control) {
        return Err("问题标题须为 1 到 180 个字，写在同一行。".into());
    }
    Ok(title)
}

fn read_draft(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuestionDraft> {
    Ok(QuestionDraft {
        title: row.get(0)?,
        body: row.get(1)?,
        reason: row.get(2)?,
    })
}

pub struct Node<'a> {
    pub question: &'a Question,
    pub number: String,
    pub depth: usize,
    pub cross: Option<i64>,
}

pub fn tree(questions: &[Question]) -> Vec<Node<'_>> {
    let children = children_by_parent(questions);
    children
        .get(&None)
        .into_iter()
        .flatten()
        .flat_map(|root| page_tree(&children, root))
        .collect()
}

pub fn tree_for_page(questions: &[Question], root: i64) -> Vec<Node<'_>> {
    let children = children_by_parent(questions);
    children
        .get(&None)
        .into_iter()
        .flatten()
        .find(|question| question.id == root)
        .map_or_else(Vec::new, |root| page_tree(&children, root))
}

fn children_by_parent(questions: &[Question]) -> HashMap<Option<i64>, Vec<&Question>> {
    let mut children = HashMap::<_, Vec<_>>::new();
    for question in questions {
        children.entry(question.parent).or_default().push(question);
    }
    children
}

fn page_tree<'a>(
    children: &HashMap<Option<i64>, Vec<&'a Question>>,
    root: &'a Question,
) -> Vec<Node<'a>> {
    let mut detached: Vec<_> = children
        .get(&Some(root.id))
        .into_iter()
        .flatten()
        .filter_map(|question| question.cross_number.map(|ordinal| (ordinal, *question)))
        .collect();
    detached.sort_by_key(|&(number, _)| number);
    let mut queue: Vec<_> = detached
        .into_iter()
        .rev()
        .map(|(number, question)| Node {
            question,
            number: format!("X{number}"),
            depth: 0,
            cross: Some(question.id),
        })
        .collect();
    queue.push(Node {
        question: root,
        number: String::new(),
        depth: 0,
        cross: None,
    });
    let mut ordered = Vec::new();
    while let Some(node) = queue.pop() {
        if let Some(branches) = children.get(&Some(node.question.id)) {
            let mut sibling = 0;
            let ordinary: Vec<_> = branches
                .iter()
                .filter(|question| question.cross_number.is_none())
                .map(|question| {
                    if question.is_answer {
                        (*question, None)
                    } else {
                        sibling += 1;
                        (*question, Some(sibling))
                    }
                })
                .collect();
            for (question, ordinal) in ordinary.into_iter().rev() {
                let number = match ordinal {
                    None => "回答".to_owned(),
                    Some(ordinal) if node.number.is_empty() => ordinal.to_string(),
                    Some(ordinal) => format!("{}.{}", node.number, ordinal),
                };
                queue.push(Node {
                    question,
                    number,
                    depth: node.depth + 1,
                    cross: node.cross,
                });
            }
        }
        ordered.push(node);
    }
    ordered
}
