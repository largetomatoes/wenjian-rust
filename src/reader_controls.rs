use objc2::msg_send;
use objc2_app_kit::{NSColor, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

pub(crate) fn contains(rect: NSRect, point: NSPoint) -> bool {
    point.x >= rect.origin.x
        && point.x <= rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y <= rect.origin.y + rect.size.height
}

pub(crate) fn intersects(a: NSRect, b: NSRect) -> bool {
    a.origin.x < b.origin.x + b.size.width
        && a.origin.x + a.size.width > b.origin.x
        && a.origin.y < b.origin.y + b.size.height
        && a.origin.y + a.size.height > b.origin.y
}

pub(crate) fn place_toolbar(anchor: NSRect, pane: NSRect, size: NSSize) -> NSPoint {
    let left = pane.origin.x + 8.0;
    let bottom = pane.origin.y + 8.0;
    let right = (pane.origin.x + pane.size.width - size.width - 8.0).max(left);
    let top = (pane.origin.y + pane.size.height - size.height - 8.0).max(bottom);
    let beside = anchor.origin.x + anchor.size.width + 9.0;
    if beside >= left && beside <= right {
        return NSPoint::new(
            beside,
            (anchor.origin.y + (anchor.size.height - size.height) / 2.0).clamp(bottom, top),
        );
    }
    let x = (anchor.origin.x + (anchor.size.width - size.width) / 2.0).clamp(left, right);
    let below = anchor.origin.y - size.height - 8.0;
    let above = anchor.origin.y + anchor.size.height + 8.0;
    NSPoint::new(
        x,
        if below >= bottom { below } else { above }.clamp(bottom, top),
    )
}

pub(crate) fn shadow(view: &NSView) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        unsafe {
            let black = NSColor::blackColor().CGColor();
            let _: () = msg_send![&layer,setShadowColor:&*black];
            let _: () = msg_send![&layer,setShadowOpacity:0.12_f32];
            let _: () = msg_send![&layer,setShadowRadius:7.0_f64];
            let _: () = msg_send![&layer,setShadowOffset:NSSize::new(0.0,-2.0)];
        }
    }
}
