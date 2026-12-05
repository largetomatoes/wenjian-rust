use crate::app::{Controller, button, ns, reading_text, rect};
use crate::{
    appearance,
    workspace_overlay::{Overlay, Size},
};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSMutableAttributedString, NSRange, NSRect};

pub use crate::first_run_data::*;

pub struct FirstRun {
    letter: Retained<Overlay>,
    setup: Retained<Overlay>,
}

impl FirstRun {
    pub fn new(owner: &Controller, host: &NSView) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let colors = appearance::color(0xfbfaF6, 0x252b25);
        let header = appearance::color(0xf4f4eb, 0x28322b);
        let ink = appearance::color(0x3a5648, 0xcbdcd2);
        let olive = appearance::color(0x7c8675, 0xb8c3b3);
        let rule = appearance::color(0xe7e6dc, 0x3a4238);
        let body = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 780.0, 678.0));
        let letter = Overlay::new(
            m,
            host,
            &body,
            Size::Inset {
                max_width: 780.0,
                max_height: 850.0,
                margin_x: 28.0,
                margin_y: 32.0,
            },
        );
        let background = appearance::surface(m, body.bounds(), &colors);
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        body.addSubview(&background);
        let top = appearance::surface(m, rect(0.0, 543.0, 780.0, 135.0), &header);
        top.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        body.addSubview(&top);
        for (word, y, size, color) in [
            ("问间 · 圆周率版", 92.0, 11.0, &*olive),
            ("一封给使用者的信", 47.0, 29.0, &*ink),
            ("西林（sirens）", 18.0, 13.0, &*olive),
        ] {
            let text = label(
                m,
                word,
                rect(48.0, y, 630.0, if size > 20.0 { 42.0 } else { 23.0 }),
                size,
                color,
            );
            if size > 20.0 {
                text.setFont(NSFont::fontWithName_size(&ns("Songti SC"), size).as_deref());
            }
            top.addSubview(&text);
        }
        let top_rule = appearance::surface(m, rect(0.0, 0.0, 780.0, 1.0), &rule);
        top_rule.setAutoresizingMask(A::ViewWidthSizable);
        top.addSubview(&top_rule);
        let (scroll, text) = reading_text(m, rect(39.0, 69.0, 705.0, 466.0), "", false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setBackgroundColor(&colors);
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        text.setBackgroundColor(&colors);
        text.setAccessibilityLabel(Some(&ns("给使用者的信正文")));
        text.setTextContainerInset(objc2_foundation::NSSize::new(8.0, 13.0));
        fill_letter(&text, &ink);
        body.addSubview(&scroll);
        let bottom = appearance::surface(m, rect(0.0, 0.0, 780.0, 66.0), &header);
        bottom.setAutoresizingMask(A::ViewWidthSizable);
        bottom.addSubview(&label(
            m,
            "以后可在「设置 → 给使用者的信」重新阅读。",
            rect(31.0, 19.0, 430.0, 21.0),
            12.0,
            &olive,
        ));
        let enter_face = appearance::bordered_surface(
            m,
            rect(648.0, 14.0, 100.0, 37.0),
            &appearance::color(0x415f4e, 0x425e50),
            &appearance::color(0x415f4e, 0x425e50),
            8.0,
        );
        enter_face.setAutoresizingMask(A::ViewMinXMargin);
        let enter = button(
            owner,
            "进入问间",
            sel!(acknowledgeAuthorLetter:),
            rect(0.0, 2.0, 100.0, 33.0),
        );
        appearance::toolbar_button(&enter);
        enter.setContentTintColor(Some(&NSColor::whiteColor()));
        enter_face.addSubview(&enter);
        bottom.addSubview(&enter_face);
        let bottom_rule = appearance::surface(m, rect(0.0, 65.0, 780.0, 1.0), &rule);
        bottom_rule.setAutoresizingMask(A::ViewWidthSizable);
        bottom.addSubview(&bottom_rule);
        body.addSubview(&bottom);

        let setup_body = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 480.0, 224.0));
        let setup = Overlay::new(
            m,
            host,
            &setup_body,
            Size::Inset {
                max_width: 480.0,
                max_height: 224.0,
                margin_x: 28.0,
                margin_y: 32.0,
            },
        );
        setup_body.addSubview(&label(
            m,
            "欢迎使用问间",
            rect(24.0, 145.0, 425.0, 42.0),
            24.0,
            &ink,
        ));
        setup_body.addSubview(&label(
            m,
            "围绕你想处理的问题开始记录。",
            rect(25.0, 104.0, 425.0, 29.0),
            14.0,
            &olive,
        ));
        let start = button(
            owner,
            "先开始使用",
            sel!(startFirstQuestion:),
            rect(338.0, 32.0, 111.0, 34.0),
        );
        appearance::toolbar_toggle(&start);
        setup_body.addSubview(&start);
        Self { letter, setup }
    }

    pub fn show_letter(&self) {
        self.setup.setHidden(true);
        self.letter.setHidden(false);
    }

    pub fn finish_letter(&self, needs_setup: bool) {
        self.letter.setHidden(true);
        self.setup.setHidden(!needs_setup);
    }

    pub fn close_setup(&self) {
        self.setup.setHidden(true);
    }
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
    text
}

fn fill_letter(view: &NSTextView, ink: &NSColor) {
    let storage = unsafe { view.textStorage() }.expect("信正文使用可滚动的文本容器");
    let letter = include_str!("author_letter_text.txt");
    let styled = NSMutableAttributedString::new();
    for (index, paragraph) in letter.trim().split("\n\n").enumerate() {
        let quote = paragraph.starts_with("“我宁愿要");
        let signature = paragraph == "西林（sirens）" || paragraph == "2026年10月16日";
        let frame = NSMutableParagraphStyle::new();
        frame.setLineSpacing(11.0);
        frame.setParagraphSpacing(if signature { 4.0 } else { 19.0 });
        frame.setAlignment(if signature {
            NSTextAlignment::Right
        } else {
            NSTextAlignment::Justified
        });
        if index != 0 && !signature && !quote {
            frame.setFirstLineHeadIndent(32.0);
        }
        if quote {
            frame.setHeadIndent(25.0);
            frame.setFirstLineHeadIndent(25.0);
            frame.setTailIndent(-25.0);
        }
        let line = NSMutableAttributedString::initWithString(
            NSMutableAttributedString::alloc(),
            &ns(&format!("{paragraph}\n")),
        );
        let range = NSRange::new(0, line.length());
        let size = if quote { 17.0 } else { 16.0 };
        let font = NSFont::fontWithName_size(&ns("Songti SC"), size)
            .unwrap_or_else(|| NSFont::systemFontOfSize(size));
        unsafe {
            line.addAttribute_value_range(NSParagraphStyleAttributeName, &frame, range);
            line.addAttribute_value_range(NSFontAttributeName, &font, range);
            line.addAttribute_value_range(NSForegroundColorAttributeName, ink, range);
            if quote {
                line.addAttribute_value_range(
                    NSBackgroundColorAttributeName,
                    &appearance::color(0xf0f1e7, 0x323a2e),
                    range,
                );
            }
        }
        styled.appendAttributedString(&line);
    }
    storage.setAttributedString(&styled);
    view.setSelectedRange(NSRange::new(0, 0));
    view.scrollRangeToVisible(NSRange::new(0, 0));
}
