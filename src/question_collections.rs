use crate::questions::{NewRecord, Question};
use crate::store::{Result, Store};
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE question_collections (
             page INTEGER PRIMARY KEY REFERENCES questions(id)
         );
         CREATE TABLE question_collection_sources (
             page INTEGER NOT NULL REFERENCES question_collections(page),
             source INTEGER NOT NULL REFERENCES questions(id),
             ordinal INTEGER NOT NULL,
             PRIMARY KEY(page,source)
         ) WITHOUT ROWID;
         CREATE TABLE question_collection_positions (
             page INTEGER NOT NULL REFERENCES question_collections(page),
             question INTEGER NOT NULL REFERENCES questions(id),
             parent INTEGER REFERENCES questions(id),
             hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN(0,1)),
             CHECK(parent IS NOT question AND page<>question),
             PRIMARY KEY(page,question)
         ) WITHOUT ROWID;
         PRAGMA user_version=22;
         COMMIT;",
    )?;
    Ok(())
}

impl Store {
    pub fn is_question_collection(&self, id: i64) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM question_collections WHERE page=?1")?
            .exists([id])?)
    }

    pub fn create_question_collection(&mut self, title: &str, sources: &[i64]) -> Result<i64> {
        if sources.is_empty() {
            return Err("请至少选择一个问题页。".into());
        }
        let selected: HashSet<_> = sources.iter().copied().collect();
        if selected.len() != sources.len() {
            return Err("请每个问题页只选一次。".into());
        }
        let tx = self.db.transaction()?;
        let id = crate::questions::insert_question(&tx, None, title, "", "创建汇总问题页")?;
        tx.execute("INSERT INTO question_collections VALUES(?1)", [id])?;
        for (ordinal, root) in sources.iter().enumerate() {
            let found = tx
                .prepare_cached(
                    "SELECT 1 FROM questions q WHERE q.id=?1 AND q.parent_id IS NULL
                 AND NOT EXISTS(SELECT 1 FROM question_collections c WHERE c.page=q.id)",
                )?
                .exists([root])?;
            if !found {
                return Err("请选择已有的原问题页。".into());
            }
            tx.execute(
                "INSERT INTO question_collection_sources VALUES(?1,?2,?3)",
                params![id, root, ordinal],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn collection_projection(
        &self,
        page: i64,
        questions: &[Question],
    ) -> Result<Option<Vec<Question>>> {
        if !self.is_question_collection(page)? {
            return Ok(None);
        }
        let mut roots = self.db.prepare_cached(
            "SELECT source FROM question_collection_sources WHERE page=?1 ORDER BY ordinal",
        )?;
        let wanted = roots
            .query_map([page], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut changes = self.db.prepare_cached(
            "SELECT question,parent,hidden FROM question_collection_positions WHERE page=?1",
        )?;
        let changes = changes
            .query_map([page], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    (row.get::<_, Option<i64>>(1)?, row.get::<_, bool>(2)?),
                ))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let mut kids = HashMap::<i64, Vec<&Question>>::new();
        let by_id: HashMap<_, _> = questions.iter().map(|q| (q.id, q)).collect();
        for q in questions {
            if let Some(parent) = q.parent {
                kids.entry(parent).or_default().push(q);
            }
        }
        let mut included = Vec::new();
        let mut queued = wanted.iter().rev().copied().collect::<Vec<_>>();
        let mut expanded = HashSet::new();
        while let Some(id) = queued.pop() {
            if !expanded.insert(id) {
                continue;
            }
            let Some(q) = by_id.get(&id) else {
                continue;
            };
            let mut entry = (*q).clone();
            if entry.parent.is_none() {
                entry.parent = Some(page);
            }
            included.push(entry);
            queued.extend(
                kids.get(&id)
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|child| child.id),
            );
        }
        let root = by_id.get(&page).ok_or("找不到汇总问题页。")?;
        let mut output = vec![(*root).clone()];
        let mut queued = kids
            .get(&page)
            .into_iter()
            .flatten()
            .rev()
            .map(|q| q.id)
            .collect::<Vec<_>>();
        while let Some(id) = queued.pop() {
            if !expanded.insert(id) {
                continue;
            }
            let Some(q) = by_id.get(&id) else {
                continue;
            };
            included.push((*q).clone());
            queued.extend(
                kids.get(&id)
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|child| child.id),
            );
        }
        let mut next_cross = 0;
        for item in &mut included {
            if item.cross_number.is_some() {
                next_cross += 1;
                item.cross_number = Some(next_cross);
                item.parent = Some(page);
            } else if let Some((Some(parent), _)) = changes.get(&item.id) {
                item.parent = Some(*parent);
            }
        }
        let parent: HashMap<_, _> = included.iter().map(|q| (q.id, q.parent)).collect();
        for entry in included {
            let mut cursor = Some(entry.id);
            let mut seen = HashSet::new();
            let mut visible = false;
            while let Some(id) = cursor {
                if id == page {
                    visible = true;
                    break;
                }
                if !seen.insert(id) || changes.get(&id).is_some_and(|(_, hidden)| *hidden) {
                    break;
                }
                cursor = parent.get(&id).copied().flatten();
            }
            if visible {
                output.push(entry);
            }
        }
        // Ordinals are per occurrence on this page; original ordinals remain in the store.
        for (ordinal, item) in output.iter_mut().enumerate() {
            item.ordinal = ordinal + 1;
        }
        Ok(Some(output))
    }

    pub fn place_collection_question(&self, page: i64, question: i64, parent: i64) -> Result<()> {
        let all = self.questions()?;
        let visible = self
            .collection_projection(page, &all)?
            .ok_or("请先打开汇总问题页。")?;
        let source = visible
            .iter()
            .find(|q| q.id == question)
            .ok_or("这个问题当前不在汇总页。")?;
        if source.id == page || source.cross_number.is_some() || question == parent {
            return Err("请选择这个问题的新上层。".into());
        }
        let destination = visible
            .iter()
            .find(|q| q.id == parent)
            .ok_or("这个上层问题当前不在汇总页。")?;
        if destination.is_answer {
            return Err("不能放到回答下面。".into());
        }
        let map: HashMap<_, _> = visible.iter().map(|q| (q.id, q.parent)).collect();
        let mut root = Some(parent);
        while let Some(id) = root {
            if id == question {
                return Err("不能把问题移到自己的子问题下面。".into());
            }
            root = map.get(&id).copied().flatten();
        }
        self.db.execute(
            "INSERT INTO question_collection_positions(page,question,parent,hidden) VALUES(?1,?2,?3,0)
             ON CONFLICT(page,question) DO UPDATE SET parent=excluded.parent,hidden=0",
            params![page, question, parent],
        )?;
        Ok(())
    }

    pub fn hide_collection_question(&self, page: i64, question: i64) -> Result<()> {
        let Some(visible) = self.collection_projection(page, &self.questions()?)? else {
            return Ok(());
        };
        if question == page || !visible.iter().any(|q| q.id == question) {
            return Err("这个问题当前不在汇总页。".into());
        }
        self.db.execute(
            "INSERT INTO question_collection_positions(page,question,parent,hidden) VALUES(?1,?2,NULL,1)
             ON CONFLICT(page,question) DO UPDATE SET hidden=1", params![page,question],
        )?;
        Ok(())
    }

    pub fn create_collection_record(
        &mut self,
        page: i64,
        parent: i64,
        record: &NewRecord,
    ) -> Result<i64> {
        let visible = self
            .collection_projection(page, &self.questions()?)?
            .ok_or("请先打开汇总问题页。")?;
        if !visible
            .iter()
            .any(|item| item.id == parent && !item.is_answer)
        {
            return Err("请选择汇总页中的一个上层问题。".into());
        }
        let tx = self.db.transaction()?;
        let id = crate::questions::insert_question_record(&tx, page, record)?;
        if parent != page {
            tx.execute(
                "INSERT INTO question_collection_positions(page,question,parent,hidden) VALUES(?1,?2,?3,0)",
                params![page,id,parent],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }
}
