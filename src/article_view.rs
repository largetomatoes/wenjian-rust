use crate::app::{Controller, button, ns, rect};
use crate::articles::{Article, display_title};
use crate::autosave::Autosave;
use crate::board::{self, BoardView, Citation};
use crate::library_search::Target;
use crate::store::{Result, Store};
use crate::{appearance, writing_notes};
use objc2::{
    AnyThread, ClassType, MainThreadOnly,
    rc::{Retained, Weak},
    runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::time::Instant;

#[derive(Clone, Copy)]
pub struct Insertion {
    article: i64,
    position: usize,
    revision: u64,
    body: bool,
    start: usize,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Resume {
    writing: bool,
    article: Option<i64>,
    caret: usize,
    notes: writing_notes::Resume,
}

pub struct Articles {
    pub window: Retained<NSWindow>,
    compose: Retained<NSView>,
    pub notes: writing_notes::Notes,
    mode: Retained<NSSegmentedControl>,
    list: Retained<NSScrollView>,
    owner: Weak<Controller>,
    article_ids: Vec<i64>,
    mode_label: Retained<NSTextField>,
    title: Retained<NSTextField>,
    pub editor: Retained<BoardView>,
    organize: Retained<NSButton>,
    save: Retained<NSButton>,
    delete: Retained<NSButton>,
    placeholder: Retained<NSTextField>,
    status: Retained<NSTextField>,
    resumed: bool,
    active: Option<Article>,
    due: Autosave,
    preview: Option<(Retained<NSPopover>, Target)>,
}

impl Articles {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                rect(0.0, 0.0, 1140.0, 698.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 文稿"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(control) = window.standardWindowButton(button) {
                control.setHidden(true);
            }
        }
        window.setContentMinSize(NSSize::new(760.0, 490.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1140.0, 615.0));
        view.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        let ink = appearance::color(0x344b42, 0xcbdcd2);
        let paper = appearance::color(0xfffefa, 0x252b25);
        let muted = appearance::color(0x5b735f, 0xb7c4b2);
        let line = appearance::color(0xe0e5d9, 0x3a4238);
        let rail = appearance::surface(
            m,
            rect(0.0, 0.0, 230.0, 615.0),
            &appearance::color(0xf0f2e9, 0x2b3229),
        );
        rail.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&rail);
        let rail_edge = appearance::surface(m, rect(229.0, 0.0, 1.0, 615.0), &line);
        rail_edge.setAutoresizingMask(A::ViewHeightSizable);
        rail.addSubview(&rail_edge);
        let rail_title = NSTextField::labelWithString(&ns("我的文稿"), m);
        rail_title.setFrame(rect(43.0, 560.0, 123.0, 29.0));
        rail_title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        rail_title.setTextColor(Some(&ink));
        rail_title.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&rail_title);
        if let Some(image) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("doc.text"), None)
        {
            let icon = NSImageView::imageViewWithImage(&image, m);
            icon.setFrame(rect(17.0, 566.0, 19.0, 22.0));
            icon.setContentTintColor(Some(&ink));
            icon.setAutoresizingMask(A::ViewMinYMargin);
            rail.addSubview(&icon);
        }
        let new = button(owner, "", sel!(newArticle:), rect(171.0, 560.0, 43.0, 32.0));
        appearance::toolbar_button(&new);
        appearance::add_icon(&new, "doc.badge.plus");
        new.setAccessibilityLabel(Some(&ns("新建文稿")));
        new.setToolTip(Some(&ns("新建文稿")));
        new.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&new);
        let list = NSScrollView::initWithFrame(m.alloc(), rect(12.0, 0.0, 206.0, 550.0));
        list.setDrawsBackground(false);
        list.setHasVerticalScroller(true);
        list.setAutohidesScrollers(true);
        list.setAutoresizingMask(A::ViewHeightSizable);
        list.setAccessibilityLabel(Some(&ns("我的文稿")));
        rail.addSubview(&list);

        let workspace = appearance::surface(m, rect(230.0, 0.0, 910.0, 615.0), &paper);
        workspace.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&workspace);
        let mode_label = NSTextField::labelWithString(&ns("新建文稿"), m);
        mode_label.setFrame(rect(35.0, 552.0, 194.0, 22.0));
        mode_label.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        mode_label.setTextColor(Some(&muted));
        mode_label.setAutoresizingMask(A::ViewMinYMargin);
        workspace.addSubview(&mode_label);
        let organize_face =
            appearance::bordered_surface(m, rect(783.0, 547.0, 92.0, 33.0), &paper, &line, 7.0);
        organize_face.setAutoresizingMask(A::ViewMinYMargin | A::ViewMinXMargin);
        workspace.addSubview(&organize_face);
        let organize = button(
            owner,
            "整理成文",
            sel!(openArticleActions:),
            rect(2.0, 1.0, 88.0, 31.0),
        );
        appearance::toolbar_button(&organize);
        organize.setContentTintColor(Some(&appearance::action_ink()));
        appearance::add_icon(&organize, "list.bullet.indent");
        organize_face.addSubview(&organize);
        let title = NSTextField::initWithFrame(m.alloc(), rect(32.0, 473.0, 837.0, 53.0));
        title.setBordered(false);
        title.setDrawsBackground(false);
        title.setFocusRingType(NSFocusRingType::None);
        title.setFont(NSFont::fontWithName_size(&ns("Songti SC"), 28.0).as_deref());
        title.setTextColor(Some(&ink));
        title.setPlaceholderString(Some(&ns("文稿标题")));
        title.setAccessibilityLabel(Some(&ns("文稿标题")));
        title.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        workspace.addSubview(&title);
        for (y, width) in [(534.0, 840.0), (463.0, 840.0), (76.0, 840.0)] {
            let edge = appearance::surface(m, rect(35.0, y, width, 1.0), &line);
            edge.setAutoresizingMask(
                A::ViewWidthSizable
                    | if y > 100.0 {
                        A::ViewMinYMargin
                    } else {
                        A::empty()
                    },
            );
            workspace.addSubview(&edge);
        }
        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(30.0, 82.0, 845.0, 365.0));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setBackgroundColor(&paper);
        let editor = BoardView::new_for_scroll(owner, scroll.bounds());
        editor.setRichText(true);
        editor.setImportsGraphics(false);
        editor.setAllowsUndo(true);
        editor.setAutomaticQuoteSubstitutionEnabled(false);
        editor.setTextContainerInset(NSSize::new(1.0, 17.0));
        editor.setFont(Some(&NSFont::systemFontOfSize(17.0)));
        editor.setBackgroundColor(&paper);
        editor.setTextColor(Some(&ink));
        editor.setAccessibilityLabel(Some(&ns("文稿正文")));
        scroll.setDocumentView(Some(&editor));
        workspace.addSubview(&scroll);
        let placeholder = NSTextField::labelWithString(&ns("从这里开始写作…"), m);
        placeholder.setFrame(rect(6.0, 14.0, 430.0, 29.0));
        placeholder.setTextColor(Some(&appearance::color(0x63796e, 0xa5b8c0)));
        placeholder.setFont(NSFont::fontWithName_size(&ns("Songti SC"), 17.0).as_deref());
        editor.addSubview(&placeholder);
        let status = NSTextField::labelWithString(&ns("选中文字，建立句子与问题的联系"), m);
        status.setFrame(rect(35.0, 27.0, 625.0, 26.0));
        status.setTextColor(Some(&appearance::color(0x5d746b, 0xa8bbc1)));
        status.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        status.setAutoresizingMask(A::ViewWidthSizable);
        workspace.addSubview(&status);
        let save_face = appearance::bordered_surface(
            m,
            rect(770.0, 24.0, 105.0, 36.0),
            &appearance::color(0x456653, 0x405f4d),
            &line,
            7.0,
        );
        save_face.setAutoresizingMask(A::ViewMinXMargin);
        workspace.addSubview(&save_face);
        let save = button(
            owner,
            "保存文稿",
            sel!(saveCurrentWriting:),
            rect(2.0, 2.0, 101.0, 31.0),
        );
        appearance::toolbar_button(&save);
        appearance::add_icon(&save, "checkmark");
        save.setContentTintColor(Some(&NSColor::whiteColor()));
        save_face.addSubview(&save);
        let delete = button(
            owner,
            "删除",
            sel!(deleteCurrentArticle:),
            rect(686.0, 24.0, 75.0, 36.0),
        );
        appearance::toolbar_button(&delete);
        appearance::add_icon(&delete, "trash");
        delete.setAutoresizingMask(A::ViewMinXMargin);
        delete.setAccessibilityLabel(Some(&ns("删除当前文稿")));
        delete.setHidden(true);
        workspace.addSubview(&delete);
        unsafe {
            let notices = NSNotificationCenter::defaultCenter();
            notices.addObserver_selector_name_object(
                owner,
                sel!(articleTextChanged:),
                Some(NSTextDidChangeNotification),
                Some(&editor),
            );
            notices.addObserver_selector_name_object(
                owner,
                sel!(articleTextChanged:),
                Some(NSControlTextDidChangeNotification),
                Some(&title),
            );
        }
        let workspace = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1140.0, 698.0));
        window.setContentView(Some(&workspace));
        let paper = appearance::color(0xf7f8f2, 0x252b25);
        let line = appearance::color(0xe0e5d9, 0x3a4238);
        let header = appearance::surface(m, rect(0.0, 615.0, 1140.0, 83.0), &paper);
        header.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        workspace.addSubview(&header);
        let rule = appearance::surface(m, rect(0.0, 0.0, 1140.0, 1.0), &line);
        rule.setAutoresizingMask(A::ViewWidthSizable);
        header.addSubview(&rule);
        let heading = NSTextField::labelWithString(&ns("文稿"), m);
        heading.setFrame(rect(25.0, 22.0, 150.0, 33.0));
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(21.0)));
        heading.setTextColor(Some(&appearance::color(0x334940, 0xcbdcd2)));
        header.addSubview(&heading);
        let mode = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&[ns("阅读笔记"), ns("我的文稿")]),
                NSSegmentSwitchTracking::SelectOne,
                Some(owner),
                Some(sel!(changeWritingMode:)),
                m,
            )
        };
        mode.setFrame(rect(862.0, 20.0, 215.0, 43.0));
        mode.setAutoresizingMask(A::ViewMinXMargin);
        mode.setSelectedSegment(0);
        header.addSubview(&mode);
        let close = button(
            owner,
            "",
            sel!(closeWritingWorkspace:),
            rect(1090.0, 32.0, 35.0, 35.0),
        );
        appearance::toolbar_button(&close);
        appearance::add_icon(&close, "xmark");
        close.setAutoresizingMask(A::ViewMinXMargin);
        close.setAccessibilityLabel(Some(&ns("关闭文稿")));
        close.setKeyEquivalent(&ns("\u{1b}"));
        header.addSubview(&close);
        view.setFrame(rect(0.0, 0.0, 1140.0, 615.0));
        workspace.addSubview(&view);
        view.setHidden(true);
        let notes = writing_notes::Notes::new(owner, rect(0.0, 0.0, 1140.0, 615.0));
        workspace.addSubview(&notes.view);
        let result = Self {
            window,
            compose: view,
            notes,
            mode,
            list,
            owner: Weak::new(owner),
            article_ids: Vec::new(),
            mode_label,
            title,
            editor,
            organize,
            save,
            delete,
            placeholder,
            status,
            resumed: false,
            active: None,
            due: Autosave::default(),
            preview: None,
        };
        result.update_controls();
        result
    }

    pub fn remember(&self, store: &Store) {
        let value = Resume {
            writing: self.mode.selectedSegment() == 1,
            article: self.id(),
            caret: NSTextInputClient::selectedRange(self.editor.as_super()).location,
            notes: self.notes.snapshot(),
        };
        let _ = crate::local_ui::save(store.root(), "writing", &value);
    }

    pub fn reopen(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        target: Option<i64>,
    ) -> Result<()> {
        let resume = if !self.resumed && self.active.is_none() {
            crate::local_ui::load::<Resume>(store.root(), "writing")
        } else {
            None
        };
        let mut article = target;
        let mut writing = self.mode.selectedSegment() == 1;
        let mut cursor = None;
        if let Some(r) = resume {
            self.notes.restore(r.notes);
            writing = r.writing;
            if article.is_none()
                && let Some(id) = r.article
                && store.article_headings()?.iter().any(|a| a.id == id)
            {
                article = Some(id);
                cursor = Some(r.caret);
            }
        }
        self.set_view_mode(target.is_some() || writing);
        self.notes.reopen(owner, store)?;
        self.show(store, article)?;
        self.resumed = true;
        if let Some(offset) = cursor {
            let range = NSRange::new(offset.min(self.editor.string().length()), 0);
            self.editor.setSelectedRange(range);
            self.editor.scrollRangeToVisible(range);
        }
        Ok(())
    }

    pub fn show(&mut self, store: &Store, target: Option<i64>) -> Result<()> {
        self.reload_list(store)?;
        if let Some(id) = target.or_else(|| {
            self.active
                .is_none()
                .then(|| self.article_ids.first().copied())
                .flatten()
        }) {
            self.select(store, id)?;
        }
        self.update_delete(store);
        self.window.makeKeyAndOrderFront(None);
        Ok(())
    }

    pub fn set_view_mode(&self, writing: bool) {
        self.mode.setSelectedSegment(isize::from(writing));
        self.compose.setHidden(!writing);
        self.notes.view.setHidden(writing);
    }

    fn id(&self) -> Option<i64> {
        self.active.as_ref().map(|a| a.id)
    }

    pub fn update_delete(&self, store: &Store) {
        self.delete
            .setHidden(self.active.is_none() || !crate::plugins::enabled(store.root()));
    }

    pub fn delete_current(&mut self, store: &Store) -> Result<()> {
        if !crate::plugins::enabled(store.root()) {
            return Ok(());
        }
        self.flush(store)?;
        let Some(article) = &self.active else {
            return Ok(());
        };
        if !crate::plugins::confirm_delete(
            self.window.mtm(),
            display_title(&article.title),
            "文稿及其引文关联仍可恢复。",
        ) {
            return Ok(());
        }
        crate::plugin_archive::change(
            store,
            crate::plugin_archive::Kind::Article,
            &article.id.to_string(),
            true,
        )?;
        self.close_preview();
        self.active = None;
        self.reload_list(store)?;
        if let Some(&next) = self.article_ids.first() {
            self.select(store, next)?;
        } else {
            self.window.makeFirstResponder(None);
            self.title.setStringValue(&ns(""));
            self.editor.setAllowsUndo(false);
            self.editor.setString(&ns(""));
            self.editor.setAllowsUndo(true);
            self.update_controls();
            self.update_delete(store);
            self.message("");
        }
        Ok(())
    }

    fn reload_list(&mut self, store: &Store) -> Result<()> {
        let Some(owner) = self.owner.load() else {
            return Ok(());
        };
        let headings = store.article_headings()?;
        self.article_ids = headings.iter().map(|heading| heading.id).collect();
        let clip = self.list.contentView();
        let viewport = clip.bounds();
        let width = (viewport.size.width - 7.0).max(1.0);
        let height = viewport.size.height.max(heading_height(headings.len()));
        let document = crate::reading_shelf_rail::ShelfList::new(
            owner.mtm(), NSSize::new(width, height),
        );
        let current = self.id();
        let mut offset = viewport.origin.y;
        for (index, article) in headings.iter().enumerate() {
            let y = heading_height(index);
            let selected = current == Some(article.id);
            if selected {
                // Keep the current row in view without recentering the list on each save.
                offset = offset.clamp((y + 39.0 - viewport.size.height).min(y), y);
                let face = appearance::bordered_surface(
                    owner.mtm(), rect(0.0, y, width, 39.0),
                    &appearance::action_fill(), &appearance::color(0xcbdac9, 0x4b6252), 8.0,
                );
                document.addSubview(&face);
            }
            let name = display_title(&article.title);
            let item = button(&owner, name, sel!(chooseArticle:), rect(7.0, y, width - 14.0, 39.0));
            appearance::toolbar_button(&item);
            item.setAlignment(NSTextAlignment::Left);
            item.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            item.setTag(article.id as isize);
            item.setToolTip(Some(&ns(name)));
            if selected {
                item.setContentTintColor(Some(&appearance::action_ink()));
                item.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
            }
            document.addSubview(&item);
        }
        crate::reading_shelf_rail::show_shelf_document(&self.list, &document, height, offset);
        Ok(())
    }

    pub fn choose(&mut self, store: &Store, id: i64) -> Result<()> {
        if self.article_ids.contains(&id) {
            self.select(store, id)?;
        }
        Ok(())
    }

    pub fn ready_for_writing(&mut self, store: &Store) -> Result<()> {
        if self.id().is_none() {
            self.create(store)?;
        }
        Ok(())
    }

    fn select(&mut self, store: &Store, id: i64) -> Result<()> {
        if self.id() == Some(id) {
            return Ok(());
        }
        self.flush(store)?;
        let article = store.article(id)?;
        let (body, _) = board::decode(
            &article.body,
            &NSFont::systemFontOfSize(16.0),
            self.window.mtm(),
        )?;
        self.close_preview();
        self.window.makeFirstResponder(None);
        self.title.setStringValue(&ns(&article.title));
        self.editor.setAllowsUndo(false);
        self.editor.storage().setAttributedString(&body);
        self.editor.setAllowsUndo(true);
        self.editor.setSelectedRange(NSRange::new(0, 0));
        self.editor.scrollRangeToVisible(NSRange::new(0, 0));
        self.active = Some(article);
        self.update_delete(store);
        self.due.clear();
        self.update_controls();
        self.reload_list(store)?;
        self.message("");
        Ok(())
    }

    pub fn create(&mut self, store: &Store) -> Result<i64> {
        self.flush(store)?;
        let id = store.new_article()?;
        self.select(store, id)?;
        self.window.makeFirstResponder(Some(&self.title));
        Ok(id)
    }

    fn update_controls(&self) {
        let ready = self.active.is_some();
        self.mode_label.setStringValue(&ns(if ready { "正在写作" } else { "新建文稿" }));
        self.title.setEnabled(ready);
        self.editor.setEditable(ready);
        self.organize.setEnabled(ready);
        self.save.setEnabled(ready);
        self.placeholder
            .setHidden(self.editor.string().length() > 0);
    }

    pub fn message(&self, text: &str) {
        self.status.setStringValue(&ns(text));
        self.status.setToolTip(Some(&ns(text)));
    }

    pub fn changed(&mut self) {
        self.placeholder
            .setHidden(self.editor.string().length() > 0);
        if self.active.is_some() {
            self.due.changed(Instant::now());
        }
    }

    fn composing(&self) -> bool {
        NSTextInputClient::hasMarkedText(self.editor.as_super())
            || self
                .title
                .currentEditor()
                .and_then(|field| field.downcast::<NSTextView>().ok())
                .is_some_and(|field| NSTextInputClient::hasMarkedText(&*field))
    }

    pub fn poll(&mut self, store: &Store) {
        if self.due.ready(Instant::now())
            && !self.composing()
            && let Err(error) = self.flush(store)
        {
            self.due.retry(Instant::now());
            self.message(&error.to_string());
        }
    }

    pub fn flush(&mut self, store: &Store) -> Result<()> {
        let Some(old) = &self.active else {
            return Ok(());
        };
        if self.composing() {
            return Err("请先完成正在输入的文字。".into());
        }
        let title = self
            .title
            .currentEditor()
            .map(|field| field.string())
            .unwrap_or_else(|| self.title.stringValue())
            .to_string();
        let body = board::encode(self.editor.storage())?;
        let title_changed = title != old.title;
        if !title_changed
            && (body == old.body || (old.body.is_empty() && self.editor.storage().length() == 0))
        {
            self.due.clear();
            return Ok(());
        }
        let id = old.id;
        store.save_article(id, &title, &body)?;
        self.active = Some(Article { id, title, body });
        self.due.clear();
        if title_changed {
            self.reload_list(store)?;
        }
        self.message("文稿已保存");
        Ok(())
    }

    pub fn save_version(&mut self, store: &Store) -> Result<()> {
        self.flush(store)?;
        if let Some(id) = self.id() {
            store.checkpoint_article(id)?;
            self.message("文稿版本已保存");
        }
        Ok(())
    }

    pub fn prepare_insert(&mut self, store: &Store, body: bool) -> Result<Insertion> {
        self.flush(store)?;
        let id = self.id().ok_or("请先新建一篇文稿。")?;
        let range = NSTextInputClient::selectedRange(self.editor.as_super());
        if !body && range.length == 0 {
            return Err("先在文稿里选中文字。".into());
        }
        if range.location > self.editor.storage().length() {
            return Err("请先在正文里放好光标。".into());
        }
        Ok(Insertion {
            article: id,
            position: range.location + range.length,
            start: range.location,
            revision: self.editor.edit_generation(),
            body,
        })
    }

    pub fn insert(&mut self, store: &Store, request: Insertion, target: Target) -> Result<()> {
        if self.id() != Some(request.article)
            || self.editor.edit_generation() != request.revision
            || self.composing()
        {
            return Err("文稿刚有改动，请回到文稿重新选择插入位置。".into());
        }
        let source = store.article_source(&target)?;
        let storage = self.editor.storage();
        if request.position > storage.length() {
            return Err("找不到刚才的插入位置。".into());
        }
        let label: String = source
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(19)
            .collect();
        let cite = board::attachment(
            Citation {
                id: 0,
                instance: None,
                selected_text: (!request.body).then(|| {
                    storage
                        .string()
                        .substringWithRange(NSRange::new(
                            request.start,
                            request.position - request.start,
                        ))
                        .to_string()
                }),
                label,
                target: Some(target),
            },
            self.window.mtm(),
        );
        let value =
            NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns(""));
        if request.body && !source.body.trim().is_empty() {
            let line = storage.string();
            if request.position > 0 && !is_break(line.characterAtIndex(request.position - 1)) {
                value.appendAttributedString(&plain("\n"));
            }
            value.appendAttributedString(&plain(&source.body));
        }
        value.appendAttributedString(&cite);
        if request.body && !source.body.trim().is_empty() {
            value.appendAttributedString(&plain("\n"));
        }
        self.replace(
            NSRange::new(request.position, 0),
            &value,
            NSRange::new(request.position + value.length(), 0),
        )?;
        self.flush(store)?;
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.editor));
        self.message("已插入引用");
        Ok(())
    }

    fn replace(
        &self,
        range: NSRange,
        replacement: &NSAttributedString,
        cursor: NSRange,
    ) -> Result<()> {
        if !self
            .editor
            .shouldChangeTextInRange_replacementString(range, Some(&replacement.string()))
        {
            return Err("暂时无法更改文稿。".into());
        }
        self.editor
            .storage()
            .replaceCharactersInRange_withAttributedString(range, replacement);
        self.editor.didChangeText();
        self.editor.setSelectedRange(cursor);
        let font = NSFont::systemFontOfSize(16.0);
        let keys = [unsafe { NSFontAttributeName }];
        let attrs = NSDictionary::from_slices(&keys, &[font.as_ref()]);
        unsafe { self.editor.setTypingAttributes(&attrs) };
        self.editor.scrollRangeToVisible(cursor);
        Ok(())
    }

    pub fn move_paragraph(&mut self, store: &Store, down: bool) -> Result<()> {
        if self.composing() {
            return Err("请先完成正在输入的文字。".into());
        }
        let storage = self.editor.storage();
        if storage.length() == 0 {
            return Ok(());
        }
        let string = storage.string();
        let chosen =
            string.paragraphRangeForRange(NSTextInputClient::selectedRange(self.editor.as_super()));
        let end = chosen.location + chosen.length;
        let (first, second) = if down {
            if end >= string.length() {
                return Ok(());
            }
            (chosen, string.paragraphRangeForRange(NSRange::new(end, 1)))
        } else {
            if chosen.location == 0 {
                return Ok(());
            }
            (
                string.paragraphRangeForRange(NSRange::new(chosen.location - 1, 1)),
                chosen,
            )
        };
        let (a, a_break) = split_paragraph(&string, first);
        let (b, b_break) = split_paragraph(&string, second);
        let value =
            NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns(""));
        for range in [b, a_break, a, b_break] {
            if range.length > 0 {
                value.appendAttributedString(&storage.attributedSubstringFromRange(range));
            }
        }
        let cursor = if down {
            NSRange::new(first.location + b.length + a_break.length, a.length)
        } else {
            NSRange::new(first.location, b.length)
        };
        self.replace(
            NSRange::new(first.location, first.length + second.length),
            &value,
            cursor,
        )?;
        self.flush(store)
    }

    pub fn find(&self, query: &str) {
        if let Some(range) = crate::library_search::match_range(&self.editor.string(), query) {
            self.window.makeFirstResponder(Some(&self.editor));
            self.editor.setSelectedRange(range);
            self.editor.scrollRangeToVisible(range);
        }
    }

    pub fn show_reference(
        &mut self,
        owner: &Controller,
        store: &Store,
        citation: Citation,
        attachment_offset: usize,
        at: NSRect,
    ) -> Result<()> {
        self.close_preview();
        let target = citation.target.ok_or("找不到关联来源。")?;
        let material = store.article_source(&target)?;
        let anchor = citation.selected_text.map(|text| {
            let count = ns(&text).length();
            let matched = attachment_offset
                .checked_sub(count)
                .map(|start| NSRange::new(start, count))
                .filter(|range| {
                    self.editor.string().substringWithRange(*range).to_string() == text
                });
            if let Some(range) = matched {
                self.editor.setSelectedRange(range);
            }
            (text, matched.is_some())
        });
        let m = owner.mtm();
        let height = if anchor.is_some() { 250.0 } else { 200.0 };
        let panel = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 390.0, height));
        let title = NSTextField::labelWithString(&ns(&material.title), m);
        title.setFrame(rect(12.0, height - 34.0, 366.0, 22.0));
        title.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        title.setToolTip(Some(&ns(&material.attribution)));
        panel.addSubview(&title);
        if let Some((text, matched)) = anchor {
            let line = if matched {
                "关联原句"
            } else {
                "原句已改动，关联位置待核对"
            };
            let original = crate::process_margin::note_label(
                m,
                &format!("{line} · {text}"),
                366.0,
                12.0,
                &crate::reader_header::muted(),
                2,
            );
            original.setFrameOrigin(NSPoint::new(12.0, 164.0));
            original.setToolTip(Some(&ns(&text)));
            panel.addSubview(&original);
        }
        let scroll = NSTextView::scrollableTextView(m);
        scroll.setFrame(rect(12.0, 48.0, 366.0, 108.0));
        scroll.setBorderType(NSBorderType::BezelBorder);
        if let Some(doc) = scroll
            .documentView()
            .and_then(|item| item.downcast::<NSTextView>().ok())
        {
            doc.setEditable(false);
            doc.setTextContainerInset(NSSize::new(6.0, 6.0));
            doc.setString(&ns(if material.body.trim().is_empty() {
                &material.attribution
            } else {
                &material.body
            }));
        }
        panel.addSubview(&scroll);
        panel.addSubview(&button(
            owner,
            "打开来源",
            sel!(openArticleSource:),
            rect(268.0, 11.0, 110.0, 28.0),
        ));
        let view = NSViewController::new(m);
        view.setView(&panel);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&view));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(390.0, height));
        popover.showRelativeToRect_ofView_preferredEdge(at, &self.editor, NSRectEdge::MinY);
        self.preview = Some((popover, target));
        Ok(())
    }

    pub fn source_target(&mut self) -> Option<Target> {
        let (popover, target) = self.preview.take()?;
        popover.close();
        Some(target)
    }

    fn close_preview(&mut self) {
        self.source_target();
    }

    pub fn export(&mut self, store: &Store) -> Result<()> {
        self.flush(store)?;
        let active = self.active.as_ref().ok_or("请先打开一篇文稿。")?;
        let text = store.article_markdown(active.id)?;
        let name: String = display_title(&active.title)
            .chars()
            .take(80)
            .map(|c| {
                if c.is_control() || matches!(c, '/' | '\\' | ':') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let panel = NSSavePanel::savePanel(self.window.mtm());
        panel.setNameFieldStringValue(&ns(&format!("{name}.md")));
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[ns("md")])));
        if panel.runModal() == NSModalResponseOK
            && let Some(path) = panel.URL().and_then(|url| url.path())
        {
            crate::articles::write_export(std::path::Path::new(&path.to_string()), &text)?;
            self.message("文稿已导出");
        }
        Ok(())
    }

    pub fn rehearse_long_list(&mut self, store: &Store) -> Result<()> {
        let mut ids = Vec::new();
        for index in 1..=30 {
            let id = store.new_article()?;
            store.save_article(id, &format!("阅读札记 · 第 {index} 篇"), "从上次的阅读继续写。")?;
            ids.push(id);
        }
        self.select(store, ids[1])?;
        let top = self.list.contentView().bounds().origin.y;
        assert!(top > 0.0);
        self.choose(store, ids[3])?;
        assert_eq!(self.id(), Some(ids[3]));
        assert_eq!(self.list.contentView().bounds().origin.y, top);
        self.rehearsal_title("长标题的文稿在书目中应保持选中，悬停时可以查看完整标题");
        self.flush(store)?;
        assert_eq!(self.list.contentView().bounds().origin.y, top);
        Ok(())
    }

    pub fn rehearsal_title(&self, title: &str) {
        self.title.setStringValue(&ns(title));
    }
}

fn plain(text: &str) -> Retained<NSAttributedString> {
    NSAttributedString::initWithString(NSAttributedString::alloc(), &ns(text))
}

fn split_paragraph(text: &NSString, range: NSRange) -> (NSRange, NSRange) {
    let end = range.location + range.length;
    let mut split = end;
    while split > range.location && is_break(text.characterAtIndex(split - 1)) {
        split -= 1;
    }
    (
        NSRange::new(range.location, split - range.location),
        NSRange::new(split, end - split),
    )
}

fn is_break(unit: u16) -> bool {
    matches!(unit, 10 | 13 | 0x2028 | 0x2029)
}

fn heading_height(count: usize) -> f64 {
    count as f64 * 42.0
}
