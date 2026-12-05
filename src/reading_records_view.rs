use crate::app::{Controller, button, ns, popup, reading_text, rect};
use crate::epub::Publication;
use crate::question_view::timestamp;
use crate::reading_records::{self, Cursor, Filter, Job, Kind, Page};
use crate::store::{Book, BookFormat, Result, Store};
use objc2::{MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub struct View {
    pub window: Retained<NSWindow>,
    book_menu: Retained<NSPopUpButton>,
    kind_menu: Retained<NSPopUpButton>,
    chapter_menu: Retained<NSPopUpButton>,
    pages: Retained<NSTextField>,
    query: Retained<NSSearchField>,
    status: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    details: Retained<NSTextField>,
    quote: Retained<NSTextView>,
    comment: Retained<NSTextView>,
    previous: Retained<NSButton>,
    next: Retained<NSButton>,
    open: Retained<NSButton>,
    delete: Retained<NSButton>,
    books: Vec<Book>,
    chapters: Vec<ChapterFilter>,
    chapter_job: Option<Receiver<Result<Vec<String>>>>,
    job: Option<Job>,
    cursor_stack: Vec<Option<Cursor>>,
    page: Option<Page>,
    selected: Option<i64>,
    refresh_pending: bool,
    accepted: Option<Filter>,
    preserving: bool,
}

struct ChapterFilter {
    id: i64,
    title: String,
    range: RangeInclusive<usize>,
}

impl View {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let area = rect(0.0, 0.0, 835.0, 549.0);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                area,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 阅读记录"));
        window.setContentMinSize(NSSize::new(735.0, 380.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let view = NSView::initWithFrame(m.alloc(), area);
        window.setContentView(Some(&view));

        let book_menu = popup(
            owner,
            sel!(chooseRecordsBook:),
            rect(14.0, 505.0, 301.0, 28.0),
        );
        book_menu.setAccessibilityLabel(Some(&ns("阅读记录书目")));
        book_menu.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        view.addSubview(&book_menu);
        let chapter_menu = popup(
            owner,
            sel!(filterReadingRecords:),
            rect(322.0, 505.0, 171.0, 28.0),
        );
        chapter_menu.setAccessibilityLabel(Some(&ns("筛选章节")));
        chapter_menu.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        view.addSubview(&chapter_menu);
        let pages = NSTextField::initWithFrame(m.alloc(), rect(502.0, 508.0, 127.0, 22.0));
        pages.setPlaceholderString(Some(&ns("页码，如 12–24")));
        pages.setAccessibilityLabel(Some(&ns("筛选 PDF 页码")));
        pages.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        unsafe {
            pages.setTarget(Some(owner));
            pages.setAction(Some(sel!(filterReadingRecords:)));
        }
        view.addSubview(&pages);
        let kind_menu = popup(
            owner,
            sel!(filterReadingRecords:),
            rect(642.0, 505.0, 177.0, 28.0),
        );
        kind_menu.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        kind_menu.setAccessibilityLabel(Some(&ns("阅读记录类型")));
        kind_menu.addItemWithTitle(&ns("全部记录"));
        for kind in Kind::ALL {
            kind_menu.addItemWithTitle(&ns(kind.label()));
        }
        view.addSubview(&kind_menu);
        let query = NSSearchField::initWithFrame(m.alloc(), rect(16.0, 469.0, 718.0, 26.0));
        query.setPlaceholderString(Some(&ns("查找原文或笔记")));
        query.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        query.setSendsWholeSearchString(true);
        unsafe {
            query.setTarget(Some(owner));
            query.setAction(Some(sel!(filterReadingRecords:)));
        }
        view.addSubview(&query);
        let apply = button(
            owner,
            "查找",
            sel!(filterReadingRecords:),
            rect(744.0, 467.0, 75.0, 29.0),
        );
        apply.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        view.addSubview(&apply);

        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(15.0, 57.0, 376.0, 400.0));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(false);
        scroll.setScrollerStyle(NSScrollerStyle::Legacy);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&scroll);
        let reading = NSView::initWithFrame(m.alloc(), rect(404.0, 58.0, 414.0, 399.0));
        reading.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&reading);
        let details = NSTextField::labelWithString(&ns("选择一条记录"), m);
        details.setFrame(rect(1.0, 367.0, 412.0, 23.0));
        details.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        details.setAutoresizingMask(A::ViewMinYMargin | A::ViewWidthSizable);
        reading.addSubview(&details);
        let quote_label = NSTextField::labelWithString(&ns("原文"), m);
        quote_label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        quote_label.setFrame(rect(1.0, 344.0, 411.0, 19.0));
        quote_label.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        reading.addSubview(&quote_label);
        let (quote_scroll, quote) = reading_text(m, rect(0.0, 230.0, 413.0, 113.0), "", false);
        quote_scroll.setAutoresizingMask(A::ViewMinYMargin | A::ViewWidthSizable);
        quote.setAccessibilityLabel(Some(&ns("原文")));
        reading.addSubview(&quote_scroll);
        let body_label = NSTextField::labelWithString(&ns("笔记"), m);
        body_label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        body_label.setFrame(rect(1.0, 205.0, 411.0, 19.0));
        body_label.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        reading.addSubview(&body_label);
        let (comment_scroll, comment) = reading_text(m, rect(0.0, 0.0, 413.0, 202.0), "", false);
        comment_scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        comment.setAccessibilityLabel(Some(&ns("笔记正文")));
        reading.addSubview(&comment_scroll);

        let status = NSTextField::labelWithString(&ns(""), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(18.0, 15.0, 225.0, 24.0));
        view.addSubview(&status);
        let previous = button(
            owner,
            "上一组",
            sel!(previousReadingRecords:),
            rect(248.0, 11.0, 70.0, 30.0),
        );
        let next = button(
            owner,
            "下一组",
            sel!(nextReadingRecords:),
            rect(321.0, 11.0, 70.0, 30.0),
        );
        for item in [&previous, &next] {
            item.setEnabled(false);
            view.addSubview(item);
        }
        let open = button(
            owner,
            "回到原文",
            sel!(openReadingRecordSource:),
            rect(695.0, 10.0, 124.0, 30.0),
        );
        open.setAutoresizingMask(A::ViewMinXMargin | A::ViewMaxYMargin);
        open.setEnabled(false);
        view.addSubview(&open);
        let delete = button(
            owner,
            "删除",
            sel!(deleteReadingRecord:),
            rect(610.0, 10.0, 76.0, 30.0),
        );
        crate::appearance::toolbar_button(&delete);
        crate::appearance::add_icon(&delete, "trash");
        delete.setAutoresizingMask(A::ViewMinXMargin | A::ViewMaxYMargin);
        delete.setAccessibilityLabel(Some(&ns("删除选中的阅读记录")));
        delete.setHidden(true);
        view.addSubview(&delete);
        Self {
            window,
            book_menu,
            kind_menu,
            chapter_menu,
            pages,
            query,
            status,
            scroll,
            details,
            quote,
            comment,
            previous,
            next,
            open,
            delete,
            books: Vec::new(),
            chapters: Vec::new(),
            chapter_job: None,
            job: None,
            cursor_stack: vec![None],
            page: None,
            selected: None,
            refresh_pending: false,
            accepted: None,
            preserving: false,
        }
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn message(&self, value: &str) {
        self.status.setStringValue(&ns(value));
        self.status.setToolTip(Some(&ns(value)));
    }

    pub fn refresh_when_visible(&mut self) {
        self.refresh_pending = true;
    }

    pub fn activate(
        &mut self,
        books: &[Book],
        book: &str,
        store: &Store,
        root: &Path,
    ) -> Result<()> {
        let previous = self.current().map(|book| book.id.clone());
        let index = books
            .iter()
            .position(|entry| entry.id == book)
            .ok_or("请先打开一本书。")?;
        self.books = books.to_vec();
        self.book_menu.removeAllItems();
        for (index, book) in books.iter().enumerate() {
            self.book_menu
                .addItemWithTitle(&ns(&format!("{}  {}", index + 1, book.title)));
        }
        self.book_menu.selectItemAtIndex(index as isize);
        if previous.as_deref() != Some(book) {
            self.query.setStringValue(&ns(""));
            self.kind_menu.selectItemAtIndex(0);
            self.choose_book(store, root)
        } else {
            self.start(root, false)
        }
    }

    pub fn activate_process_notes(
        &mut self,
        books: &[Book],
        book: &str,
        store: &Store,
        root: &Path,
    ) -> Result<()> {
        self.activate(books, book, store, root)?;
        let index = Kind::ALL
            .iter()
            .position(|kind| *kind == Kind::Note)
            .unwrap_or(0);
        self.kind_menu.selectItemAtIndex(index as isize + 1);
        self.chapter_menu.selectItemAtIndex(0);
        self.pages.setStringValue(&ns(""));
        self.query.setStringValue(&ns(""));
        self.filter(root)
    }

    fn current(&self) -> Option<&Book> {
        self.books
            .get(self.book_menu.indexOfSelectedItem() as usize)
    }

    pub fn choose_book(&mut self, store: &Store, root: &Path) -> Result<()> {
        let book = self.current().ok_or("请选择书籍。")?.clone();
        let epub = book.format == BookFormat::Epub;
        self.chapter_job = None;
        self.chapters.clear();
        self.chapter_menu.removeAllItems();
        self.chapter_menu.addItemWithTitle(&ns("全部章节"));
        self.chapter_menu.setEnabled(false);
        self.pages.setHidden(epub);
        self.pages.setStringValue(&ns(""));
        if epub {
            let path = root.join("library").join(format!("{}.epub", book.id));
            let (send, output) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("wenjian-record-chapters".into())
                .spawn(move || {
                    let result = Publication::open(&path).map(|book| {
                        book.chapters
                            .into_iter()
                            .map(|chapter| chapter.title)
                            .collect()
                    });
                    let _ = send.send(result);
                })?;
            self.chapter_job = Some(output);
        } else {
            self.load_pdf_chapters(store, &book.id)?;
        }
        self.filter(root)
    }

    fn selected_chapter(&self) -> Option<&ChapterFilter> {
        let index = usize::try_from(self.chapter_menu.indexOfSelectedItem())
            .ok()?
            .checked_sub(1)?;
        self.chapters.get(index)
    }

    fn load_pdf_chapters(&mut self, store: &Store, book: &str) -> Result<()> {
        let stored = store.pdf_chapters(book)?;
        let mut entries = Vec::new();
        if let Some(first) = stored.first().filter(|first| first.start > 0) {
            entries.push(ChapterFilter {
                id: -1,
                title: "未分章".into(),
                range: 0..=first.start - 1,
            });
        }
        for (index, chapter) in stored.iter().enumerate() {
            let last = stored
                .get(index + 1)
                .map_or(i64::MAX as usize, |next| next.start - 1);
            entries.push(ChapterFilter {
                id: chapter.id,
                title: chapter.title.clone(),
                range: chapter.start..=last,
            });
        }
        self.replace_chapters(entries, BookFormat::Pdf);
        Ok(())
    }

    pub fn refresh_pdf_chapters(&mut self, store: &Store, root: &Path, book: &str) -> Result<()> {
        if self
            .current()
            .is_some_and(|selected| selected.id == book && selected.format == BookFormat::Pdf)
        {
            self.load_pdf_chapters(store, book)?;
            self.filter(root)?;
        }
        Ok(())
    }

    fn replace_chapters(&mut self, chapters: Vec<ChapterFilter>, format: BookFormat) {
        let selected = self.selected_chapter().map(|item| item.id);
        self.chapter_menu.removeAllItems();
        self.chapter_menu.addItemWithTitle(&ns("全部章节"));
        for (index, chapter) in chapters.iter().enumerate() {
            let label = if format == BookFormat::Pdf {
                format!("第 {} 页 · {}", chapter.range.start() + 1, chapter.title)
            } else {
                format!("{}  {}", index + 1, chapter.title)
            };
            self.chapter_menu.addItemWithTitle(&ns(&label));
        }
        let selected = selected
            .and_then(|id| chapters.iter().position(|chapter| chapter.id == id))
            .map_or(0, |index| index as isize + 1);
        self.chapter_menu.selectItemAtIndex(selected);
        self.chapter_menu.setEnabled(!chapters.is_empty());
        self.chapters = chapters;
    }

    fn filter_values(&self) -> Result<Filter> {
        let book = self.current().ok_or("请选择书籍。")?;
        let kind = Kind::ALL
            .get(self.kind_menu.indexOfSelectedItem().saturating_sub(1) as usize)
            .filter(|_| self.kind_menu.indexOfSelectedItem() > 0)
            .copied();
        let chapter = self.selected_chapter().map(|chapter| chapter.range.clone());
        let pages = if book.format == BookFormat::Pdf {
            reading_records::pdf_pages(&field_text(&self.pages))?
        } else {
            None
        };
        let location = match (chapter, pages) {
            (Some(a), Some(b)) => Some((*a.start().max(b.start()))..=(*a.end().min(b.end()))),
            (chapter, pages) => chapter.or(pages),
        };
        Ok(Filter {
            book: book.id.clone(),
            kind,
            location,
            query: field_text(&self.query),
        })
    }

    pub fn filter(&mut self, root: &Path) -> Result<()> {
        self.accepted = Some(self.filter_values()?);
        self.cursor_stack.truncate(1);
        self.start(root, false)
    }

    fn start(&mut self, root: &Path, preserving: bool) -> Result<()> {
        let filter = self.accepted.clone().ok_or("请选择要查找的书籍。")?;
        let cursor = self.cursor_stack.last().copied().flatten();
        self.job = Some(Job::start(root.to_owned(), filter, cursor)?);
        self.preserving = preserving;
        self.refresh_pending = false;
        self.previous.setEnabled(false);
        self.next.setEnabled(false);
        if !preserving {
            self.page = None;
            self.scroll.setDocumentView(None);
            self.set_details(None);
            self.message("正在查找…");
        }
        Ok(())
    }

    pub fn turn(&mut self, root: &Path, forward: bool) -> Result<()> {
        if forward {
            let Some(cursor) = self.page.as_ref().and_then(|page| page.next) else {
                return Ok(());
            };
            self.cursor_stack.push(Some(cursor));
        } else if self.cursor_stack.len() > 1 {
            self.cursor_stack.pop();
        } else {
            return Ok(());
        }
        self.start(root, false)
    }

    pub fn poll(&mut self, owner: &Controller, root: &Path) {
        if let Some(result) = self
            .chapter_job
            .as_ref()
            .and_then(|job| match job.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("无法读取 EPUB 章节。".into())),
            })
        {
            self.chapter_job = None;
            match result {
                Ok(chapters) => {
                    let entries = chapters
                        .into_iter()
                        .enumerate()
                        .map(|(index, title)| ChapterFilter {
                            id: index as i64,
                            title,
                            range: index..=index,
                        })
                        .collect();
                    self.replace_chapters(entries, BookFormat::Epub);
                    self.render(owner, true);
                }
                Err(error) => self.message(&error.to_string()),
            }
        }
        if let Some(result) = self.job.as_ref().and_then(Job::poll) {
            self.job = None;
            match result {
                Ok(page) => {
                    self.previous.setEnabled(self.cursor_stack.len() > 1);
                    self.next.setEnabled(page.next.is_some());
                    self.message(&if page.rows.is_empty() {
                        "没有找到记录。".into()
                    } else {
                        format!("第 {} 组 · {} 条", self.cursor_stack.len(), page.rows.len())
                    });
                    if self
                        .selected
                        .is_some_and(|id| !page.rows.iter().any(|row| row.cursor.1 == id))
                    {
                        self.set_details(None);
                    }
                    self.page = Some(page);
                    self.render(owner, self.preserving);
                }
                Err(error) => self.message(&error.to_string()),
            }
        }
        if self.refresh_pending && self.job.is_none() && self.window.isVisible() {
            self.refresh_pending = false;
            if let Err(error) = self.start(root, true) {
                self.message(&error.to_string());
            }
        }
    }

    fn location(&self, number: usize) -> String {
        let chapter = self
            .chapters
            .iter()
            .find(|chapter| chapter.range.contains(&number));
        match (self.current().map(|book| book.format), chapter) {
            (Some(BookFormat::Epub), Some(chapter)) => chapter.title.clone(),
            (Some(BookFormat::Epub), None) => format!("第 {} 节", number + 1),
            (_, Some(chapter)) if chapter.id >= 0 => {
                format!("{} · 第 {} 页", chapter.title, number + 1)
            }
            (_, _) => format!("第 {} 页", number + 1),
        }
    }

    fn render(&self, owner: &Controller, preserving: bool) {
        let Some(page) = &self.page else {
            return;
        };
        let clip = self.scroll.contentView();
        let size = clip.bounds().size;
        let distance_from_top = self.scroll.documentView().map_or(0.0, |view| {
            (view.bounds().size.height - size.height - clip.bounds().origin.y).max(0.0)
        });
        let height = (page.rows.len() as f64 * 37.0).max(size.height);
        let area = NSView::initWithFrame(owner.mtm().alloc(), rect(0.0, 0.0, size.width, height));
        for (index, record) in page.rows.iter().enumerate() {
            let brief = if record.comment.trim().is_empty() {
                &record.quote
            } else {
                &record.comment
            };
            let brief: String = brief
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(82)
                .collect();
            let title = format!(
                "{} · {}   {brief}",
                record.kind.label(),
                self.location(record.cursor.0)
            );
            let row = button(
                owner,
                &title,
                sel!(selectReadingRecord:),
                rect(
                    3.0,
                    height - (index + 1) as f64 * 37.0,
                    (size.width - 6.0).max(1.0),
                    32.0,
                ),
            );
            row.setAlignment(NSTextAlignment::Left);
            row.setTag(index as isize);
            row.setToolTip(Some(&ns(&title)));
            area.addSubview(&row);
        }
        self.scroll.setDocumentView(Some(&area));
        let maximum = (height - size.height).max(0.0);
        clip.scrollToPoint(NSPoint::new(
            0.0,
            if preserving {
                (maximum - distance_from_top).max(0.0)
            } else {
                maximum
            },
        ));
        self.scroll.reflectScrolledClipView(&clip);
    }

    pub fn select(&mut self, store: &Store, index: usize) -> Result<()> {
        let row = self
            .page
            .as_ref()
            .and_then(|page| page.rows.get(index))
            .ok_or("这条记录已不可用。")?;
        let id = row.cursor.1;
        let mark = store.reading_mark(id)?.ok_or("这条阅读记录已不可用。")?;
        let comment = if row.kind == Kind::Note {
            store
                .process_note(id)?
                .map(|note| note.body)
                .unwrap_or_default()
        } else if row.kind == Kind::Zotero {
            store
                .zotero_annotation(id)?
                .map(|note| note.comment)
                .unwrap_or_default()
        } else {
            String::new()
        };
        let title = format!(
            "{} · {} · {}",
            row.kind.label(),
            self.location(row.cursor.0),
            timestamp(row.created_at)
        );
        self.set_details(Some((id, title, mark.anchor.quote, comment)));
        self.update_delete(store.root());
        Ok(())
    }

    pub fn update_delete(&self, root: &Path) {
        self.delete
            .setHidden(self.selected.is_none() || !crate::plugins::enabled(root));
    }

    pub fn selected(&self) -> Option<i64> {
        self.selected
    }

    pub fn rehearsed_ready(&self) -> bool {
        self.job.is_none() && self.chapter_job.is_none() && !self.refresh_pending
    }

    pub fn rehearsed_ids(&self) -> Vec<i64> {
        self.page.as_ref().map_or_else(Vec::new, |page| {
            page.rows.iter().map(|row| row.cursor.1).collect()
        })
    }

    pub fn rehearsed_filter(
        &mut self,
        root: &Path,
        kind: Kind,
        pages: &str,
        chapter_menu_index: isize,
        query: &str,
    ) -> Result<()> {
        let index = Kind::ALL
            .iter()
            .position(|candidate| *candidate == kind)
            .unwrap();
        self.kind_menu.selectItemAtIndex(index as isize + 1);
        self.pages.setStringValue(&ns(pages));
        self.chapter_menu.selectItemAtIndex(chapter_menu_index);
        self.query.setStringValue(&ns(query));
        self.filter(root)
    }

    pub fn rehearsed_text(&self) -> (String, String) {
        (
            self.quote.string().to_string(),
            self.comment.string().to_string(),
        )
    }

    fn set_details(&mut self, data: Option<(i64, String, String, String)>) {
        let (title, quote, body) = if let Some((id, title, quote, body)) = data {
            self.selected = Some(id);
            (title, quote, body)
        } else {
            self.selected = None;
            ("选择一条记录".into(), String::new(), String::new())
        };
        self.details.setStringValue(&ns(&title));
        self.details.setToolTip(Some(&ns(&title)));
        self.quote.setString(&ns(&quote));
        self.comment.setString(&ns(&body));
        for view in [&self.quote, &self.comment] {
            view.scrollRangeToVisible(NSRange::new(0, 0));
        }
        self.open.setEnabled(self.selected.is_some());
        if self.selected.is_none() {
            self.delete.setHidden(true);
        }
    }
}

fn field_text(field: &NSTextField) -> String {
    field
        .currentEditor()
        .map(|text| text.string())
        .unwrap_or_else(|| field.stringValue())
        .to_string()
}
