use crate::app::{Controller, button, ns, rect};
use crate::library_search::{Filters, Hit, Job, PAGE, Target};
use crate::store::Result;
use crate::{appearance, reader_header};
use objc2::AnyThread;
use objc2::{MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::path::Path;

pub struct Finder {
    pub window: Retained<NSWindow>,
    query: Retained<NSTextField>,
    submit_button: Retained<NSButton>,
    source: Retained<NSTextField>,
    references: bool,
    status: Retained<NSTextField>,
    results: Retained<NSScrollView>,
    job: Option<Job>,
    index: crate::library_search::Index,
    scope: Retained<NSPopUpButton>,
    mode: Retained<NSPopUpButton>,
    prev: Retained<NSButton>,
    next: Retained<NSButton>,
    page: usize,
    hits: Vec<Hit>,
    submitted: String,
    picking: bool,
    count: usize,
    request: Option<(std::path::PathBuf, Filters, bool)>,
    options: Retained<NSView>,
    toggle: Retained<NSButton>,
    fields: [Retained<NSTextField>; 3],
    period: Retained<NSPopUpButton>,
}

impl Finder {
    pub fn new(owner: &Controller) -> Self {
        let m = owner.mtm();
        use NSAutoresizingMaskOptions as A;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                rect(0.0, 0.0, 655.0, 518.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 资料查找"));
        window.setContentMinSize(NSSize::new(630.0, 350.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 655.0, 518.0));
        window.setContentView(Some(&view));
        let paper = appearance::surface(m, view.bounds(), &reader_header::note_paper());
        paper.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&paper);
        let query = NSTextField::initWithFrame(m.alloc(), rect(18.0, 473.0, 527.0, 27.0));
        query.setPlaceholderString(Some(&ns("问题、卡片、书籍和笔记")));
        query.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        unsafe {
            query.setTarget(Some(owner));
            query.setAction(Some(sel!(submitLibrarySearch:)));
        }
        view.addSubview(&query);
        let submit = button(
            owner,
            "查找",
            sel!(submitLibrarySearch:),
            rect(553.0, 471.0, 84.0, 31.0),
        );
        submit.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        appearance::reader_action(&submit);
        appearance::add_icon(&submit, "magnifyingglass");
        submit.setContentTintColor(Some(&appearance::action_ink()));
        view.addSubview(&submit);
        let source = NSTextField::labelWithString(&ns(""), m);
        source.setFrame(rect(20., 472., 613., 26.));
        source.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        source.setFont(Some(&NSFont::systemFontOfSize(14.)));
        source.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        source.setHidden(true);
        view.addSubview(&source);
        let status = NSTextField::labelWithString(&ns(""), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let scope = crate::app::popup(
            owner,
            sel!(filterLibraryResults:),
            rect(16., 434., 124., 28.),
        );
        for name in [
            "全部资料",
            "问题与思考",
            "卡片",
            "书籍",
            "阅读笔记",
            "过程笔记",
            "高亮与摘录",
            "Zotero 批注",
            "文稿",
        ] {
            scope.addItemWithTitle(&ns(name));
        }
        let mode = crate::app::popup(
            owner,
            sel!(submitLibrarySearch:),
            rect(145., 434., 120., 28.),
        );
        for name in ["全部词匹配", "任一词匹配"] {
            mode.addItemWithTitle(&ns(name));
        }
        for menu in [&scope, &mode] {
            appearance::quiet_menu(menu);
            menu.setAutoresizingMask(A::ViewMinYMargin);
            view.addSubview(menu);
        }
        let toggle = button(
            owner,
            "筛选",
            sel!(toggleLibraryFilters:),
            rect(279., 434., 70., 28.),
        );
        toggle.setAutoresizingMask(A::ViewMinYMargin);
        appearance::reader_action(&toggle);
        appearance::add_icon(&toggle, "line.3.horizontal.decrease.circle");
        toggle.setContentTintColor(Some(&reader_header::ink()));
        view.addSubview(&toggle);
        let options = NSView::initWithFrame(m.alloc(), rect(16., 395., 622., 32.));
        options.setAutoresizingMask(A::ViewMinYMargin | A::ViewWidthSizable);
        let fields = [
            ("书名", 0., 164.),
            ("章节名", 172., 129.),
            ("笔记主题", 309., 117.),
        ]
        .map(|(name, x, w)| {
            let field = NSTextField::initWithFrame(m.alloc(), rect(x, 3., w, 26.));
            field.setPlaceholderString(Some(&ns(name)));
            field.setToolTip(Some(&ns(match name {
                "笔记主题" => "阅读笔记的主题标签，可只输入一部分",
                "章节名" => "按原文所在的章节查找高亮、批注和引用该章节的笔记",
                _ => "可只输入书名的一部分，按回车查找",
            })));
            unsafe {
                field.setTarget(Some(owner));
                field.setAction(Some(sel!(submitLibrarySearch:)));
            }
            options.addSubview(&field);
            field
        });
        let period =
            crate::app::popup(owner, sel!(submitLibrarySearch:), rect(431., 1., 105., 29.));
        for t in ["不限时间", "近 7 天", "近 30 天", "近一年"] {
            period.addItemWithTitle(&ns(t));
        }
        period.setToolTip(Some(&ns("按记录的最近修改时间筛选")));
        appearance::quiet_menu(&period);
        options.addSubview(&period);
        let reset = button(
            owner,
            "重置",
            sel!(resetLibraryFilters:),
            rect(539., 1., 64., 29.),
        );
        appearance::reader_action(&reset);
        options.addSubview(&reset);
        options.setHidden(true);
        view.addSubview(&options);
        let prev = button(
            owner,
            "上一页",
            sel!(pageLibraryResults:),
            rect(490., 434., 72., 28.),
        );
        let next = button(
            owner,
            "下一页",
            sel!(pageLibraryResults:),
            rect(565., 434., 72., 28.),
        );
        prev.setTag(-1);
        next.setTag(1);
        for item in [&prev, &next] {
            item.setAutoresizingMask(A::ViewMinYMargin | A::ViewMinXMargin);
            appearance::toolbar_button(item);
            item.setEnabled(false);
            view.addSubview(item);
        }
        status.setFont(Some(&NSFont::systemFontOfSize(12.)));
        status.setTextColor(Some(&reader_header::muted()));
        status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        status.setFrame(rect(360.0, 439.0, 127.0, 18.0));
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        view.addSubview(&status);
        let results = NSScrollView::initWithFrame(m.alloc(), rect(12.0, 12.0, 630.0, 416.0));
        results.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        results.setBackgroundColor(&reader_header::header_paper());
        results.setHasVerticalScroller(true);
        results.setAutohidesScrollers(true);
        view.addSubview(&results);
        let finder = Self {
            window,
            query,
            submit_button: submit,
            source,
            references: false,
            status,
            results,
            job: None,
            index: Default::default(),
            scope,
            mode,
            prev,
            next,
            page: 0,
            hits: Vec::new(),
            submitted: String::new(),
            picking: false,
            count: 0,
            request: None,
            options,
            toggle,
            fields,
            period,
        };
        finder.show_prompt();
        finder
    }

    fn empty(&self, title: &str, hint: &str) {
        let page = appearance::empty_page(
            self.window.mtm(), self.results.contentView().bounds(), "magnifyingglass", title, hint,
        );
        self.results.setDocumentView(Some(&page));
    }

    fn show_prompt(&self) {
        self.empty("查找资料", "输入记得的几个词，或按书名、章节和主题筛选");
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        if self.references {
            self.window.makeFirstResponder(None);
        } else {
            self.window.makeFirstResponder(Some(&self.query));
        }
    }

    pub fn references(&self) -> bool {
        self.references
    }

    fn field(field: &NSTextField) -> String {
        field
            .currentEditor()
            .map(|v| v.string())
            .unwrap_or_else(|| field.stringValue())
            .to_string()
            .trim()
            .to_owned()
    }
    fn filters(&self) -> Filters {
        let [book, chapter, topic] = self.fields.each_ref().map(|v| Self::field(v));
        let days: i64 = match self.period.indexOfSelectedItem() {
            1 => 7,
            2 => 30,
            3 => 365,
            _ => 0,
        };
        Filters {
            scope: self.scope.indexOfSelectedItem(),
            book,
            chapter,
            topic,
            after: if days == 0 {
                0
            } else {
                crate::store::clock_ms() - days * 86_400_000
            },
            picking: self.picking,
        }
    }
    fn update_badge(&self) {
        let active = self.period.indexOfSelectedItem() > 0
            || self.fields.iter().any(|f| !Self::field(f).is_empty());
        self.toggle
            .setTitle(&ns(match (self.options.isHidden(), active) {
                (true, true) => "筛选 ·",
                (true, false) => "筛选",
                (false, _) => "收起",
            }));
    }
    pub fn toggle_filters(&self) {
        let show = self.options.isHidden();
        self.options.setHidden(!show);
        let mut frame = self.results.frame();
        frame.size.height += if show { -38. } else { 38. };
        self.results.setFrame(frame);
        self.update_badge();
        if show {
            self.window.makeFirstResponder(Some(&self.fields[0]));
        }
    }
    pub fn reset_filters(&self) {
        self.window.makeFirstResponder(None);
        for f in &self.fields {
            f.setStringValue(&ns(""));
        }
        for m in [&self.scope, &self.mode, &self.period] {
            m.selectItemAtIndex(0);
        }
        self.update_badge();
    }
    fn show_source(&mut self, visible: bool) {
        self.request = None;
        self.reset_filters();
        if !self.options.isHidden() {
            self.toggle_filters();
        }
        self.toggle.setHidden(visible);
        self.references = visible;
        self.query.setHidden(visible);
        self.submit_button.setHidden(visible);
        self.mode.setHidden(visible);
        self.source.setHidden(!visible);
    }

    pub fn destinations(&mut self, root: &Path, id: i64, quote: &str) -> Result<()> {
        let job = Job::destinations(root.to_owned(), id)?;
        self.cancel();
        self.picking = false;
        self.show_source(true);
        self.window.setTitle(&ns("问间 · 引用去向"));
        let line = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        self.source.setStringValue(&ns(&format!("「{line}」")));
        self.source.setToolTip(Some(&ns(&line)));
        self.scope.selectItemAtIndex(0);
        self.page = 0;
        self.prev.setEnabled(false);
        self.next.setEnabled(false);
        self.submitted.clear();
        self.hits.clear();
        self.results.setDocumentView(None);
        self.message("正在查找引用…");
        self.job = Some(job);
        Ok(())
    }

    pub fn set_picking(&mut self, picking: bool) {
        if self.references || self.picking != picking {
            self.show_source(false);
            self.prev.setEnabled(false);
            self.next.setEnabled(false);
            self.cancel();
            self.picking = picking;
            self.scope.selectItemAtIndex(0);
            self.hits.clear();
            self.results.setDocumentView(None);
            self.show_prompt();
            self.query.setStringValue(&ns(""));
            self.message("");
        }
        self.window.setTitle(&ns(if picking {
            "问间 · 选择文稿资料"
        } else {
            "问间 · 资料查找"
        }));
    }

    pub fn message(&self, message: &str) {
        self.status.setStringValue(&ns(message));
        self.status.setToolTip(Some(&ns(message)));
    }

    pub fn submit(&mut self, root: &Path) -> Result<()> {
        if self.references {
            return Ok(());
        }
        let text = self
            .query
            .currentEditor()
            .map(|view| view.string())
            .unwrap_or_else(|| self.query.stringValue())
            .to_string();
        self.submit_text(root, &text)
    }

    pub fn submit_text(&mut self, root: &Path, text: &str) -> Result<()> {
        self.update_badge();
        let filters = self.filters();
        let any = self.mode.indexOfSelectedItem() == 1;
        if !self.picking && text.trim().is_empty() && !filters.active() {
            self.request = None;
            self.job = None;
            self.hits.clear();
            self.count = 0;
            self.prev.setEnabled(false);
            self.next.setEnabled(false);
            self.results.setDocumentView(None);
            self.show_prompt();
            self.message("");
            return Ok(());
        }
        self.job = None;
        self.request = None;
        self.prev.setEnabled(false);
        self.next.setEnabled(false);
        self.count = 0;
        self.hits.clear();
        self.results.setDocumentView(None);
        let job = Job::start(
            root.to_owned(),
            text,
            filters.clone(),
            0,
            any,
            self.index.clone(),
        )?;
        self.request = Some((root.to_owned(), filters, any));
        self.page = 0;
        self.job = Some(job);
        self.submitted = text.to_owned();
        self.message("正在查找…");
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.index = Default::default();
        if self.job.take().is_some() {
            self.message("查找已停止。");
        }
    }

    pub fn poll(&mut self, owner: &Controller) {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        let result = match result {
            Ok(report) => report,
            Err(error) => {
                if self.request.is_some() && !self.hits.is_empty() {
                    self.prev.setEnabled(self.page > 0);
                    self.next.setEnabled((self.page + 1) * PAGE < self.count);
                }
                self.message(&error.to_string());
                return;
            }
        };
        self.hits = result.hits;
        self.page = result.page;
        self.count = result.total;
        self.render(owner, 0);
    }
    pub fn display(&mut self, owner: &Controller, direction: isize) {
        if self.references {
            if self.job.is_none() {
                self.render(owner, direction);
            }
            return;
        }
        if self.job.is_some() {
            return;
        }
        let Some((root, f, any)) = &self.request else {
            return;
        };
        let page = self.page.saturating_add_signed(direction);
        if page * PAGE >= self.count {
            return;
        }
        match Job::start(
            root.clone(),
            &self.submitted,
            f.clone(),
            page,
            *any,
            self.index.clone(),
        ) {
            Ok(job) => {
                self.job = Some(job);
                self.prev.setEnabled(false);
                self.next.setEnabled(false);
                self.message("正在查找…");
            }
            Err(e) => self.message(&e.to_string()),
        }
    }
    fn render(&mut self, owner: &Controller, direction: isize) {
        let scope = self.scope.indexOfSelectedItem();
        let rows = self
            .hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| {
                !self.references
                    || scope == 0
                    || match hit.label {
                        "问题" | "后来想到的" | "思考回答" | "问题摘录" => 1,
                        "卡片" => 2,
                        "书籍" => 3,
                        "笔记板" | "阅读笔记" => 4,
                        "过程笔记" => 5,
                        "高亮" | "摘录" | "摘录联系" => 6,
                        "Zotero 批注" => 7,
                        _ => 8,
                    } == scope
            })
            .collect::<Vec<_>>();
        let count = if self.references {
            rows.len()
        } else {
            self.count
        };
        if self.references {
            self.page = if direction == 0 {
                0
            } else {
                self.page
                    .saturating_add_signed(direction)
                    .min(count.saturating_sub(1) / PAGE)
            };
        }
        let start = self.page * PAGE;
        let end = (start + PAGE).min(count);
        self.prev.setEnabled(start > 0);
        self.next.setEnabled(end < count);
        if count == 0 {
            self.message("0 条结果");
            if self.references && scope == 0 {
                self.empty("这处原文还没有引用", "在笔记中引用后，可以从这里回到对应的笔记");
            } else if self.references {
                self.empty("这个分类中没有引用", "切换到「全部资料」，查看其他引用");
            } else if self.filters().active() {
                self.empty("没有符合筛选条件的资料", "重置筛选条件，或试试更短的关键词");
            } else {
                self.empty("没有找到匹配的资料", "试试更短的关键词，或选择「任一词匹配」");
            }
            return;
        }
        self.message(&format!("{}–{} / {}", start + 1, end, count));
        let clip = self.results.contentView();
        let size = clip.bounds().size;
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let row_height = if self.references && rows[start..end].iter()
            .all(|(_, hit)| hit.context.is_empty() || hit.context == hit.title) {
            46.0
        } else {
            64.0
        };
        let height = ((end - start) as f64 * row_height).max(size.height);
        let width = size.width;
        let visible = if self.references {
            &rows[start..end]
        } else {
            &rows[..]
        };
        let date = NSDateFormatter::new();
        date.setDateFormat(Some(&ns("yyyy-MM-dd")));
        let style = PageStyle {
            query: self.submitted.clone(),
            height: row_height,
            rows: visible
                .iter()
                .map(|(_, hit)| ResultRow {
                    label: hit.label,
                    title: hit.title.clone(),
                    stamp: hit.stamp,
                    context: (!hit.context.is_empty() && hit.context != hit.title)
                        .then(|| hit.context.clone()),
                    formatted: OnceCell::new(),
                })
                .collect(),
            ink: reader_header::ink(),
            muted: appearance::color(0x65766a, 0xafbcac),
            rule: reader_header::rule(),
            emphasis: appearance::color(0xffedb5, 0x664e1e),
            date,
        };
        let view: Retained<ResultPage> = unsafe {
            msg_send![super(m.alloc::<ResultPage>().set_ivars(style)),initWithFrame:rect(0.,0.,width,height)]
        };
        view.setAutoresizingMask(A::ViewWidthSizable);
        for (index, &(target, hit)) in visible.iter().enumerate() {
            let title = if hit.context.is_empty() || hit.context == hit.title {
                format!("{} · {}", hit.label, hit.title)
            } else {
                format!("{} · {}   {}", hit.label, hit.title, hit.context)
            };
            let y = index as f64 * row_height;
            let row = button(
                owner,
                "",
                sel!(openLibraryHit:),
                rect(0., y, width, row_height),
            );
            appearance::toolbar_button(&row);
            row.setAccessibilityLabel(Some(&ns(&title)));
            row.setAutoresizingMask(A::ViewWidthSizable);
            row.setToolTip(Some(&ns(&title)));
            row.setTag(target as isize);
            view.addSubview(&row);
        }
        self.results.setDocumentView(Some(&view));
        clip.scrollToPoint(NSPoint::ZERO);
        self.results.reflectScrolledClipView(&clip);
    }

    pub fn section(&self, index: isize) -> Option<crate::library_search::Section> {
        self.hits.get(index as usize)?.section
    }

    pub fn target(&self, index: isize) -> Option<(Target, String)> {
        Some((
            self.hits.get(index as usize)?.target.clone(),
            self.submitted.clone(),
        ))
    }

    pub fn rehearse_filters(&mut self, root: &Path, owner: &Controller) -> Result<()> {
        let original = self.results.frame();
        self.toggle_filters();
        self.query.setStringValue(&ns("线索"));
        self.scope.selectItemAtIndex(5);
        self.period.selectItemAtIndex(1);
        self.submit(root)?;
        let start = std::time::Instant::now();
        while !self.rehearsal_ready() {
            self.poll(owner);
            if start.elapsed() > std::time::Duration::from_secs(5) {
                return Err("filtered search timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        if self.count < 2 || self.hits.iter().any(|h| h.label != "过程笔记") {
            return Err("incorrect filtered lookup".into());
        }
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            crate::app::capture_test_view(
                &self.window.contentView().unwrap(),
                &std::path::PathBuf::from(dir).join("finder-filters.png"),
            )?;
        }
        self.query.setStringValue(&ns("no-match-54-独立测试"));
        self.submit(root)?;
        let started = std::time::Instant::now();
        while !self.rehearsal_ready() {
            self.poll(owner);
            if started.elapsed() > std::time::Duration::from_secs(5) {
                return Err("empty search timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        assert_eq!(self.result_count(), 0);
        assert!(self.results.documentView().is_some());
        assert!(!self.prev.isEnabled() && !self.next.isEnabled());
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            crate::app::capture_test_view(
                &self.window.contentView().unwrap(),
                &std::path::PathBuf::from(dir).join("finder-empty.png"),
            )?;
        }
        self.query.setStringValue(&ns("线索"));
        self.reset_filters();
        self.toggle_filters();
        if self.filters().active() || self.results.frame() != original {
            return Err("filter reset or geometry failed".into());
        }
        Ok(())
    }

    pub fn rehearsal_page(&self) -> (usize, bool, bool) {
        (self.page, self.prev.isEnabled(), self.next.isEnabled())
    }

    pub fn rehearsal_ready(&self) -> bool {
        self.job.is_none()
    }

    pub fn result_count(&self) -> usize {
        self.count
    }

    pub fn rehearsal_hits(&self) -> &[Hit] {
        &self.hits
    }
}

// Keep one native action per result for focus, accessibility and tooltips.
// Layout only the rows AppKit actually asks us to paint.
use objc2::{DefinedClass, define_class, msg_send};
use std::cell::OnceCell;

struct RowText {
    kind: Retained<NSMutableAttributedString>,
    title: Retained<NSMutableAttributedString>,
    date: Option<Retained<NSMutableAttributedString>>,
    context: Option<Retained<NSMutableAttributedString>>,
}
struct ResultRow {
    label: &'static str,
    title: String,
    stamp: i64,
    context: Option<String>,
    formatted: OnceCell<RowText>,
}
struct PageStyle {
    query: String,
    height: f64,
    rows: Vec<ResultRow>,
    ink: Retained<NSColor>,
    muted: Retained<NSColor>,
    rule: Retained<NSColor>,
    emphasis: Retained<NSColor>,
    date: Retained<NSDateFormatter>,
}
impl PageStyle {
    fn format(&self, row: &ResultRow) -> RowText {
        let line = |s: &str, font: &NSFont, ink: &NSColor, highlight: bool, right: bool| {
            let text = ns(s);
            let rich = NSMutableAttributedString::initWithString(
                NSMutableAttributedString::alloc(),
                &text,
            );
            let all = NSRange::new(0, text.length());
            let paragraph = NSMutableParagraphStyle::new();
            paragraph.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            if right {
                paragraph.setAlignment(NSTextAlignment::Right);
            }
            unsafe {
                rich.addAttribute_value_range(NSParagraphStyleAttributeName, &paragraph, all);
                rich.addAttribute_value_range(NSFontAttributeName, font, all);
                rich.addAttribute_value_range(NSForegroundColorAttributeName, ink, all);
                if highlight
                    && let Some(span) = crate::library_search::match_range(&text, &self.query)
                {
                    rich.addAttribute_value_range(
                        NSBackgroundColorAttributeName,
                        &self.emphasis,
                        span,
                    );
                }
            }
            rich
        };
        let meta = NSFont::systemFontOfSize(11.);
        RowText {
            kind: line(row.label, &meta, &self.muted, false, false),
            title: line(
                &row.title,
                &NSFont::boldSystemFontOfSize(13.),
                &self.ink,
                true,
                false,
            ),
            context: row
                .context
                .as_ref()
                .map(|s| line(s, &NSFont::systemFontOfSize(12.), &self.muted, true, false)),
            date: (row.stamp > 0).then(|| {
                let date = NSDate::dateWithTimeIntervalSince1970(row.stamp as f64 / 1000.);
                line(
                    &self.date.stringFromDate(&date).to_string(),
                    &meta,
                    &self.muted,
                    false,
                    true,
                )
            }),
        }
    }
}
define_class!(
    #[unsafe(super(NSView,NSResponder))]
    #[thread_kind=MainThreadOnly]
    #[ivars=PageStyle]
    struct ResultPage;
    impl ResultPage{
        #[unsafe(method(isFlipped))]
        fn from_top(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw(&self,dirty:NSRect){
            let page=self.ivars();
            let size=self.bounds().size;
            let w=size.width;
            for (i,row) in page.rows.iter().enumerate(){
                let y=i as f64*page.height;
                if y+page.height<dirty.origin.y || y>dirty.origin.y+dirty.size.height{continue;}
                let lines=row.formatted.get_or_init(||page.format(row));
                let top=if lines.context.is_some(){y+10.}else{y+(page.height-19.)/2.};
                page.rule.setFill();
                NSBezierPath::fillRect(rect(12.,y+page.height-1.,w-24.,1.));
                lines.kind.drawInRect(rect(14.,top+1.,78.,18.));
                lines.title.drawInRect(rect(94.,top,w-if lines.date.is_some(){197.}else{108.},20.));
                if let Some(date)=&lines.date{date.drawInRect(rect(w-104.,top,92.,18.));}
                if let Some(body)=&lines.context{body.drawInRect(rect(94.,y+34.,w-108.,20.));}
            }
        }
    }
);
