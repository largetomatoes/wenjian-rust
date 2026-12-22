use super::*;
use crate::reader_header;
use epub_view::Preferences;

pub(super) fn panel(owner: &Controller, style: Preferences) -> Retained<NSView> {
    let m = owner.mtm();
    let root = NSView::initWithFrame(m.alloc(), rect(0., 0., 254., 282.));
    let title = NSTextField::labelWithString(&ns("本书排版"), m);
    title.setFrame(rect(16., 246., 120., 20.));
    title.setTextColor(Some(&reader_header::ink()));
    title.setFont(Some(&NSFont::boldSystemFontOfSize(14.)));
    root.addSubview(&title);
    let reset = button(
        owner,
        "恢复默认",
        sel!(resetEpubStyle:),
        rect(159., 243., 80., 26.),
    );
    appearance::reader_action(&reset);
    reset.setContentTintColor(Some(&appearance::color(0x597052, 0xb8d4ac)));
    root.addSubview(&reset);
    let groups: [(&str, &[&str]); 6] = [
        ("字体", &["宋体", "苹方", "楷体"]),
        ("字号", &["18", "14", "16", "20", "22", "25"]),
        ("行距", &["标准", "紧凑", "宽松"]),
        ("页边距", &["标准", "窄", "宽"]),
        ("纸张", &["跟随系统", "米白", "纯白", "浅灰", "夜间"]),
        ("翻页", &["自动", "单页", "双页"]),
    ];
    for (i, (name, values)) in groups.iter().enumerate() {
        let y = 204. - 37. * i as f64;
        let label = NSTextField::labelWithString(&ns(name), m);
        label.setTextColor(Some(&reader_header::muted()));
        label.setFrame(rect(17., y + 4., 65., 20.));
        root.addSubview(&label);
        let menu = popup(owner, sel!(setEpubStyle:), rect(87., y, 152., 27.));
        menu.setTag(i as isize);
        menu.setAccessibilityLabel(Some(&ns(name)));
        // Preference indexes predate the sorted font menu. Map by stable tags.
        let mut choices: Vec<_> = values.iter().enumerate().collect();
        if i == 1 {
            choices.sort_by_key(|(_, name)| name.parse::<u32>().unwrap_or_default());
        }
        for (tag, value) in choices {
            menu.addItemWithTitle(&ns(value));
            if let Some(item) = menu.lastItem() {
                item.setTag(tag as isize);
            }
        }
        menu.selectItemWithTag(style.0[i] as isize);
        root.addSubview(&menu);
    }
    root
}
impl State {
    pub(super) fn apply_type(&mut self, owner: &Controller, style: Preferences) -> Result<()> {
        let Some(epub) = &mut self.epub else {
            return Ok(());
        };
        let Some(book) = &self.current else {
            return Ok(());
        };
        let style = style.normalized();
        let old = self.epub_view.style.get().normalized();
        if style.0 == old.0 {
            return Ok(());
        }
        let key = format!("type-{}", book.id);
        // Margins and page count affect geometry only. Keep the attributed
        // string, temporary highlights, inline attachments and native selection.
        if style.0[..3] == old.0[..3] && style.0[4] == old.0[4] {
            crate::local_ui::save(&self.root, &key, &style)?;
            self.hide_selection_actions();
            self.epub_view.change_geometry(style);
        } else {
            let anchor = self.epub_view.scroll_offset();
            let selected = self.epub_view.selected(epub.chapter).ok().filter(|quote| {
                self.epub_view.visible_text_bounds()
                    .is_some_and(|(first,last)| (first..=last).contains(&quote.start))
            });
            let chapter = epub.book.chapter(epub.chapter)?;
            let marks = self.store.page_highlights(&book.id, epub.chapter)?;
            crate::local_ui::save(&self.root, &key, &style)?;
            self.hide_selection_actions();
            self.epub_view.style.set(style);
            self.apply_reader_theme();
            self.epub_view.display(&chapter, &marks, anchor);
            if let Some(quote) = selected {
                self.epub_view.reveal(&quote)?;
            }
        }
        self.update_epub_page_field();
        self.refresh_process_margins(owner)?;
        self.refresh_following_process_notes(owner)
    }
}
impl Controller {
    pub(super) fn present_footnote(&self, sender: &NSView, at: NSRect, body: &str) {
        self.close_navigation();
        let m = self.mtm();
        let lines = body
            .lines()
            .map(|l| l.chars().count().max(1).div_ceil(21))
            .sum::<usize>();
        let h = (lines as f64 * 24. + 22.).clamp(62., 260.);
        let view = NSView::initWithFrame(m.alloc(), rect(0., 0., 340., h + 22.));
        let (scroll, text) = reading_text(m, rect(12., 11., 316., h), body, false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setDrawsBackground(false);
        text.setDrawsBackground(false);
        text.setTextColor(Some(&reader_header::ink()));
        text.setFont(Some(&NSFont::systemFontOfSize(14.)));
        text.setAccessibilityLabel(Some(&ns("原书注释")));
        view.addSubview(&scroll);
        let vc = NSViewController::new(m);
        vc.setView(&view);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&vc));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(view.bounds().size);
        popover.showRelativeToRect_ofView_preferredEdge(at, sender, NSRectEdge::MinY);
        self.ivars().navigation.replace(Some(popover));
    }
}
