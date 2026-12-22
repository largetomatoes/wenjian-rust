use crate::app::{Controller, button, ns, rect};
use crate::appearance;
use crate::plugins::{IMPORT, INSTALL, MANAGE_BUILTIN, Tile};
use crate::reading_shelf_rail::ShelfList;
use crate::workspace_overlay::{Overlay, Size};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSSize};
use std::cell::Cell;

const MARGIN: f64 = 22.0;
const HEADER: f64 = 66.0;
const TILE_HEIGHT: f64 = 78.0;
const GAP: f64 = 10.0;
const GRID_TOP: f64 = 17.0;
const GRID_BOTTOM: f64 = 18.0;

fn columns(width: f64) -> usize {
    match width {
        760.0.. => 4,
        484.0.. => 3,
        310.0.. => 2,
        _ => 1,
    }
}

struct GridLayout {
    scroll: Retained<NSScrollView>,
    document: Retained<ShelfList>,
    tiles: Vec<Retained<NSBox>>,
    width_and_height: Cell<Option<NSSize>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = GridLayout]
    struct Grid;

    impl Grid {
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize(&self, _previous: NSSize) {
            self.reflow();
        }
    }
);

impl Grid {
    fn new(m: MainThreadMarker, tiles: Vec<Retained<NSBox>>, height: f64) -> Retained<Self> {
        let frame = rect(0.0, 0.0, 880.0, height);
        let scroll = NSScrollView::initWithFrame(m.alloc(), frame);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        let document = ShelfList::new(m, frame.size);
        for tile in &tiles {
            document.addSubview(tile);
        }
        scroll.setDocumentView(Some(&document));
        let grid: Retained<Self> = unsafe {
            msg_send![super(m.alloc::<Self>().set_ivars(GridLayout {
                scroll, document, tiles, width_and_height: Cell::new(None)
            })), initWithFrame: frame]
        };
        grid.addSubview(&grid.ivars().scroll);
        grid.reflow();
        grid
    }

    fn reflow(&self) {
        let bounds = self.bounds();
        let layout = self.ivars();
        if layout.width_and_height.replace(Some(bounds.size)) == Some(bounds.size) {
            return;
        }
        let clip = layout.scroll.contentView();
        let previous_y = clip.bounds().origin.y;
        layout.scroll.setFrame(bounds);
        let viewport = clip.bounds().size;
        let width = (viewport.width - 2.0 * MARGIN).max(1.0);
        let columns = columns(width);
        let cell = ((width - (columns - 1) as f64 * GAP) / columns as f64).floor();
        let height = grid_height(layout.tiles.len(), columns).max(viewport.height);
        layout
            .document
            .setFrameSize(NSSize::new(viewport.width, height));
        for (index, tile) in layout.tiles.iter().enumerate() {
            tile.setFrame(rect(
                MARGIN + (index % columns) as f64 * (cell + GAP),
                GRID_TOP + (index / columns) as f64 * (TILE_HEIGHT + GAP),
                cell,
                TILE_HEIGHT,
            ));
        }
        clip.scrollToPoint(NSPoint::new(
            0.0,
            previous_y.clamp(0.0, (height - viewport.height).max(0.0)),
        ));
        layout.scroll.reflectScrolledClipView(&clip);
    }
}

fn grid_height(count: usize, columns: usize) -> f64 {
    let rows = count.div_ceil(columns).max(1);
    GRID_TOP + rows as f64 * TILE_HEIGHT + (rows - 1) as f64 * GAP + GRID_BOTTOM
}

fn label(
    m: MainThreadMarker,
    text: &str,
    size: f64,
    color: &NSColor,
    frame: objc2_foundation::NSRect,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&ns(text), m);
    label.setFrame(frame);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    label.setTextColor(Some(color));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label
}

fn icon(
    m: MainThreadMarker,
    name: &str,
    frame: objc2_foundation::NSRect,
    tint: &NSColor,
) -> Retained<NSImageView> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None);
    let view = NSImageView::initWithFrame(m.alloc(), frame);
    view.setImage(image.as_deref());
    view.setContentTintColor(Some(tint));
    view.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    view
}

fn card(owner: &Controller, item: &Tile) -> Retained<NSBox> {
    use NSAutoresizingMaskOptions as A;
    let m = owner.mtm();
    let tile = appearance::bordered_surface(
        m,
        rect(0.0, 0.0, 198.0, TILE_HEIGHT),
        &appearance::color(0xfffefa, 0x2c352e),
        &appearance::color(0xdce5db, 0x414e43),
        9.0,
    );
    let title_color = appearance::color(0x354e4f, 0xd7e6da);
    let detail_color = appearance::color(0x63766d, 0xa7b8ad);
    let accent = appearance::color(0x516d57, 0xb6d0b4);
    let badge = appearance::bordered_surface(
        m,
        rect(11.0, 30.0, 33.0, 33.0),
        &appearance::color(0xe9efe6, 0x394e3d),
        &NSColor::clearColor(),
        8.0,
    );
    let symbol = if item.action == MANAGE_BUILTIN {
        "archivebox"
    } else {
        "puzzlepiece.extension"
    };
    badge.addSubview(&icon(m, symbol, rect(7.5, 7.5, 18.0, 18.0), &accent));
    tile.addSubview(&badge);
    let name = label(
        m,
        &item.title,
        13.0,
        &title_color,
        rect(53.0, 49.0, 121.0, 18.0),
    );
    name.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    let detail = label(
        m,
        &item.detail,
        11.0,
        &detail_color,
        rect(53.0, 31.0, 121.0, 16.0),
    );
    let status = if item.enabled {
        "已启用"
    } else {
        "已停用"
    };
    let state = label(
        m,
        status,
        10.5,
        if item.enabled { &accent } else { &detail_color },
        rect(53.0, 12.0, 121.0, 15.0),
    );
    for field in [&name, &detail, &state] {
        field.setAutoresizingMask(A::ViewWidthSizable);
        tile.addSubview(field);
    }
    let arrow = icon(
        m,
        "chevron.right",
        rect(179.0, 31.0, 9.0, 14.0),
        &detail_color,
    );
    arrow.setAutoresizingMask(A::ViewMinXMargin);
    tile.addSubview(&arrow);
    let open = button(owner, "", sel!(openNativePlugins:), tile.bounds());
    appearance::toolbar_button(&open);
    open.setAccessibilityLabel(Some(&ns(&format!("{}，{}", item.title, status))));
    open.setToolTip(Some(&ns(&item.title)));
    open.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
    open.setTag(item.action);
    tile.addSubview(&open);
    tile
}

pub(crate) fn show(owner: &Controller, host: &NSView, items: &[Tile]) -> Retained<Overlay> {
    use NSAutoresizingMaskOptions as A;
    let m = owner.mtm();
    let max_width: f64 = if items.len() < 4 { 660.0 } else { 880.0 };
    let actual_width = (host.bounds().size.width - 46.0).min(max_width);
    let height =
        (HEADER + grid_height(items.len(), columns(actual_width - 2.0 * MARGIN))).min(492.0);
    let content = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 880.0, height));
    let backdrop = appearance::surface(m, content.bounds(), &appearance::color(0xf7f8f3, 0x262e28));
    backdrop.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
    content.addSubview(&backdrop);
    let ink = appearance::color(0x3d5653, 0xd1e2da);
    let header = appearance::surface(
        m,
        rect(0.0, height - HEADER, 880.0, HEADER),
        &appearance::color(0xfffefa, 0x2a322c),
    );
    header.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
    header.addSubview(&icon(
        m,
        "puzzlepiece.extension",
        rect(23.0, 24.0, 19.0, 19.0),
        &ink,
    ));
    let title = label(m, "插件", 20.0, &ink, rect(52.0, 20.0, 124.0, 27.0));
    title.setFont(Some(&NSFont::boldSystemFontOfSize(20.0)));
    header.addSubview(&title);

    let add = button(
        owner,
        "从文件安装",
        sel!(openNativePlugins:),
        rect(730.0, 18.0, 102.0, 29.0),
    );
    appearance::toolbar_button(&add);
    appearance::add_icon(&add, "plus");
    add.setContentTintColor(Some(&ink));
    add.setTag(INSTALL);
    let button_fill = appearance::bordered_surface(
        m,
        add.frame(),
        &appearance::color(0xe9efe6, 0x394b3e),
        &appearance::color(0xdbe5d9, 0x465b49),
        6.0,
    );
    button_fill.setAutoresizingMask(A::ViewMinXMargin);
    header.addSubview(&button_fill);
    add.setAutoresizingMask(A::ViewMinXMargin);
    header.addSubview(&add);
    let import = button(
        owner,
        "导入原版",
        sel!(openNativePlugins:),
        rect(646.0, 18.0, 78.0, 29.0),
    );
    appearance::toolbar_button(&import);
    import.setTag(IMPORT);
    import.setAutoresizingMask(A::ViewMinXMargin);
    header.addSubview(&import);
    let market = button(
        owner,
        "插件市场",
        sel!(openPluginMarket:),
        rect(557.0, 18.0, 82.0, 29.0),
    );
    appearance::toolbar_button(&market);
    market.setAutoresizingMask(A::ViewMinXMargin);
    header.addSubview(&market);
    let close = button(
        owner,
        "",
        sel!(closeWorkspacePreference:),
        rect(840.0, 18.0, 29.0, 29.0),
    );
    appearance::toolbar_button(&close);
    appearance::add_icon(&close, "xmark");
    close.setAccessibilityLabel(Some(&ns("关闭插件")));
    close.setKeyEquivalent(&ns("\u{1b}"));
    close.setAutoresizingMask(A::ViewMinXMargin);
    header.addSubview(&close);
    let line = appearance::surface(
        m,
        rect(0.0, 0.0, 880.0, 1.0),
        &appearance::color(0xdce5db, 0x414e43),
    );
    line.setAutoresizingMask(A::ViewWidthSizable);
    header.addSubview(&line);
    content.addSubview(&header);

    let grid = Grid::new(
        m,
        items.iter().map(|item| card(owner, item)).collect(),
        height - HEADER,
    );
    grid.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
    content.addSubview(&grid);
    Overlay::new(
        m,
        host,
        &content,
        Size::Inset {
            max_width,
            max_height: height,
            margin_x: 23.0,
            margin_y: 24.0,
        },
    )
}
