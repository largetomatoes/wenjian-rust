use crate::epub::{Chapter, Style};
use crate::store::{Anchor, Mark, Result};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::CGImage;
use objc2_foundation::*;
use objc2_quartz_core::{
    CAMediaTiming, CATransition, kCATransitionFromLeft, kCATransitionFromRight, kCATransitionPush,
};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

const TOP_MARGIN: f64 = 38.0;
const FOOT_MARGIN: f64 = 40.0;
const SPREAD_WIDTH: f64 = 965.0;

#[derive(Clone, Copy)]
struct Page {
    offset: usize,
    top: f64,
    bottom: f64,
}

define_class!(
    #[unsafe(super(NSClipView, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<f64>]
    struct PageClip;

    impl PageClip {
        #[unsafe(method(constrainBoundsRect:))]
        fn constrain_page(&self, bounds: NSRect) -> NSRect {
            let mut bounds: NSRect = unsafe { msg_send![super(self), constrainBoundsRect: bounds] };
            bounds.origin.y = self.ivars().get();
            bounds
        }
    }
);

#[derive(Default)]
struct WheelTurn {
    x: f64,
    y: f64,
    turned: bool,
    last: Option<f64>,
}

impl WheelTurn {
    fn step(&mut self, event: &NSEvent) -> Option<isize> {
        if !event.momentumPhase().is_empty() {
            return None;
        }
        let phase = event.phase();
        let time = event.timestamp();
        if phase.contains(NSEventPhase::Began)
            || (phase.is_empty() && self.last.is_none_or(|last| time - last > 0.18))
        {
            *self = Self::default();
        }
        self.last = Some(time);
        if self.turned || phase.intersects(NSEventPhase::Ended | NSEventPhase::Cancelled) {
            return None;
        }
        self.x += event.scrollingDeltaX();
        self.y += event.scrollingDeltaY();
        let precise = event.hasPreciseScrollingDeltas();
        let travel = if self.x.abs() >= self.y.abs() {
            self.x
        } else if precise {
            return None;
        } else {
            self.y
        };
        let threshold = if precise { 28.0 } else { 0.5 };
        if travel.abs() < threshold {
            return None;
        }
        self.turned = true;
        Some(if travel < 0.0 { 1 } else { -1 })
    }
}

pub(crate) struct Leaf {
    pub scroll: Retained<NSScrollView>,
    pub text: Retained<NSTextView>,
    clip: Retained<PageClip>,
    layout: Retained<NSLayoutManager>,
    container: Retained<NSTextContainer>,
}

impl Leaf {
    fn new(mtm: objc2::MainThreadMarker, storage: &NSTextStorage) -> Self {
        let scroll = NSScrollView::initWithFrame(mtm.alloc(), NSRect::ZERO);
        let clip: Retained<PageClip> = unsafe {
            msg_send![super(mtm.alloc::<PageClip>().set_ivars(Cell::new(0.0))), initWithFrame: NSRect::ZERO]
        };
        scroll.setContentView(&clip);
        scroll.setHasVerticalScroller(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setHasHorizontalScroller(false);
        scroll.setVerticalScrollElasticity(NSScrollElasticity::None);
        scroll.setDrawsBackground(false);
        clip.setDrawsBackground(false);

        let layout = NSLayoutManager::new();
        let container =
            NSTextContainer::initWithSize(NSTextContainer::alloc(), NSSize::new(400.0, 1.0e7));
        container.setWidthTracksTextView(false);
        storage.addLayoutManager(&layout);
        layout.addTextContainer(&container);
        layout.setAllowsNonContiguousLayout(true);
        let text =
            NSTextView::initWithFrame_textContainer(mtm.alloc(), NSRect::ZERO, Some(&container));
        text.setMinSize(NSSize::new(0.0, 0.0));
        text.setMaxSize(NSSize::new(1.0e6, 1.0e7));
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setEditable(false);
        text.setSelectable(true);
        text.setDrawsBackground(false);
        text.setTextContainerInset(NSSize::new(0.0, 28.0));
        scroll.setDocumentView(Some(&text));
        Self {
            scroll,
            text,
            clip,
            layout,
            container,
        }
    }

    fn set_width(&self, width: f64, height: f64) {
        let mut frame = self.scroll.frame();
        if frame.size.width != width {
            frame.size.width = width;
            self.scroll.setFrame(frame);
        }
        self.container.setContainerSize(NSSize::new(width, 1.0e7));
        self.text.setFrameSize(NSSize::new(
            width,
            self.text.frame().size.height.max(height),
        ));
    }

    fn present(&self, page: &Page, sheet: NSSize, x: f64, width: f64) {
        let height =
            (page.bottom - page.top).clamp(1.0, (sheet.height - TOP_MARGIN - FOOT_MARGIN).max(1.0));
        self.clip.ivars().set(page.top);
        self.scroll.setFrame(crate::app::rect(
            x,
            (sheet.height - TOP_MARGIN - height).max(0.0),
            width,
            height,
        ));
        self.clip.scrollToPoint(NSPoint::new(0.0, page.top));
        self.scroll.reflectScrolledClipView(&self.clip);
    }

    fn contains(&self, point: NSPoint) -> bool {
        if self.scroll.isHidden() {
            return false;
        }
        let local = self.scroll.convertPoint_fromView(point, None);
        contains(self.scroll.bounds(), local) && contains(self.scroll.visibleRect(), local)
    }
}

pub struct Reader {
    pub view: Retained<NSBox>,
    pub(crate) left: Leaf,
    pub(crate) right: Leaf,
    paper: Retained<NSBox>,
    spread_view: Retained<NSView>,
    spine: Retained<NSBox>,
    footer: Retained<NSTextField>,
    edges: [Retained<NSButton>; 2],
    wheel: RefCell<WheelTurn>,
    storage: Retained<NSTextStorage>,
    canonical: RefCell<Retained<NSString>>,
    offset: Cell<usize>,
    pages: RefCell<Vec<Page>>,
    layout_size: Cell<NSSize>,
    image_only: Cell<bool>,
    columns: Cell<usize>,
    selection_side: Cell<usize>,
    images: RefCell<Vec<(usize, Retained<NSTextAttachment>)>>,
}

impl Reader {
    pub fn new(owner: &crate::app::Controller, frame: NSRect, secondary: bool) -> Self {
        let mtm = owner.mtm();
        let view =
            crate::appearance::surface(mtm, frame, &crate::appearance::color(0xe9ede7, 0x303832));
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.setPostsFrameChangedNotifications(true);
        let paper =
            crate::appearance::surface(mtm, NSRect::ZERO, &crate::reader_header::header_paper());
        view.addSubview(&paper);
        let spread_view = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
        spread_view.setWantsLayer(true);
        if let Some(layer) = spread_view.layer() {
            layer.setMasksToBounds(true);
        }
        let spine = crate::appearance::surface(mtm, NSRect::ZERO, &crate::reader_header::rule());
        paper.addSubview(&spine);
        paper.addSubview(&spread_view);
        let footer = NSTextField::labelWithString(&crate::app::ns(""), mtm);
        footer.setAlignment(NSTextAlignment::Center);
        footer.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            11.0,
            unsafe { NSFontWeightRegular },
        )));
        footer.setTextColor(Some(&crate::reader_header::muted()));
        footer.setAccessibilityLabel(Some(&crate::app::ns("阅读进度")));
        footer.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        paper.addSubview(&footer);
        let edges = [
            (-1, "chevron.left", "上一页"),
            (1, "chevron.right", "下一页"),
        ]
        .map(|(step, icon, label)| {
            let edge = crate::app::button(owner, "", sel!(turnEpubLeaf:), NSRect::ZERO);
            crate::appearance::toolbar_button(&edge);
            crate::appearance::add_icon(&edge, icon);
            edge.setAccessibilityLabel(Some(&crate::app::ns(label)));
            edge.setToolTip(Some(&crate::app::ns(label)));
            edge.setContentTintColor(Some(&crate::reader_header::ink()));
            edge.setTag(step * if secondary { 2 } else { 1 });
            view.addSubview(&edge);
            edge
        });

        let storage = NSTextStorage::new();
        let left = Leaf::new(mtm, &storage);
        let right = Leaf::new(mtm, &storage);
        spread_view.addSubview(&left.scroll);
        spread_view.addSubview(&right.scroll);
        right.scroll.setHidden(true);
        view.setHidden(true);
        Self {
            view,
            left,
            right,
            paper,
            spread_view,
            spine,
            footer,
            edges,
            wheel: RefCell::new(WheelTurn::default()),
            storage,
            canonical: RefCell::new(NSString::from_str("")),
            offset: Cell::new(0),
            pages: RefCell::new(Vec::new()),
            layout_size: Cell::new(NSSize::ZERO),
            image_only: Cell::new(false),
            columns: Cell::new(1),
            selection_side: Cell::new(0),
            images: RefCell::new(Vec::new()),
        }
    }

    pub fn display(&self, chapter: &Chapter, highlights: &[Mark], location: usize) {
        let source = NSString::from_str(&chapter.text);
        let image_only = chapter.illustrations.len() == 1
            && chapter.text.trim().lines().all(|line| {
                let line = line.trim();
                line.is_empty()
                    || line == "〔图片〕"
                    || (line.starts_with("〔图片：") && line.ends_with('〕'))
            });
        self.image_only.set(image_only);
        let value =
            NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &source);
        let serif = NSString::from_str("Songti SC");
        let regular = NSFont::fontWithName_size(&serif, 18.0)
            .unwrap_or_else(|| NSFont::systemFontOfSize(18.0));
        let large = NSFont::fontWithName_size(&serif, 25.0)
            .unwrap_or_else(|| NSFont::systemFontOfSize(25.0));
        let fonts = NSFontManager::sharedFontManager(self.left.text.mtm());
        let heading = fonts.convertFont_toHaveTrait(&large, NSFontTraitMask::BoldFontMask);
        let bold = fonts.convertFont_toHaveTrait(&regular, NSFontTraitMask::BoldFontMask);
        let italic = fonts.convertFont_toHaveTrait(&regular, NSFontTraitMask::ItalicFontMask);
        let code = NSFont::monospacedSystemFontOfSize_weight(15.0, unsafe { NSFontWeightRegular });
        let paragraph = NSMutableParagraphStyle::new();
        paragraph.setLineSpacing(5.0);
        if image_only {
            paragraph.setAlignment(NSTextAlignment::Center);
        }
        let all = NSRange::new(0, value.length());
        if all.length > 0 {
            unsafe {
                value.addAttribute_value_range(NSFontAttributeName, &regular, all);
                value.addAttribute_value_range(NSParagraphStyleAttributeName, &paragraph, all);
                value.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &crate::appearance::color(0x28332c, 0xe5e5d9),
                    all,
                );
            }
        }
        for run in &chapter.runs {
            let font = match run.style {
                Style::Text => continue,
                Style::Heading => &heading,
                Style::Bold => &bold,
                Style::Italic => &italic,
                Style::Code => &code,
            };
            unsafe {
                value.addAttribute_value_range(
                    NSFontAttributeName,
                    font,
                    NSRange::new(run.start, run.len),
                );
            }
        }
        let width = (self.view.bounds().size.width - 90.0).clamp(100.0, 570.0);
        let mut images = Vec::new();
        for illustration in &chapter.illustrations {
            let Some(image) = thumbnail(&illustration.bytes, width) else {
                continue;
            };
            image.setAccessibilityDescription(Some(&NSString::from_str(&illustration.label)));
            let attachment = NSTextAttachment::new();
            attachment.setImage(Some(&image));
            attachment.setBounds(NSRect::new(NSPoint::ZERO, image.size()));
            // Preserve the chapter's UTF-16 offsets for existing marks and citations.
            let display = format!("\u{fffc}{}", "\u{200b}".repeat(illustration.len - 1));
            value.replaceCharactersInRange_withString(
                NSRange::new(illustration.start, illustration.len),
                &NSString::from_str(&display),
            );
            unsafe {
                value.addAttribute_value_range(
                    NSAttachmentAttributeName,
                    &attachment,
                    NSRange::new(illustration.start, 1),
                );
            }
            images.push((illustration.start, attachment));
        }
        let invisible = NSString::from_str("\u{200b}");
        let note_color = crate::reader_header::muted();
        for note in &chapter.footnotes {
            let range = NSRange::new(note.start, note.len);
            let marker = format!("⁕{}", "\u{200b}".repeat(note.len - 1));
            value.replaceCharactersInRange_withString(range, &NSString::from_str(&marker));
            // Remove block-image spacing only in the rendered text and keep source offsets.
            if note.leading_break {
                value.replaceCharactersInRange_withString(
                    NSRange::new(note.start - 1, 1),
                    &invisible,
                );
            }
            let end = note.start + note.len;
            if end < source.length() && source.characterAtIndex(end) == 10 {
                value.replaceCharactersInRange_withString(NSRange::new(end, 1), &invisible);
            }
            unsafe {
                value.addAttribute_value_range(NSForegroundColorAttributeName, &note_color, range);
                if !note.text.is_empty() {
                    value.addAttribute_value_range(
                        NSToolTipAttributeName,
                        &NSString::from_str(&note.text),
                        range,
                    );
                }
            }
        }
        self.images.replace(images);
        self.canonical.replace(source);
        self.storage.setAttributedString(&value);
        self.layout_size.set(NSSize::ZERO);
        self.set_selection(0, NSRange::new(0, 0));
        for item in highlights {
            self.highlight(&item.anchor, item.color);
        }
        self.scroll_to(location);
    }

    pub fn clear(&self) {
        self.offset.set(0);
        self.layout_size.set(NSSize::ZERO);
        self.pages.borrow_mut().clear();
        self.images.borrow_mut().clear();
        self.left.clip.ivars().set(0.0);
        self.right.clip.ivars().set(0.0);
        self.canonical.replace(NSString::from_str(""));
        self.left.text.setString(&NSString::from_str(""));
        self.view.setHidden(true);
    }

    pub fn selected(&self, chapter: usize) -> Result<Anchor> {
        self.selection(self.active_text(), chapter)
    }

    fn selection(&self, text: &NSTextView, chapter: usize) -> Result<Anchor> {
        let range = NSTextInputClient::selectedRange(text);
        let string = self.canonical.borrow();
        if range.length == 0
            || range
                .location
                .checked_add(range.length)
                .is_none_or(|end| end > string.length())
        {
            return Err("请先在 EPUB 里选中一段原文。".into());
        }
        let quote = string.substringWithRange(range).to_string();
        if quote.trim().is_empty() {
            return Err("请选择含有文字的原文。".into());
        }
        Ok(Anchor {
            page: chapter,
            start: range.location,
            len: range.length,
            quote,
            rects: Vec::new(),
        })
    }

    fn range(&self, anchor: &Anchor) -> Option<NSRange> {
        let string = self.canonical.borrow();
        if anchor.len == 0 || anchor.start.checked_add(anchor.len)? > string.length() {
            return None;
        }
        let range = NSRange::new(anchor.start, anchor.len);
        (string.substringWithRange(range).to_string() == anchor.quote).then_some(range)
    }

    pub fn highlight(&self, anchor: &Anchor, tint: usize) {
        if let Some(range) = self.range(anchor) {
            let color = crate::mark_colors::tint(tint, crate::mark_colors::READER_OPACITY);
            for leaf in [&self.left, &self.right] {
                unsafe {
                    leaf.layout.addTemporaryAttribute_value_forCharacterRange(
                        NSBackgroundColorAttributeName,
                        &color,
                        range,
                    );
                }
            }
        }
    }

    pub fn rehearsal_highlight_visible(&self, anchor: &Anchor) -> bool {
        self.range(anchor).is_some_and(|range| unsafe {
            self.left
                .layout
                .temporaryAttribute_atCharacterIndex_effectiveRange(
                    NSBackgroundColorAttributeName,
                    range.location,
                    std::ptr::null_mut(),
                )
                .is_some()
        })
    }

    pub fn anchor_rects(&self, anchor: &Anchor) -> Vec<NSRect> {
        let Some(range) = self.range(anchor) else {
            return Vec::new();
        };
        let pages = self.pages.borrow();
        let first = self.spread_start(&pages);
        let end = range.location + range.length;
        let mut rects = Vec::new();
        for (index, leaf) in [&self.left, &self.right]
            .into_iter()
            .enumerate()
            .take(self.columns.get())
        {
            let page = first + index;
            let Some(bounds) = self.page_range(&pages, page) else {
                break;
            };
            let start = range.location.max(bounds.location);
            let stop = end.min(bounds.location + bounds.length);
            if start < stop {
                Self::append_rects(leaf, NSRange::new(start, stop - start), &mut rects);
            }
        }
        rects
    }

    fn append_rects(leaf: &Leaf, range: NSRange, rects: &mut Vec<NSRect>) {
        leaf.layout.ensureLayoutForCharacterRange(range);
        let glyphs = unsafe {
            leaf.layout
                .glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut())
        };
        let origin = leaf.text.textContainerOrigin();
        let mut index = glyphs.location;
        while index < glyphs.location + glyphs.length {
            let mut line = NSRange::new(index, 0);
            unsafe {
                leaf.layout
                    .lineFragmentUsedRectForGlyphAtIndex_effectiveRange(index, &mut line)
            };
            let end = (line.location + line.length).min(glyphs.location + glyphs.length);
            if end <= index {
                break;
            }
            let mut rect = leaf.layout.boundingRectForGlyphRange_inTextContainer(
                NSRange::new(index, end - index),
                &leaf.container,
            );
            rect.origin.x += origin.x;
            rect.origin.y += origin.y;
            rects.push(leaf.text.convertRect_toView(rect, None));
            index = end;
        }
    }

    pub fn select_mark(&self, anchor: &Anchor, point: NSPoint) -> bool {
        let Some(range) = self.range(anchor) else {
            return false;
        };
        let side = usize::from(self.right.contains(point));
        self.remember_selection(side, range.location);
        self.set_selection(side, range);
        true
    }

    pub fn reveal(&self, anchor: &Anchor) -> Result<()> {
        let range = self
            .range(anchor)
            .ok_or("这一段暂时无法定位，摘录仍保留。")?;
        self.scroll_to(range.location);
        let pages = self.pages.borrow();
        let side = self.page_index(&pages, range.location) - self.spread_start(&pages);
        self.set_selection(side, range);
        Ok(())
    }

    fn set_selection(&self, side: usize, range: NSRange) {
        let [active, other] = if side == 1 {
            [&self.right, &self.left]
        } else {
            [&self.left, &self.right]
        };
        other.text.setSelectedRange(NSRange::new(0, 0));
        self.selection_side.set(side);
        active.text.setSelectedRange(range);
    }

    pub fn note_selection(&self, view: &NSTextView) {
        let range = NSTextInputClient::selectedRange(view);
        if range.length == 0 {
            return;
        }
        let is_right = std::ptr::eq(view, &*self.right.text) && !self.right.scroll.isHidden();
        if !is_right && !std::ptr::eq(view, &*self.left.text) {
            return;
        }
        let (side, other) = if is_right {
            (1, &self.left)
        } else {
            (0, &self.right)
        };
        self.selection_side.set(side);
        if NSTextInputClient::selectedRange(&*other.text).length > 0 {
            other.text.setSelectedRange(NSRange::new(0, 0));
        }
        self.remember_selection(side, range.location);
    }

    fn remember_selection(&self, side: usize, offset: usize) {
        let pages = self.pages.borrow();
        let index = self.spread_start(&pages) + side;
        if let Some(page) = self.page_range(&pages, index) {
            let inside = (page.location..page.location + page.length).contains(&offset);
            self.offset.set(if inside { offset } else { page.location });
        }
    }

    pub fn active_text(&self) -> &NSTextView {
        if !self.right.scroll.isHidden() && self.selection_side.get() == 1 {
            &self.right.text
        } else {
            &self.left.text
        }
    }

    pub fn owns_text(&self, view: &NSView) -> bool {
        view.isDescendantOf(&self.left.text)
            || (!self.right.scroll.isHidden() && view.isDescendantOf(&self.right.text))
    }

    pub fn observe_selection(&self, owner: &crate::app::Controller) {
        let notices = NSNotificationCenter::defaultCenter();
        for leaf in [&self.left, &self.right] {
            unsafe {
                notices.addObserver_selector_name_object(
                    owner,
                    sel!(readingSelectionChanged:),
                    Some(NSTextViewDidChangeSelectionNotification),
                    Some(&leaf.text),
                );
            }
        }
    }

    pub fn paper_view(&self) -> &NSView {
        &self.paper
    }

    pub fn clear_selection(&self) {
        self.set_selection(0, NSRange::new(0, 0));
    }

    pub fn drag_at(
        &self,
        window_point: NSPoint,
        chapter: usize,
    ) -> Option<(Retained<NSView>, Anchor)> {
        let leaf = [&self.left, &self.right]
            .into_iter()
            .find(|leaf| leaf.contains(window_point))?;
        let anchor = self.selection(&leaf.text, chapter).ok()?;
        let local = leaf.text.convertPoint_fromView(window_point, None);
        let origin = leaf.text.textContainerOrigin();
        let point = NSPoint::new(local.x - origin.x, local.y - origin.y);
        let glyph = unsafe {
            leaf.layout
                .glyphIndexForPoint_inTextContainer_fractionOfDistanceThroughGlyph(
                    point,
                    &leaf.container,
                    std::ptr::null_mut(),
                )
        };
        if glyph >= leaf.layout.numberOfGlyphs() {
            return None;
        }
        let index = leaf.layout.characterIndexForGlyphAtIndex(glyph);
        if index < anchor.start || index >= anchor.start + anchor.len {
            return None;
        }
        let bounds = leaf
            .layout
            .boundingRectForGlyphRange_inTextContainer(NSRange::new(glyph, 1), &leaf.container);
        contains(bounds, point).then(|| (leaf.text.clone().into_super().into_super(), anchor))
    }

    pub fn rehearsal_point(&self, range: NSRange) -> NSPoint {
        let pages = self.pages.borrow();
        let right = self.page_index(&pages, range.location) == self.spread_start(&pages) + 1
            && !self.right.scroll.isHidden();
        let leaf = if right { &self.right } else { &self.left };
        leaf.layout.ensureLayoutForCharacterRange(range);
        let glyphs = unsafe {
            leaf.layout
                .glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut())
        };
        let rect = leaf
            .layout
            .boundingRectForGlyphRange_inTextContainer(glyphs, &leaf.container);
        let origin = leaf.text.textContainerOrigin();
        leaf.text.convertPoint_toView(
            NSPoint::new(
                rect.origin.x + origin.x + rect.size.width / 2.0,
                rect.origin.y + origin.y + rect.size.height / 2.0,
            ),
            None,
        )
    }

    pub fn rehearsal_mark_present(&self, anchor: &Anchor) -> bool {
        self.range(anchor).is_some_and(|range| unsafe {
            self.left
                .layout
                .temporaryAttribute_atCharacterIndex_effectiveRange(
                    NSBackgroundColorAttributeName,
                    range.location,
                    std::ptr::null_mut(),
                )
                .is_some()
        })
    }

    pub fn rehearsal_illustration_height(&self, offset: usize) -> f64 {
        let range = NSRange::new(offset, 1);
        self.left.layout.ensureLayoutForCharacterRange(range);
        let glyphs = unsafe {
            self.left
                .layout
                .glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut())
        };
        self.left
            .layout
            .boundingRectForGlyphRange_inTextContainer(glyphs, &self.left.container)
            .size
            .height
    }

    pub fn scroll_offset(&self) -> usize {
        self.offset.get()
    }

    pub fn wheel_step(&self, event: &NSEvent) -> Option<isize> {
        if NSEvent::pressedMouseButtons() & 1 != 0 {
            return None;
        }
        self.wheel.borrow_mut().step(event)
    }

    pub fn begin_turn(&self, step: isize) {
        let workspace = NSWorkspace::sharedWorkspace();
        let selector = sel!(accessibilityDisplayShouldReduceMotion);
        if workspace.respondsToSelector(selector)
            && unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceMotion] }
        {
            return;
        }
        if let Some(layer) = self.spread_view.layer() {
            self.spread_view.displayIfNeeded();
            let slide = CATransition::animation();
            let direction = if step > 0 {
                unsafe { kCATransitionFromRight }
            } else {
                unsafe { kCATransitionFromLeft }
            };
            slide.setType(unsafe { kCATransitionPush });
            slide.setSubtype(Some(direction));
            slide.setDuration(0.16);
            layer.addAnimation_forKey(&slide, Some(&crate::app::ns("epubPageTurn")));
        }
    }

    pub fn scroll_to(&self, offset: usize) {
        self.offset.set(offset.min(self.storage.length()));
        self.layout_pages();
        let pages = self.pages.borrow();
        let index = self.spread_start(&pages);
        let sheet = self.spread_view.bounds().size;
        let leaf_width = sheet.width / self.columns.get() as f64;
        let (inset, width) = Self::text_width(leaf_width);
        if let Some(page) = pages.get(index) {
            self.left.present(page, sheet, inset, width);
        }
        let second = (self.columns.get() == 2)
            .then(|| pages.get(index + 1))
            .flatten();
        if let Some(page) = second {
            self.right.present(page, sheet, leaf_width + inset, width);
        } else if !self.right.scroll.isHidden() {
            let right_was_focused = self
                .right
                .text
                .window()
                .and_then(|window| window.firstResponder())
                .is_some_and(|responder| {
                    responder
                        .downcast_ref::<NSTextView>()
                        .is_some_and(|text| std::ptr::eq(text, &*self.right.text))
                });
            if self.selection_side.get() == 1 {
                let selected = NSTextInputClient::selectedRange(&*self.right.text);
                self.set_selection(0, selected);
            }
            if right_was_focused && let Some(window) = self.left.text.window() {
                window.makeFirstResponder(Some(&self.left.text));
            }
        }
        self.right.scroll.setHidden(second.is_none());
    }

    pub fn set_progress(&self, label: &str) {
        self.footer.setStringValue(&crate::app::ns(label));
    }

    fn page_index(&self, pages: &[Page], offset: usize) -> usize {
        pages
            .partition_point(|page| page.offset <= offset)
            .saturating_sub(1)
    }

    fn spread_start(&self, pages: &[Page]) -> usize {
        let index = self.page_index(pages, self.offset.get());
        index - index % self.columns.get()
    }

    fn page_range(&self, pages: &[Page], index: usize) -> Option<NSRange> {
        let start = pages.get(index)?.offset;
        let end = pages
            .get(index + 1)
            .map_or_else(|| self.storage.length(), |next| next.offset);
        Some(NSRange::new(start, end - start))
    }

    pub fn screen_page(&self) -> (usize, usize) {
        let pages = self.pages.borrow();
        (self.page_index(&pages, self.offset.get()), pages.len())
    }

    pub fn visible_pages(&self) -> std::ops::Range<usize> {
        let pages = self.pages.borrow();
        let first = self.spread_start(&pages);
        first..(first + self.columns.get()).min(pages.len())
    }

    pub fn rehearsal_visible_text(&self, side: usize) -> Option<NSRange> {
        let page = self.visible_pages().nth(side)?;
        self.page_range(&self.pages.borrow(), page)
    }

    pub fn turn_page(&self, step: isize) -> bool {
        self.refresh_pagination();
        let target = {
            let pages = self.pages.borrow();
            self.spread_start(&pages)
                .checked_add_signed(step * self.columns.get() as isize)
                .and_then(|index| pages.get(index))
                .map(|page| page.offset)
        };
        if let Some(target) = target {
            self.begin_turn(step);
            self.clear_selection();
            self.scroll_to(target);
        }
        target.is_some()
    }

    pub fn refresh_pagination(&self) {
        if !self.view.isHidden() && self.layout_size.get() != self.view.bounds().size {
            self.scroll_to(self.offset.get());
        }
    }

    fn paper_frame(size: NSSize, columns: usize) -> NSRect {
        let vertical = (size.height * 0.022).clamp(7.0, 17.0);
        let horizontal = (size.width * 0.07).clamp(18.0, 31.0);
        let height = (size.height - 2.0 * vertical).max(1.0);
        let width =
            (size.width - 2.0 * horizontal).clamp(1.0, if columns == 2 { 1160.0 } else { 680.0 });
        crate::app::rect(
            ((size.width - width) / 2.0).max(0.0),
            vertical,
            width,
            height,
        )
    }

    fn text_width(leaf_width: f64) -> (f64, f64) {
        let inset = (leaf_width * 0.11).clamp(18.0, 60.0).min(leaf_width * 0.24);
        (inset, (leaf_width - 2.0 * inset).max(1.0))
    }

    fn layout_pages(&self) {
        let size = self.view.bounds().size;
        if self.layout_size.replace(size) == size {
            return;
        }
        let columns = if size.width >= SPREAD_WIDTH && !self.image_only.get() {
            2
        } else {
            1
        };
        self.columns.set(columns);
        let paper = Self::paper_frame(size, columns);
        self.paper.setFrame(paper);
        self.spread_view.setFrame(self.paper.bounds());
        self.footer
            .setFrame(crate::app::rect(0.0, 11.0, paper.size.width, 17.0));
        self.spine.setFrame(crate::app::rect(
            (paper.size.width / 2.0).floor(),
            25.0,
            1.0,
            (paper.size.height - 50.0).max(0.0),
        ));
        self.spine.setHidden(columns == 1);
        let gutter = paper.origin.x;
        for (index, edge) in self.edges.iter().enumerate() {
            let side = if index == 0 {
                0.0
            } else {
                paper.origin.x + paper.size.width
            };
            let x = side + ((gutter - 28.0) * 0.5).max(0.0);
            edge.setFrame(crate::app::rect(
                x,
                (size.height - 46.0) * 0.5,
                gutter.min(28.0),
                46.0,
            ));
            edge.setHidden(gutter < 18.0);
        }
        let height = (paper.size.height - TOP_MARGIN - FOOT_MARGIN).max(1.0);
        let (_, width) = Self::text_width(paper.size.width / columns as f64);
        self.left.set_width(width, height);
        if columns == 2 {
            self.right.set_width(width, height);
        }
        for (offset, attachment) in &*self.images.borrow() {
            if let Some(image) = attachment.image() {
                let natural = image.size();
                let ratio = ((width - 12.0).max(1.0) / natural.width)
                    .min((height - 16.0).max(1.0) / natural.height)
                    .min(1.0);
                let new_size = NSSize::new(natural.width * ratio, natural.height * ratio);
                if attachment.bounds().size != new_size {
                    attachment.setBounds(NSRect::new(NSPoint::ZERO, new_size));
                    unsafe {
                        self.left
                            .layout
                            .invalidateLayoutForCharacterRange_actualCharacterRange(
                                NSRange::new(*offset, 1),
                                std::ptr::null_mut(),
                            );
                        self.right
                            .layout
                            .invalidateLayoutForCharacterRange_actualCharacterRange(
                                NSRange::new(*offset, 1),
                                std::ptr::null_mut(),
                            );
                    }
                }
            }
        }
        let layout = &self.left.layout;
        layout.ensureLayoutForTextContainer(&self.left.container);
        let origin = self.left.text.textContainerOrigin().y;
        let mut pages = self.pages.borrow_mut();
        pages.clear();
        let last_glyph = layout.numberOfGlyphs();
        let mut glyph = 0;
        while glyph < last_glyph {
            let mut line = NSRange::new(glyph, 0);
            let frame =
                unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, &mut line) };
            let end = line.location + line.length;
            if end <= glyph {
                break;
            }
            let top = frame.origin.y + origin;
            let bottom = top + frame.size.height;
            if let Some(page) = pages.last_mut()
                && bottom - page.top <= height
            {
                page.bottom = bottom;
            } else {
                let offset = if pages.is_empty() {
                    0
                } else {
                    layout.characterIndexForGlyphAtIndex(glyph)
                };
                pages.push(Page {
                    offset,
                    top,
                    bottom,
                });
            }
            glyph = end;
        }
        let end = pages
            .last()
            .map_or(height, |page| {
                page.bottom + self.left.text.textContainerInset().height
            })
            .ceil()
            .max(height);
        self.left.text.setFrameSize(NSSize::new(width, end));
        if columns == 2 {
            self.right.text.setFrameSize(NSSize::new(width, end));
        }
    }
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageSourceCreateThumbnailFromImageAlways: &'static CFString;
    static kCGImageSourceCreateThumbnailWithTransform: &'static CFString;
    static kCGImageSourceThumbnailMaxPixelSize: &'static CFString;
    static kCGImagePropertyPixelWidth: &'static CFString;
    static kCGImagePropertyPixelHeight: &'static CFString;
    fn CGImageSourceCreateWithData(data: &CFData, options: *const CFType) -> *mut CFType;
    fn CGImageSourceCopyPropertiesAtIndex(
        source: &CFType,
        index: usize,
        options: *const CFType,
    ) -> *mut CFDictionary<CFString, CFType>;
    fn CGImageSourceCreateThumbnailAtIndex(
        source: &CFType,
        index: usize,
        options: &CFDictionary<CFString, CFType>,
    ) -> *mut CGImage;
}

fn thumbnail(bytes: &[u8], max_width: f64) -> Option<Retained<NSImage>> {
    let bytes = CFData::from_bytes(bytes);
    let pixels = CFNumber::new_i32(760);
    let yes = CFBoolean::new(true).as_ref();
    // Both ImageIO Create calls return owned Core Foundation objects.
    let cg =
        unsafe {
            let source = NonNull::new(CGImageSourceCreateWithData(&bytes, std::ptr::null()))?;
            let source = CFRetained::from_raw(source);
            let properties = CFRetained::from_raw(NonNull::new(
                CGImageSourceCopyPropertiesAtIndex(&source, 0, std::ptr::null()),
            )?);
            let width = properties
                .get(kCGImagePropertyPixelWidth)?
                .downcast::<CFNumber>()
                .ok()?
                .as_i64()?;
            let height = properties
                .get(kCGImagePropertyPixelHeight)?
                .downcast::<CFNumber>()
                .ok()?
                .as_i64()?;
            if width <= 0 || height <= 0 || width.checked_mul(height)? > 32_000_000 {
                return None;
            }
            let options = CFDictionary::from_slices(
                &[
                    kCGImageSourceCreateThumbnailFromImageAlways,
                    kCGImageSourceCreateThumbnailWithTransform,
                    kCGImageSourceThumbnailMaxPixelSize,
                ],
                &[yes, yes, pixels.as_ref()],
            );
            CFRetained::from_raw(NonNull::new(CGImageSourceCreateThumbnailAtIndex(
                &source, 0, &options,
            ))?)
        };
    let width = CGImage::width(Some(&cg)) as f64;
    let height = CGImage::height(Some(&cg)) as f64;
    if width == 0.0 || height == 0.0 {
        return None;
    }
    let scale = (max_width / width).min(355.0 / height).min(1.0);
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg,
        NSSize::new(width * scale, height * scale),
    ))
}

fn contains(bounds: NSRect, point: NSPoint) -> bool {
    point.x >= bounds.origin.x
        && point.y >= bounds.origin.y
        && point.x <= bounds.origin.x + bounds.size.width
        && point.y <= bounds.origin.y + bounds.size.height
}
