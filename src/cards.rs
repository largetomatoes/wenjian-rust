use crate::questions::insert_question;
use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PAGE_SIZE: usize = 60;

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE cards (
             id INTEGER PRIMARY KEY,
             data TEXT NOT NULL CHECK (json_valid(data)),
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX cards_recent ON cards(updated_at DESC,id DESC);
         CREATE TABLE card_drafts (
             card_id INTEGER PRIMARY KEY REFERENCES cards(id),
             data TEXT NOT NULL CHECK (json_valid(data)),
             reason TEXT NOT NULL
         );
         CREATE TABLE card_history (
             id INTEGER PRIMARY KEY,
             card_id INTEGER NOT NULL REFERENCES cards(id),
             data TEXT NOT NULL CHECK (json_valid(data)),
             reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
             saved_at INTEGER NOT NULL
         );
         CREATE INDEX card_history_time ON card_history(card_id,id DESC);
         CREATE TABLE question_card_links (
             card_id INTEGER NOT NULL REFERENCES cards(id),
             question_id INTEGER NOT NULL REFERENCES questions(id),
             linked_at INTEGER NOT NULL,
             PRIMARY KEY(card_id,question_id)
         ) WITHOUT ROWID;
         CREATE INDEX question_cards ON question_card_links(question_id,card_id);
         PRAGMA user_version=5;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Idea,
    Question,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idea => "想法",
            Self::Question => "问题",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Idea => "idea",
            Self::Question => "question",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub kind: Kind,
    pub quote: String,
    pub thought: String,
    pub source: String,
    pub tags: Vec<String>,
}

impl Content {
    pub fn is_blank(&self) -> bool {
        self.quote.trim().is_empty()
            && self.thought.trim().is_empty()
            && self.source.trim().is_empty()
            && self.tags.is_empty()
    }

    pub fn suggested_title(&self) -> String {
        [&self.thought, &self.quote]
            .into_iter()
            .flat_map(|s| s.lines())
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(120)
            .collect()
    }
}

pub fn tags(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split([',', '，', '、'])
        .map(str::trim)
        .filter(|tag| !tag.is_empty() && seen.insert(tag.to_ascii_lowercase()))
        .map(str::to_owned)
        .collect()
}

pub struct Detail {
    pub content: Content,
    pub reason: String,
    pub tracked: bool,
    pub draft: bool,
    pub created_at: i64,
}

pub struct Summary {
    pub id: i64,
    pub updated_at: i64,
    pub kind: Kind,
    pub preview: String,
    pub draft: bool,
    pub linked: bool,
}

pub struct Version {
    pub id: i64,
    pub reason: String,
    pub saved_at: i64,
}

#[derive(Default)]
pub struct Filter {
    pub kind: Option<Kind>,
    pub tag: Option<String>,
    pub text: String,
    pub linked: Option<bool>,
}

impl Store {
    pub fn create_card(&self, content: &Content) -> Result<i64> {
        if content.is_blank() {
            return Err("先写下一点内容再保存。".into());
        }
        Ok(self.db.query_row(
            "INSERT INTO cards(data,created_at,updated_at) VALUES (?1,?2,?2) RETURNING id",
            params![serde_json::to_string(content)?, clock_ms()],
            |row| row.get(0),
        )?)
    }

    pub fn card(&self, id: i64) -> Result<Detail> {
        let (data, reason, tracked, draft, created_at): (String, String, bool, bool, i64) =
            self.db.query_row(
                "SELECT COALESCE(d.data,c.data),COALESCE(d.reason,''),EXISTS(
                 SELECT 1 FROM card_history h WHERE h.card_id=c.id
             ),d.card_id IS NOT NULL,c.created_at
             FROM cards c LEFT JOIN card_drafts d ON d.card_id=c.id WHERE c.id=?1",
                [id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )?;
        Ok(Detail {
            content: serde_json::from_str(&data)?,
            reason,
            tracked,
            draft,
            created_at,
        })
    }

    pub fn edit_card(&mut self, id: i64, content: &Content, reason: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        let (previous, tracked) = committed(&tx, id)?;
        let data = serde_json::to_string(content)?;
        let draft = tracked && (data != previous || !reason.is_empty());
        if draft {
            tx.execute(
                "INSERT INTO card_drafts VALUES (?1,?2,?3)
                 ON CONFLICT(card_id) DO UPDATE SET data=excluded.data,reason=excluded.reason
                 WHERE data IS NOT excluded.data OR reason IS NOT excluded.reason",
                params![id, data, reason],
            )?;
        } else {
            tx.execute("DELETE FROM card_drafts WHERE card_id=?1", [id])?;
            if data != previous {
                tx.execute("UPDATE cards SET data=?2 WHERE id=?1", params![id, data])?;
            }
        }
        tx.execute(
            "UPDATE cards SET updated_at=?2 WHERE id=?1",
            params![id, clock_ms()],
        )?;
        tx.commit()?;
        Ok(draft)
    }

    pub fn commit_card(&mut self, id: i64) -> Result<bool> {
        let tx = self.db.transaction()?;
        let (saved, tracked) = committed(&tx, id)?;
        let draft: Option<(String, String)> = tx
            .query_row(
                "SELECT data,reason FROM card_drafts WHERE card_id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((data, reason)) = draft else {
            return Ok(false);
        };
        if !tracked {
            return Err("该卡片没有可归档的版本。".into());
        }
        if data == saved {
            tx.execute("DELETE FROM card_drafts WHERE card_id=?1", [id])?;
            tx.commit()?;
            return Ok(false);
        }
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("请写下修改原因，再保存这个版本。".into());
        }
        let time = clock_ms();
        tx.execute(
            "INSERT INTO card_history(card_id,data,reason,saved_at) VALUES (?1,?2,?3,?4)",
            params![id, data, reason, time],
        )?;
        tx.execute(
            "UPDATE cards SET data=?2,updated_at=?3 WHERE id=?1",
            params![id, data, time],
        )?;
        tx.execute("DELETE FROM card_drafts WHERE card_id=?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn attach_card(&mut self, card: i64, question: i64) -> Result<bool> {
        let tx = self.db.transaction()?;
        let linked = attach(&tx, card, question)?;
        tx.commit()?;
        Ok(linked)
    }

    pub fn promote_card(&mut self, card: i64, parent: i64, title: &str) -> Result<i64> {
        let tx = self.db.transaction()?;
        if tx
            .prepare_cached("SELECT 1 FROM card_drafts WHERE card_id=?1")?
            .exists([card])?
        {
            return Err("请先保存卡片的新版本，再创建子问题。".into());
        }
        let (data, _) = committed(&tx, card)?;
        let content: Content = serde_json::from_str(&data)?;
        if content.kind != Kind::Question {
            return Err("选择一张问题卡才能创建子问题。".into());
        }
        let question = insert_question(
            &tx,
            Some(parent),
            title,
            &content.thought,
            "由卡片加入问题图",
        )?;
        attach(&tx, card, question)?;
        tx.commit()?;
        Ok(question)
    }

    pub fn card_questions(&self, card: i64) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT question_id FROM question_card_links WHERE card_id=?1 ORDER BY linked_at,question_id",
        )?;
        let rows = query.query_map([card], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn card_count(&self) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT COUNT(*) FROM cards WHERE plugin_archived_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn page_linked_card_count(&self, page: Option<i64>) -> Result<usize> {
        Ok(self.db.query_row(
            "WITH RECURSIVE page_nodes(id) AS (
                 SELECT id FROM questions WHERE id=?1
                 UNION ALL
                 SELECT q.id FROM questions q JOIN page_nodes p ON q.parent_id=p.id
             )
             SELECT COUNT(DISTINCT l.card_id) FROM question_card_links l
             JOIN page_nodes p ON p.id=l.question_id JOIN cards c ON c.id=l.card_id WHERE c.plugin_archived_at IS NULL",
            [page],
            |row| row.get(0),
        )?)
    }

    pub fn question_cards(&self, question: i64) -> Result<Vec<Summary>> {
        let mut query = self.db.prepare_cached(
            "SELECT c.id,c.updated_at,
                 json_extract(c.data,'$.kind'),
                 substr(json_extract(c.data,'$.thought'),1,120),
                 substr(json_extract(c.data,'$.quote'),1,120),
                 substr(json_extract(c.data,'$.source'),1,120),0,1
             FROM question_card_links l JOIN cards c ON c.id=l.card_id
             WHERE l.question_id=?1 AND c.plugin_archived_at IS NULL ORDER BY l.linked_at,c.id",
        )?;
        let rows = query.query_map([question], summary)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn card_history(&self, card: i64) -> Result<Vec<Version>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,reason,saved_at FROM card_history WHERE card_id=?1 ORDER BY id DESC",
        )?;
        let rows = query.query_map([card], |row| {
            Ok(Version {
                id: row.get(0)?,
                reason: row.get(1)?,
                saved_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn card_version(&self, card: i64, version: i64) -> Result<Content> {
        let data: String = self.db.query_row(
            "SELECT data FROM card_history WHERE card_id=?1 AND id=?2",
            params![card, version],
            |row| row.get(0),
        )?;
        Ok(serde_json::from_str(&data)?)
    }

    pub fn card_tags(&self) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT DISTINCT tag.value COLLATE NOCASE FROM cards c
             LEFT JOIN card_drafts d ON d.card_id=c.id,
             json_each(COALESCE(d.data,c.data),'$.tags') tag WHERE c.plugin_archived_at IS NULL ORDER BY tag.value COLLATE NOCASE",
        )?;
        let rows = query.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn card_list(&self, filter: &Filter, before: Option<(i64, i64)>) -> Result<Vec<Summary>> {
        let mut query = self.db.prepare_cached(
            "WITH effective AS (
                 SELECT c.id,c.updated_at,COALESCE(d.data,c.data) data,d.card_id IS NOT NULL draft
                   ,EXISTS(SELECT 1 FROM question_card_links l WHERE l.card_id=c.id) linked
                 FROM cards c LEFT JOIN card_drafts d ON d.card_id=c.id
                 WHERE c.plugin_archived_at IS NULL AND (?1 IS NULL OR (c.updated_at,c.id)<(?1,?2))
             )
             SELECT id,updated_at,json_extract(data,'$.kind'),
                 substr(json_extract(data,'$.thought'),1,120),substr(json_extract(data,'$.quote'),1,120),
                 substr(json_extract(data,'$.source'),1,120),draft,linked
             FROM effective
             WHERE (?3 IS NULL OR json_extract(data,'$.kind')=?3)
               AND (?4 IS NULL OR EXISTS(SELECT 1 FROM json_each(data,'$.tags') WHERE value=?4 COLLATE NOCASE))
               AND (?5='' OR instr(lower(json_extract(data,'$.quote')),?5)>0
                 OR instr(lower(json_extract(data,'$.thought')),?5)>0
                 OR instr(lower(json_extract(data,'$.source')),?5)>0
                 OR EXISTS(SELECT 1 FROM json_each(data,'$.tags') WHERE instr(lower(value),?5)>0))
               AND (?7 IS NULL OR linked=?7)
             ORDER BY updated_at DESC,id DESC LIMIT ?6",
        )?;
        let rows = query.query_map(
            params![
                before.map(|p| p.0),
                before.map(|p| p.1),
                filter.kind.map(Kind::key),
                filter.tag,
                filter.text.trim().to_ascii_lowercase(),
                PAGE_SIZE + 1,
                filter.linked,
            ],
            summary,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn committed(db: &Connection, card: i64) -> Result<(String, bool)> {
    Ok(db.query_row(
        "SELECT data,EXISTS(SELECT 1 FROM card_history WHERE card_id=?1) FROM cards WHERE id=?1",
        [card],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

fn attach(db: &Connection, card: i64, question: i64) -> Result<bool> {
    let (saved, tracked) = committed(db, card)?;
    let time = clock_ms();
    let linked = db.execute(
        "INSERT INTO question_card_links VALUES (?1,?2,?3) ON CONFLICT(card_id,question_id) DO NOTHING",
        params![card, question, time],
    )? != 0;
    if linked && !tracked {
        db.execute(
            "INSERT INTO card_history(card_id,data,reason,saved_at) VALUES (?1,?2,'首次关联问题',?3)",
            params![card, saved, time],
        )?;
    }
    Ok(linked)
}

fn summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    let kind = match row.get::<_, String>(2)?.as_str() {
        "idea" => Kind::Idea,
        "question" => Kind::Question,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let fields = [row.get::<_, String>(3)?, row.get(4)?, row.get(5)?];
    let preview = fields
        .iter()
        .find(|field| !field.trim().is_empty())
        .map(|s| s.as_str())
        .unwrap_or("未命名卡片")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Ok(Summary {
        id: row.get(0)?,
        updated_at: row.get(1)?,
        kind,
        preview,
        draft: row.get(6)?,
        linked: row.get(7)?,
    })
}
