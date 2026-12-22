use crate::app::{Controller, button, ns, rect};
use crate::appearance;
use crate::reading_shelf_rail::{ShelfList, list_scroll, show_shelf_document};
use crate::store::{Result, Store};
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSRectEdge, NSSize};
use rusqlite::params;

#[derive(Clone, Copy)]
pub enum Mode {
    Notes,
    Excerpts,
}

pub struct View {
    pub popover: Retained<NSPopover>,
    pub book: String,
    pub note: Option<i64>,
    pub position: (usize, u64),
    mode: Mode,
    search: Retained<NSSearchField>,
    list: Retained<NSScrollView>,
    entries: Vec<Option<i64>>,
    more: Retained<NSButton>,
    limit: usize,
}

struct Row {
    id: Option<i64>,
    title: String,
    preview: String,
    metadata: String,
}

impl View {
    pub fn new(
        owner: &Controller,
        mode: Mode,
        book: String,
        note: Option<i64>,
        position: (usize, u64),
    ) -> Self {
        let m = owner.mtm();
        let content = appearance::surface(
            m,
            rect(0.0, 0.0, 346.0, 376.0),
            &crate::reader_header::note_paper(),
        );
        let title = match mode {
            Mode::Notes => "本书笔记",
            Mode::Excerpts => "已有摘录",
        };
        let heading = NSTextField::labelWithString(&ns(title), m);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        heading.setFrame(rect(13.0, 343.0, 320.0, 23.0));
        content.addSubview(&heading);
        let search = NSSearchField::initWithFrame(m.alloc(), rect(12.0, 307.0, 322.0, 28.0));
        search.setPlaceholderString(Some(&ns(match mode {
            Mode::Notes => "查找标题、正文或主题",
            Mode::Excerpts => "查找原文、注解或章节",
        })));
        unsafe {
            search.setTarget(Some(owner));
            search.setAction(Some(sel!(filterBoardLookup:)));
        }
        search.setSendsWholeSearchString(false);
        content.addSubview(&search);
        let list = list_scroll(m, rect(9.0, 41.0, 328.0, 258.0));
        content.addSubview(&list);
        let more = button(
            owner,
            "继续显示",
            sel!(moreBoardLookup:),
            rect(10.0, 8.0, 112.0, 25.0),
        );
        appearance::toolbar_button(&more);
        content.addSubview(&more);
        let dismiss = button(
            owner,
            "收起",
            sel!(closeBoardLookup:),
            rect(269.0, 8.0, 67.0, 25.0),
        );
        appearance::toolbar_button(&dismiss);
        content.addSubview(&dismiss);
        let controller = NSViewController::new(m);
        controller.setView(&content);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&controller));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(346.0, 376.0));
        Self {
            popover,
            book,
            note,
            position,
            mode,
            search,
            list,
            entries: Vec::new(),
            more,
            limit: 48,
        }
    }

    pub fn show(&self, anchor: &NSView) {
        self.popover.showRelativeToRect_ofView_preferredEdge(
            anchor.bounds(),
            anchor,
            NSRectEdge::MinX,
        );
    }

    pub fn entry(&self, tag: isize) -> Option<(Mode, Option<i64>)> {
        self.entries
            .get(tag as usize)
            .copied()
            .map(|id| (self.mode, id))
    }

    pub fn reload(&mut self, owner: &Controller, store: &Store, more: bool) -> Result<()> {
        if more {
            self.limit += 48;
        } else {
            self.limit = 48;
        }
        let query = self.search.stringValue().to_string().trim().to_lowercase();
        let rows = match self.mode {
            Mode::Notes => note_rows(store, &self.book, &query)?,
            Mode::Excerpts => excerpt_rows(store, &self.book, &query, self.limit + 1)?,
        };
        let m = owner.mtm();
        let clip = self.list.contentView();
        let width = clip.bounds().size.width;
        let count = rows.len().min(self.limit);
        let height = (count as f64 * 113.0).max(36.0);
        let doc = ShelfList::new(m, NSSize::new(width, height));
        let ink = crate::reader_header::ink();
        let muted = crate::reader_header::muted();
        let rule = crate::reader_header::rule();
        let paper = crate::reader_header::header_paper();
        let selected = appearance::color(0xe6eee4, 0x344436);
        self.entries.clear();
        for (index, row) in rows.iter().take(count).enumerate() {
            let active = matches!(self.mode, Mode::Notes) && row.id == self.note;
            let metadata = if active && !row.metadata.is_empty() {
                format!("当前 · {}", row.metadata)
            } else if active {
                "当前".to_string()
            } else {
                row.metadata.clone()
            };
            let card = appearance::bordered_surface(
                m,
                rect(2.0, index as f64 * 113.0 + 2.0, width - 8.0, 107.0),
                if active { &selected } else { &paper },
                &rule,
                7.0,
            );
            let title = NSTextField::wrappingLabelWithString(&ns(&row.title), m);
            title.setMaximumNumberOfLines(2);
            title.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
            title.setTextColor(Some(&ink));
            title.setFrame(rect(10.0, 60.0, width - 44.0, 38.0));
            card.addSubview(&title);
            let detail = NSTextField::wrappingLabelWithString(&ns(&row.preview), m);
            detail.setFont(Some(&NSFont::systemFontOfSize(13.0)));
            detail.setMaximumNumberOfLines(2);
            detail.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            detail.setTextColor(Some(&ink));
            detail.setFrame(rect(10.0, 23.0, width - 28.0, 34.0));
            card.addSubview(&detail);
            let date = NSTextField::labelWithString(&ns(&metadata), m);
            date.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            date.setTextColor(Some(&muted));
            date.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            date.setFrame(rect(10.0, 5.0, width - 28.0, 16.0));
            card.addSubview(&date);
            let arrow = NSTextField::labelWithString(&ns("›"), m);
            arrow.setFont(Some(&NSFont::systemFontOfSize(17.0)));
            arrow.setTextColor(Some(&muted));
            arrow.setFrame(rect(width - 32.0, 77.0, 14.0, 22.0));
            card.addSubview(&arrow);
            let choose = button(owner, "", sel!(chooseBoardLookup:), card.bounds());
            appearance::toolbar_button(&choose);
            choose.setTag(index as isize);
            choose.setAccessibilityLabel(Some(&ns(&format!("{} · {}", row.title, metadata))));
            choose.setToolTip(Some(&ns(&row.title)));
            card.addSubview(&choose);
            doc.addSubview(&card);
            self.entries.push(row.id);
        }
        if count == 0 {
            let empty = NSTextField::labelWithString(&ns("没有找到匹配的记录"), m);
            empty.setFrame(rect(10.0, 12.0, width - 20.0, 23.0));
            doc.addSubview(&empty);
        }
        let offset = if more { clip.bounds().origin.y } else { 0.0 };
        show_shelf_document(&self.list, &doc, height, offset);
        self.more.setHidden(rows.len() <= self.limit);
        Ok(())
    }
}

fn note_rows(store: &Store, book: &str, query: &str) -> Result<Vec<Row>> {
    let mut statement = store.db.prepare_cached(
        "SELECT NULL AS id,b.reading_note_title AS title,COALESCE(d.body,n.body,'') AS body,
           MAX(COALESCE(d.updated_at,0),COALESCE(n.saved_at,0)) AS updated
         FROM books b LEFT JOIN boards n ON n.book_id=b.id LEFT JOIN drafts d ON d.book_id=b.id WHERE b.id=?1
         UNION ALL SELECT id,title,COALESCE(draft,body),updated_at FROM reading_boards WHERE book_id=?1 AND plugin_archived_at IS NULL
         ORDER BY updated DESC,id DESC",
    )?;
    let mut rows = statement.query([book])?;
    let mut choices = Vec::new();
    while let Some(row) = rows.next()? {
        let id: Option<i64> = row.get(0)?;
        let explicit: String = row.get(1)?;
        let body: String = row.get(2)?;
        let updated: i64 = row.get(3)?;
        let visible = crate::board::searchable_text(&body);
        if !query.is_empty()
            && !explicit.to_lowercase().contains(query)
            && !visible.to_lowercase().contains(query)
            && !store
                .reading_note_topics(book, id)?
                .iter()
                .any(|topic| topic.to_lowercase().contains(query))
        {
            continue;
        }
        let first = visible
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim();
        let titled = !explicit.trim().is_empty();
        let title = if titled {
            explicit
        } else if !first.is_empty() {
            first.chars().take(40).collect()
        } else if id.is_none() {
            "随读笔记".into()
        } else {
            "未命名笔记".into()
        };
        let when = if updated > 0 {
            crate::question_view::timestamp(updated)
        } else {
            String::new()
        };
        choices.push(Row {
            id,
            title,
            preview: if titled {
                visible.trim().chars().take(160).collect()
            } else {
                visible
                    .trim()
                    .strip_prefix(&first.chars().take(40).collect::<String>())
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(160)
                    .collect()
            },
            metadata: when,
        });
    }
    Ok(choices)
}

fn excerpt_rows(store: &Store, book: &str, query: &str, limit: usize) -> Result<Vec<Row>> {
    let mut statement = store.db.prepare_cached(
        "WITH candidates AS (
           SELECT m.id,m.quote,COALESCE(p.body,z.comment,'') annotation,m.page,b.format,m.created_at,
             COALESCE((SELECT e.title FROM epub_chapter_titles e WHERE e.book_id=m.book_id AND e.section=m.page),
                      (SELECT c.title FROM pdf_chapters c WHERE c.book_id=m.book_id AND c.start_page<=m.page
                        ORDER BY c.start_page DESC LIMIT 1),'') chapter
           FROM marks m JOIN books b ON b.id=m.book_id
           LEFT JOIN process_note_at_mark p ON p.mark_id=m.id LEFT JOIN zotero_annotations z ON z.mark_id=m.id
           WHERE m.book_id=?1 AND m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL AND length(trim(m.quote))>0
         )
         SELECT id,quote,annotation,page,format,chapter FROM candidates
         WHERE ?2='' OR instr(lower(quote),?2)>0 OR instr(lower(annotation),?2)>0 OR instr(lower(chapter),?2)>0
         ORDER BY created_at DESC,id DESC LIMIT ?3",
    )?;
    let rows = statement.query_map(params![book, query, limit], |row| {
        let page = row.get::<_, usize>(3)? + 1;
        let unit = if row.get::<_, String>(4)? == "epub" {
            "节"
        } else {
            "页"
        };
        let chapter: String = row.get(5)?;
        let comment: String = row.get(2)?;
        let quote: String = row.get(1)?;
        let title = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let location = if chapter.is_empty() {
            format!("第 {page} {unit}")
        } else {
            format!("{chapter} · 第 {page} {unit}")
        };
        Ok(Row {
            id: Some(row.get(0)?),
            title,
            preview: comment.chars().take(160).collect(),
            metadata: location,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
