use crate::app::{Controller, button, ns, popup, rect};
use crate::autosave::Autosave;
use crate::board::BoardView;
use crate::store::{Result, Store};
use crate::{appearance, board, question_view::timestamp};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSPoint, NSRange, NSRect, NSSize};
use std::time::Instant;

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Target {
    Note(String, Option<i64>),
    Mark(i64),
}

struct Entry {
    target: Target,
    title: String,
    excerpt: String,
    book: String,
    updated_at: i64,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum ShelfScope {
    All,
    Unfiled,
    Folder(i64),
    Book(String),
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Resume {
    source: usize,
    scopes: [ShelfScope; 2],
    query: String,
    books: String,
    topics: Vec<String>,
    chapter: Option<String>,
    marks: bool,
    current: Option<Target>,
    caret: usize,
    limit: usize,
}

struct PageCursor {
    allowed: std::collections::HashSet<String>,
    query: String,
    chapter: Option<String>,
    marks: bool,
    generation: crate::sync_schedule::Generation,
    total: usize,
}

pub struct Notes {
    pub view: Retained<NSView>,
    source: Retained<NSSegmentedControl>,
    source_query: Retained<NSSearchField>,
    scope: Retained<NSPopUpButton>,
    scopes: Vec<ShelfScope>,
    source_scopes: [ShelfScope; 2],
    last_source: usize,
    title: Retained<NSTextField>,
    query: Retained<NSSearchField>,
    topic_filter: Retained<NSPopUpButton>,
    topics: Vec<String>,
    active_topics: Vec<String>,
    chapter_filter: Retained<NSPopUpButton>,
    count: Retained<NSTextField>,
    list: Retained<NSScrollView>,
    empty: Retained<NSView>,
    detail: Retained<NSView>,
    reading_title: Retained<NSTextField>,
    reading_text: Retained<BoardView>,
    delete: Retained<NSButton>,
    notice: Retained<NSTextField>,
    due: Autosave,
    records: Retained<NSButton>,
    more: Retained<NSButton>,
    result_limit: usize,
    show_marks: bool,
    current: Option<Target>,
    resume_caret: Option<usize>,
    entries: Vec<Entry>,
    cursor: Option<PageCursor>,
}

impl Notes {
    pub fn new(owner: &Controller, frame: NSRect) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let width = frame.size.width;
        let height = frame.size.height;
        let ink = appearance::color(0x36483e, 0xcbdcd2);
        let soft = appearance::color(0x7a8b73, 0xb6c3ad);
        let rule = appearance::color(0xe0e5d9, 0x3a4238);
        let paper = appearance::color(0xf8f7f2, 0x252b25);
        let view = NSView::initWithFrame(m.alloc(), frame);
        view.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        let background = appearance::surface(m, view.bounds(), &paper);
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&background);

        let rail = appearance::surface(
            m,
            rect(0.0, 0.0, 191.0, height),
            &appearance::color(0xf0f2e9, 0x2b3229),
        );
        rail.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&rail);
        let source = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &objc2_foundation::NSArray::from_retained_slice(&[ns("读书"), ns("Zotero")]),
                NSSegmentSwitchTracking::SelectOne,
                Some(owner),
                Some(sel!(filterWritingNotes:)),
                m,
            )
        };
        source.setFrame(rect(11.0, height - 58.0, 170.0, 38.0));
        source.setSelectedSegment(0);
        source.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&source);
        let source_query = query_field(
            owner,
            &rail,
            rect(14.0, height - 100.0, 164.0, 28.0),
            "查找书目",
        );
        let scope = popup(
            owner,
            sel!(filterWritingNotes:),
            rect(10.0, height - 141.0, 172.0, 31.0),
        );
        scope.setAccessibilityLabel(Some(&ns("按书目或文件夹查看")));
        scope.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&scope);
        let rail_edge = appearance::surface(m, rect(191.0, 0.0, 1.0, height), &rule);
        rail_edge.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&rail_edge);

        let middle = NSView::initWithFrame(m.alloc(), rect(192.0, 0.0, 306.0, height));
        middle.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&middle);
        let kicker = label(
            m,
            "阅读笔记",
            rect(18.0, height - 43.0, 270.0, 18.0),
            11.0,
            &soft,
        );
        kicker.setAutoresizingMask(A::ViewMinYMargin);
        middle.addSubview(&kicker);
        let title = label(
            m,
            "全部读书",
            rect(18.0, height - 73.0, 270.0, 26.0),
            18.0,
            &ink,
        );
        title.setFont(Some(&NSFont::boldSystemFontOfSize(18.0)));
        title.setAutoresizingMask(A::ViewMinYMargin);
        middle.addSubview(&title);
        let query = query_field(
            owner,
            &middle,
            rect(18.0, height - 126.0, 270.0, 37.0),
            "搜索标题、正文或摘录",
        );
        let topic_filter = popup(
            owner,
            sel!(changeWritingTopic:),
            rect(16.0, height - 150.0, 112.0, 26.0),
        );
        let chapter_filter = popup(
            owner,
            sel!(filterWritingNotes:),
            rect(130.0, height - 150.0, 157.0, 26.0),
        );
        for (button, label) in [(&topic_filter, "主题"), (&chapter_filter, "更多筛选")] {
            button.addItemWithTitle(&ns(label));
            appearance::quiet_menu(button);
            button.setAccessibilityLabel(Some(&ns(label)));
            button.setAutoresizingMask(A::ViewMinYMargin);
            middle.addSubview(button);
        }
        let records = button(
            owner,
            "▸ 摘录与批注",
            sel!(toggleWritingMarks:),
            rect(18.0, 9.0, 270.0, 29.0),
        );
        records.setAlignment(NSTextAlignment::Left);
        appearance::toolbar_button(&records);
        records.setFrame(rect(18.0, 9.0, 130.0, 29.0));
        middle.addSubview(&records);
        let more = button(
            owner,
            "继续显示",
            sel!(moreWritingNotes:),
            rect(152.0, 9.0, 130.0, 29.0),
        );
        appearance::toolbar_button(&more);
        more.setHidden(true);
        middle.addSubview(&more);
        let count = label(m, "", rect(18.0, height - 178.0, 270.0, 24.0), 11.0, &soft);
        count.setAutoresizingMask(A::ViewMinYMargin);
        middle.addSubview(&count);
        let list = NSScrollView::initWithFrame(m.alloc(), rect(18.0, 42.0, 272.0, height - 225.0));
        list.setDrawsBackground(false);
        list.setHasVerticalScroller(true);
        list.setAutohidesScrollers(true);
        list.setAutoresizingMask(A::ViewHeightSizable);
        middle.addSubview(&list);
        let middle_edge = appearance::surface(m, rect(498.0, 0.0, 1.0, height), &rule);
        middle_edge.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&middle_edge);

        let width = (width - 499.0).max(200.0);
        let detail = NSView::initWithFrame(m.alloc(), rect(499.0, 0.0, width, height));
        detail.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&detail);
        let empty = NSView::initWithFrame(
            m.alloc(),
            rect((width - 350.0) / 2.0, (height - 103.0) / 2.0, 350.0, 103.0),
        );
        empty.setAutoresizingMask(
            A::ViewMinYMargin | A::ViewMaxYMargin | A::ViewMinXMargin | A::ViewMaxXMargin,
        );
        let note = label(
            m,
            "选择一篇笔记，继续写下你的思考。",
            rect(0.0, 39.0, 350.0, 24.0),
            13.0,
            &soft,
        );
        note.setAlignment(NSTextAlignment::Center);
        let hint = label(
            m,
            "也可以先从左侧选择书目。",
            rect(0.0, 7.0, 350.0, 22.0),
            12.0,
            &soft,
        );
        hint.setAlignment(NSTextAlignment::Center);
        empty.addSubview(&note);
        empty.addSubview(&hint);
        if let Some(image) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("book"), None)
        {
            let icon = NSImageView::imageViewWithImage(&image, m);
            icon.setFrame(rect(159.0, 68.0, 31.0, 28.0));
            icon.setContentTintColor(Some(&soft));
            empty.addSubview(&icon);
        }
        detail.addSubview(&empty);

        let reader = NSView::initWithFrame(m.alloc(), detail.bounds());
        reader.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        detail.addSubview(&reader);
        let reading_title =
            NSTextField::initWithFrame(m.alloc(), rect(23.0, height - 72.0, width - 45.0, 37.0));
        reading_title.setBordered(false);
        reading_title.setDrawsBackground(false);
        reading_title.setFocusRingType(NSFocusRingType::None);
        reading_title.setPlaceholderString(Some(&ns("标题（选填）")));
        reading_title.setAccessibilityLabel(Some(&ns("笔记标题")));
        reading_title.setFont(Some(&NSFont::boldSystemFontOfSize(22.0)));
        reading_title.setTextColor(Some(&ink));
        reading_title.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        reader.addSubview(&reading_title);
        let scroll =
            NSScrollView::initWithFrame(m.alloc(), rect(24.0, 66.0, width - 48.0, height - 151.0));
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setBackgroundColor(&paper);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        let reading_text = BoardView::new_for_scroll(owner, scroll.bounds());
        reading_text.setRichText(true);
        reading_text.setImportsGraphics(false);
        reading_text.setAllowsUndo(true);
        reading_text.setBackgroundColor(&paper);
        reading_text.setTextColor(Some(&ink));
        reading_text.setTextContainerInset(NSSize::new(0.0, 5.0));
        reading_text.setFont(Some(&NSFont::systemFontOfSize(16.0)));
        reading_text.setAccessibilityLabel(Some(&ns("笔记正文")));
        scroll.setDocumentView(Some(&reading_text));
        reader.addSubview(&scroll);
        let notice = label(m, "", rect(150.0, 20.0, width - 253.0, 24.0), 12.0, &soft);
        notice.setAutoresizingMask(A::ViewWidthSizable);
        reader.addSubview(&notice);
        unsafe {
            let center = NSNotificationCenter::defaultCenter();
            center.addObserver_selector_name_object(
                owner,
                sel!(writingNoteChanged:),
                Some(NSControlTextDidChangeNotification),
                Some(&reading_title),
            );
            center.addObserver_selector_name_object(
                owner,
                sel!(writingNoteChanged:),
                Some(NSTextDidChangeNotification),
                Some(&reading_text),
            );
        }
        let open = button(
            owner,
            "回到书中",
            sel!(openWritingSource:),
            rect(23.0, 19.0, 103.0, 31.0),
        );
        appearance::toolbar_button(&open);
        appearance::add_icon(&open, "book");
        reader.addSubview(&open);
        let delete = button(
            owner,
            "删除",
            sel!(deleteWritingNote:),
            rect(width - 96.0, 19.0, 74.0, 31.0),
        );
        appearance::toolbar_button(&delete);
        appearance::add_icon(&delete, "trash");
        delete.setAutoresizingMask(A::ViewMinXMargin);
        delete.setAccessibilityLabel(Some(&ns("删除当前阅读记录")));
        delete.setHidden(true);
        reader.addSubview(&delete);
        reader.setHidden(true);
        Self {
            view,
            source,
            source_query,
            scope,
            scopes: Vec::new(),
            source_scopes: [ShelfScope::All, ShelfScope::All],
            last_source: 0,
            title,
            query,
            topic_filter,
            topics: Vec::new(),
            active_topics: Vec::new(),
            chapter_filter,
            count,
            list,
            empty,
            detail: reader,
            reading_title,
            reading_text,
            delete,
            notice,
            due: Autosave::default(),
            records,
            more,
            result_limit: 60,
            show_marks: false,
            current: None,
            resume_caret: None,
            entries: Vec::new(),
            cursor: None,
        }
    }

    pub(crate) fn snapshot(&self) -> Resume {
        Resume {
            source: self.last_source,
            scopes: self.source_scopes.clone(),
            query: self.query.stringValue().to_string(),
            books: self.source_query.stringValue().to_string(),
            topics: self.active_topics.clone(),
            chapter: self
                .chapter_filter
                .titleOfSelectedItem()
                .filter(|_| self.chapter_filter.indexOfSelectedItem() > 0)
                .map(|t| t.to_string()),
            marks: self.show_marks,
            current: self.current.clone(),
            limit: self.result_limit,
            caret: NSTextInputClient::selectedRange(self.reading_text.as_super()).location,
        }
    }

    pub(crate) fn restore(&mut self, r: Resume) {
        self.last_source = r.source.min(1);
        self.source.setSelectedSegment(self.last_source as isize);
        self.scopes.clear();
        self.source_scopes = r.scopes;
        self.query.setStringValue(&ns(&r.query));
        self.source_query.setStringValue(&ns(&r.books));
        self.active_topics = r.topics;
        if let Some(title) = r.chapter {
            self.chapter_filter.addItemWithTitle(&ns(&title));
            self.chapter_filter.selectItemWithTitle(&ns(&title));
        }
        self.show_marks = r.marks;
        if r.marks {
            self.records.setTitle(&ns("▾ 摘录与批注"));
        }
        self.current = r.current;
        self.resume_caret = Some(r.caret);
        self.result_limit = r.limit.clamp(60, 1200);
    }

    pub fn reopen(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.reload_results(owner, store, true)
    }

    pub fn source(&self) -> Option<Target> {
        self.current.clone()
    }

    pub fn rehearse_body(&self) -> String {
        self.reading_text.string().to_string()
    }

    pub fn selected_title(&self) -> String {
        self.reading_title.stringValue().to_string()
    }

    pub fn update_delete(&self, store: &Store) {
        self.delete
            .setHidden(self.current.is_none() || !crate::plugins::enabled(store.root()));
    }

    pub fn refresh_after_archive(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.reload_results(owner, store, true)?;
        if self
            .current
            .as_ref()
            .is_some_and(|target| !self.entries.iter().any(|entry| &entry.target == target))
        {
            self.current = None;
            self.due.clear();
            self.detail.setHidden(true);
            self.empty.setHidden(false);
        }
        self.update_delete(store);
        Ok(())
    }

    pub fn toggle_marks(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        let showing = self.show_marks;
        self.show_marks = !self.show_marks;
        self.records.setTitle(&ns(if showing {
            "▸ 摘录与批注"
        } else {
            "▾ 摘录与批注"
        }));
        self.reload(owner, store)
    }

    pub fn reload(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.result_limit = 60;
        self.reload_results(owner, store, false)
    }

    pub fn change_topic(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        let index = self.topic_filter.indexOfSelectedItem();
        self.topic_filter.selectItemAtIndex(0);
        if index == 1 {
            self.active_topics.clear();
        } else if let Some(topic) = self.topics.get(index.saturating_sub(2) as usize) {
            if let Some(index) = self.active_topics.iter().position(|active| active == topic) {
                self.active_topics.remove(index);
            } else {
                self.active_topics.push(topic.clone());
            }
        }
        self.reload(owner, store)
    }

    pub fn load_more(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(store)?;
        let cursor = self.cursor.as_ref().filter(|cursor|
            cursor.marks == self.show_marks && cursor.query == self.query.stringValue().to_string().trim().to_lowercase());
        if let Some(cursor) = cursor
            && cursor.generation == crate::sync_schedule::Generation::read(store)?
            && let Some(doc) = self.list.documentView()
        {
            let offset = self.entries.len();
            let (added, total) = page_entries(store, &cursor.allowed, &cursor.query,
                &self.active_topics, cursor.chapter.as_deref(), self.show_marks, 60, offset)?;
            if total == cursor.total && !added.is_empty()
                && cursor.generation == crate::sync_schedule::Generation::read(store)? {
                let clip = self.list.contentView();
                let viewport = clip.bounds();
                let previous = doc.frame().size;
                let height = viewport.size.height.max((offset + added.len()) as f64 * 103.);
                let dy = height - previous.height;
                // Keep existing targets and the current editor intact. AppKit's
                // document origin is at the bottom, so move old rows up together.
                doc.setFrameSize(NSSize::new(previous.width, height));
                for child in doc.subviews().iter() {
                    let origin = child.frame().origin;
                    child.setFrameOrigin(NSPoint::new(origin.x, origin.y + dy));
                }
                self.entries.extend(added);
                self.result_limit = self.entries.len();
                self.render_rows(owner, &doc, height, offset);
                self.more.setHidden(self.entries.len() >= total);
                clip.scrollToPoint(NSPoint::new(0., (viewport.origin.y+dy).max(0.)));
                self.list.reflectScrolledClipView(&clip);
                return Ok(());
            }
        }
        // A save can reorder rows. Re-read a coherent list if its generation changed.
        self.result_limit = self.result_limit.saturating_add(60);
        self.reload_results(owner, store, true)
    }

    fn reload_results(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        preserve_scroll: bool,
    ) -> Result<()> {
        self.flush(store)?;
        let mode = self.source.selectedSegment() == 1;
        let mode_index = usize::from(mode);
        let label = if mode { "全部文献" } else { "全部读书" };
        if let Some(selection) = self.scopes.get(self.scope.indexOfSelectedItem() as usize) {
            self.source_scopes[self.last_source] = selection.clone();
        }
        self.last_source = mode_index;
        let selected = self.source_scopes[mode_index].clone();
        let book_query = self
            .source_query
            .stringValue()
            .to_string()
            .trim()
            .to_lowercase();
        let folders = store.book_folders()?;
        let books = store.books()?;
        let zotero = zotero_books(store)?;
        let book_matches = books
            .iter()
            .filter(|b| zotero.contains(&b.id) == mode)
            .filter(|b| {
                book_query.is_empty()
                    || b.title.to_lowercase().contains(&book_query)
                    || b.author.to_lowercase().contains(&book_query)
            })
            .collect::<Vec<_>>();
        self.scope.removeAllItems();
        self.scope.addItemWithTitle(&ns(label));
        self.scope.addItemWithTitle(&ns("未分类"));
        self.scopes = vec![ShelfScope::All, ShelfScope::Unfiled];
        let mut append = |label: &str, key: ShelfScope| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    owner.mtm().alloc(),
                    &ns(label),
                    None,
                    &ns(""),
                )
            };
            if let Some(menu) = self.scope.menu() {
                menu.addItem(&item);
                self.scopes.push(key);
            }
        };
        let mut title_counts = std::collections::HashMap::<&str, usize>::new();
        let mut occupied = std::collections::HashSet::new();
        for book in &book_matches {
            *title_counts.entry(book.title.as_str()).or_default() += 1;
            if let Some(id) = book.folder { occupied.insert(id); }
        }
        for folder in &folders {
            if occupied.contains(&folder.id) {
                append(&folder.name, ShelfScope::Folder(folder.id));
            }
        }
        for book in &book_matches {
            let same_title = title_counts[book.title.as_str()] > 1;
            let title = if same_title && !book.author.is_empty() {
                format!("《{}》 · {}", book.title, book.author)
            } else {
                format!("《{}》", book.title)
            };
            append(&title, ShelfScope::Book(book.id.clone()));
        }
        let choice = self
            .scopes
            .iter()
            .position(|scope| *scope == selected)
            .unwrap_or(0);
        self.scope.selectItemAtIndex(choice as isize);
        let current = &self.scopes[choice];
        let allowed = book_matches
            .into_iter()
            .filter(|b| match current {
                ShelfScope::All => true,
                ShelfScope::Unfiled => b.folder.is_none(),
                ShelfScope::Folder(folder) => b.folder == Some(*folder),
                ShelfScope::Book(book) => &b.id == book,
            })
            .map(|book| book.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let heading = if choice == 0 {
            label.into()
        } else {
            self.scope
                .titleOfSelectedItem()
                .map(|s| s.to_string())
                .unwrap_or_else(|| label.into())
        };
        self.title.setStringValue(&ns(&heading));
        let text = self.query.stringValue().to_string().trim().to_lowercase();
        self.topics = values_in_scope(
            store,
            "SELECT book_id,topic FROM reading_note_topics t WHERE board_id=0 OR EXISTS (SELECT 1 FROM reading_boards r WHERE r.id=t.board_id AND r.plugin_archived_at IS NULL) ORDER BY topic COLLATE NOCASE",
            &allowed,
        )?;
        let chapters = values_in_scope(
            store,
            "SELECT book_id,title FROM pdf_chapters
             UNION SELECT m.book_id,COALESCE(e.title,'EPUB 第 '||(m.page+1)||' 节')
                 FROM marks m JOIN books b ON b.id=m.book_id
                 LEFT JOIN epub_chapter_titles e ON e.book_id=m.book_id AND e.section=m.page
             WHERE b.format='epub' AND m.plugin_archived_at IS NULL ORDER BY 2",
            &allowed,
        )?;
        self.active_topics
            .retain(|topic| self.topics.contains(topic));
        self.topic_filter.removeAllItems();
        let caption = match self.active_topics.len() {
            0 => "主题".into(),
            n => format!("主题 · {n}"),
        };
        self.topic_filter.addItemWithTitle(&ns(&caption));
        self.topic_filter.addItemWithTitle(&ns("清除主题筛选"));
        for topic in &self.topics {
            let prefix = if self.active_topics.contains(topic) {
                "✓"
            } else {
                "  "
            };
            self.topic_filter
                .addItemWithTitle(&ns(&format!("{prefix} {topic}")));
        }
        self.topic_filter.selectItemAtIndex(0);
        let chapter = update_filter(&self.chapter_filter, "更多筛选", &chapters);
        let show_marks = self.show_marks;
        let generation = crate::sync_schedule::Generation::read(store)?;
        let (entries, total) = source_entries(
            store,
            &allowed,
            &text,
            &self.active_topics,
            chapter.as_deref(),
            show_marks,
            self.result_limit,
        )?;
        self.cursor = Some(PageCursor { allowed, query: text, chapter, marks: show_marks, generation, total });
        self.entries = entries;
        self.more.setHidden(self.entries.len() == total);
        self.count.setStringValue(&ns(&format!(
            "{heading} · {} {}",
            total,
            if show_marks { "条" } else { "篇" }
        )));

        let viewport = self.list.contentView().bounds();
        let prior_height = self
            .list
            .documentView()
            .map_or(viewport.size.height, |doc| doc.frame().size.height);
        let previous_top = if preserve_scroll {
            (prior_height - viewport.size.height - viewport.origin.y).max(0.0)
        } else {
            0.0
        };
        let height = viewport.size.height.max(self.entries.len() as f64 * 103.0);
        let m = owner.mtm();
        let doc = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 272.0, height));
        self.render_rows(owner, &doc, height, 0);
        self.list.setDocumentView(Some(&doc));
        let clip = self.list.contentView();
        clip.scrollToPoint(NSPoint::new(
            0.0,
            (height - viewport.size.height - previous_top).max(0.0),
        ));
        self.list.reflectScrolledClipView(&clip);
        if let Some(target) = &self.current {
            if let Some(i) = self.entries.iter().position(|e| &e.target == target) {
                let restoring = self.resume_caret.is_some();
                self.select(store, i)?;
                if restoring {
                    doc.scrollRectToVisible(rect(
                        0.0,
                        height - (i + 1) as f64 * 103.0,
                        260.0,
                        103.0,
                    ));
                }
            } else {
                self.current = None;
                self.resume_caret = None;
                self.detail.setHidden(true);
                self.empty.setHidden(false);
                self.update_delete(store);
            }
        } else {
            self.resume_caret = None;
        }
        Ok(())
    }

    fn render_rows(&self, owner:&Controller, doc:&NSView, height:f64, start:usize) {
        let m=owner.mtm();
        let ink = appearance::color(0x36483e, 0xcbdcd2);
        let soft = appearance::color(0x7a8b73, 0xb6c3ad);
        let rule = appearance::color(0xe0e5d9, 0x3a4238);
        for (index, entry) in self.entries.iter().enumerate().skip(start) {
            let top = height - index as f64 * 103.0;
            doc.addSubview(&appearance::surface(
                m,
                rect(0.0, top - 1.0, 269.0, 1.0),
                &rule,
            ));
            let title = self::label(
                m,
                &entry.title,
                rect(9.0, top - 42.0, 246.0, 23.0),
                14.0,
                &ink,
            );
            title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
            doc.addSubview(&title);
            doc.addSubview(&self::label(
                m,
                &entry.excerpt,
                rect(9.0, top - 65.0, 246.0, 19.0),
                12.0,
                &soft,
            ));
            doc.addSubview(&self::label(
                m,
                &entry.book,
                rect(9.0, top - 89.0, 135.0, 17.0),
                11.0,
                &soft,
            ));
            let date = timestamp(entry.updated_at);
            doc.addSubview(&self::label(
                m,
                date.get(5..16).unwrap_or(&date),
                rect(175.0, top - 89.0, 84.0, 17.0),
                11.0,
                &soft,
            ));
            let control = button(
                owner,
                "",
                sel!(openWritingNote:),
                rect(0.0, top - 102.0, 269.0, 101.0),
            );
            appearance::toolbar_button(&control);
            control.setTag(index as isize);
            control.setAccessibilityLabel(Some(&ns(&entry.title)));
            doc.addSubview(&control);
        }
    }

    pub fn changed(&mut self) {
        if matches!(self.current, Some(Target::Note(..))) {
            self.due.changed(Instant::now());
        }
    }

    pub fn poll(&mut self, store: &mut Store) {
        let now = Instant::now();
        if self.due.ready(now)
            && !self.composing()
            && let Err(error) = self.flush(store)
        {
            self.due.retry(now);
            self.notice.setStringValue(&ns(&error.to_string()));
        }
    }

    fn composing(&self) -> bool {
        NSTextInputClient::hasMarkedText(self.reading_text.as_super())
            || self
                .reading_title
                .currentEditor()
                .and_then(|editor| editor.downcast::<NSTextView>().ok())
                .is_some_and(|editor| NSTextInputClient::hasMarkedText(&*editor))
    }

    pub fn flush(&mut self, store: &mut Store) -> Result<()> {
        if !self.due.pending() {
            return Ok(());
        }
        if self.composing() {
            return Err("请先完成正在输入的文字。".into());
        }
        if let Some(Target::Note(book, id)) = &self.current {
            let title = self
                .reading_title
                .currentEditor()
                .map(|editor| editor.string())
                .unwrap_or_else(|| self.reading_title.stringValue());
            let body = board::encode(self.reading_text.storage())?;
            store.save_reading_note_draft(book, *id, &title.to_string(), &body)?;
            self.notice.setStringValue(&ns("已保存"));
        }
        self.due.clear();
        Ok(())
    }

    pub fn select(&mut self, store: &mut Store, index: usize) -> Result<()> {
        self.flush(store)?;
        let Some(entry) = self.entries.get(index) else {
            return Ok(());
        };
        let editable = matches!(entry.target, Target::Note(..));
        let title = match &entry.target {
            Target::Note(book, id) => {
                store
                    .reading_boards(book)?
                    .into_iter()
                    .find(|b| b.id == *id)
                    .ok_or("笔记已归档或不存在。")?
                    .title
            }
            Target::Mark(_) => entry.title.clone(),
        };
        let body = match &entry.target {
            Target::Note(book, id) => match id {
                Some(id) => crate::reading_boards::read(&store.db, *id)?.2.body,
                None => store.default_board(book)?.body,
            },
            Target::Mark(id) => {
                let mark = store.reading_mark(*id)?.ok_or("找不到原文。")?;
                match store.process_note(*id)? {
                    Some(note) => format!("{}\n\n{}", mark.anchor.quote, note.body),
                    None => match store.zotero_annotation(*id)? {
                        Some(z) if !z.comment.is_empty() => {
                            format!("{}\n\n{}", mark.anchor.quote, z.comment)
                        }
                        _ => mark.anchor.quote,
                    },
                }
            }
        };
        let same = self.current.as_ref() == Some(&entry.target);
        let saved = self.resume_caret.take();
        if saved.is_none()
            && same
            && self.reading_title.stringValue().to_string() == title
            && board::encode(self.reading_text.storage())? == body
        {
            return Ok(());
        }
        let caret = saved.unwrap_or_else(|| {
            if same {
                NSTextInputClient::selectedRange(self.reading_text.as_super()).location
            } else {
                0
            }
        });
        let (content, _) = board::decode(&body, &NSFont::systemFontOfSize(16.0), self.view.mtm())?;
        self.reading_title.setStringValue(&ns(&title));
        self.reading_title.setEditable(editable);
        self.reading_text.setEditable(editable);
        self.reading_text.setAllowsUndo(false);
        self.reading_text.storage().setAttributedString(&content);
        self.reading_text.setAllowsUndo(true);
        let range = NSRange::new(caret.min(self.reading_text.string().length()), 0);
        self.reading_text.setSelectedRange(range);
        self.reading_text.scrollRangeToVisible(range);
        self.notice.setStringValue(&ns(""));
        self.current = Some(entry.target.clone());
        self.update_delete(store);
        self.empty.setHidden(true);
        self.detail.setHidden(false);
        Ok(())
    }

    pub fn rehearse_edit(&mut self, title: &str, body: &str) {
        self.reading_title.setStringValue(&ns(title));
        self.reading_text.setString(&ns(body));
        self.changed();
    }
}

fn zotero_books(store: &Store) -> Result<std::collections::HashSet<String>> {
    let mut query = store.db.prepare_cached(
        "SELECT book_id FROM zotero_annotations UNION SELECT book_id FROM zotero_book_sources",
    )?;
    let rows = query.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn values_in_scope(
    store: &Store,
    sql: &str,
    allowed: &std::collections::HashSet<String>,
) -> Result<Vec<String>> {
    let mut query = store.db.prepare_cached(sql)?;
    let mut result = std::collections::BTreeSet::new();
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let book: String = row.get(0)?;
        if allowed.contains(&book) {
            result.insert(row.get::<_, String>(1)?);
        }
    }
    Ok(result.into_iter().collect())
}

fn update_filter(filter: &NSPopUpButton, placeholder: &str, values: &[String]) -> Option<String> {
    let previous = filter.titleOfSelectedItem().map(|title| title.to_string());
    filter.removeAllItems();
    filter.addItemWithTitle(&ns(placeholder));
    for item in values {
        filter.addItemWithTitle(&ns(item));
    }
    if let Some(previous) = previous
        && values.contains(&previous)
    {
        filter.selectItemWithTitle(&ns(&previous));
        Some(previous)
    } else {
        filter.selectItemAtIndex(0);
        None
    }
}

fn source_entries(
    store: &Store,
    allowed: &std::collections::HashSet<String>,
    text: &str,
    topic: &[String],
    chapter: Option<&str>,
    marks: bool,
    limit: usize,
) -> Result<(Vec<Entry>, usize)> {
    page_entries(store, allowed, text, topic, chapter, marks, limit, 0)
}

fn page_entries(
    store: &Store,
    allowed: &std::collections::HashSet<String>,
    text: &str,
    topic: &[String],
    chapter: Option<&str>,
    marks: bool,
    limit: usize,
    offset: usize,
) -> Result<(Vec<Entry>, usize)> {
    let allowed_json = serde_json::to_string(allowed)?;
    let topic_json = serde_json::to_string(topic)?;
    let mut query = store.db.prepare_cached(if marks {
        "WITH matched AS (
           SELECT b.id book,m.id,CASE WHEN p.mark_id IS NOT NULL THEN '过程笔记' WHEN z.mark_id IS NOT NULL THEN 'Zotero 批注' ELSE '摘录与高亮' END title,
             b.title book_title,m.created_at updated,substr(COALESCE(p.body,NULLIF(z.comment,''),m.quote),1,140) excerpt,
             row_number() OVER (PARTITION BY COALESCE(p.note_id,m.id) ORDER BY m.id) anchor_rank
           FROM marks m JOIN books b ON b.id=m.book_id LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
           LEFT JOIN zotero_annotations z ON z.mark_id=m.id
           WHERE b.id IN (SELECT value FROM json_each(?4)) AND m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL
             AND (?1='' OR instr(lower(b.title),?1)>0 OR instr(lower(m.quote),?1)>0 OR instr(lower(COALESCE(p.body,'')),?1)>0 OR instr(lower(z.comment),?1)>0)
             AND NOT EXISTS(SELECT 1 FROM json_each(?2) chosen WHERE NOT EXISTS(SELECT 1 FROM reading_note_topics t
                         WHERE t.book_id=b.id AND t.topic=chosen.value AND (t.board_id=0 OR EXISTS (SELECT 1 FROM reading_boards r WHERE r.id=t.board_id AND r.plugin_archived_at IS NULL))))
             AND (?3 IS NULL OR ?3=CASE WHEN b.format='epub' THEN COALESCE((SELECT title FROM epub_chapter_titles e WHERE e.book_id=m.book_id AND e.section=m.page),'EPUB 第 '||(m.page+1)||' 节')
                    ELSE (SELECT c.title FROM pdf_chapters c WHERE c.book_id=m.book_id AND c.start_page<=m.page ORDER BY c.start_page DESC LIMIT 1) END)
         ) SELECT book,id,title,book_title,updated,excerpt,count(*) OVER()
           FROM matched WHERE anchor_rank=1 ORDER BY updated DESC,id DESC,book LIMIT ?5 OFFSET ?6"
    } else {
        "WITH reading_books AS (
           SELECT b.id book,NULL id,b.reading_note_title title,b.title book_title,MAX(COALESCE(d.updated_at,0),COALESCE(n.saved_at,0)) updated,
              COALESCE(d.body,n.body,'') body FROM books b LEFT JOIN boards n ON n.book_id=b.id LEFT JOIN drafts d ON d.book_id=b.id
           WHERE b.plugin_archived_at IS NULL
           UNION ALL
           SELECT b.id,r.id,r.title,b.title,r.updated_at,COALESCE(r.draft,r.body) FROM reading_boards r JOIN books b ON b.id=r.book_id
           WHERE r.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL
         ), unpacked AS (
           SELECT *, substr(body,1,length(?6))=?6 encoded,
                        CASE WHEN substr(body,1,length(?6))=?6 AND json_valid(substr(body,length(?6)+1))
                        THEN substr(body,length(?6)+1) END parts
           FROM reading_books WHERE (title<>'' OR body<>'')
         ), projected AS (
           SELECT *,CASE WHEN encoded THEN COALESCE((SELECT group_concat(CASE WHEN json_extract(value,'$.kind')='text'
                       THEN json_extract(value,'$.value') ELSE json_extract(value,'$.value.label') END, '')
                       FROM json_each(parts)),'') ELSE body END visible
           FROM unpacked
         ), hits AS (
           SELECT book,id,title,book_title,updated,substr(visible,1,160) excerpt FROM projected n WHERE
           (book IN (SELECT value FROM json_each(?4)) OR EXISTS(
             SELECT 1 FROM json_each(n.parts) cite
             JOIN marks source ON source.id=json_extract(cite.value,'$.value.id')
             WHERE json_extract(cite.value,'$.kind')='citation'
               AND json_extract(cite.value,'$.value.target') IS NULL
               AND source.plugin_archived_at IS NULL AND source.book_id IN (SELECT value FROM json_each(?4))))
           AND (?1='' OR instr(lower(title),?1)>0 OR instr(lower(book_title),?1)>0 OR instr(lower(visible),?1)>0
             OR EXISTS(SELECT 1 FROM reading_note_topics t WHERE t.book_id=n.book AND t.board_id=COALESCE(n.id,0) AND instr(lower(t.topic),?1)>0)
             OR EXISTS(SELECT 1 FROM json_each(n.parts) r JOIN marks m ON m.id=json_extract(r.value,'$.value.id')
                       JOIN books b ON b.id=m.book_id WHERE json_extract(r.value,'$.kind')='citation'
                       AND json_extract(r.value,'$.value.target') IS NULL
                       AND m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL AND (instr(lower(m.quote),?1)>0 OR instr(lower(b.title),?1)>0
                            OR EXISTS(SELECT 1 FROM mark_segments part JOIN marks segment ON segment.id=part.mark_id
                                WHERE part.root_id=m.id AND segment.plugin_archived_at IS NULL AND instr(lower(segment.quote),?1)>0)))
             OR EXISTS(SELECT 1 FROM json_each(n.parts) r
                       JOIN board_connections c ON c.id=json_extract(r.value,'$.value.id')
                       JOIN board_connection_versions v ON v.connection_id=c.id AND v.version=c.version
                       WHERE json_extract(r.value,'$.value.target.type')='connection'
                       AND json_extract(r.value,'$.value.target.id')=c.id
                       AND (instr(lower(v.title),?1)>0 OR instr(lower(v.body),?1)>0)))
           AND NOT EXISTS(SELECT 1 FROM json_each(?2) chosen WHERE NOT EXISTS(SELECT 1 FROM reading_note_topics t
                         WHERE t.book_id=n.book AND t.board_id=COALESCE(n.id,0) AND t.topic=chosen.value))
           AND (?3 IS NULL OR EXISTS(
             SELECT 1 FROM json_each(n.parts) r
             JOIN marks m ON m.id=json_extract(r.value,'$.value.id') JOIN books b ON b.id=m.book_id
             WHERE m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL AND json_extract(r.value,'$.kind')='citation' AND json_extract(r.value,'$.value.target') IS NULL
               AND ?3=CASE WHEN b.format='epub' THEN COALESCE((SELECT title FROM epub_chapter_titles e WHERE e.book_id=m.book_id AND e.section=m.page),'EPUB 第 '||(m.page+1)||' 节')
                  ELSE (SELECT c.title FROM pdf_chapters c WHERE c.book_id=m.book_id AND c.start_page<=m.page ORDER BY c.start_page DESC LIMIT 1) END
           ))
         ) SELECT *,count(*) OVER() FROM hits ORDER BY updated DESC,id DESC,book LIMIT ?5 OFFSET ?7"
    })?;
    let parameters = rusqlite::params![text, topic_json, chapter, allowed_json, limit, offset];
    let mut rows = if marks {
        query.query(parameters)?
    } else {
        query.query(rusqlite::params![
            text,
            topic_json,
            chapter,
            allowed_json,
            limit,
            board::FORMAT,
            offset
        ])?
    };
    let mut results = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        let book: String = row.get(0)?;
        let id: Option<i64> = row.get(1)?;
        let title: String = row.get(2)?;
        let excerpt: String = row.get::<_, Option<String>>(5)?.unwrap_or_default();
        total = row.get(6)?;
        let target = if marks {
            Target::Mark(id.ok_or("缺少批注编号。")?)
        } else {
            Target::Note(book, id)
        };
        let title = if title.trim().is_empty() {
            excerpt
                .lines()
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().chars().take(40).collect())
                .unwrap_or_else(|| {
                    if id.is_none() {
                        "随读笔记".into()
                    } else {
                        "未命名笔记".into()
                    }
                })
        } else {
            title
        };
        results.push(Entry {
            target,
            title,
            excerpt: excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
            book: row.get(3)?,
            updated_at: row.get(4)?,
        });
    }
    Ok((results, total))
}

fn label(
    m: MainThreadMarker,
    value: &str,
    frame: NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let text = NSTextField::labelWithString(&ns(value), m);
    text.setFrame(frame);
    text.setFont(Some(&NSFont::systemFontOfSize(size)));
    text.setTextColor(Some(color));
    text.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    text
}

fn query_field(
    owner: &Controller,
    parent: &NSView,
    frame: NSRect,
    placeholder: &str,
) -> Retained<NSSearchField> {
    let field = NSSearchField::initWithFrame(owner.mtm().alloc(), frame);
    field.setPlaceholderString(Some(&ns(placeholder)));
    field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
    field.setSendsSearchStringImmediately(true);
    unsafe {
        field.setTarget(Some(owner));
        field.setAction(Some(sel!(filterWritingNotes:)));
    }
    parent.addSubview(&field);
    field
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Anchor, MarkKind};
    use std::path::PathBuf;

    struct Profile(PathBuf);
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn searches_actual_cited_words_and_counts_beyond_the_first_page() -> Result<()> {
        let profile = Profile(std::env::temp_dir().join(format!(
            "wenjian-writing-notes-{}-{}",
            std::process::id(),
            crate::store::clock_ms()
        )));
        let mut store = Store::open(&profile.0)?;
        let book = store.import_book(std::path::Path::new("tests/fixtures/reading.pdf"))?;
        let allowed = std::collections::HashSet::from([book.clone()]);
        let source = store.add_mark(
            &book,
            MarkKind::Highlight,
            Anchor {
                page: 0,
                start: 0,
                len: 8,
                quote: "原书独有阿尔法".into(),
                rects: vec![],
            },
        )?;
        let note = store.create_reading_board(&book, "检索样例")?;
        let body = board::import_citations(
            "我写的正文【词】",
            &[(
                5,
                8,
                board::Citation::reading(source.id, "自选显示词".into()),
            )],
        )?;
        store.save_reading_note_draft(&book, Some(note), "检索样例", &body)?;
        let (results, total) =
            source_entries(&store, &allowed, "原书独有阿尔法", &[], None, false, 60)?;
        assert_eq!(total, 1);
        store.add_reading_note_topic(&book, Some(note), "经验")?;
        store.add_reading_note_topic(&book, Some(note), "阅读")?;
        assert_eq!(
            source_entries(
                &store,
                &allowed,
                "",
                &["经验".into(), "阅读".into()],
                None,
                false,
                60
            )?
            .1,
            1
        );
        assert_eq!(
            source_entries(
                &store,
                &allowed,
                "",
                &["经验".into(), "未加入".into()],
                None,
                false,
                60
            )?
            .1,
            0
        );

        assert!(matches!(results[0].target,Target::Note(_,Some(id)) if id==note));
        assert_eq!(results[0].excerpt, "我写的正文自选显示词");
        assert_eq!(
            source_entries(&store, &allowed, "citation", &[], None, false, 60)?.1,
            0
        );
        for number in 0..205 {
            store.add_mark(
                &book,
                MarkKind::Highlight,
                Anchor {
                    page: 0,
                    start: number,
                    len: 1,
                    quote: format!("批注 {number}"),
                    rects: vec![],
                },
            )?;
        }
        let (results, total) = source_entries(&store, &allowed, "", &[], None, true, 60)?;
        assert_eq!(total, 206);
        assert_eq!(results.len(), 60);
        let mut ids: Vec<_> = results.into_iter().map(|v|v.target).collect();
        for offset in [60,120,180] {
            let (next, count) = page_entries(&store,&allowed,"",&[],None,true,60,offset)?;
            assert_eq!(count,206);
            ids.extend(next.into_iter().map(|v|v.target));
        }
        let (results, _) = source_entries(&store, &allowed, "", &[], None, true, 240)?;
        assert!(ids.iter().eq(results.iter().map(|v|&v.target)));
        assert!(
            matches!(results.last().map(|entry| &entry.target),Some(Target::Mark(id)) if *id==source.id)
        );
        Ok(())
    }
}
