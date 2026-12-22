use crate::{
    app::{Controller, button, ns, rect},
    appearance,
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, rc::Retained,
    sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSBox, NSButton, NSButtonType, NSCellImagePosition,
    NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSImage, NSPopUpButton,
    NSResponder, NSSplitView, NSView,
};
use objc2_foundation::{NSRect, NSSize};
use objc2_pdf_kit::PDFDisplayMode;
use std::cell::{Cell, RefCell};

pub(crate) const HEIGHT: f64 = 96.0;
pub(crate) fn header_paper() -> Retained<NSColor> {
    appearance::color(0xfffefa, 0x252824)
}
pub(crate) fn note_paper() -> Retained<NSColor> {
    appearance::color(0xfafaf6, 0x272b25)
}
pub(crate) fn stage() -> Retained<NSColor> {
    appearance::color(0xe6e9e6, 0x303832)
}
pub(crate) fn ink() -> Retained<NSColor> {
    appearance::color(0x334e59, 0xd7e0d5)
}
pub(crate) fn muted() -> Retained<NSColor> {
    appearance::color(0x607578, 0xadb8a9)
}
pub(crate) fn rule() -> Retained<NSColor> {
    appearance::color(0xdce2da, 0x424a3f)
}
pub(crate) fn active() -> Retained<NSColor> {
    appearance::color(0xe4ece2, 0x384b3c)
}

define_class!(
    #[unsafe(super(NSSplitView, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    pub(crate) struct ReadingSplit;
    impl ReadingSplit {
        #[unsafe(method(drawDividerInRect:))]
        fn draw_divider(&self, frame: NSRect) {
            if self.arrangedSubviews().iter().filter(|view| !view.isHidden()).count() > 1 {
                let _: () = unsafe { msg_send![super(self), drawDividerInRect: frame] };
            }
        }
    }
);

impl ReadingSplit {
    pub fn new(m: MainThreadMarker, frame: NSRect) -> Retained<NSSplitView> {
        let view: Retained<Self> =
            unsafe { msg_send![super(m.alloc::<Self>().set_ivars(())), initWithFrame: frame] };
        view.into_super()
    }
}

#[derive(Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PdfLayout {
    Single,
    Continuous,
    Facing,
}

impl PdfLayout {
    pub fn mode(self) -> PDFDisplayMode {
        match self {
            Self::Single => PDFDisplayMode::SinglePage,
            Self::Continuous => PDFDisplayMode::SinglePageContinuous,
            Self::Facing => PDFDisplayMode::TwoUp,
        }
    }

    pub fn from_tag(tag: isize) -> Self {
        match tag {
            1 => Self::Continuous,
            2 => Self::Facing,
            _ => Self::Single,
        }
    }
}

pub(crate) struct PdfLayouts {
    pub view: Retained<NSBox>,
    options: [(PdfLayout, Retained<NSBox>, Retained<NSButton>); 3],
}

impl PdfLayouts {
    pub fn new(owner: &Controller) -> Self {
        let m = owner.mtm();
        let view = appearance::bordered_surface(
            m,
            rect(0.0, 0.0, 126.0, 26.0),
            &appearance::color(0xffffff, 0x2e3630),
            &rule(),
            7.0,
        );
        view.setAccessibilityLabel(Some(&ns("PDF 阅读布局")));
        let options = [("单页", 0), ("双页", 2), ("连续", 1)].map(|(name, tag)| {
            let face = appearance::bordered_surface(
                m,
                rect(0.0, 0.0, 40.0, 24.0),
                &NSColor::clearColor(),
                &NSColor::clearColor(),
                5.0,
            );
            let choice = button(owner, name, sel!(selectPdfLayout:), face.bounds());
            appearance::toolbar_button(&choice);
            choice.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            choice.setButtonType(NSButtonType::OnOff);
            choice.setTag(tag);
            choice.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
            face.addSubview(&choice);
            view.addSubview(&face);
            (PdfLayout::from_tag(tag), face, choice)
        });
        let layouts = Self { view, options };
        layouts.select(PdfLayout::Single);
        layouts
    }

    pub fn select(&self, layout: PdfLayout) {
        for (option, face, button) in &self.options {
            let selected = *option == layout;
            let (fill, tint) = if selected {
                (active(), appearance::color(0x3b574d, 0xcfdece))
            } else {
                (NSColor::clearColor(), muted())
            };
            face.setFillColor(&fill);
            button.setContentTintColor(Some(&tint));
            button.setState(if selected {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Role {
    Shelf,
    Title,
    Color,
    Search,
    Compare,
    Board,
    ProcessNotes,
    More,
    Exit,
    Previous,
    Next,
    Page,
    PageTotal,
    EpubPage,
    EpubKind,
    Modes,
    Zoom,
    PdfChapter,
    EpubChapter,
    Appearance,
    Ocr,
}
pub(crate) struct Layout {
    controls: RefCell<Vec<(Role, Retained<NSView>)>>,
    comparing: Cell<bool>,
    epub: Cell<bool>,
    density: Cell<Option<(bool, bool, bool, bool, bool)>>,
}

define_class!(
    #[unsafe(super(NSView,NSResponder))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Layout]
    pub(crate) struct Header;
    impl Header {
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize(&self,previous:NSSize) {
            let _:()=unsafe{msg_send![super(self),resizeSubviewsWithOldSize:previous]};
            self.arrange();
        }
    }
);

impl Header {
    pub(crate) fn new(m: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        unsafe {
            msg_send![super(m.alloc::<Self>().set_ivars(Layout{
            controls:RefCell::new(Vec::new()),comparing:Cell::new(false),epub:Cell::new(false),density:Cell::new(None),
        })),initWithFrame:frame]
        }
    }
    pub(crate) fn bind(&self, items: &[(Role, &NSView)]) {
        for &(role, view) in items {
            self.ivars()
                .controls
                .borrow_mut()
                .push((role, view.retain()));
        }
        self.arrange();
    }
    pub(crate) fn set_comparing(&self, on: bool) {
        self.ivars().comparing.set(on);
        self.ivars().density.set(None);
        self.arrange();
    }
    pub(crate) fn set_epub(&self, on: bool) {
        if self.ivars().epub.replace(on) != on {
            self.arrange();
        }
    }
    fn arrange(&self) {
        let width = self.bounds().size.width;
        let compact = width < 655.0;
        let narrow = width < 418.0;
        let tight = width < 350.0;
        let label_color = width >= 760.0;
        let label_board = width >= 500.0;
        let label_exit = width >= 535.0;
        let label_process = width >= 720.0;
        let small = width < 505.0;
        let epub = self.ivars().epub.get();
        let epub_field = if narrow { 62.0 } else { 78.0 };
        let epub_left = if narrow { 34.0 } else { 45.0 };
        let epub_kind = epub_left + epub_field + 5.0;
        let epub_next = epub_kind + 34.0;
        let first = 61.0;
        let nav = 12.0;
        let nav_height = 28.0;
        let centered = |height: f64| nav + (nav_height - height) / 2.0;
        let gap = if tight {
            2.0
        } else if compact {
            3.0
        } else {
            8.0
        };
        let actions = if tight {
            [22.0, 22.0, 22.0, 22.0, 18.0, 22.0]
        } else if narrow {
            [22.0, 27.0, 27.0, 27.0, 22.0, 26.0]
        } else if compact {
            [
                30.0,
                if label_board { 86.0 } else { 36.0 },
                32.0,
                32.0,
                26.0,
                if label_exit { 72.0 } else { 34.0 },
            ]
        } else {
            [
                32.0,
                86.0,
                if label_process { 86.0 } else { 32.0 },
                66.0,
                34.0,
                72.0,
            ]
        };
        let room = actions.iter().sum::<f64>() + gap * (actions.len() - 1) as f64;
        let dock = width - if narrow { 6.0 } else { 16.0 } - room;
        let title_x = if label_color {
            124.0
        } else if narrow {
            62.0
        } else {
            69.0
        };
        let ocr_x = width - if narrow { 28.0 } else { 43.0 };
        let zoom_x = if narrow {
            193.0
        } else if small {
            230.0
        } else {
            292.0
        };
        let zoom_width: f64 = if narrow {
            if width >= 350.0 { 112.0 } else { 48.0 }
        } else if small {
            116.0
        } else {
            151.0
        };
        let density = (compact, label_color, label_board, label_exit, label_process);
        let changed = self.ivars().density.replace(Some(density)) != Some(density);
        for (role, view) in self.ivars().controls.borrow().iter() {
            let action = match role {
                Role::Search => Some(0),
                Role::Board => Some(1),
                Role::ProcessNotes => Some(2),
                Role::Compare => Some(3),
                Role::More => Some(4),
                Role::Exit => Some(5),
                _ => None,
            };
            if let Some(i) = action {
                let x = dock + actions[..i].iter().map(|w| *w + gap).sum::<f64>();
                let frame = rect(x, first - 5.0, actions[i], 30.0);
                view.setFrame(frame);
                if let Some(button) = layout_button(view) {
                    if view.downcast_ref::<NSBox>().is_some() {
                        let inset = if matches!(role, Role::Board) && label_board {
                            8.0
                        } else {
                            1.0
                        };
                        button.setFrame(rect(inset, 1.0, actions[i] - 2.0 * inset, 28.0));
                    }
                    if changed {
                        match role {
                            Role::Board => {
                                icon_caption(&button, if label_board { "写笔记" } else { "" });
                                button.setAlignment(objc2_app_kit::NSTextAlignment::Center);
                            }
                            Role::ProcessNotes => {
                                icon_caption(&button, if label_process { "过程笔记" } else { "" })
                            }
                            Role::Compare => icon_caption(
                                &button,
                                if compact {
                                    ""
                                } else if self.ivars().comparing.get() {
                                    "结束对照"
                                } else {
                                    "对照"
                                },
                            ),
                            Role::Exit => {
                                let image = if !label_exit {
                                    NSImage::imageWithSystemSymbolName_accessibilityDescription(
                                        &ns("xmark"),
                                        None,
                                    )
                                } else {
                                    None
                                };
                                button.setImage(image.as_deref());
                                button.setTitle(&ns(if label_exit { "退出阅读" } else { "" }));
                                button.setImagePosition(if label_exit {
                                    NSCellImagePosition::NoImage
                                } else {
                                    NSCellImagePosition::ImageOnly
                                });
                            }
                            _ => {}
                        }
                    }
                }
                continue;
            }
            let frame = match role {
                Role::Color => {
                    let width = if label_color { 57.0 } else { 30.0 };
                    if let Some(button) = layout_button(view) {
                        button.setFrame(rect(0.0, 0.0, width, 30.0));
                        if changed {
                            button.setTitle(&ns(if label_color { "颜色" } else { "" }));
                        }
                    }
                    rect(
                        if label_color { 21.0 } else { 7.0 },
                        first - 5.0,
                        width,
                        30.0,
                    )
                }
                Role::Shelf => rect(
                    if label_color {
                        83.0
                    } else if narrow {
                        34.0
                    } else {
                        37.0
                    },
                    first - 5.0,
                    if narrow { 28.0 } else { 33.0 },
                    30.0,
                ),
                Role::Title => rect(title_x, first - 4.0, (dock - title_x - 10.0).max(1.0), 28.0),
                Role::Previous => rect(8.0, nav, if small { 22.0 } else { 32.0 }, nav_height),
                Role::Next if epub => rect(epub_next, nav, 27.0, nav_height),
                Role::Next => rect(
                    if narrow {
                        78.0
                    } else if small {
                        94.0
                    } else {
                        118.0
                    },
                    nav,
                    if small { 22.0 } else { 32.0 },
                    nav_height,
                ),
                Role::EpubPage => rect(epub_left, centered(24.0), epub_field, 24.0),
                Role::EpubKind => rect(epub_kind, centered(20.0), 33.0, 20.0),
                Role::Page => rect(
                    if small { 30.0 } else { 49.0 },
                    centered(21.0),
                    if narrow { 24.0 } else { 32.0 },
                    21.0,
                ),
                Role::PageTotal => rect(
                    if narrow {
                        54.0
                    } else if small {
                        62.0
                    } else {
                        82.0
                    },
                    centered(21.0),
                    if narrow { 24.0 } else { 35.0 },
                    21.0,
                ),
                Role::Modes => {
                    let (x, span) = if narrow {
                        (100.0, 90.0)
                    } else if small {
                        (119.0, 106.0)
                    } else {
                        (160.0, 126.0)
                    };
                    if let Some(group) = view.downcast_ref::<NSBox>().and_then(NSBox::contentView) {
                        for (index, face) in group.subviews().iter().enumerate() {
                            let w = (span - 4.0) / 3.0;
                            face.setFrame(rect(1.0 + index as f64 * (w + 1.0), 1.0, w, 24.0));
                        }
                    }
                    rect(x, centered(26.0), span, 26.0)
                }
                Role::Zoom => {
                    let side = if narrow {
                        20.0
                    } else if small {
                        25.0
                    } else {
                        32.0
                    };
                    let mini = zoom_width < 70.0;
                    let middle = (zoom_width - 2.0 * side - 4.0).max(4.0);
                    for child in view.subviews() {
                        if child.downcast_ref::<NSBox>().is_some() {
                            child.setHidden(mini);
                            child.setFrame(rect(side + 2.0, 0.0, middle, 27.0));
                            continue;
                        }
                        if let Some(menu) = child.downcast_ref::<NSPopUpButton>() {
                            menu.setHidden(mini);
                            menu.setFrame(rect(side + 3.0, 0.0, middle - 2.0, 27.0));
                            for (index, title) in (if small {
                                ["适宽", "整页"]
                            } else {
                                ["适合宽度", "适合页面"]
                            })
                            .into_iter()
                            .enumerate()
                            {
                                if let Some(item) = menu.itemAtIndex(index as isize) {
                                    let title = ns(title);
                                    if *item.title() != *title {
                                        item.setTitle(&title);
                                    }
                                }
                            }
                            continue;
                        }
                        if let Some(button) = child.downcast_ref::<NSButton>() {
                            let x = if button.tag() == -1 {
                                0.0
                            } else {
                                zoom_width - side
                            };
                            button.setFrame(rect(x, 0.0, side, 27.0));
                        } else {
                            child.setFrame(rect(side + 2.0, 0.0, middle, 27.0));
                        }
                    }
                    rect(zoom_x, centered(27.0), zoom_width, 27.0)
                }
                Role::PdfChapter => {
                    let x = zoom_x + zoom_width + 3.0;
                    let w = (ocr_x - x - 2.0).clamp(0.0, 124.0);
                    if w < 54.0 {
                        rect(-180.0, nav, 110.0, 26.0)
                    } else {
                        rect(x, centered(26.0), w, 26.0)
                    }
                }
                Role::Appearance => {
                    view.setHidden(!epub);
                    rect((width - 54.0).max(0.0), centered(28.0), 44.0, 28.0)
                }
                Role::EpubChapter => {
                    let x = epub_next + 33.0;
                    rect(
                        x,
                        centered(26.0),
                        (width - x - 60.0).clamp(0.0, 360.0),
                        26.0,
                    )
                }
                Role::Ocr => rect(ocr_x, centered(27.0), 25.0, 27.0),
                _ => continue,
            };
            view.setFrame(frame);
        }
    }
}

fn layout_button(view: &NSView) -> Option<Retained<NSButton>> {
    view.downcast_ref::<NSButton>()
        .map(|button| button.retain())
        .or_else(|| {
            view.downcast_ref::<NSBox>()?
                .contentView()?
                .subviews()
                .iter()
                .find_map(|view| view.downcast::<NSButton>().ok())
        })
}

fn icon_caption(button: &NSButton, title: &str) {
    button.setTitle(&ns(title));
    button.setImagePosition(if title.is_empty() {
        NSCellImagePosition::ImageOnly
    } else {
        NSCellImagePosition::ImageLeft
    });
}

/// Keeping the shelf open reduces the available width of this split only.
pub(crate) fn reader_split_limits(width: f64) -> (f64, f64) {
    let upper = (width - 248.0).max(0.0);
    let lower = 320.0_f64.min(upper);
    (lower, upper)
}

#[cfg(test)]
mod tests {
    use super::reader_split_limits;
    #[test]
    fn compact_workspace_preserves_both_panes() {
        let (lo, hi) = reader_split_limits(571.0);
        assert!(hi >= lo && lo >= 310.0 && 571.0 - hi >= 248.0);
    }
}
