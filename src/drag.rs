use crate::app::Controller;
use crate::pdf;
use crate::store::Anchor;
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_pdf_kit::PDFView;
use std::cell::{Cell, RefCell};

pub(crate) fn pasteboard_type() -> Retained<NSString> {
    NSString::from_str("com.wenjian.local-rust.pdf-citation")
}

#[derive(Clone)]
pub(crate) struct Quote {
    pub book_id: String,
    pub anchor: Anchor,
    pub extra: Vec<Anchor>,
}

impl Quote {
    pub(crate) fn from_segments(book_id: String, parts: Vec<Anchor>) -> Option<Self> {
        let mut parts = parts.into_iter();
        Some(Self {
            book_id,
            anchor: parts.next()?,
            extra: parts.collect(),
        })
    }

    pub(crate) fn text(&self) -> String {
        std::iter::once(&self.anchor)
            .chain(self.extra.iter())
            .map(|part| part.quote.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

struct Armed {
    origin: NSPoint,
    reader: Retained<NSView>,
    quote: Quote,
}

pub struct DragState {
    owner: Weak<Controller>,
    armed: RefCell<Option<Armed>>,
    selecting_scan: Cell<bool>,
    tap: Cell<Option<NSPoint>>,
    transfer: RefCell<Option<(Retained<NSString>, Quote)>>,
}

define_class!(
    #[unsafe(super(NSWindow, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DragState]
    pub(crate) struct ReaderWindow;

    unsafe impl NSObjectProtocol for ReaderWindow {}

    unsafe impl NSDraggingSource for ReaderWindow {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operation(&self, _session: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
            if context == NSDraggingContext::WithinApplication { NSDragOperation::Copy } else { NSDragOperation::None }
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _session: &NSDraggingSession, _point: NSPoint, _operation: NSDragOperation) {
            self.ivars().transfer.borrow_mut().take();
        }
    }

    impl ReaderWindow {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if self.intercept(event) { return; }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
            let kind = event.r#type();
            // PDFKit and NSTextView may consume mouse-up inside their own tracking loop.
            if kind == NSEventType::LeftMouseUp
                || (kind == NSEventType::LeftMouseDown && NSEvent::pressedMouseButtons() == 0)
            {
                self.finish_tap(self.mouseLocationOutsideOfEventStream());
            }
        }
    }
);

impl ReaderWindow {
    pub(crate) fn new_for_owner(
        owner: &Controller,
        frame: NSRect,
        style: NSWindowStyleMask,
    ) -> Retained<Self> {
        let allocated = owner.mtm().alloc::<Self>().set_ivars(DragState {
            owner: Weak::new(owner),
            armed: RefCell::new(None),
            selecting_scan: Cell::new(false),
            tap: Cell::new(None),
            transfer: RefCell::new(None),
        });
        unsafe {
            msg_send![super(allocated), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: objc2::runtime::Bool::NO]
        }
    }

    fn intercept(&self, event: &NSEvent) -> bool {
        match event.r#type() {
            NSEventType::KeyDown => self
                .ivars()
                .owner
                .load()
                .is_some_and(|owner| owner.handle_reading_key(self.as_super(), event)),
            NSEventType::ScrollWheel => self
                .ivars()
                .owner
                .load()
                .is_some_and(|owner| owner.handle_epub_wheel(self.as_super(), event)),
            NSEventType::LeftMouseDown => {
                self.ivars().armed.borrow_mut().take();
                self.ivars().tap.set(None);
                self.ivars().selecting_scan.set(false);
                let Some(owner) = self.ivars().owner.load() else {
                    return false;
                };
                let origin = event.locationInWindow();
                owner.dismiss_reading_folders_outside(self.as_super(), origin);
                if !owner.accepts_reader_event(self.as_super(), origin) {
                    return false;
                }
                owner.reader_clicked(origin);
                if event.clickCount() != 1
                    || event.modifierFlags().intersects(
                        NSEventModifierFlags::Shift
                            | NSEventModifierFlags::Command
                            | NSEventModifierFlags::Option
                            | NSEventModifierFlags::Control,
                    )
                {
                    return false;
                }
                self.ivars().tap.set(Some(origin));
                let draggable = owner
                    .reader_quote_has_drop_target()
                    .then(|| owner.drag_source_at(origin))
                    .flatten();
                let Some((reader, quote)) = draggable else {
                    let selecting = owner.begin_scan_selection(origin);
                    self.ivars().selecting_scan.set(selecting);
                    return selecting;
                };
                *self.ivars().armed.borrow_mut() = Some(Armed {
                    origin,
                    reader,
                    quote,
                });
                true
            }
            NSEventType::LeftMouseDragged => {
                let p = event.locationInWindow();
                if self
                    .ivars()
                    .tap
                    .get()
                    .is_some_and(|origin| Self::distance(origin, p) > 4.0)
                {
                    self.ivars().tap.set(None);
                }
                if self.ivars().selecting_scan.get() {
                    if let Some(owner) = self.ivars().owner.load() {
                        owner.extend_scan_selection(event.locationInWindow());
                    }
                    return true;
                }
                let mut pending = self.ivars().armed.borrow_mut();
                let Some(armed) = pending.as_ref() else {
                    return false;
                };
                let location = event.locationInWindow();
                if (location.x - armed.origin.x).hypot(location.y - armed.origin.y) < 4.0 {
                    return true;
                }
                let Some(armed) = pending.take() else {
                    return false;
                };
                drop(pending);
                self.begin_excerpt_drag(armed, event);
                true
            }
            NSEventType::LeftMouseUp => {
                if self.ivars().selecting_scan.replace(false) {
                    if !self.finish_tap(event.locationInWindow())
                        && let Some(owner) = self.ivars().owner.load()
                    {
                        owner.extend_scan_selection(event.locationInWindow());
                    }
                    return true;
                }
                if self.ivars().armed.borrow_mut().take().is_some() {
                    if !self.finish_tap(event.locationInWindow())
                        && let Some(owner) = self.ivars().owner.load()
                    {
                        owner.clear_pdf_selection();
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn distance(a: NSPoint, b: NSPoint) -> f64 {
        (a.x - b.x).hypot(a.y - b.y)
    }

    fn finish_tap(&self, location: NSPoint) -> bool {
        let Some(origin) = self.ivars().tap.take() else {
            return false;
        };
        Self::distance(origin, location) <= 4.0
            && self
                .ivars()
                .owner
                .load()
                .is_some_and(|owner| owner.click_saved_highlight(origin))
    }

    fn begin_excerpt_drag(&self, armed: Armed, event: &NSEvent) {
        let Some(payload) = self.offer_quote(armed.quote) else {
            return;
        };
        let item = NSDraggingItem::initWithPasteboardWriter(
            NSDraggingItem::alloc(),
            ProtocolObject::from_ref(&*payload),
        );
        let position = armed
            .reader
            .convertPoint_fromView(event.locationInWindow(), None);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("quote.bubble"),
            Some(&NSString::from_str("原文摘录")),
        );
        let frame = NSRect::new(
            NSPoint::new(position.x - 12.0, position.y - 12.0),
            NSSize::new(24.0, 24.0),
        );
        unsafe {
            item.setDraggingFrame_contents(frame, image.as_deref().map(|v| v.as_ref()));
        }
        let session = armed.reader.beginDraggingSessionWithItems_event_source(
            &NSArray::from_retained_slice(&[item]),
            event,
            ProtocolObject::from_ref(self),
        );
        session.setAnimatesToStartingPositionsOnCancelOrFail(false);
    }

    pub(crate) fn offer_quote(&self, quote: Quote) -> Option<Retained<NSPasteboardItem>> {
        let token = NSUUID::UUID().UUIDString();
        let item = NSPasteboardItem::new();
        if !item.setString_forType(&token, &pasteboard_type()) {
            return None;
        }
        *self.ivars().transfer.borrow_mut() = Some((token, quote));
        Some(item)
    }

    pub(crate) fn has_quote(&self, token: &NSString) -> bool {
        self.ivars()
            .transfer
            .borrow()
            .as_ref()
            .is_some_and(|(active, _)| &**active == token)
    }

    pub(crate) fn take_quote(&self, token: &NSString) -> Option<Quote> {
        if self.has_quote(token) {
            self.ivars()
                .transfer
                .borrow_mut()
                .take()
                .map(|(_, quote)| quote)
        } else {
            None
        }
    }
}

pub(crate) fn selection_at(reader: &PDFView, point_in_window: NSPoint) -> Option<Vec<Anchor>> {
    let point = reader.convertPoint_fromView(point_in_window, None);
    let bounds = reader.visibleRect();
    if !contains(bounds, point) {
        return None;
    }
    unsafe {
        let page = reader.pageForPoint_nearest(point, false)?;
        let point = reader.convertPoint_toPage(point, &page);
        let selected = reader.currentSelection()?;
        if !selected.selectionsByLine().to_vec().iter().any(|line| {
            line.pages()
                .to_vec()
                .iter()
                .any(|candidate| &**candidate == &*page)
                && contains(line.boundsForPage(&page), point)
        }) {
            return None;
        }
        pdf::anchor_segments(&*reader.document()?, &selected).ok()
    }
}

fn contains(bounds: NSRect, p: NSPoint) -> bool {
    p.x >= bounds.origin.x
        && p.y >= bounds.origin.y
        && p.x < bounds.origin.x + bounds.size.width
        && p.y < bounds.origin.y + bounds.size.height
}
