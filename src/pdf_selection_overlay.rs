use crate::ocr::PageRect;
use crate::store::Anchor;
use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSResponder, NSView,
};
use objc2_foundation::{NSPoint, NSRect};
use objc2_pdf_kit::{PDFPage, PDFView};
use std::cell::{Cell, RefCell};

struct Geometry {
    page: Retained<PDFPage>,
    rects: Vec<PageRect>,
    last_frame: Cell<NSRect>,
}

pub(crate) struct OverlayState {
    view: Weak<PDFView>,
    geometry: RefCell<Option<Geometry>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OverlayState]
    pub(crate) struct Overlay;

    impl Overlay {
        #[unsafe(method(hitTest:))]
        fn pass_through(&self, _point: NSPoint) -> *mut NSView { std::ptr::null_mut() }

        #[unsafe(method(drawRect:))]
        fn paint(&self, _dirty: NSRect) {
            let Some(view) = self.ivars().view.load() else { return };
            let state = self.ivars().geometry.borrow();
            let Some(geometry) = state.as_ref() else { return };
            let bounds = self.bounds();
            NSColor::colorWithSRGBRed_green_blue_alpha(0.30, 0.56, 0.84, 0.32).setFill();
            for rect in &geometry.rects {
                let local = unsafe { view.convertRect_fromPage(rect.rect(), &geometry.page) };
                let frame = self.convertRect_fromView(local, Some(&view));
                if crate::reader_controls::intersects(frame,bounds) {
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 1.2, 1.2).fill();
                }
            }
        }
    }
);

impl Overlay {
    pub(crate) fn new(reader: &PDFView) -> Retained<Self> {
        let frame = reader.bounds();
        let overlay: Retained<Self> = unsafe {
            msg_send![super(reader.mtm().alloc::<Self>().set_ivars(OverlayState {
                view: Weak::new(reader),
                geometry: RefCell::new(None),
            })), initWithFrame: frame]
        };
        overlay.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        overlay.setAccessibilityHidden(true);
        reader.addSubview(&overlay);
        overlay
    }

    pub(crate) fn show(&self, page: Retained<PDFPage>, anchor: &Anchor) {
        *self.ivars().geometry.borrow_mut() = Some(Geometry {
            page,
            rects: anchor.rects.iter().copied().filter(|r| r.valid()).collect(),
            last_frame: Cell::new(NSRect::ZERO),
        });
        self.setHidden(false);
        self.setNeedsDisplay(true);
    }

    pub(crate) fn refresh_if_moved(&self) {
        let Some(view) = self.ivars().view.load() else {
            return;
        };
        let geometry = self.ivars().geometry.borrow();
        let Some(g) = geometry.as_ref() else {
            return;
        };
        let frame = unsafe {
            view.convertRect_fromPage(
                g.page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox),
                &g.page,
            )
        };
        if frame != g.last_frame.replace(frame) {
            self.setNeedsDisplay(true);
        }
    }

    pub(crate) fn clear(&self) {
        self.ivars().geometry.borrow_mut().take();
        self.setHidden(true);
    }
}
