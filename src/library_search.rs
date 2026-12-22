#[path = "library_page.rs"]
mod paging;
use crate::board;
use crate::store::{DATABASE, Result};
pub use paging::Filters;
#[allow(unused_imports)]
pub use paging::PAGE;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::Duration;

#[derive(Clone, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "id")]
pub enum Target {
    Book(String),
    Board(String),
    ReadingBoard(i64),
    Question(i64),
    Card(i64),
    Reading(i64),
    Connection(i64),
    Article(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Thought(i64),
    Excerpt(i64),
}

pub struct Hit {
    pub section: Option<Section>,
    pub target: Target,
    pub label: &'static str,
    pub title: String,
    pub context: String,
    pub stamp: i64,
}

pub struct Report {
    pub hits: Vec<Hit>,
    pub total: usize,
    pub page: usize,
}

#[derive(Clone, Default)]
pub struct Index(Arc<Mutex<Option<Session>>>);

struct Session {
    db: Connection,
    version: i64,
    streaming: bool,
    order: Option<paging::Order>,
    root: PathBuf,
}
const SOURCES: [&str; 9] = [
    BOOKS,
    BOARDS,
    NAMED_BOARDS,
    QUESTIONS,
    THINKING,
    CARDS,
    READING,
    ARTICLES,
    CONNECTIONS,
];

impl Index {
    // Private, disposable search acceleration. No extra copy of the reader's
    // texts on disk. Only the worker holds the connection during a query.
    fn run(
        &self,
        root: &Path,
        query: &Query,
        filters: &Filters,
        page: usize,
        stop: &AtomicBool,
    ) -> Result<Report> {
        let mut guard = self.0.lock().map_err(|_| "查找服务已停止。")?;
        check(stop)?;
        let mut stream = false;
        loop {
            check(stop)?;
            if guard.as_ref().is_none_or(|s| s.root != root) {
                let db = Connection::open_with_flags(
                    root.join(DATABASE),
                    OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?;
                db.busy_timeout(Duration::from_millis(600))?;
                db.execute_batch("PRAGMA temp_store=MEMORY;")?;
                *guard = Some(Session {
                    db,
                    version: -1,
                    streaming: stream,
                    order: None,
                    root: root.into(),
                });
            }
            let session = guard.as_mut().unwrap();
            let tx = session.db.transaction()?;
            let version: i64 = tx.query_row("PRAGMA main.data_version", [], |r| r.get(0))?;
            if session.version != version {
                session.order = None;
                if !session.streaming {
                    let built = build_index(&tx, stop);
                    if !matches!(built, Ok(true)) {
                        // Replacing a virtual table and rolling it back can abort
                        // pending statements. Retire this disposable connection
                        // before reading the library again in streaming mode.
                        drop(tx);
                        *guard = None;
                        check(stop)?;
                        if cfg!(debug_assertions)
                            && let Err(e) = built
                        {
                            eprintln!("本地索引未启用：{e}");
                        }
                        stream = true;
                        continue;
                    }
                }
            }
            let out = paging::render(
                &tx,
                !session.streaming,
                query,
                filters,
                page,
                &mut session.order,
                stop,
            )?;
            tx.commit()?;
            session.version = version;
            return Ok(out);
        }
    }
}

fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err("查找已取消。".into())
    } else {
        Ok(())
    }
}

fn build_index(db: &Connection, stop: &AtomicBool) -> Result<bool> {
    db.execute_batch("DROP TABLE IF EXISTS temp.material;
        CREATE VIRTUAL TABLE temp.material USING fts5(words, kind UNINDEXED,ident UNINDEXED,
        title UNINDEXED,body UNINDEXED,extra UNINDEXED,stamp UNINDEXED,part UNINDEXED, tokenize='trigram');")?;
    let mut put = db.prepare("INSERT INTO temp.material VALUES(?1,?2,?3,?4,?5,?6,?7,?8)")?;
    let mut size = 0usize;
    for sql in SOURCES {
        let mut stmt = db.prepare(sql)?;
        let has_part = stmt.column_count() > 6;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            check(stop)?;
            let kind = row.get_ref(0)?.as_str()?;
            let title = row.get_ref(2)?.as_str()?;
            let body = body_text(kind, row.get_ref(3)?.as_str()?);
            let extra = row.get_ref(4)?.as_str()?;
            size += title.len() + body.len() + extra.len() + 128;
            if size > 12 * 1024 * 1024 {
                return Ok(false);
            }
            let part: Option<i64> = if has_part { row.get(6)? } else { None };
            put.execute(rusqlite::params![
                format!("{} {} {}", fold(title), fold(&body), fold(extra)),
                kind,
                row.get_ref(1)?.as_str()?,
                title,
                body.as_ref(),
                extra,
                row.get::<_, i64>(5)?,
                part
            ])?;
        }
    }
    Ok(true)
}

pub struct Job {
    receiver: Receiver<Result<Report>>,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    pub fn start(
        root: PathBuf,
        query: &str,
        filters: Filters,
        page: usize,
        any: bool,
        index: Index,
    ) -> Result<Self> {
        let mut query = if (filters.picking || filters.active()) && query.trim().is_empty() {
            Query(Vec::new(), false)
        } else {
            Query::new(query)?
        };
        query.1 = any;
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("wenjian-library-search".into())
            .spawn(move || {
                let _ = sender.send(index.run(&root, &query, &filters, page, &stop));
            })?;
        Ok(Self {
            receiver,
            cancelled,
        })
    }

    #[cfg(target_os = "macos")]
    pub fn destinations(root: PathBuf, id: i64) -> Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("wenjian-cited-by".into())
            .spawn(move || {
                let result = (|| -> Result<Report> {
                    let store = crate::store::Store::open_existing_read_only(&root)?;
                    let read = store.db.unchecked_transaction()?;
                    let entries = crate::backlinks::find(&store, id, || check(&stop))?;
                    read.commit()?;
                    let hits: Vec<_> = entries
                        .into_iter()
                        .map(|(line, target)| {
                            let label = match &target {
                                Target::Question(_) => "问题",
                                Target::Article(_) => "文稿",
                                Target::Connection(_) => "摘录联系",
                                _ => "阅读笔记",
                            };
                            let title = line
                                .split_once(" · ")
                                .map_or(line.as_str(), |(_, name)| name);
                            Hit {
                                target,
                                section: None,
                                label,
                                title: one_line(title),
                                context: String::new(),
                                stamp: 0,
                            }
                        })
                        .collect();
                    Ok(Report {
                        total: hits.len(),
                        page: 0,
                        hits,
                    })
                })();
                let _ = sender.send(result);
            })?;
        Ok(Self {
            receiver,
            cancelled,
        })
    }

    pub fn poll(&self) -> Option<Result<Report>> {
        match self.receiver.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("查找已中断，请重试。".into())),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Query(Vec<String>, bool);

impl Query {
    pub fn new(text: &str) -> Result<Self> {
        if text.chars().count() > 160 {
            return Err("请把搜索词缩短到 160 字以内。".into());
        }
        let words: Vec<_> = text
            .split(|c: char| c.is_whitespace() || "，,、；;".contains(c))
            .map(fold)
            .filter(|word| !word.is_empty())
            .collect();
        if words.is_empty() {
            return Err("请输入要查找的文字。".into());
        }
        Ok(Self(words, false))
    }

    fn rank(&self, title: &str, body: &str, extra: &str) -> Option<usize> {
        let title = fold(title);
        if title.is_empty() && body.is_empty() && extra.is_empty() {
            return None;
        }
        let body = fold(body);
        let extra = fold(extra);
        self.rank_folded(&title, &body, &extra)
    }

    fn rank_folded(&self, title: &str, body: &str, extra: &str) -> Option<usize> {
        let mut score = 0;
        let mut matched = 0;
        for word in &self.0 {
            if title.starts_with(word) {
                score += 4;
            } else if title.contains(word) {
                score += 3;
            } else if body.contains(word) {
                score += 2;
            } else if extra.contains(word) {
                score += 1;
            } else if self.1 {
                continue;
            } else {
                return None;
            }
            matched += 1;
        }
        if matched == 0 && !self.0.is_empty() {
            return None;
        }
        Some(matched * 1000 + score)
    }

    // Map a normalized hit back to its original UTF-8 boundaries. No
    // per-character offset table is retained for long manuscripts.
    fn span(&self, text: &str) -> Option<std::ops::Range<usize>> {
        if self.0.is_empty() {
            return None;
        }
        let normalized = fold(text);
        let (start, end) = self.0.iter().find_map(|word| {
            normalized
                .find(word)
                .map(|start| (start, start + word.len()))
        })?;
        let mut original = None;
        let mut offset = 0;
        for (byte, ch) in text.char_indices() {
            if !ch.is_alphanumeric() {
                continue;
            }
            if offset == start {
                original = Some(byte);
            }
            offset += ch.len_utf8();
            if offset == end {
                return Some(original?..byte + ch.len_utf8());
            }
        }
        None
    }

    fn excerpt(&self, body: &str, extra: &str) -> String {
        let context = [body, extra]
            .into_iter()
            .find_map(|text| self.span(text).map(|r| text.split_at(r.start)));
        if let Some((before, tail)) = context {
            let start = before
                .char_indices()
                .rev()
                .nth(22)
                .map_or(0, |(index, _)| index);
            let right: String = tail.chars().take(82).collect();
            return one_line(&format!(
                "{}{}{right}",
                if start == 0 { "" } else { "…" },
                &before[start..]
            ));
        }
        one_line(
            &[body, extra]
                .into_iter()
                .find(|t| !t.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(104)
                .collect::<String>(),
        )
    }
}

#[cfg(target_os = "macos")]
pub fn match_range(
    text: &objc2_foundation::NSString,
    query: &str,
) -> Option<objc2_foundation::NSRange> {
    let q = Query::new(query).ok()?;
    let body = text.to_string();
    let span = q.span(&body)?;
    Some(objc2_foundation::NSRange::new(
        body[..span.start].encode_utf16().count(),
        body[span].encode_utf16().count(),
    ))
}

fn fold(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

const BOOKS: &str = "SELECT 'book',b.id,b.title,b.author,COALESCE(f.name,''),b.imported_at
    FROM books b LEFT JOIN book_folders f ON f.id=b.folder_id AND f.plugin_archived_at IS NULL
    WHERE b.plugin_archived_at IS NULL";
const BOARDS: &str =
    "SELECT 'board',b.id,COALESCE(NULLIF(b.reading_note_title,''),b.title),COALESCE(d.body,n.body,''),
        b.title || ' ' || COALESCE((SELECT group_concat(topic,' ') FROM reading_note_topics WHERE book_id=b.id AND board_id=0),''),
        COALESCE(d.updated_at,n.saved_at,b.imported_at)
     FROM books b LEFT JOIN drafts d ON d.book_id=b.id LEFT JOIN boards n ON n.book_id=b.id
     WHERE b.plugin_archived_at IS NULL AND (b.reading_note_title<>'' OR d.book_id IS NOT NULL OR n.book_id IS NOT NULL)";
const NAMED_BOARDS: &str =
    "SELECT 'named_board',CAST(n.id AS TEXT),n.title,COALESCE(n.draft,n.body),b.title || ' ' ||
     COALESCE((SELECT group_concat(topic,' ') FROM reading_note_topics WHERE book_id=n.book_id AND board_id=n.id),''),n.updated_at
     FROM reading_boards n JOIN books b ON b.id=n.book_id
     WHERE n.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL";
const QUESTIONS: &str =
    "SELECT 'question',CAST(q.id AS TEXT),COALESCE(d.title,v.title),COALESCE(d.body,v.body),'',COALESCE(d.updated_at,v.saved_at)
     FROM questions q JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
     LEFT JOIN question_drafts d ON d.question_id=q.id
     WHERE NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)";
const THINKING: &str =
    "WITH active AS (SELECT q.id,v.title FROM questions q JOIN question_versions v
      ON v.question_id=q.id AND v.version=q.version WHERE NOT EXISTS (SELECT 1 FROM archived_questions WHERE id=q.id))
     SELECT 'thought',CAST(q.id AS TEXT),q.title,t.body,t.origin || ' ' || t.reason,t.created_at,t.id
     FROM question_thoughts t JOIN active q ON q.id=t.question_id
     UNION ALL SELECT 'reply',CAST(q.id AS TEXT),q.title,r.body,'',r.created_at,t.id
     FROM question_thought_replies r JOIN question_thoughts t ON t.id=r.thought_id JOIN active q ON q.id=t.question_id
     UNION ALL SELECT 'manual',CAST(q.id AS TEXT),q.title,e.interpretation,
     e.book || ' ' || e.author || ' ' || e.chapter || ' ' || e.locator || ' ' || e.quote,e.created_at,e.id
     FROM question_excerpts e JOIN active q ON q.id=e.question_id";
const CARDS: &str =
    "WITH effective AS (SELECT c.id,c.updated_at,COALESCE(d.data,c.data) data
     FROM cards c LEFT JOIN card_drafts d ON d.card_id=c.id WHERE c.plugin_archived_at IS NULL)
     SELECT 'card',CAST(id AS TEXT),json_extract(data,'$.source'),
        json_extract(data,'$.thought'),
        json_extract(data,'$.quote') || ' ' || json_extract(data,'$.tags'),updated_at FROM effective";
const READING: &str =
    "SELECT CASE WHEN p.mark_id IS NOT NULL THEN 'process' WHEN z.mark_id IS NOT NULL THEN 'zotero' WHEN m.kind=1 THEN 'excerpt' ELSE 'highlight' END,
      CAST(m.id AS TEXT),b.title,COALESCE(p.body,NULLIF(z.comment,''),m.quote),
      CASE WHEN p.mark_id IS NOT NULL OR z.mark_id IS NOT NULL THEN m.quote ELSE '' END,COALESCE(p.updated_at,m.created_at)
     FROM marks m JOIN books b ON b.id=m.book_id LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
       LEFT JOIN zotero_annotations z ON z.mark_id=m.id
     WHERE m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL";
const ARTICLES: &str = "SELECT 'article',CAST(id AS TEXT),title,body,'',updated_at FROM articles WHERE plugin_archived_at IS NULL";
const CONNECTIONS: &str =
    "SELECT 'connection',CAST(c.id AS TEXT),v.title,v.body,b.title || ' ' || v.reason,v.saved_at
     FROM board_connections c JOIN board_connection_versions v ON v.connection_id=c.id AND v.version=c.version
     JOIN books b ON b.id=c.book_id WHERE b.plugin_archived_at IS NULL";

pub fn search(root: &Path, query: &Query, stop: &AtomicBool) -> Result<Report> {
    let mut connection =
        Connection::open_with_flags(root.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.busy_timeout(Duration::from_millis(600))?;
    let db = connection.transaction()?;
    let mut hits = Vec::new();
    for sql in SOURCES {
        let mut statement = db.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            check(stop)?;
            if let Some(rank) = score(row, query, false)? {
                hits.push(((rank, row.get(5)?), hit(row, query, false)?));
            }
        }
    }
    db.commit()?;
    Ok(finish(hits))
}

fn finish(mut all: Vec<((usize, i64), Hit)>) -> Report {
    all.sort_by(|a, b| b.0.cmp(&a.0));
    Report {
        total: all.len(),
        page: 0,
        hits: all.into_iter().map(|(_, hit)| hit).collect(),
    }
}

fn body_text<'a>(category: &str, raw: &'a str) -> std::borrow::Cow<'a, str> {
    if matches!(category, "board" | "named_board" | "article") {
        board::searchable_text(raw)
    } else {
        raw.into()
    }
}

fn score(row: &rusqlite::Row<'_>, query: &Query, indexed: bool) -> Result<Option<usize>> {
    let category = row.get_ref(0)?.as_str()?;

    let title = row.get_ref(2)?.as_str()?;
    let raw = row.get_ref(3)?.as_str()?;
    let body = if indexed {
        raw.into()
    } else {
        body_text(category, raw)
    };
    let extra = row.get_ref(4)?.as_str()?;
    if category == "board" && body.trim().is_empty() && extra.trim() == title {
        return Ok(None);
    }
    if query.0.is_empty() {
        // With only filters, include matching individual excerpts and thoughts.
        // Material picking has already excluded nested sections.
        return Ok(Some(0));
    }
    let rank = if indexed {
        // fold() drops whitespace, leaving exactly two field separators.
        let words = row.get_ref(8)?.as_str()?;
        let (t, rest) = words.split_once(' ').ok_or("查找索引缺少标题")?;
        let (b, e) = rest.split_once(' ').ok_or("查找索引缺少正文")?;
        query.rank_folded(t, b, e)
    } else {
        query.rank(title, &body, extra)
    };
    let Some(score) = rank else { return Ok(None) };
    if matches!(category, "thought" | "reply" | "manual")
        && query.rank(title, "", "").is_some()
        && query.rank("", &body, extra).is_none()
    {
        return Ok(None);
    }
    Ok(Some(score))
}

fn hit(row: &rusqlite::Row<'_>, query: &Query, indexed: bool) -> Result<Hit> {
    let category = row.get_ref(0)?.as_str()?;
    let id = row.get_ref(1)?.as_str()?;
    let title = row.get_ref(2)?.as_str()?;
    let raw = row.get_ref(3)?.as_str()?;
    let body = if indexed {
        raw.into()
    } else {
        body_text(category, raw)
    };
    let extra = row.get_ref(4)?.as_str()?;
    let section = match category {
        "thought" | "reply" => Some(Section::Thought(row.get(6)?)),
        "manual" => Some(Section::Excerpt(row.get(6)?)),
        _ => None,
    };
    let (_, label, target) = match category {
        "thought" => (9, "后来想到的", Target::Question(id.parse()?)),
        "reply" => (10, "思考回答", Target::Question(id.parse()?)),
        "manual" => (11, "问题摘录", Target::Question(id.parse()?)),
        "book" => (0, "书籍", Target::Book(id.into())),
        "board" => (1, "笔记板", Target::Board(id.into())),
        "named_board" => (1, "阅读笔记", Target::ReadingBoard(id.parse()?)),
        "question" => (2, "问题", Target::Question(id.parse()?)),
        "card" => (3, "卡片", Target::Card(id.parse()?)),
        "process" => (4, "过程笔记", Target::Reading(id.parse()?)),
        "excerpt" => (5, "摘录", Target::Reading(id.parse()?)),
        "zotero" => (6, "Zotero 批注", Target::Reading(id.parse()?)),
        "article" => (7, "文稿", Target::Article(id.parse()?)),
        "connection" => (8, "摘录联系", Target::Connection(id.parse()?)),
        _ => (6, "高亮", Target::Reading(id.parse()?)),
    };

    let context = query.excerpt(&body, extra);
    let title = if title.trim().is_empty() {
        context.chars().take(46).collect()
    } else {
        one_line(&title.chars().take(150).collect::<String>())
    };
    Ok(Hit {
        section,
        target,
        label,
        title,
        context,
        stamp: row.get(5)?,
    })
}

#[test]
fn indexed_search_handles_long_lists_and_drafts() -> Result<()> {
    use crate::store::{Anchor, MarkKind, Store};
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let store = Store::open(&root)?;
    let id = store.import_book(Path::new("tests/fixtures/reading.pdf"))?;
    for i in 0..135 {
        store.add_mark(
            &id,
            MarkKind::Highlight,
            Anchor {
                page: 0,
                start: i,
                len: 6,
                quote: format!("人和世界的关系 {i}"),
                rects: vec![],
            },
        )?;
    }
    let cache = Index::default();
    let cancel = AtomicBool::new(false);
    let results = cache.run(
        &root,
        &Query::new("世界的关系")?,
        &Filters::default(),
        0,
        &cancel,
    )?;
    assert_eq!(results.total, 135);
    assert!(cache.0.lock().unwrap().is_some());
    assert_eq!(
        cache
            .run(&root, &Query::new("世界")?, &Filters::default(), 0, &cancel)?
            .total,
        135
    );
    let mut query = Query::new("世界的关系、思想实验")?;
    assert!(
        cache
            .run(&root, &query, &Filters::default(), 0, &cancel)?
            .hits
            .is_empty()
    );
    store.draft(&id, "这是一句关于思想实验和世界的关系的文字")?;
    assert_eq!(
        cache
            .run(&root, &query, &Filters::default(), 0, &cancel)?
            .hits
            .len(),
        1
    );
    query.1 = true;
    let partial = cache.run(&root, &query, &Filters::default(), 0, &cancel)?;
    assert_eq!(partial.total, 136);
    assert_eq!(partial.hits[0].target, Target::Board(id));
    drop(cache);
    drop(store);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
