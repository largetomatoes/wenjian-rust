use crate::app::{Controller, button, ns, popup, reading_text, rect};
use crate::appearance;
use crate::cards::{Content, Filter, Kind, PAGE_SIZE, Summary};
use crate::reading_shelf_rail::{ShelfList, list_scroll, show_shelf_document};
use crate::store::{Result, Store};
use objc2::{MainThreadOnly, rc::Retained, runtime::Sel, sel};
use objc2_app_kit::*;
use objc2_foundation::NSSize;

pub struct Drawer {
    pub view: Retained<NSView>,
    kind: Retained<NSPopUpButton>,
    filter: Retained<NSPopUpButton>,
    destination: Retained<NSPopUpButton>,
    source: Retained<NSTextField>,
    count: Retained<NSTextField>,
    capture_box: Retained<NSBox>,
    capture_content: Retained<NSView>,
    disclosure: Retained<NSButton>,
    search: Retained<NSSearchField>,
    input: Retained<NSTextView>,
    list: Retained<NSScrollView>,
    more: Retained<NSButton>,
    rows: Vec<Summary>,
    status: Retained<NSTextField>,
}

impl Drawer {
    pub const WIDTH: f64 = 390.0;

    pub fn new(owner: &Controller, x: f64) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let view = NSView::initWithFrame(m.alloc(), rect(x, 40.0, Self::WIDTH, 632.0));
        view.setAutoresizingMask(A::ViewMinXMargin | A::ViewHeightSizable);
        let face = appearance::color(0xf8f7f2, 0x242923);
        let line = appearance::color(0xdbdfd3, 0x3a4238);
        let ink = appearance::color(0x33454d, 0xc8dce0);
        let paper = appearance::color(0xfffefa, 0x2a302c);
        let background = appearance::surface(m, view.bounds(), &face);
        background.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&background);
        let divider = appearance::surface(m, rect(0.0, 0.0, 1.0, 632.0), &line);
        divider.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&divider);
        let rule = appearance::surface(m, rect(0.0, 571.0, 390.0, 1.0), &line);
        rule.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&rule);
        let heading = label(m, "卡片集", rect(44.0, 588.0, 90.0, 28.0), 17.0, &ink);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(17.0)));
        heading.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&heading);
        if let Some(image) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("archivebox"), None)
        {
            let icon = NSImageView::imageViewWithImage(&image, m);
            icon.setFrame(rect(16.0, 592.0, 19.0, 21.0));
            icon.setContentTintColor(Some(&ink));
            icon.setAutoresizingMask(A::ViewMinYMargin);
            view.addSubview(&icon);
        }
        let count = label(
            m, "0", rect(105.0, 591.0, 69.0, 20.0), 12.0, &crate::reader_header::muted(),
        );
        count.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&count);
        for (action, symbol, name, x) in [
            (
                sel!(openCards:),
                "arrow.up.left.and.arrow.down.right",
                "展开卡片架",
                296.0,
            ),
            (sel!(toggleCardDrawer:), "xmark", "收起卡片集", 340.0),
        ] {
            let control = button(owner, "", action, rect(x, 586.0, 33.0, 32.0));
            appearance::toolbar_button(&control);
            appearance::add_icon(&control, symbol);
            control.setAccessibilityLabel(Some(&ns(name)));
            control.setToolTip(Some(&ns(name)));
            control.setAutoresizingMask(A::ViewMinYMargin);
            view.addSubview(&control);
        }
        let search = NSSearchField::initWithFrame(m.alloc(), rect(13.0, 522.0, 364.0, 36.0));
        search.setPlaceholderString(Some(&ns("找回一个念头…")));
        search.setAccessibilityLabel(Some(&ns("查找卡片")));
        search.setSendsWholeSearchString(false);
        search.setSendsSearchStringImmediately(true);
        search.setAutoresizingMask(A::ViewMinYMargin);
        unsafe {
            search.setTarget(Some(owner));
            search.setAction(Some(sel!(filterCardDrawer:)));
        }
        view.addSubview(&search);
        let filter = choice(
            owner,
            &view,
            rect(13.0, 479.0, 106.0, 35.0),
            "筛选卡片类型",
            &["全部类型", "想法", "问题"],
        );
        let destination = choice(
            owner,
            &view,
            rect(126.0, 479.0, 106.0, 35.0),
            "筛选卡片去向",
            &["全部去向", "未入图", "已入图"],
        );
        let capture_box =
            appearance::bordered_surface(m, rect(13.0, 181.0, 364.0, 284.0), &paper, &line, 9.0);
        capture_box.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&capture_box);
        let capture_header = appearance::bordered_surface(
            m,
            rect(1.0, 243.0, 362.0, 40.0),
            &appearance::action_fill(),
            &appearance::action_fill(),
            8.0,
        );
        capture_header.setAutoresizingMask(A::ViewMinYMargin);
        capture_box.addSubview(&capture_header);
        let disclosure = button(
            owner,
            "⌄  记下一张卡片",
            sel!(toggleCardCapture:),
            rect(12.0, 2.0, 336.0, 35.0),
        );
        appearance::toolbar_button(&disclosure);
        disclosure.setContentTintColor(Some(&appearance::action_ink()));
        disclosure.setAlignment(NSTextAlignment::Left);
        capture_header.addSubview(&disclosure);
        let capture_content = NSView::initWithFrame(m.alloc(), rect(0.0, 1.0, 364.0, 242.0));
        capture_box.addSubview(&capture_content);
        let kind = popup(owner, sel!(cardDrawerKind:), rect(13.0, 208.0, 323.0, 30.0));
        for title in ["想法", "问题"] {
            kind.addItemWithTitle(&ns(title));
        }
        kind.setAccessibilityLabel(Some(&ns("新卡片类型")));
        capture_content.addSubview(&kind);
        let writing_frame =
            appearance::bordered_surface(m, rect(13.0, 95.0, 323.0, 106.0), &paper, &line, 6.0);
        capture_content.addSubview(&writing_frame);
        let (writing, input) = reading_text(m, rect(4.0, 3.0, 315.0, 100.0), "", true);
        writing.setBorderType(NSBorderType::NoBorder);
        writing.setBackgroundColor(&paper);
        input.setBackgroundColor(&paper);
        input.setTextContainerInset(NSSize::new(7.0, 7.0));
        input.setAccessibilityLabel(Some(&ns("记下一个想法")));
        writing_frame.addSubview(&writing);
        let source = NSTextField::initWithFrame(m.alloc(), rect(13.0, 57.0, 323.0, 26.0));
        source.setPlaceholderString(Some(&ns("来源（可选）")));
        source.setBordered(false);
        source.setDrawsBackground(false);
        capture_content.addSubview(&source);
        let save_box = appearance::bordered_surface(
            m,
            rect(240.0, 12.0, 96.0, 32.0),
            &appearance::color(0xe5eae3, 0x303c34),
            &line,
            8.0,
        );
        capture_content.addSubview(&save_box);
        let save = button(
            owner,
            "添加卡片",
            sel!(captureDrawerCard:),
            rect(2.0, 1.0, 92.0, 29.0),
        );
        appearance::toolbar_button(&save);
        appearance::add_icon(&save, "plus");
        save.setKeyEquivalent(&ns("\r"));
        save.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        save_box.addSubview(&save);
        let status = label(m, "", rect(13.0, 17.0, 223.0, 19.0), 11.0, &ink);
        capture_content.addSubview(&status);
        let list = list_scroll(m, rect(13.0, 40.0, 364.0, 129.0));
        list.setAutoresizingMask(A::ViewHeightSizable);
        list.setAccessibilityLabel(Some(&ns("卡片")));
        view.addSubview(&list);
        let more = button(
            owner,
            "更多卡片",
            sel!(moreDrawerCards:),
            rect(15.0, 6.0, 102.0, 28.0),
        );
        appearance::toolbar_button(&more);
        more.setHidden(true);
        view.addSubview(&more);
        view.setHidden(true);
        let drawer = Self {
            view,
            kind,
            filter,
            destination,
            source,
            count,
            capture_box,
            capture_content,
            disclosure,
            search,
            input,
            list,
            more,
            rows: Vec::new(),
            status,
        };
        drawer.toggle_capture();
        drawer
    }

    pub fn toggle_capture(&self) {
        let collapse = !self.capture_content.isHidden();
        let delta = if collapse { 243.0 } else { -243.0 };
        self.capture_content.setHidden(collapse);
        let mut frame = self.capture_box.frame();
        frame.origin.y += delta;
        frame.size.height -= delta;
        self.capture_box.setFrame(frame);
        let mut list = self.list.frame();
        list.size.height += delta;
        self.list.setFrame(list);
        self.disclosure.setTitle(&ns(if collapse {
            "›  记下一张卡片"
        } else {
            "⌄  记下一张卡片"
        }));
    }

    pub fn change_kind(&self) {
        let label = if self.kind.indexOfSelectedItem() == 1 {
            "记下一个问题"
        } else {
            "记下一个想法"
        };
        self.input.setAccessibilityLabel(Some(&ns(label)));
    }

    pub fn capture(&self, store: &Store) -> Result<()> {
        if NSTextInputClient::hasMarkedText(&*self.input) {
            return Err("请先完成正在输入的文字。".into());
        }
        let kind = if self.kind.indexOfSelectedItem() == 1 {
            Kind::Question
        } else {
            Kind::Idea
        };
        let thought = self.input.string().to_string();
        store.create_card(&Content {
            kind,
            thought,
            source: self.source.stringValue().to_string(),
            ..Content::default()
        })?;
        self.input.setString(&ns(""));
        self.source.setStringValue(&ns(""));
        self.status.setStringValue(&ns("卡片已记下"));
        Ok(())
    }

    pub fn message(&self, message: &str) {
        self.status.setStringValue(&ns(message));
    }

    pub fn reload(&mut self, owner: &Controller, store: &Store, more: bool) -> Result<()> {
        let kind = match self.filter.indexOfSelectedItem() {
            1 => Some(Kind::Idea),
            2 => Some(Kind::Question),
            _ => None,
        };
        self.count
            .setStringValue(&ns(&store.card_count()?.to_string()));
        let before = if more {
            self.rows.last().map(|last| (last.updated_at, last.id))
        } else {
            None
        };
        let mut cards = store.card_list(
            &Filter {
                kind,
                text: self.search.stringValue().to_string(),
                linked: match self.destination.indexOfSelectedItem() {
                    1 => Some(false),
                    2 => Some(true),
                    _ => None,
                },
                ..Filter::default()
            },
            before,
        )?;
        let has_more = cards.len() > PAGE_SIZE;
        cards.truncate(PAGE_SIZE);
        if more {
            self.rows.extend(cards);
        } else {
            self.rows = cards;
        }
        let bounds = self.list.contentView().bounds();
        let width = bounds.size.width;
        let height = self.rows.len() as f64 * CARD_SPACING + 2.0;
        let document = ShelfList::new(owner.mtm(), NSSize::new(width, height));
        if self.rows.is_empty() {
            let empty = label(
                owner.mtm(),
                "没有符合条件的卡片",
                rect(9.0, 8.0, width - 18.0, 22.0),
                13.0,
                &crate::reader_header::muted(),
            );
            document.addSubview(&empty);
        }
        for (index, card) in self.rows.iter().enumerate() {
            let box_view = list_card(owner, index, width, card, sel!(openDrawerCard:), false);
            document.addSubview(&box_view);
        }
        let offset = if more { bounds.origin.y } else { 0.0 };
        show_shelf_document(&self.list, &document, height.max(38.0), offset);
        self.more.setHidden(!has_more);
        Ok(())
    }

    pub fn rehearsal_ids(&self) -> Vec<i64> {
        self.rows.iter().map(|card| card.id).collect()
    }

    pub fn rehearsal_text(&self, thought: &str) {
        self.input.setString(&ns(thought));
    }
}

const CARD_HEIGHT: f64 = 92.0;
pub(crate) const CARD_SPACING: f64 = CARD_HEIGHT + 8.0;

pub(crate) fn list_card(
    owner: &Controller,
    index: usize,
    width: f64,
    card: &Summary,
    action: Sel,
    selected: bool,
) -> Retained<NSBox> {
    use NSAutoresizingMaskOptions as A;
    let m = owner.mtm();
    let width = width - 10.0;
    let fill = if selected {
        appearance::color(0xe9efe7, 0x334236)
    } else {
        crate::reader_header::header_paper()
    };
    let row = appearance::bordered_surface(
        m,
        rect(2.0, index as f64 * CARD_SPACING + 2.0, width, CARD_HEIGHT),
        &fill,
        &crate::reader_header::rule(),
        7.0,
    );
    row.setAutoresizingMask(A::ViewWidthSizable);
    let muted = crate::reader_header::muted();
    let meta = format!(
        "{}  ·  {}",
        card.kind.label(),
        if card.draft {
            "草稿"
        } else if card.linked {
            "已入图"
        } else {
            "未入图"
        }
    );
    let kind = label(m, &meta, rect(11.0, 66.0, 86.0, 16.0), 11.0, &muted);
    kind.setFont(Some(&NSFont::boldSystemFontOfSize(11.0)));
    if matches!(card.kind, Kind::Question) {
        kind.setTextColor(Some(&appearance::color(0x465e86, 0xb7ceef)));
    } else {
        kind.setTextColor(Some(&appearance::action_ink()));
    }
    row.addSubview(&kind);
    let time = label(
        m,
        &crate::question_view::timestamp(card.updated_at),
        rect(99.0, 66.0, width - 110.0, 16.0),
        11.0,
        &muted,
    );
    time.setAutoresizingMask(A::ViewWidthSizable);
    time.setAlignment(NSTextAlignment::Right);
    time.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    row.addSubview(&time);
    let preview = NSTextField::wrappingLabelWithString(&ns(&card.preview), m);
    preview.setFont(Some(&NSFont::systemFontOfSize(14.0)));
    preview.setTextColor(Some(&crate::reader_header::ink()));
    preview.setMaximumNumberOfLines(3);
    preview.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    if let Some(cell) = preview.cell() {
        cell.setTruncatesLastVisibleLine(true);
    }
    preview.setFrame(rect(11.0, 6.0, width - 43.0, 55.0));
    preview.setAutoresizingMask(A::ViewWidthSizable);
    row.addSubview(&preview);
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &ns("chevron.right"), None,
    ) {
        let arrow = NSImageView::imageViewWithImage(&image, m);
        arrow.setFrame(rect(width - 26.0, 24.0, 14.0, 20.0));
        arrow.setContentTintColor(Some(&muted));
        arrow.setAutoresizingMask(A::ViewMinXMargin);
        row.addSubview(&arrow);
    }
    let open = button(owner, "", action, row.bounds());
    appearance::toolbar_button(&open);
    open.setAutoresizingMask(A::ViewWidthSizable);
    open.setTag(card.id as isize);
    open.setToolTip(Some(&ns("查看全文")));
    open.setAccessibilityLabel(Some(&ns(&format!("查看全文 · {meta} · {}", card.preview))));
    row.addSubview(&open);
    row
}

fn label(
    mtm: objc2::MainThreadMarker,
    value: &str,
    frame: objc2_foundation::NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let text = NSTextField::labelWithString(&ns(value), mtm);
    text.setFrame(frame);
    text.setFont(Some(&NSFont::systemFontOfSize(size)));
    text.setTextColor(Some(color));
    text
}

fn choice(
    owner: &Controller,
    container: &NSView,
    frame: objc2_foundation::NSRect,
    accessible: &str,
    titles: &[&str],
) -> Retained<NSPopUpButton> {
    let control = popup(owner, sel!(filterCardDrawer:), frame);
    for title in titles {
        control.addItemWithTitle(&ns(title));
    }
    appearance::quiet_menu(&control);
    control.setContentTintColor(Some(&appearance::action_ink()));
    control.setAccessibilityLabel(Some(&ns(accessible)));
    control.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
    container.addSubview(&control);
    control
}
