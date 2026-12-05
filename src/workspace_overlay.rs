use crate::app::rect;
use crate::appearance;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSBox, NSColor, NSResponder, NSView};
use objc2_foundation::{NSRect, NSSize};

#[derive(Clone, Copy)]
pub enum Size {
    Inset {
        max_width: f64,
        max_height: f64,
        margin_x: f64,
        margin_y: f64,
    },
}

impl Size {
    fn frame(self, bounds: NSRect) -> NSRect {
        let area = bounds.size;
        let (width, height) = match self {
            Self::Inset {
                max_width,
                max_height,
                margin_x,
                margin_y,
            } => (
                (area.width - 2.0 * margin_x).max(0.0).min(max_width),
                (area.height - 2.0 * margin_y).max(0.0).min(max_height),
            ),
        };
        rect(
            (area.width - width) / 2.0,
            (area.height - height) / 2.0,
            width,
            height,
        )
    }
}

pub(crate) struct Layout {
    surface: Retained<NSBox>,
    size: Size,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Layout]
    pub(crate) struct Overlay;

    impl Overlay {
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_children(&self, old: NSSize) {
            let _: () = unsafe { msg_send![super(self), resizeSubviewsWithOldSize: old] };
            self.ivars().surface.setFrame(self.ivars().size.frame(self.bounds()));
        }
    }
);

impl Overlay {
    pub fn workspace(m: MainThreadMarker, parent: &NSView, content: &NSView) -> Retained<Self> {
        Self::new(
            m,
            parent,
            content,
            Size::Inset {
                max_width: f64::MAX,
                max_height: f64::MAX,
                margin_x: 15.0,
                margin_y: 15.0,
            },
        )
    }

    pub fn new(
        m: MainThreadMarker,
        parent: &NSView,
        content: &NSView,
        size: Size,
    ) -> Retained<Self> {
        let bounds = parent.bounds();
        let paper = appearance::color(0xfffefa, 0x242923);
        let rule = appearance::color(0xdfe5e1, 0x3a4238);
        let surface = appearance::bordered_surface(m, size.frame(bounds), &paper, &rule, 11.0);
        surface.setContentView(Some(content));
        surface.setWantsLayer(true);
        if let Some(layer) = surface.layer() {
            unsafe {
                let _: () = msg_send![&layer, setCornerRadius: 11.0_f64];
                let _: () = msg_send![&layer, setMasksToBounds: objc2::runtime::Bool::YES];
            }
        }
        let overlay: Retained<Self> = unsafe {
            msg_send![super(m.alloc::<Self>().set_ivars(Layout { surface, size })), initWithFrame: bounds]
        };
        overlay.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let shade = appearance::surface(
            m,
            bounds,
            &NSColor::blackColor().colorWithAlphaComponent(0.50),
        );
        shade.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        overlay.addSubview(&shade);
        overlay.addSubview(&overlay.ivars().surface);
        overlay.setHidden(true);
        parent.addSubview(&overlay);
        overlay
    }
}
