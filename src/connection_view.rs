use crate::app::{Controller, button, ns, popup, reading_text, rect};
use crate::autosave::Autosave;
use crate::connections::Draft;
use crate::question_view::timestamp;
use crate::store::{Result, Store};
use objc2::{MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::time::Instant;

pub struct Source {
    pub id: i64,
    pub label: String,
    pub quote: String,
}

pub struct View {
    pub window: Retained<NSWindow>,
    title: Retained<NSTextField>,
    editor: Retained<NSTextView>,
    reason: Retained<NSTextField>,
    status: Retained<NSTextField>,
    history: Retained<NSPopUpButton>,
    questions: Retained<NSPopUpButton>,
    save: Retained<NSButton>,
    sources: Vec<(i64, Retained<NSButton>)>,
    versions: Vec<usize>,
    question_ids: Vec<i64>,
    draft: Draft,
    saved: Draft,
    editing_history: Option<Draft>,
    due: Autosave,
    pub insertion: Option<(usize, u64)>,
}

impl View {
    pub fn new(
        owner: &Controller,
        draft: Draft,
        sources: Vec<Source>,
        insertion: Option<(usize, u64)>,
        restored: bool,
    ) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let area = rect(0.0, 0.0, 760.0, 548.0);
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
        window.setTitle(&ns("摘录联系"));
        window.setContentMinSize(NSSize::new(655.0, 380.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let surface = NSView::initWithFrame(m.alloc(), area);
        window.setContentView(Some(&surface));
        let source_label = NSTextField::labelWithString(&ns("选择要放在一起的摘录"), m);
        source_label.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        source_label.setFrame(rect(18.0, 507.0, 310.0, 22.0));
        source_label.setAutoresizingMask(A::ViewMinYMargin);
        surface.addSubview(&source_label);
        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(16.0, 64.0, 322.0, 434.0));
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setHasVerticalScroller(true);
        scroll.setScrollerStyle(NSScrollerStyle::Legacy);
        scroll.setAutohidesScrollers(false);
        scroll.setAutoresizingMask(A::ViewHeightSizable);
        surface.addSubview(&scroll);
        let size = scroll.contentView().bounds().size;
        let height = (sources.len() as f64 * 53.0).max(size.height);
        let list = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, size.width, height));
        let mut checks = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let top = height - (index + 1) as f64 * 53.0;
            let check = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    &ns(&source.label),
                    Some(owner),
                    Some(sel!(connectionSourceChanged:)),
                    m,
                )
            };
            check.setFrame(rect(8.0, top + 24.0, size.width - 64.0, 24.0));
            check.setState(if draft.sources.contains(&source.id) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            check.setToolTip(Some(&ns(&source.quote)));
            list.addSubview(&check);
            let short: String = source
                .quote
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(90)
                .collect();
            let quote = NSTextField::labelWithString(&ns(&short), m);
            quote.setTextColor(Some(&NSColor::secondaryLabelColor()));
            quote.setFrame(rect(26.0, top + 6.0, size.width - 34.0, 18.0));
            quote.setToolTip(Some(&ns(&source.quote)));
            list.addSubview(&quote);
            let go = button(
                owner,
                "原文",
                sel!(revealConnectionSource:),
                rect(size.width - 52.0, top + 25.0, 46.0, 24.0),
            );
            go.setTag(source.id as isize);
            list.addSubview(&go);
            checks.push((source.id, check));
        }
        scroll.setDocumentView(Some(&list));
        let clip = scroll.contentView();
        clip.scrollToPoint(NSPoint::new(0.0, (height - size.height).max(0.0)));
        scroll.reflectScrolledClipView(&clip);

        let title = NSTextField::initWithFrame(m.alloc(), rect(353.0, 502.0, 388.0, 27.0));
        title.setPlaceholderString(Some(&ns("标题（选填）")));
        title.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        surface.addSubview(&title);
        let (body, editor) = reading_text(m, rect(352.0, 105.0, 390.0, 384.0), "", true);
        body.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        editor.setAccessibilityLabel(Some(&ns("摘录之间的联系")));
        surface.addSubview(&body);
        let reason = NSTextField::initWithFrame(m.alloc(), rect(353.0, 67.0, 388.0, 26.0));
        reason.setPlaceholderString(Some(&ns("修改原因")));
        reason.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        surface.addSubview(&reason);
        let status = NSTextField::labelWithString(&ns(if restored { "已恢复草稿" } else { "" }), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(17.0, 19.0, 175.0, 22.0));
        surface.addSubview(&status);
        let history = popup(
            owner,
            sel!(chooseConnectionVersion:),
            rect(184.0, 17.0, 152.0, 26.0),
        );
        surface.addSubview(&history);
        let questions = popup(
            owner,
            sel!(chooseConnectionQuestion:),
            rect(349.0, 17.0, 170.0, 26.0),
        );
        questions.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        surface.addSubview(&questions);
        let discard = button(
            owner,
            "放弃草稿…",
            sel!(discardConnectionDraft:),
            rect(524.0, 16.0, 99.0, 29.0),
        );
        let save = button(
            owner,
            "保存联系",
            sel!(saveConnection:),
            rect(628.0, 16.0, 113.0, 29.0),
        );
        for control in [&discard, &save] {
            control.setAutoresizingMask(A::ViewMinXMargin | A::ViewMaxYMargin);
            surface.addSubview(control);
        }
        let value = Self {
            window,
            title,
            editor,
            reason,
            status,
            history,
            questions,
            save,
            sources: checks,
            versions: Vec::new(),
            question_ids: Vec::new(),
            saved: draft.clone(),
            draft,
            editing_history: None,
            due: Autosave::default(),
            insertion,
        };
        value.populate(&value.draft.clone(), false);
        unsafe {
            let center = NSNotificationCenter::defaultCenter();
            center.addObserver_selector_name_object(
                owner,
                sel!(connectionTextChanged:),
                Some(NSTextDidChangeNotification),
                Some(&value.editor),
            );
            for field in [&value.title, &value.reason] {
                center.addObserver_selector_name_object(
                    owner,
                    sel!(connectionTextChanged:),
                    Some(NSControlTextDidChangeNotification),
                    Some(field),
                );
            }
        }
        value
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.editor));
    }

    pub fn message(&self, value: &str) {
        self.status.setStringValue(&ns(value));
        self.status.setToolTip(Some(&ns(value)));
    }

    pub fn changed(&mut self) {
        if self.editing_history.is_none() {
            self.due.changed(Instant::now());
        }
    }

    fn composing(&self) -> bool {
        NSTextInputClient::hasMarkedText(&*self.editor)
            || [&self.title, &self.reason].iter().any(|field| {
                field
                    .currentEditor()
                    .and_then(|value| value.downcast::<NSTextView>().ok())
                    .is_some_and(|value| NSTextInputClient::hasMarkedText(&*value))
            })
    }

    pub fn read(&self) -> Result<Draft> {
        if self.editing_history.is_some() {
            return Err("请切回当前版本再编辑。".into());
        }
        if self.composing() {
            return Err("请先完成正在输入的文字。".into());
        }
        let mut result = self.draft.clone();
        result.title = field_text(&self.title);
        result.body = self.editor.string().to_string();
        result.reason = field_text(&self.reason);
        if result.occurrences.is_empty() {
            result.sources = self
                .sources
                .iter()
                .filter(|(_, check)| check.state() == NSControlStateValueOn)
                .map(|(id, _)| *id)
                .collect();
        }
        Ok(result)
    }

    pub fn flush(&mut self, store: &Store) -> Result<()> {
        if self.editing_history.is_none() {
            let draft = self.read()?;
            if draft != self.saved {
                store.keep_connection_draft(&draft)?;
                self.saved = draft;
                self.message("草稿已保存");
            }
        }
        self.due.clear();
        Ok(())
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

    fn populate(&self, data: &Draft, viewing: bool) {
        self.title.setStringValue(&ns(&data.title));
        self.editor.setString(&ns(&data.body));
        self.reason.setStringValue(&ns(&data.reason));
        self.title.setEditable(!viewing);
        self.editor.setEditable(!viewing);
        self.reason.setEditable(!viewing);
        self.reason.setHidden(data.id.is_none());
        for (id, check) in &self.sources {
            check.setState(if data.sources.contains(id) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            check.setEnabled(!viewing && data.occurrences.is_empty());
        }
        self.save.setEnabled(!viewing);
        self.questions.setEnabled(!viewing);
    }

    pub fn metadata(&mut self, store: &Store) -> Result<()> {
        self.history.removeAllItems();
        self.history.addItemWithTitle(&ns("当前版本"));
        self.questions.removeAllItems();
        self.questions.addItemWithTitle(&ns("关联问题"));
        self.versions.clear();
        self.question_ids.clear();
        let Some(id) = self.draft.id else {
            self.history.setHidden(true);
            self.questions.setHidden(true);
            return Ok(());
        };
        self.history.setHidden(false);
        self.questions.setHidden(false);
        for (version, time, _) in store.connection_versions(id)? {
            self.versions.push(version);
            self.history
                .addItemWithTitle(&ns(&format!("第 {version} 版 · {}", timestamp(time))));
        }
        self.questions.addItemWithTitle(&ns("选择关联问题…"));
        let linked = store.connection_questions(id)?;
        let questions = store.questions()?;
        for row in crate::questions::tree(&questions) {
            let key = row.question.id;
            if !linked.contains(&key) {
                continue;
            }
            let prefix = "✓ ";
            let number = if row.number.is_empty() {
                "核心"
            } else {
                &row.number
            };
            self.questions
                .addItemWithTitle(&ns(&format!("{prefix}{number} · {}", row.question.title)));
            self.question_ids.push(key);
        }
        Ok(())
    }

    pub fn choose_history(&mut self, store: &Store) -> Result<()> {
        let index = self.history.indexOfSelectedItem();
        if index == 0 {
            if let Some(working) = self.editing_history.take() {
                self.populate(&working, false);
                self.message("");
            }
        } else if let Some(version) = self
            .versions
            .get(index.checked_sub(1).unwrap_or(-1) as usize)
            .copied()
            && let Some(id) = self.draft.id
        {
            if self.editing_history.is_none() {
                self.flush(store)?;
                self.editing_history = Some(self.read()?);
            }
            let old = store.connection(id, Some(version))?;
            self.populate(&old.draft, true);
            self.message(&timestamp(old.saved_at));
        }
        Ok(())
    }

    pub fn chosen_question(&self) -> Option<(i64, Option<i64>)> {
        let index = self.questions.indexOfSelectedItem();
        self.questions.selectItemAtIndex(0);
        if index == 1 {
            return Some((self.draft.id?, None));
        }
        Some((
            self.draft.id?,
            Some(*self.question_ids.get(index.checked_sub(2)? as usize)?),
        ))
    }

    pub fn close(&self, owner: &Controller) {
        unsafe {
            let center = NSNotificationCenter::defaultCenter();
            center.removeObserver_name_object(
                owner,
                Some(NSTextDidChangeNotification),
                Some(&self.editor),
            );
            for field in [&self.title, &self.reason] {
                center.removeObserver_name_object(
                    owner,
                    Some(NSControlTextDidChangeNotification),
                    Some(field),
                );
            }
        }
        self.window.orderOut(None);
    }

    pub fn rehearse_text(&self, title: &str, body: &str, reason: &str) {
        self.title.setStringValue(&ns(title));
        self.editor.setString(&ns(body));
        self.reason.setStringValue(&ns(reason));
        self.editor.didChangeText();
    }

    pub fn rehearse_question(&self, id: i64) -> Result<()> {
        let index = self
            .question_ids
            .iter()
            .position(|&question| question == id)
            .ok_or("missing relation question")?;
        self.questions.selectItemAtIndex(index as isize + 2);
        Ok(())
    }

    pub fn rehearse_version(&mut self, store: &Store, version: usize) -> Result<String> {
        let index = self
            .versions
            .iter()
            .position(|&value| value == version)
            .ok_or("missing relation version")?;
        self.history.selectItemAtIndex(index as isize + 1);
        self.choose_history(store)?;
        Ok(self.editor.string().to_string())
    }

    pub fn rehearse_current(&mut self, store: &Store) -> Result<()> {
        self.history.selectItemAtIndex(0);
        self.choose_history(store)
    }
}

fn field_text(field: &NSTextField) -> String {
    field
        .currentEditor()
        .map(|field| field.string())
        .unwrap_or_else(|| field.stringValue())
        .to_string()
}
