//! Read effective drafts on demand. A citation is identified by its stored target, never by a label.
use crate::{
    board_format::{FORMAT, Part},
    library_search::Target,
    store::{Result, Store},
};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub enum Owner {
    Mark(i64),
    Connection(i64),
}

impl Owner {
    pub fn linked(self, s: &Store) -> Result<Vec<i64>> {
        match self {
            Self::Mark(id) => s.reading_questions(id),
            Self::Connection(id) => s.connection_questions(id),
        }
    }

    pub fn replace(self, s: &Store, picked: &[i64]) -> Result<()> {
        let tx = s.db.unchecked_transaction()?;
        let old = self.linked(s)?;
        let visible: HashSet<_> = s.questions()?.into_iter().map(|q| q.id).collect();
        if picked.iter().any(|id| !visible.contains(id)) {
            return Err("问题有变化，请重新选择。".into());
        }
        let mark = match self {
            Self::Mark(id) => Some(s.process_note_root(id)?),
            _ => None,
        };
        for q in old
            .iter()
            .filter(|q| visible.contains(q) && !picked.contains(q))
        {
            match self {
                Self::Mark(_)=>s.db.execute("DELETE FROM question_reading_links WHERE mark_id=?1 AND question_id=?2",rusqlite::params![mark,q])?,
                Self::Connection(id)=>s.db.execute("DELETE FROM board_connection_questions WHERE connection_id=?1 AND question_id=?2",rusqlite::params![id,q])?,
            };
        }
        for &q in picked.iter().filter(|q| !old.contains(q)) {
            if let Self::Connection(id) = self {
                s.link_connection(id, q)?;
            } else {
                s.db.execute("INSERT OR IGNORE INTO question_reading_links(question_id,mark_id,linked_at) VALUES (?1,?2,?3)",rusqlite::params![q,mark,crate::store::clock_ms()])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
fn destinations(s: &Store, id: i64) -> Result<Vec<(String, Target)>> {
    find(s, id, || Ok(()))
}

pub fn find(s: &Store, id: i64, check: impl Fn() -> Result<()>) -> Result<Vec<(String, Target)>> {
    check()?;
    let mut out = Vec::new();
    let mut related = HashSet::<i64>::new();
    // The reader may create distinct highlighter and excerpt records for the same selection.
    let mut q=s.db.prepare_cached("WITH matching AS (
        SELECT m.id FROM marks a JOIN marks m ON m.book_id=a.book_id AND m.page=a.page
        AND m.start=a.start AND m.length=a.length AND m.quote=a.quote AND (a.start<2147483647 OR m.id=a.id)
        WHERE a.id=?1 AND m.plugin_archived_at IS NULL AND a.plugin_archived_at IS NULL
    ), roots AS (SELECT DISTINCT COALESCE(p.note_id,g.root_id,t.id) root FROM matching t
        LEFT JOIN process_note_at_mark p ON p.mark_id=t.id LEFT JOIN mark_segments g ON g.mark_id=t.id)
    SELECT m.id FROM marks m JOIN books b ON b.id=m.book_id WHERE m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL
      AND (m.id IN (SELECT root FROM roots) OR m.id IN (SELECT mark_id FROM process_note_sources WHERE note_id IN (SELECT root FROM roots))
        OR m.id IN (SELECT mark_id FROM mark_segments WHERE root_id IN (SELECT root FROM roots)))")?;
    for r in q.query_map([id], |r| r.get(0))? {
        related.insert(r?);
    }
    if related.is_empty() {
        return Ok(out);
    }
    check()?;
    let mut qs = HashSet::new();
    for &mark in &related {
        qs.extend(s.reading_questions(mark)?);
    }
    for node in crate::questions::tree(&s.questions()?) {
        if qs.contains(&node.question.id) {
            out.push((
                format!("问题 · {} {}", node.number, node.question.title),
                Target::Question(node.question.id),
            ));
        }
    }
    let mut connections = HashSet::new();
    let mut q=s.db.prepare_cached("SELECT c.id,v.title,v.sources FROM board_connections c
        JOIN board_connection_versions v ON c.id=v.connection_id AND c.version=v.version
        JOIN books b ON b.id=c.book_id WHERE b.plugin_archived_at IS NULL ORDER BY v.saved_at DESC,c.id")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        check()?;
        let ids: Vec<i64> = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
        if ids.iter().any(|id| related.contains(id)) {
            let key = row.get(0)?;
            connections.insert(key);
            out.push((
                format!("摘录联系 · {}", row.get_ref(1)?.as_str()?),
                Target::Connection(key),
            ));
        }
    }
    let mut q=s.db.prepare_cached("SELECT b.id,0,b.title,COALESCE(NULLIF(b.reading_note_title,''),'随读笔记'),COALESCE(d.body,n.body)
        FROM books b LEFT JOIN drafts d ON b.id=d.book_id LEFT JOIN boards n ON b.id=n.book_id
        WHERE b.plugin_archived_at IS NULL AND substr(COALESCE(d.body,n.body),1,length(?1))=?1
        UNION ALL SELECT b.id,n.id,b.title,COALESCE(NULLIF(n.title,''),'未命名笔记'),COALESCE(n.draft,n.body)
        FROM reading_boards n JOIN books b ON n.book_id=b.id WHERE b.plugin_archived_at IS NULL AND n.plugin_archived_at IS NULL
        AND substr(COALESCE(n.draft,n.body),1,length(?1))=?1
        UNION ALL SELECT '',id,'',COALESCE(NULLIF(title,''),'未命名文稿'),body FROM articles
        WHERE plugin_archived_at IS NULL AND substr(body,1,length(?1))=?1")?;
    let mut rows = q.query([FORMAT])?;
    while let Some(row) = rows.next()? {
        check()?;
        let raw = row.get_ref(4)?.as_str()?;
        let Ok(parts) = serde_json::from_str::<Vec<Part>>(&raw[FORMAT.len()..]) else {
            continue;
        };
        let found = parts.iter().any(|part| match part {
            Part::Citation(c) => match &c.target {
                None => related.contains(&c.id),
                Some(Target::Reading(mark)) => related.contains(mark),
                Some(Target::Connection(key)) => connections.contains(key),
                _ => false,
            },
            _ => false,
        });
        if !found {
            continue;
        }
        let book = row.get_ref(0)?.as_str()?;
        let key = row.get(1)?;
        let name = row.get_ref(3)?.as_str()?;
        if book.is_empty() {
            out.push((format!("文稿 · {name}"), Target::Article(key)))
        } else {
            let label = format!("笔记 · {name} · 《{}》", row.get_ref(2)?.as_str()?);
            out.push((
                label,
                if key == 0 {
                    Target::Board(book.to_owned())
                } else {
                    Target::ReadingBoard(key)
                },
            ));
        }
    }
    Ok(out)
}

#[test]
fn searches_real_sections_and_follows_visible_citations() -> Result<()> {
    use crate::{
        board_format::{Citation, import_citations},
        library_search::{Query, Section, search},
        store::{Anchor, MarkKind},
    };
    use std::{path::Path, sync::atomic::AtomicBool};
    let root = std::env::temp_dir().join(format!("wenjian-links-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut s = Store::open(&root)?;
        let book = s.import_book(Path::new("tests/fixtures/reading.pdf"))?;
        let q = s.create_question(None, "思考原点")?;
        let child = s.create_question(Some(q), "子问题")?;
        let t = s.add_question_thought(
            child,
            &crate::question_thoughts::Draft {
                body: "荧光矿石".into(),
                ..Default::default()
            },
        )?;
        s.save_question_thought_reply(child, t, "河岸沉积")?;
        let excerpt = s.create_question_excerpt(
            q,
            &crate::question_excerpts::Excerpt {
                book: "本章".into(),
                quote: "未加工的引文".into(),
                interpretation: "思考含义".into(),
                ..Default::default()
            },
        )?;
        let lookup = |term: &str| search(&root, &Query::new(term)?, &AtomicBool::new(false));
        for (term, part) in [
            ("荧光矿石", Section::Thought(t)),
            ("河岸沉积", Section::Thought(t)),
            ("未加工的引文", Section::Excerpt(excerpt)),
        ] {
            let found = lookup(term)?;
            assert_eq!(found.hits.len(), 1);
            assert_eq!(found.hits[0].section, Some(part));
        }
        let anchor = Anchor {
            page: 0,
            start: 0,
            len: 6,
            quote: "Page 1".into(),
            rects: vec![],
        };
        let high = s.add_mark(&book, MarkKind::Highlight, anchor.clone())?;
        let mark = s.add_mark(&book, MarkKind::Excerpt, anchor.clone())?;
        let other = s.add_mark(&book, MarkKind::Highlight, Anchor { page: 1, ..anchor })?;
        let m = Owner::Mark(high.id);
        m.replace(&s, &[q, child])?;
        assert!(m.replace(&s, &[q, 123456]).is_err());
        assert_eq!(m.linked(&s)?.len(), 2);
        m.replace(&s, &[child])?;
        let body = import_citations(
            "aabb",
            &[
                (0, 2, Citation::reading(mark.id, "引文".into())),
                (2, 4, Citation::reading(mark.id, "引文".into())),
            ],
        )?;
        let note = s.blank_reading_board(&book)?;
        s.save_reading_note_draft(&book, Some(note), "光谱成因", &body)?;
        let article = s.new_article()?;
        let mut citation = Citation::reading(mark.id, "引文".into());
        citation.target = Some(Target::Reading(mark.id));
        s.save_article(
            article,
            "文章",
            &import_citations("abc", &[(0, 3, citation)])?,
        )?;
        let found = destinations(&s, high.id)?;
        assert_eq!(found.len(), 3);
        for target in [
            Target::Question(child),
            Target::Article(article),
            Target::ReadingBoard(note),
        ] {
            assert!(found.iter().any(|(_, t)| *t == target));
        }
        assert!(destinations(&s, other.id)?.is_empty());
        assert_eq!(lookup("光谱成因")?.hits.len(), 1);
        crate::plugin_archive::archive_board(&s, &book, Some(note))?;
        assert!(lookup("光谱成因")?.hits.is_empty());
        assert!(
            s.save_reading_note_draft(&book, Some(note), "误改", "草稿")
                .is_err()
        );
        assert_eq!(destinations(&s, high.id)?.len(), 2);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    result
}
