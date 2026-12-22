use crate::board::{Citation, FORMAT, Part};
use crate::epub::Publication;
use crate::questions::{NewRecord, QuestionDraft};
use crate::reading_notes::NoteDraft;
use crate::store::{Anchor, Book, BookFormat, Mark, Result, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub fn book_json(book: &Book) -> Value {
    json!({"id": book.id, "title": book.title, "author": book.author, "folder": book.folder,
        "finished": book.finished, "page": book.page, "offset": book.offset, "format": book.format.extension()})
}

pub fn catalog(store: &Store) -> Result<Value> {
    let books = store.books()?.iter().map(book_json).collect::<Vec<_>>();
    let folders = store
        .book_folders()?
        .into_iter()
        .map(|f| json!({"id": f.id, "name": f.name}))
        .collect::<Vec<_>>();
    let recent = crate::last_reading::load(store.root())
        .filter(|id| books.iter().any(|b| b["id"] == id.as_str()));
    let pending = store.process_draft()?.map(|d| d.source);
    Ok(json!({"books": books, "folders": folders, "recent": recent, "pending": pending}))
}

pub fn book(store: &Store, id: &str) -> Result<Book> {
    store
        .books()?
        .into_iter()
        .find(|book| book.id == id)
        .ok_or_else(|| "没有找到该书。".into())
}

pub fn location_path(store: &Store, id: &str, format: BookFormat) -> Result<PathBuf> {
    if book(store, id)?.format != format {
        return Err("书籍格式不匹配。".into());
    }
    let path = store.book_path(id, format)?;
    if !path.symlink_metadata()?.is_file() {
        return Err("找不到本机书籍原件。".into());
    }
    Ok(path)
}

pub fn open_book(store: &Store, id: &str) -> Result<Value> {
    let record = book(store, id)?;
    let mut result = book_json(&record);
    result["active_board"] = json!(crate::reading_boards::active(&store.db,id)?);
    match record.format {
        BookFormat::Epub => {
            let path = location_path(store, id, BookFormat::Epub)?;
            let epub = Publication::open(&path)?;
            store.remember_epub_chapters(id, &epub)?;
            result["entries"] = json!(epub.chapters.len());
            result["toc"] = json!(epub.toc.into_iter().map(|c| json!({
                "title": c.title, "page": c.chapter, "fragment": c.fragment, "depth": c.depth,
            })).collect::<Vec<_>>());
        }
        BookFormat::Pdf => {
            result["toc"] = json!(
                store
                    .pdf_chapters(id)?
                    .into_iter()
                    .map(|c| json!({
                        "title": c.title, "page": c.start, "id": c.id,
                    }))
                    .collect::<Vec<_>>()
            );
        }
    }
    Ok(result)
}

fn mark_json(mark: Mark, note: Option<(String, i64)>) -> Value {
    json!({"id": mark.id, "anchor": mark.anchor, "color": mark.color, "note": note.map(|x| x.0)})
}

pub fn annotations(store: &Store, id: &str, page: usize) -> Result<Value> {
    // Select only this page. A join against the union view of all process
    // notes can materialize the entire library for every page turn.
    let mut statement=store.db.prepare_cached(
        "SELECT m.id,m.page,m.start,m.length,m.quote,m.rectangles,m.book_id,m.color,
                p.body, CASE WHEN TRIM(z.comment)<>'' THEN z.comment END
         FROM marks m
         JOIN books b ON b.id=m.book_id AND b.plugin_archived_at IS NULL
         LEFT JOIN process_note_sources s ON s.mark_id=m.id
         LEFT JOIN process_notes p ON p.mark_id=COALESCE(s.note_id,m.id)
         LEFT JOIN zotero_annotations z ON z.mark_id=m.id
         WHERE m.book_id=?1 AND m.page=?2 AND m.plugin_archived_at IS NULL
           AND (m.kind=0 OR p.mark_id IS NOT NULL OR TRIM(z.comment)<>'')
         ORDER BY m.id")?;
    let rows=statement.query_map(rusqlite::params![id,page],|row|{
        let mark=Store::mark_row(row)?;
        let process:Option<String>=row.get(8)?;
        let external:Option<String>=row.get(9)?;
        let mut result=mark_json(mark,None);
        result["external"]=json!(process.is_none() && external.is_some());
        result["note"]=json!(process.or(external));
        Ok(result)
    })?;
    let output=rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!(output))
}

pub fn chapter(path: &Path, index: usize) -> Result<Value> {
    let chapter=match Publication::open(path)?.chapter(index){
        Err(e) if e.is::<crate::epub::EmptySection>()=>return Ok(json!({"empty":true})),
        result=>result?,
    };
    let images = chapter
        .illustrations
        .iter()
        .enumerate()
        .map(|(i, image)| {
            json!({
                "id": i, "start": image.start, "len": image.len, "label": image.label,
            })
        })
        .collect::<Vec<_>>();
    let runs = chapter.runs.iter().map(|r| json!({
        "start": r.start, "len": r.len, "style": match r.style {
            crate::epub::Style::Text => "text", crate::epub::Style::Heading => "heading",
            crate::epub::Style::Bold => "bold", crate::epub::Style::Italic => "italic", crate::epub::Style::Code => "code"
        },
    })).collect::<Vec<_>>();
    let notes = chapter
        .footnotes
        .iter()
        .map(|n| {
            json!({
                "start": n.start, "len": n.len, "text": n.text,
            })
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"text": chapter.text, "fragments": chapter.fragments, "pageBreaks": chapter.page_breaks,
        "images": images, "runs": runs, "notes": notes}),
    )
}

pub fn illustration(path: &Path, page: usize, number: usize) -> Result<Vec<u8>> {
    let image = Publication::open(path)?
        .chapter(page)?
        .illustrations
        .into_iter()
        .nth(number)
        .ok_or("找不到书中的图像。")?;
    Ok(image.bytes)
}

pub fn note_choices(store: &Store, id: &str) -> Result<Value> {
    Ok(json!(
        store
            .reading_boards(id)?
            .into_iter()
            .map(|note| json!({"id":note.id,"title":note.title}))
            .collect::<Vec<_>>()
    ))
}

pub fn note_body(store: &Store, book: &str, note: Option<i64>) -> Result<Value> {
    let (title, board) = if let Some(id) = note {
        let (owner, title, board) = crate::reading_boards::read(&store.db, id)?;
        if owner != book {
            return Err("笔记不属于这本书。".into());
        }
        (title, board)
    } else {
        let title: String = store.db.query_row(
            "SELECT reading_note_title FROM books WHERE id=?",
            [book],
            |r| r.get(0),
        )?;
        (title, store.default_board(book)?)
    };
    Ok(json!({"title": title, "body": board.body, "draft": board.is_draft}))
}

pub fn questions(store: &Store) -> Result<Value> {
    let sources = store.cross_sources()?;
    Ok(json!(store.questions()?.into_iter().map(|q| json!({
        "id": q.id, "parent": q.parent, "ordinal": q.ordinal, "title": q.title, "cross": q.cross_number,
        "answer": q.is_answer, "sources": sources.get(&q.id),
    })).collect::<Vec<_>>()))
}

pub fn question(store: &Store, id: i64, revision: Option<i64>) -> Result<Value> {
    let detail = store.question_detail(id)?;
    let record = if revision.is_some() {
        store.question_revision(id, revision)?
    } else {
        detail.draft
    };
    let history = store
        .question_history(id)?
        .into_iter()
        .map(|v| {
            json!({
                "version": v.version, "reason": v.reason, "saved_at": v.saved_at
            })
        })
        .collect::<Vec<_>>();
    let readings = store
        .question_reading_links(id)?
        .into_iter()
        .map(|v| {
            json!({
                "id": v.id, "book": v.book, "page": v.page, "chapter": v.chapter, "quote": v.preview
            })
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"title":record.title,"body":record.body,"reason":record.reason,"draft":detail.unsaved,
        "history":history,"readings":readings}),
    )
}

pub fn card_list(store: &Store, text: String) -> Result<Value> {
    let entries = store.card_list(
        &crate::cards::Filter {
            text,
            ..Default::default()
        },
        None,
    )?;
    Ok(json!(
        entries
            .into_iter()
            .map(|c| json!({"id":c.id,"title":c.preview,"kind":c.kind,
        "summary":c.preview,"linked":c.linked}))
            .collect::<Vec<_>>()
    ))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Change {
    RememberBook { book: String },
    Position {
        book: String,
        page: usize,
        offset: usize,
    },
    Folder {
        name: String,
    },
    BookInfo {
        book: String,
        title: String,
        author: String,
        folder: Option<i64>,
        finished: bool,
    },
    PdfChapter {
        book: String,
        page: usize,
        total: usize,
        title: String,
    },
    Highlight {
        book: String,
        anchor: Anchor,
        color: usize,
    },
    DismissDraft { draft: NoteDraft },
    ProcessDraft {
        draft: NoteDraft,
    },
    ProcessCommit {
        draft: NoteDraft,
        question: Option<i64>,
    },
    SelectBoard { book: String, id: Option<i64> },
    NewNote {
        book: String,
    },
    SaveNote {
        book: String,
        id: Option<i64>,
        title: String,
        body: String,
        commit: bool,
    },
    Cite {
        book: String,
        id: Option<i64>,
        title: String,
        body: String,
        anchor: Anchor,
    },
    Color {
        process: bool,
        color: usize,
    },
    NewQuestion {
        parent: Option<i64>,
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        answer: bool,
    },
    NewCross {
        root: i64,
        title: String,
        sources: Vec<i64>,
    },
    SaveQuestion {
        id: i64,
        title: String,
        body: String,
        reason: String,
        commit: bool,
    },
    NewCard {
        content: crate::cards::Content,
    },
    SaveCard {
        id: i64,
        content: crate::cards::Content,
        reason: String,
    },
    LinkCard {
        id: i64,
        question: i64,
    },
    NewArticle,
    SaveArticle {
        id: i64,
        title: String,
        body: String,
    },
    ReadLetter,
}

// Older desktop libraries have one autosaved process draft. Never let the
// second pane, a stale dialog, or another book silently claim that slot.
fn guard_pending(store: &Store, next: &NoteDraft) -> Result<()> {
    if let Some(active) = store.process_draft()? {
        let same = active.source == next.source && active.anchor == next.anchor
            && active.mark_id == next.mark_id && active.continuous_passage == next.continuous_passage
            && active.extra.len() == next.extra.len()
            && active.extra.iter().zip(&next.extra)
                .all(|(a,b)| a.book == b.book && a.anchor == b.anchor);
        if !same {
            return Err("还有一份未完成的过程笔记，请先回到书库继续。".into());
        }
    }
    Ok(())
}

pub fn change(store: &mut Store, request: Change) -> Result<Value> {
    match request {
        Change::RememberBook { book: id } => {
            book(store, &id)?;
            crate::last_reading::save(store.root(), &id)?;
        }
        Change::Position {
            book: id,
            page,
            offset,
        } => {
            book(store, &id)?;
            store.position(&id, page, offset)?;
        }
        Change::Folder { name } => return Ok(json!(store.create_book_folder(&name)?)),
        Change::BookInfo {
            book,
            title,
            author,
            folder,
            finished,
        } => {
            store.edit_book(&book, &title, &author, folder)?;
            store.set_book_finished(&book, finished)?;
        }
        Change::PdfChapter {
            book,
            page,
            total,
            title,
        } => {
            if page >= total || super::backend::book(store, &book)?.format != BookFormat::Pdf {
                return Err("PDF 章节页码超出范围。".into());
            }
            let existing = store
                .pdf_chapter_at(&book, page)?
                .filter(|chapter| chapter.start == page);
            store.save_pdf_chapter(&book, existing.map(|c| c.id), page, &title)?;
        }
        Change::Highlight {
            book,
            anchor,
            color,
        } => {
            check_anchor(store, &book, &anchor)?;
            crate::mark_colors::set_preference(&store.db, false, color)?;
            let mark = store.add_mark(&book, crate::store::MarkKind::Highlight, anchor)?;
            return Ok(mark_json(mark, None));
        }
        Change::DismissDraft { draft } => {
            let Some(current) = store.process_draft()? else {return Ok(Value::Null)};
            if serde_json::to_value(&current)? != serde_json::to_value(&draft)? {
                return Err("草稿已变化，请重新打开后核对。".into());
            }
            store.discard_process_draft()?;
        }
        Change::ProcessDraft { draft } => {
            guard_pending(store, &draft)?;
            store.save_process_draft(&draft)?;
        }
        Change::ProcessCommit { mut draft, question } => {
            guard_pending(store, &draft)?;
            if let Some(mark_id) = draft.mark_id {
                let anchor = store.reading_mark(mark_id)?.ok_or("这条批注的原文不存在。")?;
                if anchor.book_id != draft.source || anchor.anchor != draft.anchor {
                    return Err("原文位置已变化，请重新打开批注。".into());
                }
                // The second book's marker only points to the shared process note.
                let root = store.process_note_root(mark_id)?;
                if root != mark_id {
                    let primary = store.reading_mark(root)?.ok_or("共同批注的第一处原文不存在。")?;
                    draft.mark_id = Some(root);
                    draft.source = primary.book_id;
                    draft.anchor = primary.anchor;
                }
            }
            check_anchor(store, &draft.source, &draft.anchor)?;
            for extra in &draft.extra {
                check_anchor(store, &extra.book, &extra.anchor)?;
            }
            if let Some(id) = question {
                store.question_detail(id)?;
            }
            let id = store.commit_process_draft(&draft)?;
            if let Some(question) = question {
                store.link_reading(id, question)?;
            }
            return Ok(json!(id));
        }
        Change::SelectBoard { book, id } => store.select_reading_board(&book,id)?,
        Change::NewNote { book } => return Ok(json!(store.blank_reading_board(&book)?)),
        Change::SaveNote {
            book,
            id,
            title,
            body,
            commit,
        } => {
            check_board(&body)?;
            store.save_reading_note_draft(&book, id, &title, &body)?;
            if commit {
                store.select_reading_board(&book, id)?;
                store.commit_board(&book, None, &body)?;
            }
        }
        Change::Cite {
            book,
            id,
            title,
            body,
            anchor,
        } => {
            check_anchor(store, &book, &anchor)?;
            check_board(&body)?;
            let mut parts: Vec<Part> =
                serde_json::from_str(body.strip_prefix(FORMAT).ok_or("选文位置无效。")?)?;
            let count = parts
                .iter()
                .filter(|p| matches!(p,Part::Citation(c) if c.id == 0))
                .count();
            if count != 1 {
                return Err("请在笔记中选择一处插入位置。".into());
            }
            let current = note_body(store, &book, id)?;
            if current["title"].as_str() != Some(&title) {
                let previous = current["body"].as_str().ok_or("读不到当前笔记。")?;
                store.save_reading_note_draft(&book, id, &title, previous)?;
            }
            store.select_reading_board(&book, id)?;
            let mut result = String::new();
            let label = anchor.quote.clone();
            store.add_excerpt(&book, &book, anchor, Vec::new(), |mark| {
                for part in &mut parts {
                    if let Part::Citation(c) = part
                        && c.id == 0
                    {
                        *c = Citation::reading(mark, label.clone());
                    }
                }
                result = format!("{FORMAT}{}", serde_json::to_string(&parts)?);
                Ok(result.clone())
            })?;
            return Ok(json!({"body":result}));
        }
        Change::Color { process, color } => {
            crate::mark_colors::set_preference(&store.db, process, color)?
        }
        Change::NewQuestion {
            parent,
            title,
            body,
            answer,
        } => {
            let id = if let Some(parent) = parent {
                store.create_question_record(
                    parent,
                    &NewRecord {
                        title,
                        body,
                        origin: "自己的思考".into(),
                        source: String::new(),
                        is_answer: answer,
                    },
                )?
            } else {
                store.create_question(None, &title)?
            };
            return Ok(json!(id));
        }
        Change::NewCross {
            root,
            title,
            sources,
        } => return Ok(json!(store.create_cross_on_page(root, &title, &sources)?)),
        Change::SaveQuestion {
            id,
            title,
            body,
            reason,
            commit,
        } => {
            let draft = QuestionDraft {
                title,
                body,
                reason,
            };
            if commit {
                store.save_question(id, &draft)?;
            } else {
                store.question_draft(id, &draft)?;
            }
        }
        Change::NewCard { content } => return Ok(json!(store.create_card(&content)?)),
        Change::SaveCard {
            id,
            content,
            reason,
        } => {
            store.edit_card(id, &content, &reason)?;
            store.commit_card(id)?;
        }
        Change::LinkCard { id, question } => {
            store.attach_card(id, question)?;
        }
        Change::NewArticle => return Ok(json!(store.new_article()?)),
        Change::SaveArticle { id, title, body } => {
            check_board(&body)?;
            store.save_article(id, &title, &body)?;
        }
        Change::ReadLetter => crate::first_run::acknowledge_letter(store)?,
    }
    Ok(json!({"ok":true}))
}

fn check_board(body: &str) -> Result<()> {
    if body.len() > 2 * 1024 * 1024 {
        return Err("笔记文字过长，已保留原记录。".into());
    }
    if let Some(value) = body.strip_prefix(FORMAT) {
        serde_json::from_str::<Vec<Part>>(value)?;
    }
    Ok(())
}

fn check_anchor(store: &Store, id: &str, anchor: &Anchor) -> Result<()> {
    let record = book(store, id)?;
    if anchor.quote.trim().is_empty()
        || anchor.quote.len() > 64 * 1024
        || anchor.len == 0
        || anchor.rects.len() > 200
        || anchor.rects.iter().any(|r| !r.valid())
    {
        return Err("选文已失效，请重新选择原文。".into());
    }
    if record.format == BookFormat::Epub {
        let path = store.book_path(id, BookFormat::Epub)?;
        let response = Publication::open(&path)?.chapter(anchor.page)?;
        let units: Vec<_> = response.text.encode_utf16().collect();
        let end = anchor
            .start
            .checked_add(anchor.len)
            .ok_or("选文超出章节范围。")?;
        if units
            .get(anchor.start..end)
            .and_then(|u| String::from_utf16(u).ok())
            .as_ref()
            != Some(&anchor.quote)
        {
            return Err("章节文字发生变化，请重新选中原文。".into());
        }
    } else if anchor.rects.is_empty() {
        return Err("PDF 原文坐标缺失，请重新选中原文。".into());
    }
    Ok(())
}

pub fn import(store: &Store, path: &Path, folder: Option<i64>) -> Result<String> {
    store.import_book_in(path, folder)
}

pub struct Upload(pub PathBuf);

impl Upload {
    pub fn new(root: &Path) -> Result<Self> {
        let path = root.join(format!(".upload-{}", Uuid::new_v4()));
        crate::portable_fs::private_dir(&path, false)?;
        Ok(Self(path))
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
