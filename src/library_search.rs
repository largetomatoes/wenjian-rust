use crate::board;
use crate::store::{DATABASE, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

const PER_KIND: usize = 24;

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

pub struct Hit {
    pub target: Target,
    pub label: &'static str,
    pub title: String,
    pub context: String,
}

pub struct Report {
    pub hits: Vec<Hit>,
    pub limited: bool,
}

pub struct Job {
    receiver: Receiver<Result<Report>>,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    pub fn start(root: PathBuf, query: &str, pick_material: bool) -> Result<Self> {
        let query = if pick_material && query.trim().is_empty() {
            Query(Vec::new())
        } else {
            Query::new(query)?
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("wenjian-library-search".into())
            .spawn(move || {
                let _ = sender.send(search(&root, &query, &stop));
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

pub struct Query(Vec<String>);

impl Query {
    pub fn new(text: &str) -> Result<Self> {
        if text.chars().count() > 160 {
            return Err("请把搜索词缩短到 160 字以内。".into());
        }
        let words: Vec<_> = text
            .split_whitespace()
            .map(fold)
            .filter(|word| !word.is_empty())
            .collect();
        if words.is_empty() {
            return Err("请输入要查找的文字。".into());
        }
        Ok(Self(words))
    }

    fn rank(&self, title: &str, body: &str, extra: &str) -> Option<usize> {
        let title = fold(title);
        if title.is_empty() && body.is_empty() && extra.is_empty() {
            return None;
        }
        let body = fold(body);
        let extra = fold(extra);
        let mut score = 0;
        for word in &self.0 {
            if title.starts_with(word) {
                score += 4;
            } else if title.contains(word) {
                score += 3;
            } else if body.contains(word) {
                score += 2;
            } else if extra.contains(word) {
                score += 1;
            } else {
                return None;
            }
        }
        Some(score)
    }

    fn excerpt(&self, body: &str, extra: &str) -> String {
        let context = [body, extra].into_iter().find_map(|text| {
            let lower = text.to_ascii_lowercase();
            self.0
                .iter()
                .find_map(|word| lower.find(word))
                .map(|start| (&text[..start], &text[start..]))
        });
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
    "SELECT 'board',b.id,b.title,COALESCE(d.body,n.body,''),'',COALESCE(d.updated_at,n.saved_at)
     FROM books b LEFT JOIN drafts d ON d.book_id=b.id LEFT JOIN boards n ON n.book_id=b.id
     WHERE b.plugin_archived_at IS NULL AND (d.book_id IS NOT NULL OR n.book_id IS NOT NULL)";
const NAMED_BOARDS: &str =
    "SELECT 'named_board',CAST(n.id AS TEXT),n.title,COALESCE(n.draft,n.body),b.title,n.updated_at
     FROM reading_boards n JOIN books b ON b.id=n.book_id
     WHERE n.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL";
const QUESTIONS: &str =
    "SELECT 'question',CAST(q.id AS TEXT),COALESCE(d.title,v.title),COALESCE(d.body,v.body),'',COALESCE(d.updated_at,v.saved_at)
     FROM questions q JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
     LEFT JOIN question_drafts d ON d.question_id=q.id
     WHERE NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)";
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
     JOIN books b ON b.id=c.book_id";

pub fn search(root: &Path, query: &Query, stop: &AtomicBool) -> Result<Report> {
    let db = Connection::open_with_flags(root.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(600))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut buckets: [Vec<((usize, i64), Hit)>; 9] = std::array::from_fn(|_| Vec::new());
    let mut limited = false;
    'sources: for sql in [
        BOOKS,
        BOARDS,
        NAMED_BOARDS,
        QUESTIONS,
        CARDS,
        READING,
        ARTICLES,
        CONNECTIONS,
    ] {
        let mut statement = db.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if stop.load(Ordering::Relaxed) {
                return Err("查找已取消。".into());
            }
            if Instant::now() >= deadline {
                limited = true;
                break 'sources;
            }
            let category = row.get_ref(0)?.as_str()?;
            let id = row.get_ref(1)?.as_str()?;
            let title = row.get_ref(2)?.as_str()?;
            let raw = row.get_ref(3)?.as_str()?;
            let body = if matches!(category, "board" | "named_board" | "article") {
                board::searchable_text(raw)
            } else {
                raw.into()
            };
            let extra = row.get_ref(4)?.as_str()?;
            if category == "board" && body.trim().is_empty() {
                continue;
            }
            let Some(score) = query.rank(title, &body, extra) else {
                continue;
            };
            let (index, label, target) = match category {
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
            let bucket = &mut buckets[index];
            let rank = (score, row.get(5)?);
            let mut replace = None;
            if bucket.len() >= PER_KIND {
                limited = true;
                if let Some((position, (lowest, _))) =
                    bucket.iter().enumerate().min_by_key(|(_, (rank, _))| *rank)
                {
                    if rank <= *lowest {
                        continue;
                    }
                    replace = Some(position);
                }
            }
            let context = query.excerpt(&body, extra);
            let title = if title.trim().is_empty() {
                context.chars().take(46).collect()
            } else {
                one_line(title)
            };
            let hit = (
                rank,
                Hit {
                    target,
                    label,
                    title,
                    context,
                },
            );
            if let Some(position) = replace {
                bucket[position] = hit;
            } else {
                bucket.push(hit);
            }
        }
    }
    let mut all: Vec<_> = buckets.into_iter().flatten().collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(Report {
        hits: all.into_iter().map(|(_, hit)| hit).collect(),
        limited,
    })
}
