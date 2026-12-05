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

pub fn toolbar_button(button: &NSButton) {
    button.setBezelStyle(NSBezelStyle::AccessoryBarAction);
    button.setBordered(false);
    button.setFont(Some(&NSFont::systemFontOfSize(13.0)));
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
