use crate::{
    app::{Controller, button, ns, rect},
    appearance,
    store::Mark,
};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

define_class!(
    #[unsafe(super(NSButton,NSControl,NSView,NSResponder))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Weak<Controller>]
    struct Marker;
    impl Marker {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self,_event:&NSEvent) {
            if let Some(owner)=self.ivars().load() {owner.hover_margin_note(self,true);}
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self,_event:&NSEvent) {
            if let Some(owner)=self.ivars().load() {owner.hover_margin_note(self,false);}
        }
    }
);

impl Marker {
    fn new(owner: &Controller, title: &str, frame: NSRect) -> Retained<Self> {
        let m = owner.mtm();
        let control: Retained<Self> = unsafe {
            msg_send![super(m.alloc::<Self>().set_ivars(Weak::new(owner))),initWithFrame:frame]
        };
        control.setTitle(&ns(title));
        unsafe {
            control.setTarget(Some(owner));
            control.setAction(Some(sel!(openMarginNotes:)));
            let tracking = NSTrackingArea::initWithRect_options_owner_userInfo(
                m.alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInKeyWindow
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&control),
                None,
            );
            control.addTrackingArea(&tracking);
        }
        control
    }
}

pub(crate) struct Hover {
    host: Retained<NSView>,
    face: Option<Retained<NSBox>>,
    tag: Option<isize>,
    dismiss_at: Option<Instant>,
}

impl Hover {
    pub(crate) fn new(owner: &Controller, workspace: &NSView) -> Self {
        let host = NSView::initWithFrame(owner.mtm().alloc(), NSRect::ZERO);
        host.setHidden(true);
        workspace.addSubview(&host);
        Self {
            host,
            face: None,
            tag: None,
            dismiss_at: None,
        }
    }
    pub(crate) fn hide(&mut self) {
        self.host.setHidden(true);
        self.tag = None;
        self.dismiss_at = None;
        if let Some(face) = self.face.take() {
            face.removeFromSuperview();
        }
    }
    pub(crate) fn leave(&mut self, tag: isize) {
        if self.tag == Some(tag) {
            self.dismiss_at = Some(Instant::now() + Duration::from_millis(260));
        }
    }

    pub(crate) fn poll(&mut self, now: Instant) {
        if !self.dismiss_at.is_some_and(|time| time <= now) {
            return;
        }
        let pointer_inside = self.host.window().is_some_and(|window| {
            let pointer = window.mouseLocationOutsideOfEventStream();
            self.contains(pointer)
        });
        self.update_pointer(now, pointer_inside);
    }

    pub(crate) fn update_pointer(&mut self, now: Instant, inside: bool) {
        if !inside && self.dismiss_at.is_some_and(|time| time <= now) {
            self.hide();
        }
    }

    pub(crate) fn presented(&self) -> bool {
        !self.host.isHidden()
    }
    pub(crate) fn contains(&self, pointer: NSPoint) -> bool {
        self.presented()
            && crate::reader_controls::contains(
                self.host.bounds(),
                self.host.convertPoint_fromView(pointer, None),
            )
    }
    pub(crate) fn preview(&self) -> Option<&NSView> {
        self.face.as_deref().map(|view| view as &NSView)
    }

    pub(crate) fn show(
        &mut self,
        owner: &Controller,
        sender: &NSButton,
        workspace: &NSView,
        pane: &NSView,
        notes: &[(&Mark, String)],
        count: usize,
    ) {
        self.hide();
        let area = pane.convertRect_toView(pane.bounds(), Some(workspace));
        let origin = sender.convertRect_toView(sender.bounds(), Some(workspace));
        let width = (area.size.width - 24.0).clamp(200.0, 340.0);
        let m = owner.mtm();
        let face = appearance::bordered_surface(
            m,
            NSRect::ZERO,
            &appearance::color(0xffffff, 0x232b29),
            &appearance::color(0xd6e1e2, 0x4d605f),
            9.0,
        );
        let content_width = width - 32.0;
        let doc = crate::reading_shelf_rail::ShelfList::new(m, NSSize::ZERO);
        let mut y = 14.0;
        for (index, (mark, body)) in notes.iter().enumerate() {
            if index > 0 {
                let rule = appearance::surface(
                    m,
                    rect(0.0, y, content_width, 1.0),
                    &appearance::color(0xe4e9e9, 0x485852),
                );
                doc.addSubview(&rule);
                y += 13.0;
            }
            if !mark.anchor.quote.trim().is_empty() {
                let quote = quote_block(m, &mark.anchor.quote, content_width, 0);
                quote.setFrameOrigin(NSPoint::new(0.0, y));
                y += quote.frame().size.height + 8.0;
                doc.addSubview(&quote);
            }
            let comment = comment_label(m, body, content_width);
            comment.setFrameOrigin(NSPoint::new(0.0, y));
            y += comment.frame().size.height + 14.0;
            doc.addSubview(&comment);
        }
        if count > notes.len() {
            let footer = note_label(
                m,
                &format!("点击页边标记查看全部 {count} 条"),
                content_width,
                11.0,
                &crate::reader_header::muted(),
                1,
            );
            footer.setFrameOrigin(NSPoint::new(0.0, y));
            y += footer.frame().size.height + 12.0;
            doc.addSubview(&footer);
        }
        let height = y.min((area.size.height - 24.0).clamp(48.0, 380.0));
        let scroll =
            NSScrollView::initWithFrame(m.alloc(), rect(16.0, 1.0, content_width, height - 2.0));
        scroll.setDrawsBackground(false);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setHasVerticalScroller(y > height);
        scroll.setAutohidesScrollers(true);
        doc.setFrameSize(NSSize::new(content_width, y));
        crate::reading_shelf_rail::show_shelf_document(&scroll, &doc, y, 0.0);
        face.addSubview(&scroll);
        let min_x = area.origin.x + 12.0;
        let left = (origin.origin.x - width - 8.0).clamp(
            min_x,
            (area.origin.x + area.size.width - width - 12.0).max(min_x),
        );
        let min_y = area.origin.y + 12.0;
        let bottom = (origin.origin.y + origin.size.height - height + 4.0).clamp(
            min_y,
            (area.origin.y + area.size.height - height - 12.0).max(min_y),
        );
        self.host.setFrame(rect(left, bottom, width, height));
        face.setFrame(self.host.bounds());
        crate::reader_controls::shadow(&face);
        self.host.addSubview(&face);
        self.host.setHidden(false);
        self.face = Some(face);
        self.tag = Some(sender.tag());
    }
}

pub(crate) fn quote_block(
    m: MainThreadMarker,
    value: &str,
    width: f64,
    lines: isize,
) -> Retained<NSBox> {
    let ink = appearance::color(0x687d82, 0xb1c9cb);
    let text = serif_note_label(m, value, width - 20.0, 13.0, 23.4, &ink, lines);
    text.setSelectable(lines == 0);
    let height = text.frame().size.height + 10.0;
    let block = appearance::surface(
        m,
        rect(0.0, 0.0, width, height),
        &appearance::color(0xf3f6f5, 0x303c38),
    );
    block.addSubview(&appearance::surface(
        m,
        rect(0.0, 0.0, 2.0, height),
        &appearance::color(0xb7c8ca, 0x839e9e),
    ));
    text.setFrameOrigin(NSPoint::new(11.0, 5.0));
    block.addSubview(&text);
    block
}

pub(crate) fn comment_label(m: MainThreadMarker, value: &str, width: f64) -> Retained<NSTextField> {
    serif_note_label(m, value, width, 14.0, 25.2, &crate::reader_header::ink(), 0)
}

type Leader = (NSPoint, f64, NSPoint);

#[derive(Default)]
pub(crate) struct LineState {
    paths: RefCell<Vec<Leader>>,
    emphasis: RefCell<Option<(Instant, Vec<NSRect>)>>,
}

struct Disclosure {
    id: i64,
    button: Retained<NSButton>,
    body: Retained<NSTextField>,
    detail: Retained<NSButton>,
    full_height: f64,
    folded: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = LineState]
    pub(crate) struct Leaders;
    impl Leaders {
        #[unsafe(method(hitTest:))]
        fn ignore_pointer(&self, _point: NSPoint) -> *mut NSView { std::ptr::null_mut() }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            appearance::color(0xb4c2b8, 0x6e8277).setStroke();
            let path = NSBezierPath::bezierPath();
            path.setLineWidth(0.8);
            for &(start, margin, end) in self.ivars().paths.borrow().iter() {
                let distance = (end.x - margin).max(1.0);
                path.moveToPoint(start);
                path.lineToPoint(NSPoint::new(margin, start.y));
                path.curveToPoint_controlPoint1_controlPoint2(
                    end,
                    NSPoint::new(margin + distance * 0.55, start.y),
                    NSPoint::new(margin + distance * 0.45, end.y),
                );
            }
            path.stroke();
            if let Some((expires, rects)) = self.ivars().emphasis.borrow().as_ref()
                && *expires > Instant::now() {
                appearance::color(0x698568, 0xbfd8b6).setStroke();
                for &frame in rects {
                    let outline = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 2., 2.);
                    outline.setLineWidth(1.5);
                    outline.stroke();
                }
            }
        }
    }
);

pub(crate) struct MarginColumn {
    pub view: Retained<NSBox>,
    lines: Retained<Leaders>,
    scroll: Retained<NSScrollView>,
    list: Retained<crate::reading_shelf_rail::ShelfList>,
    rows: Vec<(i64, crate::store::Anchor, Retained<NSBox>)>,
    disclosures: Vec<Disclosure>,
    source_positions: RefCell<Vec<Option<NSPoint>>>,
    last_geometry: Cell<Option<(NSRect, [f64; 5])>>,
    last_offset: Cell<Option<f64>>,
}

impl MarginColumn {
    pub fn new(
        owner: &Controller,
        workspace: &NSView,
        size: NSSize,
        notes: Vec<(Mark, String)>,
        can_delete: bool,
    ) -> Self {
        let m = owner.mtm();
        let view = appearance::surface(
            m,
            NSRect::new(NSPoint::ZERO, size),
            &crate::reader_header::note_paper(),
        );
        view.setAccessibilityLabel(Some(&ns("页边过程笔记")));
        let scroll = crate::reading_shelf_rail::list_scroll(m, view.bounds());
        let width = scroll.contentView().bounds().size.width;
        let list = crate::reading_shelf_rail::ShelfList::new(m, NSSize::new(width, size.height));
        let mut rows = Vec::new();
        let ink = crate::reader_header::ink();
        let muted = crate::reader_header::muted();
        let edge = crate::reader_header::rule();
        let mut top = 6.0;
        let mut disclosures = Vec::new();
        for (mark, body) in notes {
            let extra = if can_delete { 23.0 } else { 0.0 };
            let label = serif_note_label(
                m,
                &body,
                (width - 22.0 - extra).max(12.0),
                12.0,
                17.5,
                &ink,
                0,
            );
            let full_height = label.frame().size.height;
            let footer = if full_height > 9. * 17.5 + 2. {
                21.
            } else {
                0.
            };
            let height = full_height + 10.0 + footer;
            let row = appearance::bordered_surface(
                m,
                rect(4.0, top, width - 8.0, height),
                &crate::reader_header::header_paper(),
                &edge,
                4.0,
            );
            label.setFrameOrigin(NSPoint::new(7.0, 5.0 + footer));
            row.addSubview(&label);
            let details = button(
                owner,
                "",
                sel!(openMarginNoteDetail:),
                rect(0.0, footer, width - 8.0 - extra, height - footer),
            );
            appearance::toolbar_button(&details);
            details.setAccessibilityLabel(Some(&ns(&body)));
            details.setToolTip(Some(&ns("打开过程笔记详情")));
            details.setTag(mark.id as isize);
            row.addSubview(&details);
            if footer > 0. {
                let control = button(
                    owner,
                    "收起",
                    sel!(toggleMarginLength:),
                    rect(4., 1., (width - 16. - extra).max(10.), footer),
                );
                appearance::toolbar_button(&control);
                control.setAlignment(NSTextAlignment::Left);
                control.setFont(Some(&NSFont::systemFontOfSize(11.)));
                control.setContentTintColor(Some(&muted));
                control.setTag(mark.id as isize);
                row.addSubview(&control);
                disclosures.push(Disclosure {
                    id: mark.id,
                    button: control,
                    body: label,
                    detail: details,
                    full_height,
                    folded: Cell::new(false),
                });
            }
            if can_delete {
                let delete = button(
                    owner,
                    "",
                    sel!(deleteMarginAnnotation:),
                    rect(width - 31.0, 0.0, 23.0, height.min(28.0)),
                );
                appearance::toolbar_button(&delete);
                appearance::add_icon(&delete, "trash");
                delete.setToolTip(Some(&ns("删除本条过程笔记")));
                delete.setAccessibilityLabel(Some(&ns("删除本条过程笔记")));
                delete.setTag(mark.id as isize);
                row.addSubview(&delete);
            }
            list.addSubview(&row);
            rows.push((mark.id, mark.anchor, row));
            top += height + 6.0;
        }
        if rows.is_empty() {
            let empty = note_label(m, "这里还没有过程笔记", width - 16.0, 11.0, &muted, 2);
            empty.setFrameOrigin(NSPoint::new(8.0, 8.0));
            list.addSubview(&empty);
        }
        let height = size.height.max(top);
        list.setFrameSize(NSSize::new(width, height));
        crate::reading_shelf_rail::show_shelf_document(&scroll, &list, height, 0.0);
        view.addSubview(&scroll);
        let bounds = workspace.bounds();
        let lines: Retained<Leaders> = unsafe {
            msg_send![super(m.alloc::<Leaders>().set_ivars(LineState::default())), initWithFrame: bounds]
        };
        lines.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        workspace.addSubview(&view);
        workspace.addSubview(&lines);
        Self {
            view,
            lines,
            scroll,
            list,
            rows,
            disclosures,
            source_positions: RefCell::new(Vec::new()),
            last_geometry: Cell::new(None),
            last_offset: Cell::new(None),
        }
    }

    pub fn remove(&self) {
        self.lines.removeFromSuperview();
        self.view.removeFromSuperview();
    }

    pub fn toggle_length(&self, id: i64) {
        let Some(d) = self.disclosures.iter().find(|d| d.id == id) else {
            return;
        };
        let Some((_, _, row)) = self.rows.iter().find(|r| r.0 == id) else {
            return;
        };
        let folded = !d.folded.get();
        d.folded.set(folded);
        let h = if folded {
            4. * 17.5 + 2.
        } else {
            d.full_height
        };
        d.button
            .setTitle(&ns(if folded { "展开全文" } else { "收起" }));
        d.body.setMaximumNumberOfLines(if folded { 4 } else { 0 });
        d.body
            .setFrameSize(NSSize::new(d.body.frame().size.width, h));
        d.detail
            .setFrameSize(NSSize::new(d.detail.frame().size.width, h + 10.));
        row.setFrameSize(NSSize::new(row.frame().size.width, h + 31.));
        self.last_geometry.set(None);
    }

    pub fn reveal_quote(&self, id: i64, anchor: &crate::store::Anchor) {
        let same = |a: &crate::store::Anchor| {
            a.page == anchor.page
                && a.start == anchor.start
                && a.len == anchor.len
                && a.quote == anchor.quote
        };
        if let Some(row) = self
            .rows
            .iter()
            .find(|r| r.0 == id)
            .or_else(|| self.rows.iter().find(|r| same(&r.1)))
        {
            self.reveal(row.0);
        }
    }

    pub fn emphasize(&self, id: i64, rects: impl FnOnce(&crate::store::Anchor) -> Vec<NSRect>) {
        if let Some((_, anchor, _)) = self.rows.iter().find(|r| r.0 == id) {
            let frames = rects(anchor)
                .into_iter()
                .map(|r| self.lines.convertRect_fromView(r, None))
                .collect();
            *self.lines.ivars().emphasis.borrow_mut() =
                Some((Instant::now() + Duration::from_millis(1200), frames));
            self.lines.setNeedsDisplay(true);
        }
    }

    pub fn reveal(&self, id: i64) {
        if let Some((_, _, row)) = self.rows.iter().find(|(candidate, _, _)| *candidate == id) {
            self.list.scrollRectToVisible(row.frame());
        }
    }

    pub fn update(
        &self,
        frame: NSRect,
        stamp: [f64; 5],
        viewport: NSRect,
        mut source: impl FnMut(&crate::store::Anchor) -> Option<NSPoint>,
    ) {
        if self.view.frame().origin != frame.origin {
            self.view.setFrameOrigin(frame.origin);
        }
        let moved = self.last_geometry.replace(Some((frame, stamp))) != Some((frame, stamp));
        let pulse = &self.lines.ivars().emphasis;
        if moved
            || pulse
                .borrow()
                .as_ref()
                .is_some_and(|(until, _)| Instant::now() >= *until)
        {
            if pulse.borrow_mut().take().is_some() {
                self.lines.setNeedsDisplay(true);
            }
        }
        if moved {
            let mut positions = self.source_positions.borrow_mut();
            positions.clear();
            let mut top: f64 = 6.0;
            let mut previous_y: Option<f64> = None;
            for (_, anchor, row) in &self.rows {
                let position = source(anchor).map(|mut point| {
                    if let Some(previous) = previous_y {
                        point.y = point.y.min(previous - 2.0).max(viewport.origin.y + 1.0);
                    }
                    previous_y = Some(point.y);
                    point
                });
                let mut bounds = row.frame();
                if let Some(point) = position {
                    top = top.max(
                        frame.origin.y + frame.size.height
                            - point.y
                            - (bounds.size.height / 2.0).min(15.0),
                    );
                }
                if (bounds.origin.y - top).abs() >= 0.5 {
                    bounds.origin.y = top;
                    row.setFrame(bounds);
                }
                positions.push(position);
                top += bounds.size.height + 6.0;
            }
            let height = top.max(frame.size.height);
            if (height - self.list.frame().size.height).abs() >= 0.5 {
                self.list
                    .setFrameSize(NSSize::new(self.list.frame().size.width, height));
            }
        }
        let offset = self.scroll.contentView().bounds().origin.y;
        let scrolled = self.last_offset.replace(Some(offset)) != Some(offset);
        if !moved && !scrolled {
            return;
        }
        let margin = viewport.origin.x + viewport.size.width + 1.0;
        let mut current = self.lines.ivars().paths.borrow_mut();
        let updated = self
            .rows
            .iter()
            .zip(self.source_positions.borrow().iter())
            .filter_map(|((_, _, row), &point)| {
                let start = point?;
                let row = row.frame();
                let center = row.origin.y + (row.size.height / 2.0).min(15.0) - offset;
                if center < 0.5 || center >= frame.size.height - 0.5 {
                    return None;
                }
                let end = NSPoint::new(
                    frame.origin.x + row.origin.x,
                    frame.origin.y + frame.size.height - center,
                );
                (margin < end.x).then_some((start, margin.max(start.x + 1.0), end))
            })
            .collect::<Vec<_>>();
        if *current != updated {
            *current = updated;
            self.lines.setNeedsDisplay(true);
        }
    }

    pub fn line_count(&self) -> usize {
        self.lines.ivars().paths.borrow().len()
    }

    pub fn scroll_offset(&self) -> f64 {
        self.scroll.contentView().bounds().origin.y
    }

    pub fn rows_are_separate(&self) -> bool {
        self.rows.windows(2).all(|rows| {
            let upper = rows[0].2.frame();
            upper.origin.y + upper.size.height < rows[1].2.frame().origin.y
        })
    }
}

fn serif_note_label(
    m: MainThreadMarker,
    value: &str,
    width: f64,
    size: f64,
    line: f64,
    ink: &NSColor,
    lines: isize,
) -> Retained<NSTextField> {
    let font = NSFont::fontWithName_size(&ns("Songti SC"), size)
        .or_else(|| NSFont::fontWithName_size(&ns("STSong"), size))
        .unwrap_or_else(|| NSFont::systemFontOfSize(size));
    let paragraph = NSMutableParagraphStyle::new();
    paragraph.setMinimumLineHeight(line);
    paragraph.setMaximumLineHeight(line);
    paragraph.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    let value = ns(value);
    let text = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &value,
            Some(&NSDictionary::from_slices(
                &[
                    NSFontAttributeName,
                    NSForegroundColorAttributeName,
                    NSParagraphStyleAttributeName,
                ],
                &[font.as_ref(), ink.as_ref(), paragraph.as_ref()],
            )),
        )
    };
    let height = text
        .boundingRectWithSize_options_context(
            NSSize::new(width, 1.0e7),
            NSStringDrawingOptions::UsesLineFragmentOrigin,
            None,
        )
        .size
        .height
        .ceil()
        .max(line);
    let label = NSTextField::wrappingLabelWithString(&value, m);
    label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    label.setMaximumNumberOfLines(lines);
    label.setAttributedStringValue(&text);
    label.setFrame(rect(
        0.0,
        0.0,
        width,
        if lines > 0 {
            height.min(line * lines as f64)
        } else {
            height
        } + 2.0,
    ));
    label
}

pub(crate) fn note_label(
    m: MainThreadMarker,
    value: &str,
    width: f64,
    size: f64,
    color: &NSColor,
    lines: isize,
) -> Retained<NSTextField> {
    let text = ns(value);
    let font = NSFont::systemFontOfSize(size);
    let attributes = unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[font.as_ref()]) };
    let measured = unsafe {
        text.boundingRectWithSize_options_attributes_context(
            NSSize::new(width, 1.0e7),
            NSStringDrawingOptions::UsesLineFragmentOrigin
                | NSStringDrawingOptions::UsesFontLeading,
            Some(&attributes),
            None,
        )
    };
    let line = (font.ascender() - font.descender() + font.leading()).ceil() + 2.0;
    let height = (measured.size.height.ceil() + 6.0).max(line);
    let height = if lines > 0 {
        height.min(lines as f64 * line + 3.0)
    } else {
        height
    };
    let label = NSTextField::wrappingLabelWithString(&text, m);
    label.setFont(Some(&font));
    label.setTextColor(Some(color));
    label.setMaximumNumberOfLines(lines);
    if lines > 0 {
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    }
    label.setFrame(rect(0.0, 0.0, width, height));
    label
}

pub(crate) type Note = (Mark, String);
pub(crate) struct Rail {
    pub view: Retained<NSView>,
    source: Option<(String, Vec<usize>)>,
    stamp: Option<[f64; 5]>,
    notes: Vec<Note>,
    groups: Vec<(Vec<i64>, Retained<NSBox>)>,
    secondary: bool,
}

impl Rail {
    pub(crate) fn new(owner: &Controller, host: &NSView, secondary: bool) -> Self {
        let view = NSView::initWithFrame(owner.mtm().alloc(), NSRect::ZERO);
        view.setAccessibilityLabel(Some(&ns("页边过程笔记")));
        view.setHidden(true);
        host.addSubview(&view);
        Self {
            view,
            source: None,
            stamp: None,
            notes: Vec::new(),
            groups: Vec::new(),
            secondary,
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.source = None;
        self.stamp = None;
    }
    pub(crate) fn close(&mut self) {
        self.invalidate();
        self.notes.clear();
        for (_, control) in self.groups.drain(..) {
            control.removeFromSuperview();
        }
        self.view.setHidden(true);
    }
    pub(crate) fn position_changed(&self, source: &str, pages: &[usize], stamp: &[f64; 5]) -> bool {
        !self.same_source(source, pages) || self.stamp.as_ref() != Some(stamp)
    }
    pub(crate) fn same_source(&self, source: &str, pages: &[usize]) -> bool {
        self.source
            .as_ref()
            .is_some_and(|(id, p)| id == source && p == pages)
    }
    pub(crate) fn use_notes(&mut self, source: String, pages: Vec<usize>, notes: Vec<Note>) {
        self.source = Some((source, pages));
        self.notes = notes;
    }
    pub(crate) fn notes(&self) -> &[Note] {
        &self.notes
    }
    pub(crate) fn note(&self, id: i64) -> Option<&Note> {
        self.notes.iter().find(|(mark, _)| mark.id == id)
    }
    pub(crate) fn count(&self) -> usize {
        self.groups.len()
    }
    pub(crate) fn ids(&self, index: usize) -> &[i64] {
        self.groups.get(index).map_or(&[], |(ids, _)| ids)
    }
    pub(crate) fn marker_for(&self, id: i64) -> Option<Retained<NSBox>> {
        self.groups
            .iter()
            .find(|(ids, _)| ids.contains(&id))
            .map(|(_, marker)| marker.clone())
    }
    pub(crate) fn apply(
        &mut self,
        owner: &Controller,
        frame: NSRect,
        stamp: [f64; 5],
        positions: Vec<(i64, f64)>,
    ) {
        self.stamp = Some(stamp);
        self.view.setFrame(frame);
        let positioned = group(positions, frame.size.height);
        if self
            .groups
            .iter()
            .map(|(v, _)| v)
            .eq(positioned.iter().map(|(v, _)| v))
        {
            for ((_, control), (_, y)) in self.groups.iter().zip(positioned) {
                control.setFrameOrigin(NSPoint::new(1.0, y - 13.0));
            }
            return;
        }
        for (_, control) in self.groups.drain(..) {
            control.removeFromSuperview();
        }
        let ink = appearance::color(0x53717b, 0xc1dbe5);
        for (index, (ids, y)) in positioned.into_iter().enumerate() {
            let marker = appearance::bordered_surface(
                owner.mtm(),
                rect(1.0, y - 13.0, 29.0, 26.0),
                &appearance::color(0xf6f9f9, 0x32444c),
                &appearance::color(0xbdccd0, 0x687f88),
                8.0,
            );
            let name = if ids.len() == 1 {
                String::new()
            } else {
                ids.len().to_string()
            };
            let button = Marker::new(owner, &name, rect(0.0, 0.0, 29.0, 26.0));
            appearance::toolbar_button(&button);
            button.setContentTintColor(Some(&ink));
            appearance::add_icon(&button, "text.bubble");
            if ids.len() == 1 {
                button.setImagePosition(NSCellImagePosition::ImageOnly);
            } else {
                button.setFont(Some(&NSFont::systemFontOfSize(10.0)));
            }
            let action_index = index as isize + 1;
            button.setTag(if self.secondary {
                -action_index
            } else {
                action_index
            });
            button.setAccessibilityLabel(Some(&ns(&format!("查看 {} 条过程笔记", ids.len()))));
            marker.addSubview(&button);
            self.view.addSubview(&marker);
            self.groups.push((ids, marker));
        }
        self.view.setHidden(self.groups.is_empty());
    }
}

fn group(mut rows: Vec<(i64, f64)>, height: f64) -> Vec<(Vec<i64>, f64)> {
    if height < 26.0 {
        return Vec::new();
    }
    rows.retain(|(_, y)| y.is_finite() && *y >= 0.0 && *y <= height);
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut output: Vec<(Vec<i64>, f64)> = Vec::new();
    for (id, y) in rows {
        let y = y.clamp(13.0, height - 13.0);
        if let Some((items, anchor)) = output.last_mut()
            && (*anchor - y) < 29.0
        {
            items.push(id);
        } else {
            output.push((vec![id], y));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::group;

    #[test]
    fn keeps_overlapping_comments_under_one_marker() {
        assert_eq!(
            group(vec![(4, 80.0), (5, 65.0), (6, 30.0), (7, 104.0)], 100.0),
            vec![(vec![4, 5], 80.0), (vec![6], 30.0)]
        );
    }
}
