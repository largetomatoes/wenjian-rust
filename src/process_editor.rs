use crate::app::{Controller, button, ns, reading_text, rect};
use crate::reading_notes::NoteDraft;
use crate::store::{Result, Store};
use crate::{appearance, autosave::Autosave};
use objc2::{MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::time::Instant;

pub struct ProcessEditor {
    pub window: Retained<NSWindow>,
    editor: Retained<NSTextView>,
    reason: Retained<NSTextField>,
    status: Retained<NSTextField>,
    draft: NoteDraft,
    due: Autosave,
}

impl ProcessEditor {
    pub fn new(
        owner: &Controller,
        draft: NoteDraft,
        restored: bool,
        chapter: Option<&str>,
    ) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let frame = rect(0.0, 0.0, 518.0, 389.0);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                frame,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setContentMinSize(NSSize::new(380.0, 300.0));
        let label = if draft.mark_id.is_some() {
            "编辑过程笔记"
        } else {
            "过程笔记"
        };
        let title = chapter.map_or_else(
            || label.to_owned(),
            |chapter| format!("{label} · {chapter}"),
        );
        window.setTitle(&ns(&title));
        unsafe { window.setReleasedWhenClosed(false) };
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        window.center();
        let content = NSView::initWithFrame(m.alloc(), frame);
        window.setContentView(Some(&content));
        let paper = appearance::color(0xf7f8f3, 0x272f29);
        let white = appearance::color(0xfffefa, 0x303a31);
        let line = appearance::color(0xdce6da, 0x4b584d);
        let muted = appearance::color(0x708372, 0xb9c9b6);
        let ink = appearance::color(0x3e564a, 0xc8ddcf);
        let background = appearance::surface(m, frame, &paper);
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        content.addSubview(&background);
        let source = NSTextField::labelWithString(&ns("原文"), m);
        source.setFrame(rect(21.0, 354.0, 100.0, 20.0));
        source.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        source.setTextColor(Some(&muted));
        source.setAutoresizingMask(A::ViewMinYMargin);
        content.addSubview(&source);
        let quote_card =
            appearance::bordered_surface(m, rect(17.0, 264.0, 484.0, 85.0), &white, &line, 7.0);
        quote_card.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        let passage = if draft.extra.is_empty() {
            draft.anchor.quote.clone()
        } else {
            std::iter::once(&draft.anchor)
                .chain(draft.extra.iter().map(|p| &p.anchor))
                .enumerate()
                .map(|(i, anchor)| format!("{}  {}", i + 1, anchor.quote))
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let (quote, text) = reading_text(m, rect(5.0, 3.0, 473.0, 77.0), &passage, false);
        quote.setDrawsBackground(false);
        quote.setBorderType(NSBorderType::NoBorder);
        quote.setAutoresizingMask(A::ViewWidthSizable);
        text.setDrawsBackground(false);
        text.setTextColor(Some(&ink));
        quote_card.addSubview(&quote);
        content.addSubview(&quote_card);
        let caption = NSTextField::labelWithString(&ns("我的注解"), m);
        caption.setFrame(rect(21.0, 235.0, 100.0, 21.0));
        caption.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        caption.setTextColor(Some(&muted));
        caption.setAutoresizingMask(A::ViewMinYMargin);
        content.addSubview(&caption);
        let editing = draft.mark_id.is_some();
        let extra = if editing { 34.0 } else { 0.0 };
        let note_card = appearance::bordered_surface(
            m,
            rect(17.0, 60.0 + extra, 484.0, 168.0 - extra),
            &white,
            &line,
            7.0,
        );
        note_card.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        let (body, editor) =
            reading_text(m, rect(5.0, 3.0, 473.0, 160.0 - extra), &draft.body, true);
        body.setBorderType(NSBorderType::NoBorder);
        body.setDrawsBackground(false);
        body.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        editor.setDrawsBackground(false);
        editor.setTextColor(Some(&ink));
        editor.setAccessibilityLabel(Some(&ns("过程笔记正文")));
        note_card.addSubview(&body);
        content.addSubview(&note_card);
        let reason = NSTextField::initWithFrame(m.alloc(), rect(20.0, 55.0, 478.0, 27.0));
        reason.setStringValue(&ns(&draft.reason));
        reason.setPlaceholderString(Some(&ns("修改原因（选填）")));
        reason.setAccessibilityLabel(Some(&ns("修改原因")));
        reason.setHidden(!editing);
        reason.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        content.addSubview(&reason);
        let status = NSTextField::labelWithString(&ns(if restored { "已恢复草稿" } else { "" }), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(18.0, 20.0, 245.0, 22.0));
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        content.addSubview(&status);
        let discard = button(
            owner,
            "放弃草稿…",
            sel!(discardProcessDraft:),
            rect(271.0, 15.0, 104.0, 30.0),
        );
        let save = button(
            owner,
            "保存笔记",
            sel!(saveProcessDraft:),
            rect(380.0, 15.0, 122.0, 30.0),
        );
        appearance::toolbar_button(&discard);
        appearance::toolbar_button(&save);
        discard.setContentTintColor(Some(&muted));
        let face = appearance::bordered_surface(
            m,
            save.frame(),
            &appearance::color(0xe4eee1, 0x405b4b),
            &line,
            7.0,
        );
        face.setAutoresizingMask(A::ViewMinXMargin);
        content.addSubview(&face);
        save.setContentTintColor(Some(&ink));
        for control in [&discard, &save] {
            control.setAutoresizingMask(A::ViewMinXMargin);
            content.addSubview(control);
        }
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                owner,
                sel!(processDraftChanged:),
                Some(NSTextDidChangeNotification),
                Some(&editor),
            );
        }
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                owner,
                sel!(processDraftChanged:),
                Some(NSControlTextDidChangeNotification),
                Some(&reason),
            );
        }
        Self {
            window,
            status,
            editor,
            reason,
            draft,
            due: Autosave::default(),
        }
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.editor));
    }

    pub fn message(&self, message: &str) {
        self.status.setStringValue(&ns(message));
        self.status.setToolTip(Some(&ns(message)));
    }

    pub fn changed(&mut self) {
        self.due.changed(Instant::now());
    }

    pub fn poll(&mut self, store: &Store) {
        if self.due.ready(Instant::now())
            && !NSTextInputClient::hasMarkedText(&*self.editor)
            && let Err(error) = self.flush(store)
        {
            self.due.retry(Instant::now());
            self.message(&error.to_string());
        }
    }

    fn read(&self) -> Result<NoteDraft> {
        if NSTextInputClient::hasMarkedText(&*self.editor) {
            return Err("请先完成正在输入的文字。".into());
        }
        let mut draft = self.draft.clone();
        draft.body = self.editor.string().to_string();
        if let Some(field) = self
            .reason
            .currentEditor()
            .and_then(|view| view.downcast::<NSTextView>().ok())
        {
            if NSTextInputClient::hasMarkedText(&*field) {
                return Err("请先完成正在输入的文字。".into());
            }
            draft.reason = field.string().to_string();
        } else {
            draft.reason = self.reason.stringValue().to_string();
        }
        Ok(draft)
    }

    pub fn flush(&mut self, store: &Store) -> Result<()> {
        let draft = self.read()?;
        if draft.body != self.draft.body || draft.reason != self.draft.reason {
            store.save_process_draft(&draft)?;
            self.draft = draft;
            self.message("草稿已保存");
        }
        self.due.clear();
        Ok(())
    }

    pub fn commit(&self, store: &mut Store) -> Result<i64> {
        store.commit_process_draft(&self.read()?)
    }

    pub fn rehearse_typing(&self, text: &str) {
        self.editor.setString(&ns(text));
        self.editor.didChangeText();
    }

    pub fn close(&self, owner: &Controller) {
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver_name_object(
                owner,
                Some(NSTextDidChangeNotification),
                Some(&self.editor),
            );
            NSNotificationCenter::defaultCenter().removeObserver_name_object(
                owner,
                Some(NSControlTextDidChangeNotification),
                Some(&self.reason),
            );
        }
        self.window.orderOut(None);
    }
}
