use crate::library_search::Target;
use crate::store::{BookFormat, Result, Store, clock_ms};
use rusqlite::{Connection, params};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE articles (
             id INTEGER PRIMARY KEY,
             title TEXT NOT NULL,
             body TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         PRAGMA user_version=8;
         COMMIT;",
    )?;
    Ok(())
}

pub fn migrate_versions(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE article_versions(
             id INTEGER PRIMARY KEY,
             article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
             title TEXT NOT NULL,
             body TEXT NOT NULL,
             saved_at INTEGER NOT NULL
         );
         CREATE INDEX article_versions_by_article ON article_versions(article_id,id);
         PRAGMA user_version=29;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Debug, PartialEq)]
pub struct Article {
    pub id: i64,
    pub title: String,
    pub body: String,
}

pub struct Heading {
    pub id: i64,
    pub title: String,
}

pub struct Source {
    pub title: String,
    pub body: String,
    pub attribution: String,
}

pub fn display_title(title: &str) -> &str {
    let text = title.trim();
    if text.is_empty() {
        "未命名文稿"
    } else {
        text
    }
}

impl Store {
    pub fn new_article(&self) -> Result<i64> {
        Ok(self.db.query_row(
            "INSERT INTO articles(title,body,created_at,updated_at) VALUES ('','',?1,?1) RETURNING id",
            [clock_ms()], |row| row.get(0),
        )?)
    }

    pub fn article(&self, id: i64) -> Result<Article> {
        Ok(self.db.query_row(
            "SELECT id,title,body FROM articles WHERE id=?1",
            [id],
            |row| {
                Ok(Article {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    body: row.get(2)?,
                })
            },
        )?)
    }

    pub fn article_headings(&self) -> Result<Vec<Heading>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id,title FROM articles WHERE plugin_archived_at IS NULL ORDER BY created_at DESC,id DESC")?;
        let rows = query.query_map([], |row| {
            Ok(Heading {
                id: row.get(0)?,
                title: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_article(&self, id: i64, title: &str, body: &str) -> Result<()> {
        self.db.execute(
            "UPDATE articles SET title=?2,body=?3,updated_at=?4
             WHERE id=?1 AND (title IS NOT ?2 OR body IS NOT ?3)",
            params![id, title, body, clock_ms()],
        )?;
        Ok(())
    }

    pub fn checkpoint_article(&self, id: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO article_versions(article_id,title,body,saved_at)
             SELECT a.id,a.title,a.body,?2 FROM articles a
             LEFT JOIN article_versions v ON v.id=(SELECT id FROM article_versions WHERE article_id=a.id ORDER BY id DESC LIMIT 1)
             WHERE a.id=?1 AND (trim(a.title)<>'' OR trim(a.body)<>'') AND
                 (v.id IS NULL OR v.title IS NOT a.title OR v.body IS NOT a.body)",
            params![id,clock_ms()],
        )?;
        Ok(())
    }

    pub fn article_source(&self, target: &Target) -> Result<Source> {
        let source = match target {
            Target::Book(id) | Target::Board(id) => {
                let (name, _format) = book_title(&self.db, id)?;
                let is_board = matches!(target, Target::Board(_));
                let title = if is_board {
                    format!("《{name}》的笔记板")
                } else {
                    format!("《{name}》")
                };
                let body = if is_board {
                    crate::board::searchable_text(&self.default_board(id)?.body).into_owned()
                } else {
                    String::new()
                };
                Source {
                    attribution: title.clone(),
                    title,
                    body,
                }
            }
            Target::ReadingBoard(id) => {
                let (book, title, board) = crate::reading_boards::read(&self.db, *id)?;
                let (name, _) = book_title(&self.db, &book)?;
                Source {
                    attribution: format!("《{name}》 · {title}"),
                    title,
                    body: crate::board::searchable_text(&board.body).into_owned(),
                }
            }
            Target::Reading(id) => {
                let mark = self.reading_mark(*id)?.ok_or("找不到这条阅读记录。")?;
                let (book, format) = book_title(&self.db, &mark.book_id)?;
                let unit = if format == BookFormat::Epub {
                    "节"
                } else {
                    "页"
                };
                let process = self.process_note(*id)?;
                let place = format!("《{book}》第 {} {unit}", mark.anchor.page + 1);
                Source {
                    title: place.clone(),
                    body: process
                        .as_ref()
                        .map_or_else(|| mark.anchor.quote.clone(), |note| note.body.clone()),
                    attribution: format!("{place}，“{}”", mark.anchor.quote),
                }
            }
            Target::Question(id) => {
                let items = self.questions()?;
                let tree = crate::questions::tree(&items);
                let number = tree
                    .iter()
                    .find(|item| item.question.id == *id)
                    .map(|item| item.number.as_str())
                    .ok_or("找不到这条问题。")?;
                let detail = self.question_detail(*id)?;
                let title = format!(
                    "{} · {}",
                    if number.is_empty() {
                        "核心问题"
                    } else {
                        number
                    },
                    detail.draft.title
                );
                Source {
                    attribution: title.clone(),
                    title,
                    body: detail.draft.body,
                }
            }
            Target::Card(id) => {
                let detail = self.card(*id)?;
                let card = detail.content;
                let title = card.suggested_title();
                let title: String = if title.is_empty() {
                    "卡片".into()
                } else {
                    title.chars().take(55).collect()
                };
                let body = if card.thought.trim().is_empty() {
                    card.quote
                } else {
                    card.thought
                };
                let attribution = if card.source.trim().is_empty() {
                    format!("卡片 · {title}")
                } else {
                    format!("卡片 · {title}（{}）", card.source)
                };
                Source {
                    title,
                    body,
                    attribution,
                }
            }
            Target::Connection(id) => {
                let relation = self.connection(*id, None)?.draft;
                let (book, _) = book_title(&self.db, &relation.book)?;
                Source {
                    attribution: format!("《{book}》笔记板 · {}", relation.title),
                    title: relation.title,
                    body: relation.body,
                }
            }
            Target::Article(_) => return Err("请选择书籍、阅读记录、笔记板、问题或卡片。".into()),
        };
        Ok(source)
    }

    pub fn article_markdown(&self, id: i64) -> Result<String> {
        let article = self.article(id)?;
        let text = crate::board::footnotes(&article.body, |target| {
            self.article_source(target).map(|source| source.attribution)
        })?;
        let title = display_title(&article.title)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Ok(format!("# {title}\n\n{text}"))
    }
}

fn book_title(db: &Connection, id: &str) -> Result<(String, BookFormat)> {
    let (name, format): (String, String) =
        db.query_row("SELECT title,format FROM books WHERE id=?1", [id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    Ok((
        name,
        BookFormat::parse(&format).ok_or("无法读取来源格式。")?,
    ))
}

pub fn write_export(path: &Path, contents: &str) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or("请选择文稿的保存位置。")?;
    let temporary = parent.join(format!(
        ".wenjian-export-{}-{}-{}",
        std::process::id(),
        clock_ms(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    let mut file = crate::portable_fs::private_file(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
