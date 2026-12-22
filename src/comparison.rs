use crate::app::{Controller, button, ns, popup, rect};
use crate::appearance;
use crate::drag;
use crate::epub::Publication;
use crate::epub_pages::{self, Location};
use crate::epub_view;
use crate::pdf;
use crate::pdf_chapters_view::Menu as PdfChapterMenu;
use crate::scan_reader::ScanReader;
use crate::store::{Anchor, Book, BookFormat, MarkKind, Result, Store};
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_pdf_kit::{PDFDisplayMode, PDFDocument, PDFView, PDFViewPageChangedNotification};
use std::collections::HashMap;

pub struct Comparison {
    pub view: Retained<NSView>,
    pub(crate) body: Retained<NSView>,
    pub books: Retained<NSPopUpButton>,
    pub book: Option<Book>,
    choices: Vec<String>,
    empty: Retained<NSTextField>,
    previous: Retained<NSButton>,
    next: Retained<NSButton>,
    recognize: Retained<NSButton>,
    position: Retained<NSTextField>,
    chapter_menu: Retained<NSPopUpButton>,
    pub pdf_chapters: PdfChapterMenu,
    swap: Retained<NSButton>,
    pub pdf: Retained<PDFView>,
    pub document: Option<Retained<PDFDocument>>,
    pub epub: epub_view::Reader,
    chapter: Option<Chapter>,
    overlays: HashMap<usize, pdf::PageHighlights>,
    pub scan: ScanReader,
}

struct Chapter {
    publication: Publication,
    index: usize,
    fragments: HashMap<String, usize>,
    index_job: Option<epub_pages::Job>,
    pages: Option<epub_pages::PageMap>,
}

impl Comparison {
    pub fn new(owner: &Controller) -> Self {
        let m = owner.mtm();
        use NSAutoresizingMaskOptions as A;
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 405.0, 713.0));
        let toolbar = NSView::initWithFrame(m.alloc(), rect(0.0, 642.0, 405.0, 71.0));
        toolbar.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        view.addSubview(&toolbar);
        let background =
            appearance::surface(m, toolbar.bounds(), &appearance::color(0xfffefa, 0x222622));
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        toolbar.addSubview(&background);
        let books = popup(
            owner,
            sel!(chooseCompareBook:),
            rect(10.0, 37.0, 306.0, 26.0),
        );
        books.setAutoresizingMask(A::ViewWidthSizable);
        toolbar.addSubview(&books);
        let swap = button(
            owner,
            "换边",
            sel!(swapCompareBooks:),
            rect(321.0, 36.0, 73.0, 28.0),
        );
        swap.setAutoresizingMask(A::ViewMinXMargin);
        swap.setToolTip(Some(&ns("交换两本书，并打开另一侧书籍自己的笔记板")));
        toolbar.addSubview(&swap);
        let previous = button(
            owner,
            "‹",
            sel!(previousCompare:),
            rect(10.0, 6.0, 35.0, 27.0),
        );
        previous.setAccessibilityLabel(Some(&ns("对照书上一页或上一章")));
        toolbar.addSubview(&previous);
        let next = button(owner, "›", sel!(nextCompare:), rect(110.0, 6.0, 35.0, 27.0));
        next.setAccessibilityLabel(Some(&ns("对照书下一页或下一章")));
        toolbar.addSubview(&next);
        let position = NSTextField::initWithFrame(m.alloc(), rect(49.0, 8.0, 57.0, 23.0));
        position.setAlignment(NSTextAlignment::Center);
        position.setPlaceholderString(Some(&ns("页码")));
        position.setAccessibilityLabel(Some(&ns("对照书页码")));
        unsafe {
            position.setTarget(Some(owner));
            position.setAction(Some(sel!(jumpComparePage:)));
        }
        toolbar.addSubview(&position);
        let chapter_menu = popup(
            owner,
            sel!(chooseCompareChapter:),
            rect(150.0, 7.0, 244.0, 25.0),
        );
        chapter_menu.setAutoresizingMask(A::ViewWidthSizable);
        toolbar.addSubview(&chapter_menu);
        let recognize = button(
            owner,
            "识别文字",
            sel!(recognizeComparePage:),
            rect(151.0, 6.0, 67.0, 27.0),
        );
        toolbar.addSubview(&recognize);
        for control in [&*swap, &*previous, &*next, &*recognize] {
            appearance::toolbar_button(control);
        }
        let pdf_chapters = PdfChapterMenu::new(
            owner,
            sel!(chooseComparePdfChapter:),
            rect(223.0, 7.0, 171.0, 25.0),
        );
        pdf_chapters.button.setAutoresizingMask(A::ViewWidthSizable);
        toolbar.addSubview(&pdf_chapters.button);
        let body = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 405.0, 642.0));
        body.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&body);
        let stage = rect(
            0.0,
            0.0,
            body.bounds().size.width - 39.0,
            body.bounds().size.height,
        );
        let pdf = unsafe { PDFView::initWithFrame(m.alloc(), stage) };
        pdf.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        unsafe {
            pdf.setDisplayMode(PDFDisplayMode::SinglePageContinuous);
            pdf.setAutoScales(true);
            pdf.setBackgroundColor(&appearance::color(0xe0e5e5, 0x282f30));
        }
        pdf.setHidden(true);
        body.addSubview(&pdf);
        let epub = epub_view::Reader::new(owner, stage, true);
        epub.observe_selection(owner);
        body.addSubview(&epub.view);
        let empty = NSTextField::labelWithString(&ns("选择对照书"), m);
        empty.setAlignment(NSTextAlignment::Center);
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        empty.setFrame(rect(12.0, 304.0, 381.0, 24.0));
        empty.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin | A::ViewMaxYMargin);
        body.addSubview(&empty);
        let notices = NSNotificationCenter::defaultCenter();
        unsafe {
            notices.addObserver_selector_name_object(
                owner,
                sel!(compareLocationChanged:),
                Some(PDFViewPageChangedNotification),
                Some(&pdf),
            );
            notices.addObserver_selector_name_object(
                owner,
                sel!(epubViewportResized:),
                Some(NSViewFrameDidChangeNotification),
                Some(&epub.view),
            );
        }
        let result = Self {
            view,
            body,
            books,
            book: None,
            choices: Vec::new(),
            empty,
            previous,
            next,
            position,
            recognize,
            chapter_menu,
            pdf_chapters,
            swap,
            pdf,
            document: None,
            epub,
            chapter: None,
            overlays: HashMap::new(),
            scan: ScanReader::default(),
        };
        result.update_controls();
        result
    }

    pub fn attached(&self) -> bool {
        unsafe { self.view.superview() }.is_some()
    }

    pub fn reserve_process_margin(&self, width: f64) {
        let size = self.body.bounds().size;
        let frame = rect(0.0, 0.0, (size.width - 39.0 - width).max(1.0), size.height);
        if self.pdf.frame() != frame {
            let page = unsafe { self.pdf.currentPage() };
            self.pdf.setFrame(frame);
            if let Some(page) = page
                && unsafe { self.pdf.currentPage().as_deref() != Some(&*page) }
            {
                unsafe { self.pdf.goToPage(&page) };
            }
        }
        if self.epub.view.frame() != frame {
            let offset = self.epub.scroll_offset();
            self.epub.view.setFrame(frame);
            self.epub.scroll_to(offset);
        }
    }

    pub fn reload_books(&mut self, books: &[Book], primary: Option<&str>) {
        self.books.removeAllItems();
        self.books.addItemWithTitle(&ns("选择对照书"));
        self.choices.clear();
        for (index, book) in books.iter().enumerate() {
            if Some(book.id.as_str()) == primary {
                continue;
            }
            self.choices.push(book.id.clone());
            self.books
                .addItemWithTitle(&ns(&format!("{}  {}", index + 1, book.title)));
        }
        self.select_displayed();
        self.books.setEnabled(!self.choices.is_empty());
        self.empty.setStringValue(&ns(if self.choices.is_empty() {
            "先导入另一本书"
        } else {
            "选择对照书"
        }));
    }

    pub fn select_displayed(&self) {
        let index = self
            .book
            .as_ref()
            .and_then(|book| self.choices.iter().position(|id| *id == book.id));
        self.books
            .selectItemAtIndex(index.map_or(0, |index| index as isize + 1));
    }

    pub fn chosen_book(&self) -> Option<&str> {
        self.books
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|index| self.choices.get(index as usize))
            .map(String::as_str)
    }

    pub fn open(&mut self, mut book: Book, store: &Store) -> Result<()> {
        if self
            .book
            .as_ref()
            .is_some_and(|current| current.id == book.id)
        {
            return Ok(());
        }
        self.persist(store)?;
        (book.page, book.offset) = store.reading_position(&book.id)?;
        let path = store.book_path(&book.id, book.format)?;
        match book.format {
            BookFormat::Pdf => {
                let document = pdf::open_for_view(&path, self.view.mtm(), &self.pdf)?;
                self.clear();
                self.pdf.setHidden(false);
                pdf::show_at(&self.pdf, &document, book.page);
                self.document = Some(document);
            }
            BookFormat::Epub => {
                let mut publication = Publication::open(&path)?;
                store.remember_epub_chapters(&book.id, &publication)?;
                let (index, mut text) = publication.opening_chapter(book.page)?;
                if index != book.page { book.offset = 0; }
                let marks = store.page_highlights(&book.id, index)?;
                self.clear();
                self.epub.view.setHidden(false);
                self.chapter = Some(Chapter {
                    publication,
                    index,
                    fragments: std::mem::take(&mut text.fragments),
                    pages: None,
                    index_job: epub_pages::Job::start(path, store.root()).ok(),
                });
                self.epub.style.set(
                    crate::local_ui::load::<crate::epub_view::Preferences>(
                        store.root(),
                        &format!("type-{}", book.id),
                    )
                    .unwrap_or_default()
                    .normalized(),
                );
                self.epub.display(&text, &marks, book.offset);
            }
        }
        self.book = Some(book);
        self.empty.setHidden(true);
        self.select_displayed();
        self.update_chapters();
        self.reload_pdf_chapters(store)?;
        self.update_controls();
        Ok(())
    }

    pub fn clear(&mut self) {
        self.scan.stop();
        self.scan.close_book();
        self.overlays.clear();
        self.document = None;
        self.pdf.setHidden(true);
        unsafe { self.pdf.setCurrentSelection(None) };
        self.chapter = None;
        self.epub.clear();
        self.book = None;
        self.pdf_chapters.button.setHidden(true);
        self.empty.setHidden(false);
        self.update_controls();
    }

    pub fn pdf_page(&self) -> Option<usize> {
        let doc = self.document.as_ref()?;
        unsafe {
            let page = self.pdf.currentPage()?;
            let index = doc.indexForPage(&page);
            (index < doc.pageCount()).then_some(index)
        }
    }

    pub fn reload_pdf_chapters(&mut self, store: &Store) -> Result<()> {
        if let Some(book) = self
            .book
            .as_ref()
            .filter(|book| book.format == BookFormat::Pdf)
        {
            let page = self.pdf_page().unwrap_or(book.page);
            let count = self
                .document
                .as_ref()
                .map_or(0, |doc| unsafe { doc.pageCount() });
            let chapter_list = store
                .pdf_chapters(&book.id)?
                .into_iter()
                .filter(|chapter| chapter.start < count)
                .collect();
            self.pdf_chapters.load(chapter_list, page);
            self.pdf_chapters.button.setHidden(false);
        } else {
            self.pdf_chapters.button.setHidden(true);
        }
        Ok(())
    }

    pub fn persist(&mut self, store: &Store) -> Result<()> {
        let location = self
            .chapter
            .as_ref()
            .map(|chapter| (chapter.index, self.epub.scroll_offset()))
            .or_else(|| self.pdf_page().map(|page| (page, 0)));
        if let Some((page, offset)) = location
            && let Some(book) = self.book.as_mut()
            && (book.page, book.offset) != (page, offset)
        {
            store.position(&book.id, page, offset)?;
            (book.page, book.offset) = (page, offset);
        }
        Ok(())
    }

    fn update_chapters(&self) {
        self.chapter_menu.removeAllItems();
        if let Some(chapter) = &self.chapter {
            let title = &chapter.publication.chapters[chapter.index].title;
            self.chapter_menu
                .addItemWithTitle(&ns(&format!("目录 · {title}")));
            for (index, entry) in chapter.publication.toc.iter().enumerate() {
                self.chapter_menu.addItemWithTitle(&ns(&format!(
                    "{}{}  {}",
                    "  ".repeat(entry.depth),
                    index + 1,
                    entry.title
                )));
            }
            self.chapter_menu.selectItemAtIndex(0);
        }
    }

    pub(crate) fn update_controls(&self) {
        self.epub.refresh_pagination();
        let loaded = self.book.is_some();
        self.swap.setEnabled(loaded);
        self.previous.setEnabled(loaded);
        self.next.setEnabled(loaded);
        self.position.setHidden(!loaded);
        self.chapter_menu.setHidden(self.chapter.is_none());
        self.recognize.setHidden(self.document.is_none());
        let (label, tip, available) = if let Some(chapter) = &self.chapter {
            let title = chapter.publication.current_title(
                chapter.index, &chapter.fragments, self.epub.scroll_offset(),
            );
            if let Some(item) = self.chapter_menu.itemAtIndex(0) {
                let label = ns(&format!("目录 · {title}"));
                if item.title() != label { item.setTitle(&label); }
            }
            if let Some(pages) = &chapter.pages {
                let (label, tip) = pages.current(Location {
                    chapter: chapter.index,
                    offset: self.epub.scroll_offset(),
                });
                self.epub.set_progress(&pages.progress(&label));
                if pages.printed() {
                    (label, tip, true)
                } else {
                    // Distinguish estimates from edition pages directly in the field.
                    (format!("≈{label}"), tip, true)
                }
            } else {
                self.epub.set_progress("");
                (String::new(), "可使用目录跳转。".into(), false)
            }
        } else if let Some(page) = self.pdf_page() {
            ((page + 1).to_string(), "输入 PDF 页码后回车。".into(), true)
        } else {
            (String::new(), String::new(), false)
        };
        self.position.setEnabled(available);
        if self.position.currentEditor().is_none() {
            self.position.setStringValue(&ns(&label));
        }
        self.position.setToolTip(Some(&ns(&tip)));
    }

    pub fn poll(&mut self, store: &Store, allow_ocr: bool) -> Result<Option<String>> {
        if let Some(chapter) = self.chapter.as_mut()
            && let Some(result) = chapter.index_job.as_ref().and_then(epub_pages::Job::poll)
        {
            chapter.index_job = None;
            chapter.pages = result.ok();
            self.update_controls();
        }
        if !self.scan.pending() || (!allow_ocr && !self.scan.busy()) {
            return Ok(None);
        }
        self.scan.poll_scheduled(
            store,
            self.book.as_ref().map(|book| book.id.as_str()),
            self.pdf_page(),
            allow_ocr,
        )
    }

    pub fn refresh(&mut self, store: &Store, allow_ocr: bool) -> Result<()> {
        self.persist(store)?;
        self.update_controls();
        let (Some(page), Some(doc), Some(book)) =
            (self.pdf_page(), self.document.as_ref(), self.book.as_ref())
        else {
            return Ok(());
        };
        self.pdf_chapters.update(page);
        let viewport = pdf::Viewport::capture(&self.pdf);
        pdf::refresh_highlights(store, &book.id, doc, page, &mut self.overlays)?;
        if let Some(viewport) = viewport {
            viewport.restore();
        }
        self.request_recognition(store, false, allow_ocr)
    }

    pub fn request_recognition(
        &mut self,
        store: &Store,
        force: bool,
        allow_ocr: bool,
    ) -> Result<()> {
        let (Some(page), Some(book)) = (self.pdf_page(), self.book.as_ref()) else {
            return Ok(());
        };
        let status = self
            .scan
            .update_scheduled(store, &book.id, page, &self.pdf, force, allow_ocr)?;
        if let Some(text) = status {
            self.ocr_status(text);
        } else if self.scan.reading(&book.id, page) {
            self.ocr_status("正在识别本页文字…");
        } else {
            self.ocr_status(if force {
                "等待另一侧识别完成。"
            } else {
                "扫描页会自动识别。"
            });
        }
        Ok(())
    }

    pub fn ocr_status(&self, text: &str) {
        self.recognize
            .setTitle(&ns(if text.starts_with("正在识别") {
                "识别中…"
            } else {
                "识别文字"
            }));
        self.recognize.setToolTip(Some(&ns(text)));
    }

    fn move_epub(
        &mut self,
        index: usize,
        fragment: Option<&str>,
        offset: usize,
        store: &Store,
    ) -> Result<()> {
        self.navigate_epub(index, fragment, offset, 0, store)
    }

    fn navigate_epub(
        &mut self, index: usize, fragment: Option<&str>, offset: usize, direction: isize, store: &Store,
    ) -> Result<()> {
        self.persist(store)?;
        let chapter = self.chapter.as_mut().ok_or("请先打开对照书。")?;
        let resolve = |fragments: &HashMap<String, usize>| -> Result<usize> {
            match fragment {
                Some(id) => fragments.get(id).copied()
                    .ok_or_else(|| "对照书的目录链接缺少定位点。".into()),
                None => Ok(offset),
            }
        };
        if index == chapter.index {
            self.epub.scroll_to(resolve(&chapter.fragments)?);
        } else {
            let Some((index, mut text)) = chapter.publication.reading_chapter(index, direction)? else {
                return Ok(());
            };
            let target = resolve(&text.fragments)?;
            let book = self.book.as_ref().ok_or("请先打开对照书。")?;
            let marks = store.page_highlights(&book.id, index)?;
            chapter.index = index;
            chapter.fragments = std::mem::take(&mut text.fragments);
            self.epub.display(&text, &marks, target);
            self.update_chapters();
        }
        self.persist(store)?;
        self.update_controls();
        Ok(())
    }

    pub fn choose_chapter(&mut self, store: &Store) -> Result<()> {
        let entry = self.chapter.as_ref().and_then(|chapter| {
            let selected = self.chapter_menu.indexOfSelectedItem().checked_sub(1)?;
            chapter.publication.toc.get(selected as usize).cloned()
        });
        self.chapter_menu.selectItemAtIndex(0);
        if let Some(entry) = entry {
            self.move_epub(entry.chapter, entry.fragment.as_deref(), 0, store)?;
        }
        Ok(())
    }

    pub fn turn_by_key(&mut self, step: isize, store: &Store) -> Result<()> {
        self.clear_selection();
        if let Some(chapter) = &self.chapter {
            if self.epub.turn_page(step) {
                self.persist(store)?;
                self.update_controls();
                return Ok(());
            }
            if let Some(index) = chapter
                .index
                .checked_add_signed(step)
                .filter(|&index| index < chapter.publication.chapters.len())
            {
                self.epub.begin_turn(step);
                return self.navigate_epub(index, None, if step < 0 { usize::MAX } else { 0 }, step, store);
            }
            return Ok(());
        }
        self.turn(step, store)
    }

    pub fn turn(&mut self, step: isize, store: &Store) -> Result<()> {
        if let Some(chapter) = &self.chapter {
            if let Some(index) = chapter
                .index
                .checked_add_signed(step)
                .filter(|&index| index < chapter.publication.chapters.len())
            {
                self.navigate_epub(index, None, 0, step, store)?;
            }
        } else if let Some(page) = self
            .pdf_page()
            .and_then(|page| page.checked_add_signed(step))
            && let Some(target) = self
                .document
                .as_ref()
                .and_then(|doc| unsafe { doc.pageAtIndex(page) })
        {
            unsafe { self.pdf.goToPage(&target) };
        }
        Ok(())
    }

    pub fn jump(&mut self, store: &Store) -> Result<()> {
        let input = self.position.stringValue().to_string();
        if let Some(chapter) = &self.chapter {
            let map = chapter.pages.as_ref().ok_or("对照书的页码暂不可用。")?;
            let at = Location {
                chapter: chapter.index,
                offset: self.epub.scroll_offset(),
            };
            let target = map.target(input.trim().trim_start_matches('≈'), at)?;
            self.move_epub(target.chapter, None, target.offset, store)?;
            self.view
                .window()
                .map(|window| window.makeFirstResponder(Some(self.epub.active_text())));
        } else if let Some(doc) = &self.document {
            let index = input
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|page| page.checked_sub(1))
                .filter(|&page| page < unsafe { doc.pageCount() })
                .ok_or("请输入有效的 PDF 页码。")?;
            self.go_to_pdf_page(index)?;
            self.view
                .window()
                .map(|window| window.makeFirstResponder(Some(&self.pdf)));
        }
        self.update_controls();
        Ok(())
    }

    pub fn go_to_pdf_page(&self, index: usize) -> Result<()> {
        let page = self
            .document
            .as_ref()
            .and_then(|doc| unsafe { doc.pageAtIndex(index) })
            .ok_or("找不到对照书的这一页。")?;
        unsafe { self.pdf.goToPage(&page) };
        Ok(())
    }

    pub fn epub_chapter(&self) -> Option<usize> {
        self.chapter.as_ref().map(|chapter| chapter.index)
    }

    pub fn body_contains(&self, point: NSPoint) -> bool {
        if self.book.is_none() || !self.attached() {
            return false;
        }
        let view: &NSView = if self.chapter.is_some() {
            self.epub.paper_view()
        } else {
            &self.pdf
        };
        let p = view.convertPoint_fromView(point, None);
        let b = view.visibleRect();
        p.x >= b.origin.x
            && p.y >= b.origin.y
            && p.x < b.origin.x + b.size.width
            && p.y < b.origin.y + b.size.height
    }

    pub fn drag_at(&self, point: NSPoint) -> Option<(Retained<NSView>, Vec<Anchor>)> {
        if !self.body_contains(point) {
            return None;
        }
        if let Some(chapter) = &self.chapter {
            let (view, anchor) = self.epub.drag_at(point, chapter.index)?;
            return Some((view, vec![anchor]));
        }
        let doc = self.document.as_ref()?;
        let selected = self
            .scan
            .source_at(doc, &self.pdf, point)
            .map(|anchor| vec![anchor])
            .or_else(|| drag::selection_at(&self.pdf, point))?;
        Some((self.pdf.clone().into_super(), selected))
    }

    pub fn selected(&self) -> Result<Anchor> {
        if let Some(chapter) = &self.chapter {
            return self.epub.selected(chapter.index);
        }
        let doc = self.document.as_ref().ok_or("请先打开对照书。")?;
        if let Some(anchor) = self.scan.visible_anchor(&self.pdf) {
            return Ok(anchor.clone());
        }
        let selection = unsafe { self.pdf.currentSelection() }.ok_or("请先在对照书里选中原文。")?;
        pdf::anchor(doc, &selection)
    }

    pub fn selected_segments(&self) -> Result<Vec<Anchor>> {
        if self.chapter.is_some() || self.scan.visible_anchor(&self.pdf).is_some() {
            return Ok(vec![self.selected()?]);
        }
        let doc = self.document.as_ref().ok_or("请先打开对照书。")?;
        let selection = unsafe { self.pdf.currentSelection() }.ok_or("请先在对照书里选中原文。")?;
        pdf::anchor_segments(doc, &selection)
    }

    pub fn clear_selection(&mut self) {
        if self.chapter.is_some() {
            self.epub.clear_selection();
        } else {
            self.scan.clear_selection();
            unsafe { self.pdf.setCurrentSelection(None) };
        }
    }

    pub fn reload_marks(&mut self, store: &Store) -> Result<()> {
        if let Some(chapter) = self.chapter.as_ref() {
            let book = self.book.as_ref().ok_or("请先打开对照书。")?;
            self.epub.replace_highlights(&store.page_highlights(&book.id, chapter.index)?);
        } else {
            self.overlays.clear();
            self.refresh(store, false)?;
        }
        Ok(())
    }

    pub fn highlight(&mut self, store: &Store, anchor: Anchor) -> Result<()> {
        let book = self.book.as_ref().ok_or("请先打开对照书。")?;
        let mark = store.add_mark(&book.id, MarkKind::Highlight, anchor.clone())?;
        if self.chapter.is_some() {
            self.epub.highlight(&anchor, mark.color);
        } else if let Some(doc) = &self.document {
            let viewport = pdf::Viewport::capture(&self.pdf);
            let painting = self
                .overlays
                .get_mut(&anchor.page)
                .map_or(pdf::Paint::Rebuild, |layer| layer.add(&anchor, mark.color));
            if painting == pdf::Paint::Rebuild {
                self.overlays.remove(&anchor.page);
                pdf::refresh_highlights(store, &book.id, doc, anchor.page, &mut self.overlays)?;
            }
            if let Some(viewport) = viewport {
                viewport.restore();
            }
        }
        self.clear_selection();
        Ok(())
    }

    pub fn reveal(&mut self, store: &Store, anchor: &Anchor) -> Result<()> {
        if let Some(chapter) = &self.chapter {
            if chapter.index != anchor.page {
                self.move_epub(anchor.page, None, 0, store)?;
            }
            self.epub.reveal(anchor)?;
            self.persist(store)?;
            self.update_controls();
        } else {
            let doc = self.document.as_ref().ok_or("请先打开原文。")?;
            self.scan.reveal(doc, &self.pdf, anchor)?;
        }
        Ok(())
    }

    pub fn chapter_title(&self, index: usize) -> Option<&str> {
        self.chapter
            .as_ref()?
            .publication
            .chapters
            .get(index)
            .map(|chapter| chapter.title.as_str())
    }
}
