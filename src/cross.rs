use crate::questions::{insert_question, root_for_question};
use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE cross_questions (
             question_id INTEGER PRIMARY KEY REFERENCES questions(id),
             ordinal INTEGER NOT NULL UNIQUE CHECK (ordinal > 0)
         );
         CREATE TABLE cross_sources (
             question_id INTEGER NOT NULL REFERENCES cross_questions(question_id),
             source_id INTEGER NOT NULL REFERENCES questions(id),
             ordinal INTEGER NOT NULL,
             CHECK (question_id != source_id),
             PRIMARY KEY(question_id,source_id),
             UNIQUE(question_id,ordinal)
         ) WITHOUT ROWID;
         CREATE TABLE cross_source_versions (
             question_id INTEGER NOT NULL REFERENCES cross_questions(question_id),
             version INTEGER NOT NULL,
             source_ids TEXT NOT NULL CHECK(json_valid(source_ids)),
             FOREIGN KEY(question_id,version) REFERENCES question_versions(question_id,version),
             PRIMARY KEY(question_id,version)
         ) WITHOUT ROWID;
         PRAGMA user_version=6;
         COMMIT;",
    )?;
    Ok(())
}

impl Store {
    pub fn cross_sources(&self) -> Result<HashMap<i64, Vec<i64>>> {
        read_sources(&self.db)
    }

    pub fn related_crosses(&self, source: i64) -> Result<Vec<(i64, i64, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT q.id,x.page_ordinal,v.title FROM cross_sources s
             JOIN cross_questions x ON x.question_id=s.question_id
             JOIN questions q ON q.id=x.question_id
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             WHERE s.source_id=?1 AND NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)
             ORDER BY x.ordinal",
        )?;
        let rows = query.query_map([source], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_cross(&mut self, title: &str, sources: &[i64]) -> Result<i64> {
        let first = sources.first().ok_or("请至少选两个不同的问题。")?;
        let root = root_for_question(&self.db, *first)?;
        self.create_cross_on_page(root, title, sources)
    }

    pub fn create_cross_on_page(&mut self, root: i64, title: &str, sources: &[i64]) -> Result<i64> {
        let tx = self.db.transaction()?;
        validate(&tx, None, sources)?;
        if root_for_question(&tx, root)? != root {
            return Err("找不到交叉思考所属的问题页。".into());
        }
        let id = insert_question(&tx, Some(root), title, "", "创建交叉思考")?;
        tx.execute(
            "INSERT INTO cross_questions(question_id,ordinal,page_ordinal)
             SELECT ?1,COALESCE(MAX(x.ordinal),0)+1,
                 COALESCE(MAX(CASE WHEN q.parent_id=?2 THEN x.page_ordinal END),0)+1
             FROM cross_questions x JOIN questions q ON q.id=x.question_id",
            params![id, root],
        )?;
        write_sources(&tx, id, 1, sources)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn revise_cross(&mut self, id: i64, sources: &[i64], reason: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        let old = read_sources(&tx)?
            .remove(&id)
            .ok_or("请先选中交叉思考本身。")?;
        if same_sources(&old, sources) {
            return Ok(false);
        }
        validate(&tx, Some(id), sources)?;
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("请写下调整关联的原因。".into());
        }
        let version: i64 = tx.query_row(
            "UPDATE questions SET version=version+1 WHERE id=?1 RETURNING version",
            [id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO question_versions
             SELECT question_id,?2,title,body,?3,?4 FROM question_versions
             WHERE question_id=?1 AND version=?2-1",
            params![id, version, reason, clock_ms()],
        )?;
        write_sources(&tx, id, version, sources)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn cross_source_version(&self, id: i64, version: i64) -> Result<Option<Vec<i64>>> {
        let json: Option<String> = self.db.query_row(
            "SELECT source_ids FROM cross_source_versions WHERE question_id=?1 AND version<=?2 ORDER BY version DESC LIMIT 1",
            params![id,version], |row| row.get(0),
        ).optional()?;
        Ok(json.as_deref().map(serde_json::from_str).transpose()?)
    }
}

pub fn same_sources(first: &[i64], second: &[i64]) -> bool {
    first.len() == second.len()
        && first.iter().copied().collect::<HashSet<_>>() == second.iter().copied().collect()
}

fn read_sources(db: &Connection) -> Result<HashMap<i64, Vec<i64>>> {
    let mut query = db.prepare_cached(
        "SELECT question_id,source_id FROM cross_sources ORDER BY question_id,ordinal",
    )?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut sources = HashMap::<i64, Vec<i64>>::new();
    for row in rows {
        let (question, source) = row?;
        sources.entry(question).or_default().push(source);
    }
    Ok(sources)
}

fn write_sources(db: &Connection, id: i64, version: i64, sources: &[i64]) -> Result<()> {
    db.execute("DELETE FROM cross_sources WHERE question_id=?1", [id])?;
    let mut insert = db.prepare_cached("INSERT INTO cross_sources VALUES (?1,?2,?3)")?;
    for (index, source) in sources.iter().enumerate() {
        insert.execute(params![id, source, index + 1])?;
    }
    db.execute(
        "INSERT INTO cross_source_versions VALUES (?1,?2,?3)",
        params![id, version, serde_json::to_string(sources)?],
    )?;
    Ok(())
}

fn validate(db: &Connection, edited: Option<i64>, sources: &[i64]) -> Result<()> {
    if sources.len() < 2 || sources.iter().copied().collect::<HashSet<_>>().len() != sources.len() {
        return Err("请至少选两个不同的问题。".into());
    }
    let mut query = db.prepare_cached("SELECT id,parent_id FROM questions")?;
    let parents = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<i64, Option<i64>>>>()?;
    if sources.iter().any(|source| !parents.contains_key(source)) {
        return Err("有个关联问题已找不到，请重新选择。".into());
    }
    let Some(edited) = edited else {
        return Ok(());
    };
    let edges = read_sources(db)?;
    let owner = |source| {
        let mut next = Some(source);
        while let Some(id) = next {
            if edges.contains_key(&id) {
                return Some(id);
            }
            next = parents.get(&id).copied().flatten();
        }
        None
    };
    let mut seen = HashSet::new();
    let mut pending: Vec<_> = sources.iter().filter_map(|&id| owner(id)).collect();
    while let Some(branch) = pending.pop() {
        if branch == edited {
            return Err("交叉思考不能关联自己的子问题，也不能形成循环关联。".into());
        }
        if seen.insert(branch)
            && let Some(links) = edges.get(&branch)
        {
            pending.extend(links.iter().filter_map(|&id| owner(id)));
        }
    }
    Ok(())
}
