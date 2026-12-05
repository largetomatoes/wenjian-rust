use crate::app::{Controller, button, ns, rect};
use crate::appearance;
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;

pub use crate::mark_color_data::*;

pub fn tint(index: usize, alpha: f64) -> Retained<NSColor> {
    let (_, rgb) = SWATCHES.get(index).unwrap_or(&SWATCHES[0]);
    let value = |shift: u32| f64::from((rgb >> shift) & 255) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(value(16), value(8), value(0), alpha)
}

pub fn palette(owner: &Controller, ordinary: usize, process: usize) -> Retained<NSView> {
    let m = owner.mtm();
    let view = appearance::surface(
        m,
        rect(0.0, 0.0, 242.0, 165.0),
        &appearance::color(0xfcfcf8, 0x242923),
    );
    let ink = appearance::color(0x526267, 0xc8dce0);
    let rule = appearance::color(0x65796b, 0xa4b4a9);
    for (group, y, chosen) in [("普通高亮", 105.0, ordinary), ("过程笔记", 42.0, process)] {
        let is_process = group == "过程笔记";
        let field = NSTextField::labelWithString(&ns(group), m);
        field.setFrame(rect(16.0, y + 30.0, 200.0, 21.0));
        field.setTextColor(Some(&ink));
        view.addSubview(&field);
        for (index, (label, _)) in SWATCHES.iter().enumerate() {
            let frame = rect(16.0 + index as f64 * 34.0, y, 25.0, 25.0);
            let color = tint(index, 1.0);
            let outline = if chosen == index { &*rule } else { &*color };
            let surface = appearance::bordered_surface(m, frame, &color, outline, 12.5);
            view.addSubview(&surface);
            let control = button(
                owner,
                if chosen == index { "✓" } else { "" },
                sel!(chooseMarkColor:),
                surface.bounds(),
            );
            appearance::toolbar_button(&control);
            control.setTag((if is_process { 6 } else { 0 } + index) as isize);
            control.setAccessibilityLabel(Some(&ns(&format!("{group}颜色 · {label}"))));
            control.setToolTip(Some(&ns(label)));
            surface.addSubview(&control);
        }
    }
    let reminder = NSTextField::labelWithString(&ns("分别记住下次标记的颜色"), m);
    reminder.setFrame(rect(16.0, 10.0, 215.0, 20.0));
    reminder.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    reminder.setTextColor(Some(&ink));
    view.addSubview(&reminder);
    view.into_super()
}
