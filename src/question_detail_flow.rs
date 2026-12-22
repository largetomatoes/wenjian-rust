use crate::app::{Controller, button, ns, popup, reading_text, rect};
use crate::appearance;
use crate::question_thoughts::{Draft, ORIGINS, Thought};
use crate::question_view::timestamp;
use crate::questions::NewRecord;
use objc2::{
    MainThreadMarker, MainThreadOnly,
    rc::{Retained, Weak},
    runtime::Sel,
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSSize};

pub(super) fn style_prose(view: &NSTextView) {
    let paragraph = NSMutableParagraphStyle::new();
    paragraph.setLineSpacing(5.0);
    paragraph.setParagraphSpacing(6.0);
    view.setDefaultParagraphStyle(Some(&paragraph));
}

pub struct Row {
    label: String,
    sublabel: String,
    action: Option<(Sel, i64)>,
    divider: bool,
    accessory: Option<(&'static str, Sel, i64)>,
}

impl Row {
    pub fn heading(label: impl Into<String>, divider: bool) -> Self {
        Self {
            label: label.into(),
            sublabel: String::new(),
            action: None,
            divider,
            accessory: None,
        }
    }

    pub fn link(
        label: impl Into<String>,
        sublabel: impl Into<String>,
        action: Sel,
        id: i64,
        divider: bool,
    ) -> Self {
        Self {
            label: label.into(),
            sublabel: sublabel.into(),
            action: Some((action, id)),
            divider,
            accessory: None,
        }
    }

    pub fn with_accessory(mut self, label: &'static str, action: Sel) -> Self {
        self.accessory = Some((label, action, 0));
        self
    }

    pub fn with_accessory_id(mut self, label: &'static str, action: Sel, id: i64) -> Self {
        self.accessory = Some((label, action, id));
        self
    }

    fn height(&self) -> f64 {
        if self
            .action
            .is_some_and(|(action, _)| action == sel!(toggleQuestionReading:))
        {
            return 54.0;
        }
        if self.sublabel.is_empty() { 41.0 } else { 64.0 }
    }
}

pub struct Flow {
    pub view: Retained<NSView>,
    owner: Weak<Controller>,
    rows: Vec<Retained<NSView>>,
    form: Retained<NSView>,
    body: Retained<NSTextView>,
    placeholder: Retained<NSTextField>,
    origin: Retained<NSPopUpButton>,
    changed: Retained<NSButton>,
    reason: Retained<NSTextField>,
    saved: Draft,
}

impl Flow {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1080.0, 370.0));
        view.setAutoresizingMask(A::ViewWidthSizable);
        let form = NSView::initWithFrame(m.alloc(), rect(160.0, 12.0, 760.0, 258.0));
        form.setAutoresizingMask(A::ViewWidthSizable);
        view.addSubview(&form);
        let label = text(m, "添加思考", 13.0, rect(0.0, 236.0, 760.0, 19.0));
        form.addSubview(&label);
        let (scroll, body) = reading_text(m, rect(0.0, 90.0, 760.0, 139.0), "", true);
        scroll.setAutoresizingMask(A::ViewWidthSizable);
        style_prose(&body);
        body.setAccessibilityLabel(Some(&ns("写下你的思考")));
        let placeholder = text(m, "写下你的思考…", 16.0, rect(13.0, 12.0, 460.0, 25.0));
        placeholder.setTextColor(Some(&appearance::color(0x758587, 0xa4b3af)));
        body.addSubview(&placeholder);
        let paper = appearance::color(0xf8f9f5, 0x29322c);
        let field = appearance::bordered_surface(
            m, scroll.frame(), &paper, &appearance::color(0xdbe3d9, 0x44564a), 9.0,
        );
        field.setAutoresizingMask(A::ViewWidthSizable);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setBackgroundColor(&paper);
        body.setBackgroundColor(&paper);
        body.setTextColor(Some(&appearance::color(0x30474c, 0xd5e1e5)));
        scroll.setFrame(rect(4.0, 4.0, 752.0, 131.0));
        field.addSubview(&scroll);
        form.addSubview(&field);
        let origin = popup(
            owner,
            sel!(questionThoughtOptions:),
            rect(0.0, 53.0, 150.0, 27.0),
        );
        origin.setAccessibilityLabel(Some(&ns("后续思考来源")));
        appearance::quiet_menu(&origin);
        for value in ORIGINS {
            origin.addItemWithTitle(&ns(value));
        }
        form.addSubview(&origin);
        let changed = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &ns("我改变了原来的判断"),
                Some(owner),
                Some(sel!(questionThoughtOptions:)),
                m,
            )
        };
        changed.setFrame(rect(156.0, 52.0, 220.0, 29.0));
        changed.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        form.addSubview(&changed);
        let reason = NSTextField::initWithFrame(m.alloc(), rect(2.0, 16.0, 555.0, 28.0));
        reason.setPlaceholderString(Some(&ns("为什么改变？")));
        reason.setAccessibilityLabel(Some(&ns("为什么改变判断")));
        reason.setAutoresizingMask(A::ViewWidthSizable);
        reason.setHidden(true);
        form.addSubview(&reason);
        let save = button(
            owner,
            "保存思考",
            sel!(saveQuestionThought:),
            rect(645.0, 17.0, 112.0, 29.0),
        );
        save.setAutoresizingMask(A::ViewMinXMargin);
        appearance::toolbar_button(&save);
        appearance::add_icon(&save, "return");
        form.addSubview(&save);
        unsafe {
            let notices = NSNotificationCenter::defaultCenter();
            notices.addObserver_selector_name_object(
                owner,
                sel!(questionTextChanged:),
                Some(NSTextDidChangeNotification),
                Some(&body),
            );
            notices.addObserver_selector_name_object(
                owner,
                sel!(questionTextChanged:),
                Some(NSControlTextDidChangeNotification),
                Some(&reason),
            );
        }
        Self {
            view,
            owner: Weak::new(owner),
            rows: Vec::new(),
            form,
            body,
            placeholder,
            origin,
            changed,
            reason,
            saved: Draft::default(),
        }
    }

    pub fn draft(&self) -> Draft {
        let i = self.origin.indexOfSelectedItem().max(0) as usize;
        let reason = self
            .reason
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| self.reason.stringValue());
        Draft {
            body: self.body.string().to_string(),
            origin: ORIGINS.get(i).unwrap_or(&ORIGINS[0]).to_string(),
            changed: self.changed.state() == NSControlStateValueOn,
            reason: reason.to_string(),
        }
    }

    pub fn update_placeholder(&self) {
        self.placeholder.setHidden(self.body.string().length() > 0);
    }

    pub fn update_options(&self) {
        self.reason
            .setHidden(self.changed.state() != NSControlStateValueOn);
    }

    pub fn load_draft(&mut self, draft: Draft) {
        self.body.setAllowsUndo(false);
        self.body.setString(&ns(&draft.body));
        self.body.setAllowsUndo(true);
        self.update_placeholder();
        let index = ORIGINS
            .iter()
            .position(|origin| *origin == draft.origin)
            .unwrap_or(0);
        self.origin.selectItemAtIndex(index as isize);
        self.changed.setState(if draft.changed {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        self.reason.setStringValue(&ns(&draft.reason));
        self.update_options();
        self.saved = draft;
    }

    pub fn rehearse_writing(&mut self, draft: &Draft) {
        let saved = self.saved.clone();
        self.load_draft(draft.clone());
        self.saved = saved;
    }

    pub fn pending_draft(&self) -> Option<Draft> {
        let draft = self.draft();
        (draft != self.saved).then_some(draft)
    }

    pub fn acknowledge(&mut self, draft: Draft) {
        self.saved = draft;
    }

    pub fn is_composing(&self) -> bool {
        NSTextInputClient::hasMarkedText(&*self.body)
            || self
                .reason
                .currentEditor()
                .and_then(|editor| editor.downcast::<NSTextView>().ok())
                .is_some_and(|editor| NSTextInputClient::hasMarkedText(&*editor))
    }

    pub fn layout(&mut self, rows: Vec<Row>, after: Vec<Row>, width: f64) -> f64 {
        use NSAutoresizingMaskOptions as A;
        let body_height = rows.iter().map(Row::height).sum::<f64>();
        let after_height = after.iter().map(Row::height).sum::<f64>();
        let height = body_height + after_height + 296.0;
        self.view.setFrameSize(NSSize::new(width, height));
        let content_width = (width - 320.0).max(280.0);
        self.form.setFrameSize(NSSize::new(content_width, 258.0));
        self.form
            .setFrameOrigin(objc2_foundation::NSPoint::new(160.0, after_height + 19.0));
        for view in self.rows.drain(..) {
            view.removeFromSuperview();
        }
        let Some(owner) = self.owner.load() else {
            return height;
        };
        let m = owner.mtm();
        let line = appearance::color(0xe4e8e5, 0x3a4238);
        let before = rows.len();
        let mut top = height;
        for (index, row) in rows.into_iter().chain(after).enumerate() {
            if index == before {
                top = after_height;
            }
            let line_height = row.height();
            let container = NSView::initWithFrame(
                m.alloc(),
                rect(160.0, top - line_height, content_width, line_height),
            );
            container.setAutoresizingMask(A::ViewWidthSizable);
            if row.divider {
                let divider =
                    appearance::surface(m, rect(0.0, line_height - 1.0, content_width, 1.0), &line);
                divider.setAutoresizingMask(A::ViewWidthSizable);
                container.addSubview(&divider);
            }
            let button_width = if row.accessory.is_some() {
                content_width - 114.0
            } else {
                content_width
            };
            let title = text(
                m,
                &row.label,
                14.0,
                rect(
                    1.0,
                    if row.sublabel.is_empty() {
                        (line_height - 23.0) / 2.0
                    } else {
                        line_height - 29.0
                    },
                    button_width - 21.0,
                    23.0,
                ),
            );
            if row.action.is_none() && row.divider {
                title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
                title.setTextColor(Some(&appearance::color(0x506d5d, 0xb8ceb8)));
            }
            title.setAutoresizingMask(A::ViewWidthSizable);
            container.addSubview(&title);
            if !row.sublabel.is_empty() {
                let subtitle = text(
                    m,
                    &row.sublabel,
                    12.0,
                    rect(2.0, 9.0, button_width - 22.0, 22.0),
                );
                subtitle.setAutoresizingMask(A::ViewWidthSizable);
                subtitle.setTextColor(Some(&appearance::color(0x6e8185, 0xa0b0ad)));
                container.addSubview(&subtitle);
            }
            if let Some((action, id)) = row.action {
                let control = button(
                    &owner,
                    "",
                    action,
                    rect(0.0, 0.0, button_width, line_height),
                );
                appearance::toolbar_button(&control);
                control.setTag(id as isize);
                control.setAccessibilityLabel(Some(&ns(&row.label)));
                let hint = if row.sublabel.is_empty() {
                    row.label.clone()
                } else {
                    format!("{}\n{}", row.label, row.sublabel)
                };
                control.setToolTip(Some(&ns(&hint)));
                control.setAutoresizingMask(A::ViewWidthSizable);
                container.addSubview(&control);
            }
            if let Some((label, action, id)) = row.accessory {
                let control = button(
                    &owner,
                    label,
                    action,
                    rect(
                        content_width - 105.0,
                        (line_height - 29.0) / 2.0,
                        105.0,
                        29.0,
                    ),
                );
                appearance::toolbar_button(&control);
                control.setTag(id as isize);
                appearance::add_icon(&control, if id == 0 { "plus" } else { "link.badge.minus" });
                control.setAutoresizingMask(A::ViewMinXMargin);
                container.addSubview(&control);
            }
            self.view.addSubview(&container);
            self.rows.push(container);
            top -= line_height;
        }
        height
    }
}

fn text(
    m: MainThreadMarker,
    value: &str,
    size: f64,
    frame: objc2_foundation::NSRect,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&ns(value), m);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field.setTextColor(Some(&appearance::color(0x344d58, 0xc8dce0)));
    field
}

pub fn ask_record(owner: &Controller, answer: bool) -> Option<NewRecord> {
    let m = owner.mtm();
    let container = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 515.0, 273.0));
    let title = NSTextField::initWithFrame(m.alloc(), rect(0.0, 229.0, 515.0, 29.0));
    let label = if answer { "回答标题" } else { "子问题" };
    title.setAccessibilityLabel(Some(&ns(label)));
    title.setPlaceholderString(Some(&ns(label)));
    container.addSubview(&title);
    container.addSubview(&text(
        m,
        "展开记录（可选）",
        13.0,
        rect(0.0, 194.0, 515.0, 20.0),
    ));
    let (scroll, body) = reading_text(m, rect(0.0, 69.0, 515.0, 119.0), "", true);
    body.setAccessibilityLabel(Some(&ns("展开记录（可选）")));
    container.addSubview(&scroll);
    let origin =
        NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 21.0, 158.0, 28.0), false);
    origin.setAccessibilityLabel(Some(&ns("记录来源")));
    for value in ORIGINS {
        origin.addItemWithTitle(&ns(value));
    }
    container.addSubview(&origin);
    let source = NSTextField::initWithFrame(m.alloc(), rect(169.0, 23.0, 346.0, 26.0));
    source.setPlaceholderString(Some(&ns("具体来源（可选）")));
    container.addSubview(&source);
    let error = text(m, "", 12.0, rect(0.0, 0.0, 510.0, 16.0));
    container.addSubview(&error);
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns(if answer {
        "添加一个回答"
    } else {
        "添加一个子问题"
    }));
    alert.setAccessoryView(Some(&container));
    alert.addButtonWithTitle(&ns("保留下来"));
    alert.addButtonWithTitle(&ns("取消"));
    alert.window().setInitialFirstResponder(Some(&title));
    loop {
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let value = title.stringValue().to_string();
        if value.trim().is_empty()
            || value.chars().count() > 180
            || value.chars().any(char::is_control)
        {
            error.setStringValue(&ns("请把标题写在一行，最多 180 字。"));
            continue;
        }
        return Some(NewRecord {
            title: value,
            body: body.string().to_string(),
            origin: ORIGINS[origin.indexOfSelectedItem().max(0) as usize].into(),
            source: source.stringValue().to_string(),
            is_answer: answer,
        });
    }
}

pub fn thought_reply(m: MainThreadMarker, thought: &Thought) -> Option<String> {
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns("回应这条思考"));
    alert.setInformativeText(&ns(&format!(
        "{} · {}",
        timestamp(thought.created_at),
        thought.origin
    )));
    let container = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 515.0, 327.0));
    let (original, _) = reading_text(m, rect(0.0, 188.0, 515.0, 133.0), &thought.body, false);
    container.addSubview(&original);
    let saved = thought.reply.as_ref();
    let label = saved.map_or_else(
        || "我的回答".into(),
        |(_, at)| format!("我的回答 · {}", timestamp(*at)),
    );
    container.addSubview(&text(m, &label, 13.0, rect(0.0, 153.0, 515.0, 25.0)));
    let (response, answer) = reading_text(
        m,
        rect(0.0, 19.0, 515.0, 130.0),
        saved.map_or("", |(text, _)| text.as_str()),
        saved.is_none(),
    );
    answer.setAccessibilityLabel(Some(&ns("我的回答")));
    container.addSubview(&response);
    alert.setAccessoryView(Some(&container));
    if saved.is_some() {
        alert.addButtonWithTitle(&ns("关闭"));
        alert.runModal();
        return None;
    }
    let error = text(m, "", 12.0, rect(0.0, 0.0, 510.0, 16.0));
    container.addSubview(&error);
    alert.addButtonWithTitle(&ns("保存回答"));
    alert.addButtonWithTitle(&ns("取消"));
    alert.window().setInitialFirstResponder(Some(&answer));
    loop {
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let value = answer.string().to_string();
        if !value.trim().is_empty() {
            return Some(value);
        }
        error.setStringValue(&ns("请先写下你此刻的回答。"));
    }
}
