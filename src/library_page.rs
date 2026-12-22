//! Keep compact row numbers for paging. Only build snippets for visible results.
use super::*;
use std::collections::{HashMap, HashSet};
pub const PAGE: usize = 60;

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Filters {
    pub scope: isize,
    pub book: String,
    pub chapter: String,
    pub topic: String,
    pub after: i64,
    pub picking: bool,
}
impl Filters {
    fn bibliographic(&self) -> bool {
        !self.book.is_empty() || !self.chapter.is_empty() || !self.topic.is_empty()
    }
    pub fn active(&self) -> bool {
        self.scope != 0 || self.after > 0 || self.bibliographic()
    }
    fn accept_kind(&self, kind: &str) -> bool {
        if self.picking && matches!(kind, "article" | "manual" | "thought" | "reply") {
            return false;
        }
        let group = match kind {
            "question" | "thought" | "reply" | "manual" => 1,
            "card" => 2,
            "book" => 3,
            "board" | "named_board" => 4,
            "process" => 5,
            "highlight" | "excerpt" | "connection" => 6,
            "zotero" => 7,
            "article" => 8,
            _ => -1,
        };
        self.scope == 0 || group == self.scope
    }
}

#[derive(Default)]
struct Eligible {
    marks: HashSet<i64>,
    boards: HashSet<String>,
    named: HashSet<i64>,
    connections: HashSet<i64>,
    manual: HashSet<i64>,
}
impl Eligible {
    fn load(db: &Connection, f: &Filters, stop: &AtomicBool) -> Result<Self> {
        let mut yes = Self::default();
        if !f.bibliographic() {
            return Ok(yes);
        }
        if f.topic.is_empty() || !f.chapter.is_empty() || !f.book.is_empty() {
            // Resolve the chapter at the anchor, not the book's current reading position.
            let mut stmt=db.prepare("SELECT m.id FROM marks m JOIN books b ON m.book_id=b.id
        WHERE b.plugin_archived_at IS NULL AND m.plugin_archived_at IS NULL
        AND (?1='' OR instr(lower(b.title),lower(?1))>0)
        AND (?2='' OR instr(lower(CASE WHEN b.format='epub' THEN
            COALESCE((SELECT title FROM epub_chapter_titles WHERE book_id=m.book_id AND section=m.page),'EPUB 第 '||(m.page+1)||' 节')
            ELSE (SELECT title FROM pdf_chapters WHERE book_id=m.book_id AND start_page<=m.page ORDER BY start_page DESC LIMIT 1) END),lower(?2))>0)")?;
            for id in stmt.query_map([&f.book, &f.chapter], |r| r.get(0))? {
                check(stop)?;
                yes.marks.insert(id?);
            }
        }
        if f.topic.is_empty() {
            let mut stmt=db.prepare("SELECT id FROM question_excerpts WHERE instr(lower(book),lower(?1))>0 AND instr(lower(chapter),lower(?2))>0")?;
            for id in stmt.query_map([&f.book, &f.chapter], |r| r.get(0))? {
                check(stop)?;
                yes.manual.insert(id?);
            }
            if f.chapter.is_empty() {
                let mut stmt=db.prepare("SELECT c.id FROM board_connections c JOIN books b ON b.id=c.book_id WHERE b.plugin_archived_at IS NULL AND instr(lower(b.title),lower(?1))>0")?;
                for id in stmt.query_map([&f.book], |r| r.get(0))? {
                    check(stop)?;
                    yes.connections.insert(id?);
                }
            }
        }
        let mut stmt=db.prepare("WITH notes(book,n,body) AS (
      SELECT b.id,0,COALESCE(d.body,n.body,'') FROM books b LEFT JOIN drafts d ON d.book_id=b.id LEFT JOIN boards n ON n.book_id=b.id
      UNION ALL SELECT book_id,id,COALESCE(draft,body) FROM reading_boards WHERE plugin_archived_at IS NULL)
      SELECT book,n,body, instr(lower(b.title),lower(?1))>0 FROM notes JOIN books b ON b.id=book
      WHERE b.plugin_archived_at IS NULL AND (?2='' OR EXISTS (SELECT 1 FROM reading_note_topics t
        WHERE t.book_id=notes.book AND t.board_id=notes.n AND instr(lower(t.topic),lower(?2))>0))")?;
        let mut rows = stmt.query([&f.book, &f.topic])?;
        while let Some(r) = rows.next()? {
            check(stop)?;
            // A cross-book reference must match both fields on the same source.
            if !(f.chapter.is_empty() && r.get::<_, bool>(3)?)
                && !board::stored_reading_citations(r.get_ref(2)?.as_str()?)
                    .iter()
                    .any(|c| yes.marks.contains(&c.id))
            {
                continue;
            }
            let id: i64 = r.get(1)?;
            if id == 0 {
                yes.boards.insert(r.get(0)?);
            } else {
                yes.named.insert(id);
            }
        }
        Ok(yes)
    }
    fn allows(&self, row: &rusqlite::Row<'_>, f: &Filters, kind: &str) -> Result<bool> {
        if !f.bibliographic() {
            return Ok(true);
        }
        let id = row.get_ref(1)?.as_str()?;
        Ok(match kind {
            "board" => self.boards.contains(id),
            "named_board" => self.named.contains(&id.parse()?),
            _ if !f.topic.is_empty() => false,
            "book" => {
                f.chapter.is_empty()
                    && row
                        .get_ref(2)?
                        .as_str()?
                        .to_ascii_lowercase()
                        .contains(&f.book.to_ascii_lowercase())
            }
            "connection" => self.connections.contains(&id.parse()?),
            "manual" => self.manual.contains(&row.get(6)?),
            "process" | "highlight" | "excerpt" | "zotero" => self.marks.contains(&id.parse()?),
            _ => false,
        })
    }
}

pub(super) struct Order {
    query: Query,
    filters: Filters,
    ids: Vec<i64>,
}
const SELECT: &str = "SELECT kind,ident,title,body,extra,stamp,part,rowid,words FROM temp.material";

fn visit(
    db: &Connection,
    query: &Query,
    indexed: bool,
    stop: &AtomicBool,
    mut f: impl FnMut(i64, &rusqlite::Row<'_>) -> Result<()>,
) -> Result<()> {
    if !indexed {
        let mut seq = 0;
        for sql in SOURCES {
            let mut stmt = db.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                check(stop)?;
                seq += 1;
                f(seq, row)?;
            }
        }
        return Ok(());
    }
    let long: Vec<_> = query
        .0
        .iter()
        .filter(|w| w.chars().count() >= 3)
        .map(|w| format!("\"{w}\""))
        .collect();
    let (sql, filter) = if !long.is_empty() && (!query.1 || long.len() == query.0.len()) {
        (
            format!("{SELECT} WHERE material MATCH ?1"),
            Some(long.join(if query.1 { " OR " } else { " AND " })),
        )
    } else if !query.1 && !query.0.is_empty() {
        (
            format!("{SELECT} WHERE instr(words,?1)>0"),
            Some(query.0[0].clone()),
        )
    } else {
        (SELECT.to_string(), None)
    };
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(filter.iter()))?;
    while let Some(row) = rows.next()? {
        check(stop)?;
        f(row.get(7)?, row)?;
    }
    Ok(())
}

pub(super) fn render(
    db: &Connection,
    indexed: bool,
    q: &Query,
    f: &Filters,
    page: usize,
    cache: &mut Option<Order>,
    stop: &AtomicBool,
) -> Result<Report> {
    if cache
        .as_ref()
        .is_none_or(|c| c.query != *q || c.filters != *f)
    {
        *cache = None;
        let yes = Eligible::load(db, f, stop)?;
        let mut keys = Vec::new();
        visit(db, q, indexed, stop, |key, row| {
            let kind = row.get_ref(0)?.as_str()?;
            let stamp: i64 = row.get(5)?;
            if (f.after > 0 && stamp < f.after)
                || !f.accept_kind(kind)
                || !yes.allows(row, f, kind)?
            {
                return Ok(());
            }
            if let Some(rank) = score(row, q, indexed)? {
                keys.push((rank, stamp, -key));
            }
            Ok(())
        })?;
        keys.sort_unstable_by(|a, b| b.cmp(a));
        check(stop)?;
        *cache = Some(Order {
            query: q.clone(),
            filters: f.clone(),
            ids: keys.into_iter().map(|k| -k.2).collect(),
        });
    }
    let ids = &cache.as_ref().unwrap().ids;
    let total = ids.len();
    let page = page.min(total.saturating_sub(1) / PAGE);
    let wanted = &ids[page * PAGE..((page + 1) * PAGE).min(total)];
    let mut hits = Vec::with_capacity(wanted.len());
    if indexed {
        let mut stmt = db.prepare(&format!("{SELECT} WHERE rowid=?1"))?;
        for key in wanted {
            check(stop)?;
            let mut rows = stmt.query([key])?;
            hits.push(hit(rows.next()?.ok_or("查找结果已改变")?, q, true)?);
        }
    } else if !wanted.is_empty() {
        let mut found = HashMap::new();
        visit(db, q, false, stop, |key, row| {
            if wanted.contains(&key) {
                found.insert(key, hit(row, q, false)?);
            }
            Ok(())
        })?;
        for key in wanted {
            hits.push(found.remove(key).ok_or("查找结果已改变")?);
        }
    }
    Ok(Report { hits, total, page })
}
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::store::{Anchor, MarkKind, Store};
    #[test]
    fn crossing_index_budget_drops_stale_order_and_keeps_new_drafts_searchable() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let store = Store::open(&root)?;
        let id = store.import_book(Path::new("tests/fixtures/reading.pdf"))?;
        let index = Index::default();
        let cancelled = AtomicBool::new(false);
        let opts = Filters::default();
        let q = Query::new("索引末尾")?;
        store.draft(&id, "索引末尾的原稿")?;
        assert_eq!(index.run(&root, &q, &opts, 0, &cancelled)?.total, 1);
        store.draft(
            &id,
            &format!("{}索引末尾的新稿", "长".repeat(4 * 1024 * 1024)),
        )?;
        cancelled.store(true, Ordering::Relaxed);
        assert!(index.run(&root, &q, &opts, 0, &cancelled).is_err());
        cancelled.store(false, Ordering::Relaxed);
        let result = index.run(&root, &q, &opts, 0, &cancelled)?;
        assert_eq!(result.total, 1);
        assert!(result.hits[0].context.ends_with("索引末尾的新稿"));
        assert!(index.0.lock().unwrap().as_ref().unwrap().streaming);
        store.draft(&id, "新的段落")?;
        assert_eq!(index.run(&root, &q, &opts, 0, &cancelled)?.total, 0);
        drop((store, index));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn normalized_snippets_and_cocoa_ranges_use_the_same_offsets() -> Result<()> {
        let text = "📝引言\n🌱我们与世—界 的关\n系。";
        let source = objc2_foundation::NSString::from_str(text);
        let q = "其他、世界的关系";
        let r = match_range(&source, q).unwrap();
        assert_eq!(source.substringWithRange(r).to_string(), "世—界 的关\n系");
        let body = format!("{}{text}", "长文本".repeat(90));
        assert!(Query::new(q)?.excerpt(&body, "").contains("世—界 的关 系"));
        assert!(match_range(&source, "不存在").is_none());
        Ok(())
    }
    #[test]
    fn pages_and_compound_filters_match_both_search_paths() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut store = Store::open(&root)?;
        let id = store.import_book(Path::new("tests/fixtures/reading.pdf"))?;
        let ebook = store.import_book(Path::new("tests/fixtures/reading.epub"))?;
        for (book, title) in [(&id, "测试甲"), (&ebook, "测试乙")] {
            store
                .db
                .execute("UPDATE books SET title=?1 WHERE id=?2", [title, book])?;
        }
        store.save_pdf_chapter(&id, None, 0, "第一章")?;
        store.save_pdf_chapter(&id, None, 1, "第二章")?;
        store.db.execute(
            "INSERT OR REPLACE INTO epub_chapter_titles(book_id,section,title) VALUES(?1,0,'引言')",
            [&ebook],
        )?;
        let anchor = |page, start| Anchor {
            page,
            start,
            len: 4,
            quote: "真实文字".into(),
            rects: vec![],
        };
        let m = store.create_process_note(&id, anchor(1, 1), "同一问题")?;
        let e = store.create_process_note(&ebook, anchor(0, 0), "同一问题")?;
        let note = store.create_reading_board(&ebook, "比较")?;
        let raw = board::import_citations(
            "参考甲乙",
            &[
                (2, 3, board::Citation::reading(m.id, "甲".into())),
                (3, 4, board::Citation::reading(e.id, "乙".into())),
            ],
        )?;
        store.save_reading_note_draft(&ebook, Some(note), "比较", &raw)?;
        store.add_reading_note_topic(&ebook, Some(note), "个人思考")?;
        for i in 0..125 {
            store.add_mark(&id, MarkKind::Highlight, anchor(0, i))?;
        }
        let stop = AtomicBool::new(false);
        let qid = store.create_question(None, "如何理解这本书")?;
        let excerpt = store.create_question_excerpt(
            qid,
            &crate::question_excerpts::Excerpt {
                book: "测试甲".into(),
                chapter: "第二章".into(),
                quote: "问题引文".into(),
                interpretation: "自己写的理解".into(),
                ..Default::default()
            },
        )?;
        for stream in [false, true] {
            let index = Index::default();
            let q = Query::new("真实文字")?;
            let empty = Query(vec![], false);
            let mut f = Filters {
                scope: 6,
                ..Default::default()
            };
            let original = index.run(&root, &q, &f, 0, &stop)?;
            if stream {
                let mut guard = index.0.lock().unwrap();
                let s = guard.as_mut().unwrap();
                s.streaming = true;
                s.order = None;
            }
            let mut unique = HashSet::new();
            for i in 0..3 {
                let page = index.run(&root, &q, &f, i, &stop)?;
                assert_eq!(page.total, 125);
                assert_eq!(page.hits.len(), if i == 2 { 5 } else { 60 });
                if i == 0 {
                    assert_eq!(original.hits[0].target, page.hits[0].target);
                }
                for h in page.hits {
                    assert!(unique.insert(h.target));
                }
            }
            f = Filters {
                scope: 4,
                book: "甲".into(),
                chapter: "第二".into(),
                topic: "思考".into(),
                after: crate::store::clock_ms() - 60_000,
                ..Default::default()
            };
            let found = index.run(&root, &empty, &f, 0, &stop)?;
            assert_eq!(found.total, 1);
            assert_eq!(found.hits[0].target, Target::ReadingBoard(note));
            let manual = Filters {
                scope: 1,
                topic: String::new(),
                ..f.clone()
            };
            let answers = index.run(&root, &empty, &manual, 0, &stop)?;
            assert_eq!(answers.hits[0].section, Some(Section::Excerpt(excerpt)));
            f.chapter = "引言".into();
            assert_eq!(index.run(&root, &empty, &f, 0, &stop)?.total, 0);
            f.book = "乙".into();
            assert_eq!(index.run(&root, &empty, &f, 0, &stop)?.total, 1);
            f.scope = 5;
            f.topic.clear();
            let result = index.run(&root, &Query::new("同一问题")?, &f, 0, &stop)?;
            assert_eq!(result.total, 1);
            assert_eq!(result.hits[0].target, Target::Reading(e.id));
            f.after = i64::MAX;
            assert_eq!(index.run(&root, &empty, &f, 0, &stop)?.total, 0);
        }
        drop(store);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
