use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSRect, NSString};
use std::ptr::NonNull;

fn rgb(value: u32) -> Retained<NSColor> {
    let component = |shift: u32| f64::from((value >> shift) & 255) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(component(16), component(8), component(0), 1.0)
}

pub fn color(light: u32, dark: u32) -> Retained<NSColor> {
    let light = rgb(light);
    let dark = rgb(dark);
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    let provider = RcBlock::new(move |appearance: NonNull<NSAppearance>| {
        let dark_mode = unsafe { appearance.as_ref() }
            .bestMatchFromAppearancesWithNames(&names)
            .is_some_and(|name| &*name == unsafe { NSAppearanceNameDarkAqua });
        let color = if dark_mode { &dark } else { &light };
        // The provider owns both colors for the lifetime of the copied block.
        NonNull::new(Retained::as_ptr(color).cast_mut()).unwrap()
    });
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}

pub fn surface(m: MainThreadMarker, frame: NSRect, fill: &NSColor) -> Retained<NSBox> {
    let view = NSBox::initWithFrame(m.alloc(), frame);
    view.setBoxType(NSBoxType::Custom);
    view.setTitlePosition(NSTitlePosition::NoTitle);
    view.setBorderWidth(0.0);
    view.setContentViewMargins(objc2_foundation::NSSize::ZERO);
    view.setFillColor(fill);
    view
}

pub fn action_ink() -> Retained<NSColor> {
    color(0x395e4b, 0xbddac6)
}

pub fn action_fill() -> Retained<NSColor> {
    color(0xe2ebe1, 0x364b3d)
}

pub fn toolbar_button(button: &NSButton) {
    button.setBezelStyle(NSBezelStyle::AccessoryBarAction);
    button.setBordered(false);
    button.setFont(Some(&NSFont::systemFontOfSize(13.0)));
}

// Native hover tracking avoids per-frame polling in the reader.
pub fn reader_action(button: &NSButton) {
    toolbar_button(button);
    button.setBordered(true);
    button.setShowsBorderOnlyWhileMouseInside(true);
}

pub fn toolbar_toggle(button: &NSButton) {
    toolbar_button(button);
    button.setBordered(true);
    button.setBezelStyle(NSBezelStyle::AccessoryBar);
    button.setButtonType(NSButtonType::OnOff);
}

pub fn quiet_menu(menu: &NSPopUpButton) {
    menu.setBordered(false);
    menu.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    menu.setContentTintColor(Some(&color(0x506873, 0xc8dce0)));
}

pub fn bordered_surface(
    m: MainThreadMarker,
    frame: NSRect,
    fill: &NSColor,
    border: &NSColor,
    radius: f64,
) -> Retained<NSBox> {
    let view = surface(m, frame, fill);
    view.setBorderWidth(1.0);
    view.setBorderColor(border);
    view.setCornerRadius(radius);
    view
}

pub fn add_icon(button: &NSButton, symbol: &str) {
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(symbol),
        None,
    ) {
        button.setImage(Some(&image));
        button.setImagePosition(NSCellImagePosition::ImageLeft);
    }
}

/// A centered, non-interactive placeholder for empty scroll views.
pub fn empty_page(
    m: MainThreadMarker, frame: NSRect, symbol: &str, title: &str, hint: &str,
) -> Retained<NSView> {
    use NSAutoresizingMaskOptions as A;
    let page = NSView::initWithFrame(m.alloc(), NSRect::new(Default::default(), frame.size));
    page.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
    let center = frame.size.height / 2.0;
    let margins = A::ViewMinYMargin | A::ViewMaxYMargin;
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(symbol), None,
    ) {
        let icon = NSImageView::imageViewWithImage(&image, m);
        icon.setFrame(crate::app::rect(frame.size.width / 2.0 - 14., center + 16., 28., 28.));
        icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        icon.setContentTintColor(Some(&color(0x718a78, 0xa1b7a6)));
        icon.setAutoresizingMask(margins | A::ViewMinXMargin | A::ViewMaxXMargin);
        page.addSubview(&icon);
    }
    for (text, offset, size, ink) in [
        (title, -16., 15., action_ink()),
        (hint, -42., 12., color(0x5f7167, 0xafc1b6)),
    ] {
        let label = NSTextField::labelWithString(&NSString::from_str(text), m);
        label.setFrame(crate::app::rect(8., center + offset, frame.size.width - 16., 22.));
        label.setFont(Some(&NSFont::systemFontOfSize(size)));
        label.setTextColor(Some(&ink));
        label.setAlignment(NSTextAlignment::Center);
        label.setAutoresizingMask(margins | A::ViewWidthSizable);
        page.addSubview(&label);
    }
    page
}
