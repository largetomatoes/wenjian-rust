use crate::app::{Controller, button, ns, reading_text, rect};
use crate::appearance;
use crate::question_excerpts::Excerpt;
use crate::question_view::timestamp;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::NSRect;

pub struct Drawer {
    view: Retained<NSBox>,
    location: Retained<NSTextField>,
    quote: Retained<NSTextView>,
    interpretation: Retained<NSTextView>,
    time: Retained<NSTextField>,
    back: Retained<NSButton>,
}

impl Drawer {
    pub fn new(owner: &Controller, parent: &NSView) -> Self {
        use NSAutoresizingMaskOptions as A;
        let mtm = owner.mtm();
        let width = 435.0;
        let height = parent.bounds().size.height;
        let view = appearance::bordered_surface(
            mtm,
            rect(parent.bounds().size.width - width, 0.0, width, height),
            &appearance::color(0xfffefa, 0x242923),
            &appearance::color(0xdfe5e1, 0x3a4238),
            0.0,
        );
        view.setAutoresizingMask(A::ViewMinXMargin | A::ViewHeightSizable);
        view.setAccessibilityLabel(Some(&ns("阅读笔记详情")));
        parent.addSubview(&view);
        let close = button(
            owner,
            "",
            sel!(closeQuestionExcerpt:),
            rect(382.0, height - 47.0, 30.0, 28.0),
        );
        appearance::toolbar_button(&close);
        appearance::add_icon(&close, "xmark");
        close.setAccessibilityLabel(Some(&ns("关闭阅读笔记")));
        close.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&close);
        let location = label(mtm, "", rect(25.0, height - 42.0, 345.0, 23.0));
        location.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&location);

        let scroll =
            NSScrollView::initWithFrame(mtm.alloc(), rect(0.0, 59.0, width, height - 122.0));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&scroll);
        let doc = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, width, 425.0));
        scroll.setDocumentView(Some(&doc));
        for (title, y) in [("原文", 390.0), ("我的理解", 174.0)] {
            doc.addSubview(&label(mtm, title, rect(26.0, y, 380.0, 22.0)));
        }
        let (source, quote) = reading_text(mtm, rect(26.0, 203.0, 382.0, 174.0), "", false);
        quote.setAccessibilityLabel(Some(&ns("原文")));
        doc.addSubview(&source);
        let (comment, interpretation) =
            reading_text(mtm, rect(26.0, 31.0, 382.0, 134.0), "", false);
        interpretation.setAccessibilityLabel(Some(&ns("我的理解")));
        doc.addSubview(&comment);
        let time = label(mtm, "", rect(26.0, 4.0, 380.0, 19.0));
        doc.addSubview(&time);
        let back = button(
            owner,
            "回到原文",
            sel!(openQuestionExcerptSource:),
            rect(26.0, 17.0, 107.0, 30.0),
        );
        appearance::toolbar_button(&back);
        appearance::add_icon(&back, "book");
        view.addSubview(&back);
        view.setHidden(true);
        Self {
            view,
            location,
            quote,
            interpretation,
            time,
            back,
        }
    }

    pub fn show(&self, excerpt: &Excerpt, created: Option<i64>, mark: Option<i64>) {
        let location = [
            &excerpt.book,
            &excerpt.author,
            &excerpt.chapter,
            &excerpt.locator,
        ]
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
        self.location.setStringValue(&ns(&location));
        self.location.setToolTip(Some(&ns(&location)));
        self.quote.setString(&ns(&excerpt.quote));
        self.interpretation.setString(&ns(&excerpt.interpretation));
        self.time
            .setStringValue(&ns(&created.map(timestamp).unwrap_or_default()));
        self.back.setHidden(mark.is_none());
        self.back.setTag(mark.unwrap_or_default() as isize);
        self.view.setHidden(false);
    }

    pub fn close(&self) {
        self.view.setHidden(true);
    }
}

pub fn ask(mtm: MainThreadMarker) -> Option<Excerpt> {
    let content = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 535.0, 409.0));
    let book = field(&content, mtm, "书名", rect(0.0, 359.0, 263.0, 27.0));
    let author = field(
        &content,
        mtm,
        "作者（可选）",
        rect(272.0, 359.0, 263.0, 27.0),
    );
    let chapter = field(&content, mtm, "章节（可选）", rect(0.0, 298.0, 263.0, 27.0));
    let locator = field(
        &content,
        mtm,
        "页码或段落编号",
        rect(272.0, 298.0, 263.0, 27.0),
    );
    content.addSubview(&label(mtm, "原文", rect(0.0, 263.0, 535.0, 22.0)));
    let (source, quote) = reading_text(mtm, rect(0.0, 152.0, 535.0, 108.0), "", true);
    content.addSubview(&source);
    content.addSubview(&label(mtm, "我的理解", rect(0.0, 122.0, 535.0, 22.0)));
    let (comment, interpretation) = reading_text(mtm, rect(0.0, 23.0, 535.0, 96.0), "", true);
    content.addSubview(&comment);
    let error = label(mtm, "", rect(0.0, 1.0, 535.0, 19.0));
    error.setTextColor(Some(&NSColor::systemRedColor()));
    content.addSubview(&error);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns("摘录原文"));
    alert.setInformativeText(&ns("同一本书的同一章节会自动集合。"));
    alert.setAccessoryView(Some(&content));
    alert.addButtonWithTitle(&ns("保存阅读笔记"));
    alert.addButtonWithTitle(&ns("取消"));
    alert.window().setInitialFirstResponder(Some(&book));
    loop {
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let value = Excerpt {
            book: book.stringValue().to_string(),
            author: author.stringValue().to_string(),
            chapter: chapter.stringValue().to_string(),
            locator: locator.stringValue().to_string(),
            quote: quote.string().to_string(),
            interpretation: interpretation.string().to_string(),
        };
        match value.validate() {
            Ok(()) => return Some(value),
            Err(cause) => error.setStringValue(&ns(&cause.to_string())),
        }
    }
}

fn label(mtm: MainThreadMarker, title: &str, frame: NSRect) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&ns(title), mtm);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    field.setTextColor(Some(&appearance::color(0x344d58, 0xc8dce0)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field
}

fn field(
    parent: &NSView,
    mtm: MainThreadMarker,
    title: &str,
    frame: NSRect,
) -> Retained<NSTextField> {
    parent.addSubview(&label(
        mtm,
        title,
        rect(
            frame.origin.x,
            frame.origin.y + 29.0,
            frame.size.width,
            20.0,
        ),
    ));
    let field = NSTextField::initWithFrame(mtm.alloc(), frame);
    field.setAccessibilityLabel(Some(&ns(title)));
    parent.addSubview(&field);
    field
}
