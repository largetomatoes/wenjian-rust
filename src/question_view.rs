use crate::app::{Controller, button, ns, popup, rect};
use crate::autosave::Autosave;
use crate::question_detail_flow::{self, Flow, Row};
use crate::question_excerpt_view;
use crate::question_excerpts::Excerpt;
use crate::questions::{NewRecord, QuestionDraft, QuestionVersion, tree, tree_for_page};
use crate::store::{Result, Store};
use crate::{appearance, cross, cross_layout, cross_picker, workspace_overlay};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject, sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

struct Drawing {
    branches: RefCell<Vec<cross_layout::Edge>>,
    bands: RefCell<Vec<NSRect>>,
    junctions: RefCell<Vec<(i64, NSPoint)>>,
    band_background: Retained<NSColor>,
    cards: RefCell<Vec<(i64, NSRect, CardStyle)>>,
    selected: Cell<Option<i64>>,
    focused: Cell<Option<i64>>,
    drag: Cell<Option<(NSPoint, NSPoint)>>,
    tree: Retained<NSColor>,
    crossed: Retained<NSColor>,
    regular_face: Retained<NSColor>,
    answer_face: Retained<NSColor>,
    root_face: Retained<NSColor>,
    cross_face: Retained<NSColor>,
}

enum CardStyle {
    Root,
    Question,
    Answer,
    Cross,
    Badge,
}

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Drawing]
    struct Canvas;

    impl Canvas {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_focus(&self) -> bool { true }

        #[unsafe(method(mouseDown:))]
        fn begin_pan(&self, event: &NSEvent) {
            if let Some(scroll) = self.enclosingScrollView() {
                if let Some(window) = self.window() { window.makeFirstResponder(Some(self)); }
                self.ivars().drag.set(Some((event.locationInWindow(), scroll.contentView().bounds().origin)));
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn pan(&self, event: &NSEvent) {
            if let (Some((start, bounds)),Some(scroll)) = (self.ivars().drag.get(),self.enclosingScrollView()) {
                let point = event.locationInWindow();
                let zoom = scroll.magnification();
                let clip = scroll.contentView();
                clip.scrollToPoint(NSPoint::new(bounds.x - (point.x-start.x)/zoom, bounds.y + (point.y-start.y)/zoom));
                scroll.reflectScrolledClipView(&clip);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn end_pan(&self, _event: &NSEvent) {
            self.ivars().drag.set(None);
        }

        #[unsafe(method(keyDown:))]
        fn key_pan(&self, event: &NSEvent) {
            let movement = match event.keyCode() { 123 => (-45.0,0.0), 124 => (45.0,0.0), 125 => (0.0,45.0), 126 => (0.0,-45.0), _ => (0.0,0.0) };
            if movement != (0.0,0.0) && let Some(scroll) = self.enclosingScrollView() {
                let clip = scroll.contentView();
                let from = clip.bounds().origin;
                clip.scrollToPoint(NSPoint::new(from.x + movement.0, from.y + movement.1));
                scroll.reflectScrolledClipView(&clip);
            } else {
                let _: () = unsafe { msg_send![super(self), keyDown: event] };
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, dirty: NSRect) {
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
            self.ivars().band_background.setFill();
            for &band in self.ivars().bands.borrow().iter() {
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(band, 11.0, 11.0).fill();
            }
            let selected = self.ivars().focused.get();
            for edge in self.ivars().branches.borrow().iter() {
                let (from, to) = (edge.from, edge.to);
                let right = from.x.max(to.x).max(edge.gutter.unwrap_or(from.x));
                if from.x.min(to.x) > dirty.origin.x + dirty.size.width || right < dirty.origin.x
                    || from.y.min(to.y) > dirty.origin.y + dirty.size.height || from.y.max(to.y) < dirty.origin.y
                { continue; }
                let lines = NSBezierPath::bezierPath();
                let focus = edge.cross.is_some() && edge.cross == selected;
                let color = if edge.cross.is_some() { &self.ivars().crossed } else { &self.ivars().tree };
                let alpha = if focus { 1.0 } else if edge.dashed { 0.43 } else { 0.9 };
                color.colorWithAlphaComponent(alpha).setStroke();
                lines.setLineWidth(if focus { 2.0 } else { 1.25 });
                if edge.dashed {
                    let dash = [4.0, 4.0];
                    unsafe { lines.setLineDash_count_phase(dash.as_ptr(), 2, 0.0) };
                }
                let middle = edge.gutter.unwrap_or((from.x + to.x) / 2.0);
                lines.moveToPoint(from);
                if edge.dashed {
                    lines.lineToPoint(to);
                } else if edge.cross.is_some() {
                    lines.lineToPoint(NSPoint::new(middle, from.y));
                    lines.lineToPoint(NSPoint::new(middle, to.y));
                    lines.lineToPoint(to);
                } else {
                    lines.curveToPoint_controlPoint1_controlPoint2(
                        to, NSPoint::new(middle, from.y), NSPoint::new(middle, to.y),
                    );
                }
                lines.stroke();
            }
            for &(id, point) in self.ivars().junctions.borrow().iter() {
                self.ivars().crossed.colorWithAlphaComponent(if Some(id)==selected {0.92} else {0.58}).setFill();
                NSBezierPath::bezierPathWithOvalInRect(rect(point.x-3.0,point.y-3.0,6.0,6.0)).fill();
            }
            let drawing = self.ivars();
            for (id, frame, style) in drawing.cards.borrow().iter() {
                if frame.origin.x >= dirty.origin.x + dirty.size.width
                    || frame.origin.x + frame.size.width <= dirty.origin.x
                    || frame.origin.y >= dirty.origin.y + dirty.size.height
                    || frame.origin.y + frame.size.height <= dirty.origin.y
                { continue; }
                let active = drawing.selected.get() == Some(*id);
                let (face, stroke, radius) = match style {
                    CardStyle::Question => (&drawing.regular_face, &drawing.tree, 10.0),
                    CardStyle::Root => (&drawing.root_face, &drawing.tree, 10.0),
                    CardStyle::Answer => (&drawing.answer_face, &drawing.tree, 10.0),
                    CardStyle::Cross => (&drawing.cross_face, &drawing.crossed, 10.0),
                    CardStyle::Badge => (&drawing.cross_face, &drawing.crossed, 15.0),
                };
                let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*frame, radius, radius);
                if active {
                    stroke.colorWithAlphaComponent(0.16).setStroke();
                    path.setLineWidth(6.0);
                    path.stroke();
                }
                face.setFill();
                path.fill();
                stroke.colorWithAlphaComponent(if active { 1.0 } else { 0.48 }).setStroke();
                path.setLineWidth(if active { 1.6 } else { 1.0 });
                path.stroke();
            }
        }
    }
);

pub struct Questions {
    pub window: Retained<NSWindow>,
    editor_overlay: Retained<workspace_overlay::Overlay>,
    editor_panel: Retained<NSView>,
    reader_shade: Retained<NSBox>,
    first_run: Option<crate::first_run::FirstRun>,
    settings: Option<Retained<workspace_overlay::Overlay>>,
    setting_detail: Option<Retained<workspace_overlay::Overlay>>,
    history: Option<Retained<workspace_overlay::Overlay>>,
    history_targets: Vec<crate::workspace_history::Target>,
    zotero_consent: Option<Retained<workspace_overlay::Overlay>>,
    editor_scroll: Retained<NSScrollView>,
    graph: Retained<NSScrollView>,
    pan_initialized: bool,
    graph_default: NSPoint,
    fit_target: NSRect,
    page_cameras: HashMap<i64, (NSPoint, f64)>,
    page_branches: HashMap<i64, HashSet<i64>>,
    canvas: Retained<Canvas>,
    page_strip: Retained<NSScrollView>,
    page_buttons: Vec<Retained<NSButton>>,
    page_root: Option<i64>,
    projection: Option<Vec<crate::questions::Question>>,
    graph_count: Retained<NSTextField>,
    zoom_controls: Retained<NSBox>,
    zoom_label: Retained<NSTextField>,
    card_button: Retained<NSButton>,
    library_picker: Retained<NSButton>,
    card_drawer: crate::card_drawer::Drawer,
    add: Retained<NSButton>,
    add_cross: Retained<NSButton>,
    parent_button: Retained<NSButton>,
    editor_caption: Retained<NSTextField>,
    revise: Retained<NSButton>,
    edit_sources: Retained<NSButton>,
    title: Retained<NSTextField>,
    body: Retained<NSTextView>,
    body_scroll: Retained<NSScrollView>,
    empty_record: Retained<NSTextField>,
    reason: Retained<NSTextField>,
    status: Retained<NSTextField>,
    save_surface: Retained<NSBox>,
    linked_ids: Vec<Material>,
    linked_boards: Vec<(String, Option<i64>)>,
    editor_document: Retained<NSView>,
    record_panel: Retained<NSView>,
    revision_footer: Retained<NSBox>,
    provenance: Retained<NSTextField>,
    branch_actions: Retained<NSView>,
    followups: Flow,
    excerpt_drawer: question_excerpt_view::Drawer,
    reading_expanded: bool,
    history_expanded: bool,
    connections_expanded: bool,
    question_more: Retained<NSButton>,
    delete: Retained<NSButton>,
    source_menu: Retained<NSPopUpButton>,
    source_catalog: HashMap<i64, Vec<(i64, String, String)>>,
    visible_sources: Vec<i64>,
    versions: Vec<QuestionVersion>,
    cards: HashMap<i64, Retained<NSButton>>,
    node_labels: Vec<Retained<NSTextField>>,
    badges: HashMap<i64, Retained<NSButton>>,
    toggles: HashMap<i64, Retained<NSButton>>,
    expanded: HashSet<i64>,
    cross_owners: HashMap<i64, i64>,
    node_numbers: HashMap<i64, String>,
    active: Option<(i64, QuestionDraft)>,
    due: Autosave,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Material {
    Card(i64),
    Reading(i64),
    Connection(i64),
}

impl Questions {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let window: Retained<NSWindow> =
            Retained::into_super(crate::drag::ReaderWindow::new_for_owner(
                owner,
                rect(0.0, 0.0, 1180.0, 742.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::FullSizeContentView,
            ));
        window.setTitle(&ns("问间"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setContentMinSize(NSSize::new(820.0, 620.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();

        let left = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1180.0, 742.0));
        window.setContentView(Some(&left));
        let right = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1080.0, 670.0));
        let paper = appearance::color(0xfffefa, 0x242923);
        let ink = appearance::color(0x344d58, 0xc8dce0);
        let rule = appearance::color(0xdfe5e1, 0x3a4238);
        let bar = appearance::surface(
            m,
            rect(0.0, 672.0, 1180.0, 70.0),
            &appearance::color(0xf9f8f4, 0x222622),
        );
        bar.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        left.addSubview(&bar);
        let divider = appearance::surface(m, rect(0.0, 0.0, 1180.0, 1.0), &rule);
        divider.setAutoresizingMask(A::ViewWidthSizable);
        bar.addSubview(&divider);
        let wordmark = NSTextField::labelWithString(&ns("问间"), m);
        wordmark.setFrame(rect(26.0, 15.0, 64.0, 36.0));
        wordmark.setFont(Some(
            &NSFont::fontWithName_size(&ns("Songti SC"), 25.0)
                .unwrap_or_else(|| NSFont::systemFontOfSize(25.0)),
        ));
        wordmark.setTextColor(Some(&ink));
        bar.addSubview(&wordmark);
        let home = button(
            owner,
            "",
            sel!(returnToQuestionMap:),
            rect(24.0, 13.0, 57.0, 44.0),
        );
        appearance::toolbar_button(&home);
        home.setAccessibilityLabel(Some(&ns("返回关系图")));
        bar.addSubview(&home);
        let dot = appearance::bordered_surface(
            m,
            rect(96.0, 45.0, 6.0, 6.0),
            &appearance::color(0xb6a17e, 0xd5bf93),
            &appearance::color(0xb6a17e, 0xd5bf93),
            3.0,
        );
        bar.addSubview(&dot);
        let sync = button(
            owner,
            "",
            sel!(openWorkspaceSync:),
            rect(83.0, 33.0, 33.0, 31.0),
        );
        appearance::toolbar_button(&sync);
        sync.setAccessibilityLabel(Some(&ns("打开同步菜单")));
        sync.setToolTip(Some(&ns("本机资料已保存")));
        bar.addSubview(&sync);
        let mut library_picker = None;
        for (title, icon, action, x, width) in [
            (
                "搜索",
                "magnifyingglass",
                sel!(openLibrarySearch:),
                143.0,
                74.0,
            ),
            (
                "修改记录",
                "clock.arrow.circlepath",
                sel!(showWorkspaceHistory:),
                220.0,
                100.0,
            ),
            ("文稿", "doc.text", sel!(openArticles:), 324.0, 76.0),
            ("书库", "books.vertical", sel!(chooseLibrary:), 405.0, 78.0),
            (
                "",
                "slider.horizontal.3",
                sel!(openWorkspaceSettings:),
                488.0,
                39.0,
            ),
        ] {
            let control = action_button(
                owner,
                &bar,
                title,
                icon,
                action,
                rect(x, 18.0, width, 34.0),
                None,
            );
            if title.is_empty() {
                control.setAccessibilityLabel(Some(&ns("设置")));
            } else if title == "书库" {
                library_picker = Some(control);
            }
        }
        let actions = NSView::initWithFrame(m.alloc(), rect(950.0, 18.0, 206.0, 34.0));
        actions.setAutoresizingMask(A::ViewMinXMargin);
        bar.addSubview(&actions);
        let add_cross = action_button(
            owner,
            &actions,
            "交叉思考",
            "point.3.connected.trianglepath.dotted",
            sel!(newCrossQuestion:),
            rect(0.0, 0.0, 98.0, 34.0),
            Some(0xfffefa),
        );
        add_cross.setEnabled(false);
        let card_button = action_button(
            owner,
            &actions,
            "卡片集",
            "archivebox",
            sel!(toggleCardDrawer:),
            rect(106.0, 0.0, 100.0, 34.0),
            Some(0xebefeb),
        );
        let graph = NSScrollView::initWithFrame(m.alloc(), rect(0.0, 40.0, 1180.0, 632.0));
        graph.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        graph.setHasVerticalScroller(true);
        graph.setHasHorizontalScroller(true);
        graph.setAutohidesScrollers(true);
        graph.setAllowsMagnification(true);
        graph.setMinMagnification(0.02);
        graph.setMaxMagnification(2.5);
        graph.setAccessibilityLabel(Some(&ns("全部问题与联系")));
        graph.setDrawsBackground(true);
        graph.setBackgroundColor(&appearance::color(0xf7f6f2, 0x242926));
        let drawing = Drawing {
            branches: RefCell::default(),
            bands: RefCell::default(),
            junctions: RefCell::default(),
            band_background: appearance::color(0xf1eef3, 0x32283b),
            cards: RefCell::default(),
            selected: Cell::default(),
            focused: Cell::default(),
            drag: Cell::default(),
            tree: appearance::color(0x839e9f, 0x91acb9),
            crossed: appearance::color(0x9873b3, 0xcaa5e6),
            regular_face: appearance::color(0xfffefa, 0x292f2b),
            answer_face: appearance::color(0xf1f5ef, 0x2c3b33),
            root_face: appearance::color(0xe0ebe5, 0x2a3e35),
            cross_face: appearance::color(0xf3edf7, 0x3b3045),
        };
        let canvas: Retained<Canvas> = unsafe {
            msg_send![super(m.alloc::<Canvas>().set_ivars(drawing)), initWithFrame: graph.bounds()]
        };
        graph.setDocumentView(Some(&canvas));
        left.addSubview(&graph);
        let add = action_button(
            owner,
            &left,
            "写下核心问题",
            "plus",
            sel!(addTopLevelQuestion:),
            rect(22.0, 622.0, 114.0, 32.0),
            Some(0xfffefa),
        );
        let summary = appearance::surface(
            m,
            rect(0.0, 61.0, 375.0, 34.0),
            &appearance::color(0xf7f6f2, 0x242926),
        );
        summary.setAutoresizingMask(A::ViewWidthSizable);
        left.addSubview(&summary);
        let graph_count = NSTextField::labelWithString(&ns(""), m);
        graph_count.setFrame(rect(22.0, 7.0, 340.0, 17.0));
        graph_count.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        graph_count.setTextColor(Some(&appearance::color(0x6e8185, 0xa0b0ad)));
        summary.addSubview(&graph_count);
        let zoom =
            appearance::bordered_surface(m, rect(986.0, 60.0, 170.0, 42.0), &paper, &rule, 8.0);
        zoom.setAutoresizingMask(A::ViewMinXMargin);
        left.addSubview(&zoom);
        let zoom_label = NSTextField::labelWithString(&ns("100%"), m);
        zoom_label.setFrame(rect(39.0, 11.0, 50.0, 17.0));
        zoom_label.setAlignment(NSTextAlignment::Center);
        zoom_label.setTextColor(Some(&ink));
        zoom_label.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        zoom.addSubview(&zoom_label);
        let reset_zoom = button(
            owner,
            "",
            sel!(zoomQuestionMap:),
            rect(39.0, 4.0, 50.0, 34.0),
        );
        appearance::toolbar_button(&reset_zoom);
        reset_zoom.setTag(2);
        reset_zoom.setAccessibilityLabel(Some(&ns("恢复百分之百大小")));
        zoom.addSubview(&reset_zoom);

        for (icon, label, tag, x) in [
            ("minus", "缩小关系图", -1, 3.0),
            ("plus", "放大关系图", 1, 91.0),
            ("viewfinder", "查看整张关系图", 0, 127.0),
        ] {
            let control = action_button(
                owner,
                &zoom,
                "",
                icon,
                sel!(zoomQuestionMap:),
                rect(x, 3.0, 33.0, 34.0),
                None,
            );
            control.setTag(tag);
            control.setAccessibilityLabel(Some(&ns(label)));
            control.setToolTip(Some(&ns(label)));
        }
        let strip_color = appearance::color(0xf0f2ed, 0x222622);
        let strip = appearance::surface(m, rect(0.0, 0.0, 1180.0, 40.0), &strip_color);
        strip.setAutoresizingMask(A::ViewWidthSizable);
        left.addSubview(&strip);
        let strip_line = appearance::surface(m, rect(0.0, 39.0, 1180.0, 1.0), &rule);
        strip_line.setAutoresizingMask(A::ViewWidthSizable);
        strip.addSubview(&strip_line);
        let page_strip = NSScrollView::initWithFrame(m.alloc(), rect(14.0, 0.0, 1152.0, 39.0));
        page_strip.setAutoresizingMask(A::ViewWidthSizable);
        page_strip.setHasHorizontalScroller(true);
        page_strip.setAutohidesScrollers(true);
        page_strip.setDrawsBackground(false);
        page_strip.setAccessibilityLabel(Some(&ns("问题页")));
        strip.addSubview(&page_strip);
        let card_drawer =
            crate::card_drawer::Drawer::new(owner, 1180.0 - crate::card_drawer::Drawer::WIDTH);
        left.addSubview(&card_drawer.view);
        let editor_overlay = workspace_overlay::Overlay::new(
            m,
            &left,
            &right,
            workspace_overlay::Size::Inset {
                max_width: 1080.0,
                max_height: 1000.0,
                margin_x: 32.0,
                margin_y: 36.0,
            },
        );

        let close_editor = action_button(
            owner,
            &right,
            "",
            "xmark",
            sel!(closeQuestionEditor:),
            rect(1027.0, 620.0, 38.0, 34.0),
            None,
        );
        close_editor.setAccessibilityLabel(Some(&ns("关闭")));
        close_editor.setKeyEquivalent(&ns("\u{1b}"));
        close_editor.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        for (label, icon, action, x, width) in [
            (
                "交叉思考",
                "point.3.connected.trianglepath.dotted",
                sel!(newCrossQuestion:),
                810.0,
                98.0,
            ),
            (
                "卡片集",
                "archivebox",
                sel!(openCardsFromQuestion:),
                935.0,
                86.0,
            ),
        ] {
            let control = action_button(
                owner,
                &right,
                label,
                icon,
                action,
                rect(x, 620.0, width, 32.0),
                Some(0xfffefa),
            );
            control.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        }
        let parent_button = action_button(
            owner,
            &right,
            "返回上层",
            "arrow.left",
            sel!(openParentQuestion:),
            rect(156.0, 622.0, 525.0, 28.0),
            None,
        );
        parent_button.setAlignment(NSTextAlignment::Left);
        parent_button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        parent_button.setAutoresizingMask(A::ViewMinYMargin | A::ViewWidthSizable);
        parent_button.setHidden(true);
        let header = appearance::surface(m, rect(0.0, 503.0, 1080.0, 1.0), &rule);
        header.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        right.addSubview(&header);
        let editor_caption = NSTextField::labelWithString(&ns("核心问题"), m);
        editor_caption.setFrame(rect(160.0, 581.0, 650.0, 18.0));
        editor_caption.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        editor_caption.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        editor_caption.setTextColor(Some(&appearance::color(0x587769, 0xb4cdbd)));
        right.addSubview(&editor_caption);
        let title = NSTextField::initWithFrame(m.alloc(), rect(158.0, 528.0, 764.0, 46.0));
        title.setFont(Some(
            &NSFont::fontWithName_size(&ns("Songti SC"), 28.0)
                .unwrap_or_else(|| NSFont::systemFontOfSize(28.0)),
        ));
        title.setTextColor(Some(&ink));
        title.setBordered(false);
        title.setDrawsBackground(false);
        title.setPlaceholderString(Some(&ns("问题标题")));
        title.setAccessibilityLabel(Some(&ns("问题标题")));
        title.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        right.addSubview(&title);

        let editor_scroll = NSScrollView::initWithFrame(m.alloc(), rect(0.0, 55.0, 1080.0, 448.0));
        editor_scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        editor_scroll.setDrawsBackground(false);
        editor_scroll.setAutohidesScrollers(true);
        editor_scroll.setHasVerticalScroller(true);
        right.addSubview(&editor_scroll);
        let editor_document = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1080.0, 610.0));
        editor_document.setAutoresizingMask(A::ViewWidthSizable);
        let content = NSView::initWithFrame(m.alloc(), rect(0.0, 362.0, 1080.0, 222.0));
        content.setBoundsOrigin(NSPoint::new(0.0, 197.0));
        content.setAutoresizingMask(A::ViewWidthSizable);
        editor_document.addSubview(&content);
        let followups = Flow::new(owner);
        editor_document.addSubview(&followups.view);
        editor_scroll.setDocumentView(Some(&editor_document));
        let revise = action_button(
            owner,
            &content,
            "修订当前记录",
            "pencil",
            sel!(beginQuestionRevision:),
            rect(812.0, 324.0, 108.0, 31.0),
            None,
        );
        revise.setAlignment(NSTextAlignment::Center);
        revise.setAutoresizingMask(A::ViewMinXMargin);
        let text_label = NSTextField::labelWithString(&ns("当前记录"), m);
        text_label.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        text_label.setTextColor(Some(&appearance::color(0x506d5d, 0xb8ceb8)));
        text_label.setFrame(rect(160.0, 329.0, 105.0, 20.0));
        content.addSubview(&text_label);
        let source_menu = popup(
            owner,
            sel!(openCrossSource:),
            rect(273.0, 327.0, 508.0, 25.0),
        );
        appearance::quiet_menu(&source_menu);
        source_menu.setAutoresizingMask(A::ViewWidthSizable);
        source_menu.setHidden(true);
        content.addSubview(&source_menu);
        let scroll = NSTextView::scrollableTextView(m);
        scroll.setFrame(rect(159.0, 271.0, 760.0, 52.0));
        scroll.setAutoresizingMask(A::ViewWidthSizable);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setBackgroundColor(&paper);
        let body = scroll
            .documentView()
            .and_then(|view| view.downcast::<NSTextView>().ok())
            .expect("text scroll view contains its editor");
        body.setRichText(false);
        body.setAllowsUndo(true);
        body.setFont(Some(&NSFont::systemFontOfSize(16.0)));
        question_detail_flow::style_prose(&body);
        body.setBackgroundColor(&paper);
        body.setTextColor(Some(&ink));
        body.setTextContainerInset(NSSize::new(0.0, 4.0));
        body.setAccessibilityLabel(Some(&ns("当前思考")));
        content.addSubview(&scroll);
        let empty_record = NSTextField::labelWithString(&ns("还没有当前记录"), m);
        empty_record.setFrame(rect(160.0, 297.0, 300.0, 19.0));
        empty_record.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        empty_record.setTextColor(Some(&appearance::color(0x6e8185, 0xa0b0ad)));
        content.addSubview(&empty_record);
        let provenance = NSTextField::labelWithString(&ns(""), m);
        provenance.setFrame(rect(160.0, 247.0, 760.0, 18.0));
        provenance.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        provenance.setTextColor(Some(&appearance::color(0x6e8185, 0xa0b0ad)));
        provenance.setAutoresizingMask(A::ViewWidthSizable);
        content.addSubview(&provenance);
        let branch_actions = NSView::initWithFrame(m.alloc(), rect(160.0, 222.0, 250.0, 36.0));
        content.addSubview(&branch_actions);
        action_button(
            owner,
            &branch_actions,
            "添加子问题",
            "point.3.connected.trianglepath.dotted",
            sel!(createQuestion:),
            rect(0.0, 1.0, 110.0, 35.0),
            Some(0xfffefa),
        );
        action_button(
            owner,
            &branch_actions,
            "添加回答",
            "text.bubble",
            sel!(createAnswer:),
            rect(118.0, 1.0, 98.0, 35.0),
            Some(0xfffefa),
        );
        let question_more = action_button(
            owner,
            &content,
            "",
            "ellipsis",
            sel!(openQuestionMore:),
            rect(887.0, 224.0, 34.0, 31.0),
            None,
        );
        question_more.setAutoresizingMask(A::ViewMinXMargin);
        question_more.setAccessibilityLabel(Some(&ns("问题更多操作")));
        let footer = appearance::surface(
            m,
            rect(0.0, 0.0, 1080.0, 55.0),
            &appearance::color(0xf9f8f4, 0x222622),
        );
        footer.setAutoresizingMask(A::ViewWidthSizable);
        right.addSubview(&footer);
        let footer_edge = appearance::surface(m, rect(0.0, 54.0, 1080.0, 1.0), &rule);
        footer_edge.setAutoresizingMask(A::ViewWidthSizable);
        footer.addSubview(&footer_edge);
        let reason = NSTextField::initWithFrame(m.alloc(), rect(371.0, 23.0, 370.0, 26.0));
        reason.setPlaceholderString(Some(&ns("修改原因")));
        reason.setAccessibilityLabel(Some(&ns("修改原因")));
        reason.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        footer.addSubview(&reason);
        let edit_sources = button(
            owner,
            "编辑关联",
            sel!(adjustCrossSources:),
            rect(732.0, 215.0, 133.0, 30.0),
        );
        appearance::toolbar_button(&edit_sources);
        appearance::add_icon(&edit_sources, "point.3.connected.trianglepath.dotted");
        edit_sources.setAutoresizingMask(A::ViewMinXMargin);
        edit_sources.setHidden(true);
        content.addSubview(&edit_sources);
        let save_surface = appearance::bordered_surface(
            m,
            rect(755.0, 13.0, 110.0, 31.0),
            &appearance::color(0xe6ede4, 0x303c34),
            &rule,
            7.0,
        );
        save_surface.setAutoresizingMask(A::ViewMinXMargin);
        footer.addSubview(&save_surface);
        let delete = action_button(
            owner,
            &footer,
            "删除",
            "trash",
            sel!(deleteActiveQuestion:),
            rect(880.0, 13.0, 74.0, 31.0),
            None,
        );
        delete.setAutoresizingMask(A::ViewMinXMargin);
        delete.setAccessibilityLabel(Some(&ns("删除当前问题或回答")));
        delete.setHidden(true);
        action_button(
            owner,
            &save_surface,
            "保存版本",
            "checkmark",
            sel!(saveQuestionVersion:),
            rect(3.0, 1.0, 104.0, 29.0),
            None,
        );
        let status = NSTextField::labelWithString(&ns(""), m);
        status.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(160.0, 5.0, 580.0, 16.0));
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        status.setDrawsBackground(true);
        status.setBackgroundColor(Some(&appearance::color(0xf9f8f4, 0x222622)));
        status.setHidden(true);
        right.addSubview(&status);
        let excerpt_drawer = question_excerpt_view::Drawer::new(owner, &right);
        unsafe {
            let notices = NSNotificationCenter::defaultCenter();
            notices.addObserver_selector_name_object(
                owner,
                sel!(questionTextChanged:),
                Some(NSTextDidChangeNotification),
                Some(&body),
            );
            for field in [&*title, &*reason] {
                notices.addObserver_selector_name_object(
                    owner,
                    sel!(questionTextChanged:),
                    Some(NSControlTextDidChangeNotification),
                    Some(field),
                );
            }
        }
        let reader_shade = appearance::surface(
            m,
            left.bounds(),
            &NSColor::blackColor().colorWithAlphaComponent(0.50),
        );
        reader_shade.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        reader_shade.setHidden(true);
        left.addSubview(&reader_shade);
        let view = Self {
            window,
            editor_overlay,
            editor_panel: right,
            reader_shade,
            first_run: None,
            settings: None,
            setting_detail: None,
            history: None,
            history_targets: Vec::new(),
            zotero_consent: None,
            editor_scroll,
            graph,
            pan_initialized: false,
            graph_default: NSPoint::ZERO,
            fit_target: NSRect::ZERO,
            page_cameras: HashMap::new(),
            page_branches: HashMap::new(),
            canvas,
            page_strip,
            page_buttons: Vec::new(),
            page_root: None,
            projection: None,
            graph_count,
            zoom_controls: zoom,
            zoom_label,
            card_button,
            library_picker: library_picker.expect("书库工具栏按钮"),
            card_drawer,
            add,
            add_cross,
            parent_button,
            editor_caption,
            revise,
            edit_sources,
            title,
            body,
            body_scroll: scroll,
            empty_record,
            reason,
            status,
            save_surface,
            revision_footer: footer,
            linked_ids: Vec::new(),
            linked_boards: Vec::new(),
            editor_document,
            record_panel: content,
            provenance,
            branch_actions,
            followups,
            excerpt_drawer,
            reading_expanded: false,
            history_expanded: false,
            connections_expanded: false,
            question_more,
            delete,
            source_menu,
            source_catalog: HashMap::new(),
            visible_sources: Vec::new(),
            versions: Vec::new(),
            cards: HashMap::new(),
            node_labels: Vec::new(),
            badges: HashMap::new(),
            toggles: HashMap::new(),
            expanded: HashSet::new(),
            cross_owners: HashMap::new(),
            node_numbers: HashMap::new(),
            active: None,
            due: Autosave::default(),
        };
        view.set_revision_mode(false);
        view
    }

    pub fn show(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let first = self.page_root.is_none();
        self.reload(owner, store)?;
        if first && let Some(id) = self.page_root {
            self.restore_camera(id);
        }
        if self.active.is_none()
            && let Some(root) = self.page_root
        {
            self.select(store, root)?;
        }
        self.window.makeKeyAndOrderFront(None);
        self.update_links(store)?;
        Ok(())
    }

    pub fn show_question(&mut self, owner: &Controller, store: &Store, id: i64) -> Result<()> {
        if !self
            .projection
            .as_ref()
            .is_some_and(|items| items.iter().any(|q| q.id == id))
        {
            self.switch_page(owner, store, store.question_root(id)?)?;
        }
        self.reload(owner, store)?;
        if let Some(&branch) = self.cross_owners.get(&id)
            && self.expanded.insert(branch)
        {
            self.reload(owner, store)?;
        }
        self.select(store, id)?;
        self.present_editor();
        Ok(())
    }

    pub fn open_canvas_question(&mut self, store: &Store, id: i64) -> Result<()> {
        self.select(store, id)?;
        self.present_editor();
        Ok(())
    }

    pub(crate) fn remember_view(&self, store: &Store) {
        let Some(id) = self.page_root else { return };
        let point = self.graph.contentView().bounds().origin;
        // A centred view should re-centre on a different window size.
        let camera = (!self.using_default_camera(point)).then_some((point.x,point.y,self.graph.magnification()));
        let _ = crate::local_ui::save(store.root(), &format!("graph-{id}"), &(&self.expanded,camera));
    }

    fn read_view(&mut self, store: &Store, id: i64) {
        type Saved = (HashSet<i64>, Option<(f64,f64,f64)>);
        if let Some((branches,camera)) = crate::local_ui::load::<Saved>(store.root(),&format!("graph-{id}")) {
            self.expanded = branches;
            if let Some((x,y,z)) = camera
                && x.abs()<1e8 && y.abs()<1e8 && (0.02..=2.5).contains(&z) {
                self.page_cameras.insert(id,(NSPoint::new(x,y),z));
            }
        }
    }

    fn restore_camera(&self, root: i64) {
        if let Some(&(origin, scale)) = self.page_cameras.get(&root) {
            self.graph.setMagnification(scale);
            let clip = self.graph.contentView();
            clip.scrollToPoint(clip.constrainBoundsRect(NSRect::new(origin, clip.bounds().size)).origin);
            self.graph.reflectScrolledClipView(&clip);
            self.zoom_label.setStringValue(&ns(&format!("{:.0}%", scale * 100.0)));
        }
    }

    pub fn switch_page(&mut self, owner: &Controller, store: &Store, root: i64) -> Result<()> {
        if self.page_root == Some(root) {
            return Ok(());
        }
        if store.question_root(root)? != root {
            return Err("找不到这个问题页。".into());
        }
        self.flush(store)?;
        store.set_active_question_page(root)?;
        self.hide_editor();
        self.remember_view(store);
        if let Some(old) = self.page_root {
            self.page_branches
                .insert(old, std::mem::take(&mut self.expanded));
            self.page_cameras.insert(
                old,
                (
                    self.graph.contentView().bounds().origin,
                    self.graph.magnification(),
                ),
            );
        }
        self.page_root = Some(root);
        self.active = None;
        if let Some(saved) = self.page_branches.remove(&root) {
            self.expanded = saved;
        } else {
            self.read_view(store, root);
        }
        self.graph.setMagnification(1.0);
        self.pan_initialized = false;
        self.reload(owner, store)?;
        self.select(store, root)?;
        self.restore_camera(root);
        Ok(())
    }

    pub fn create_page(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        title: &str,
    ) -> Result<i64> {
        self.flush(store)?;
        let root = store.create_question(None, title)?;
        self.switch_page(owner, store, root)?;
        Ok(root)
    }

    pub fn in_collection(&self) -> bool {
        self.projection.is_some()
    }

    pub fn prompt_collection(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(store)?;
        let mut pages = Vec::new();
        for question in store
            .questions()?
            .into_iter()
            .filter(|question| question.parent.is_none())
        {
            if !store.is_question_collection(question.id)? {
                pages.push(question);
            }
        }
        if pages.is_empty() {
            return Err("请先建立一个问题页。".into());
        }
        let m = owner.mtm();
        let layout = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 481.0, 298.0));
        let title = NSTextField::initWithFrame(m.alloc(), rect(0.0, 260.0, 481.0, 29.0));
        title.setPlaceholderString(Some(&ns("汇总问题页标题")));
        title.setAccessibilityLabel(Some(&ns("汇总问题页标题")));
        layout.addSubview(&title);
        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(0.0, 34.0, 481.0, 214.0));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let height = (pages.len() as f64 * 33.0).max(214.0);
        let list = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 478.0, height));
        let mut toggles = Vec::with_capacity(pages.len());
        for (index, page) in pages.iter().enumerate() {
            let toggle = unsafe {
                NSButton::checkboxWithTitle_target_action(&ns(&page.title), None, None, m)
            };
            toggle.setFrame(rect(5.0, height - (index as f64 + 1.0) * 33.0, 468.0, 32.0));
            list.addSubview(&toggle);
            toggles.push(toggle);
        }
        scroll.setDocumentView(Some(&list));
        layout.addSubview(&scroll);
        let hint = NSTextField::labelWithString(
            &ns("勾选要加入的原问题页。可以在汇总页内重新安排各个问题。"),
            m,
        );
        hint.setFrame(rect(0.0, 5.0, 480.0, 23.0));
        layout.addSubview(&hint);
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("新建汇总问题页"));
        alert.setAccessoryView(Some(&layout));
        alert.addButtonWithTitle(&ns("创建汇总页"));
        alert.addButtonWithTitle(&ns("取消"));
        alert.window().setInitialFirstResponder(Some(&title));
        loop {
            if alert.runModal() != NSAlertFirstButtonReturn {
                return Ok(());
            }
            let sources = pages
                .iter()
                .zip(&toggles)
                .filter_map(|(page, toggle)| {
                    (toggle.state() == NSControlStateValueOn).then_some(page.id)
                })
                .collect::<Vec<_>>();
            match store.create_question_collection(&title.stringValue().to_string(), &sources) {
                Ok(id) => return self.switch_page(owner, store, id),
                Err(error) => hint.setStringValue(&ns(&error.to_string())),
            }
        }
    }

    fn displayed_parent(&self, store: &Store, id: i64) -> Result<Option<(i64, String)>> {
        if let Some(items) = &self.projection
            && let Some(item) = items.iter().find(|item| item.id == id)
        {
            return Ok(item
                .parent
                .and_then(|parent| items.iter().find(|item| item.id == parent))
                .map(|parent| (parent.id, parent.title.clone())));
        }
        store.question_parent(id)
    }

    pub fn rearrange_projection(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let (Some(root), Some((id, _)), Some(items)) =
            (self.page_root, &self.active, &self.projection)
        else {
            return Ok(());
        };
        let id = *id;
        if root == id {
            return Ok(());
        }
        let m = owner.mtm();
        let picker =
            NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 0.0, 425.0, 31.0), false);
        let choices = items
            .iter()
            .filter(|item| item.id != id && !item.is_answer)
            .collect::<Vec<_>>();
        for entry in &choices {
            let number = self
                .node_numbers
                .get(&entry.id)
                .map_or("核心", String::as_str);
            picker.addItemWithTitle(&ns(&format!("{number} · {}", entry.title)));
        }
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("调整本页位置"));
        alert.setInformativeText(&ns("选择新的上层问题。这个问题会和它的子问题一起移动。"));
        alert.setAccessoryView(Some(&picker));
        alert.addButtonWithTitle(&ns("移到这里"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() == NSAlertFirstButtonReturn
            && let Some(parent) = choices.get(picker.indexOfSelectedItem().max(0) as usize)
        {
            let parent = parent.id;
            self.flush(store)?;
            store.place_collection_question(root, id, parent)?;
            self.reload(owner, store)?;
            self.active = None;
            self.select(store, id)?;
        }
        Ok(())
    }

    pub fn remove_from_projection(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let (Some(page), Some((id, _)), true) =
            (self.page_root, &self.active, self.in_collection())
        else {
            return Ok(());
        };
        let id = *id;
        self.flush(store)?;
        store.hide_collection_question(page, id)?;
        self.close_editor(store)?;
        self.reload(owner, store)?;
        self.select(store, page)
    }

    pub fn prompt_page(&self, mtm: MainThreadMarker) -> Option<String> {
        ask_text(mtm, "新建问题页", "核心问题", "创建")
    }

    pub fn create_top_level(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        let Some(root) = self.page_root else {
            if let Some(title) = ask_text(owner.mtm(), "写下核心问题", "核心问题", "开始记录")
            {
                self.create_page(owner, store, &title)?;
            }
            return Ok(());
        };
        self.flush(store)?;
        if let Some(record) = question_detail_flow::ask_record(owner, false) {
            self.create_record(owner, store, root, &record)?;
        }
        Ok(())
    }

    pub fn editing(&self) -> bool {
        !self.editor_overlay.isHidden() && self.window.isKeyWindow()
    }

    pub fn show_settings(&mut self, owner: &Controller) -> Result<()> {
        let screen = self.window.contentView().ok_or("找不到主界面。")?;
        self.settings
            .get_or_insert_with(|| crate::workspace_settings::settings(owner, &screen))
            .setHidden(false);
        self.window.makeFirstResponder(None);
        Ok(())
    }

    pub fn show_preference(
        &mut self,
        owner: &Controller,
        store: &Store,
        preference: crate::workspace_settings::Preference,
    ) -> Result<()> {
        self.close_preference();
        let host = self.window.contentView().ok_or("找不到主界面。")?;
        let detail = crate::workspace_settings::preference(owner, &host, store, preference)?;
        self.window.makeFirstResponder(None);
        detail.setHidden(false);
        self.setting_detail = Some(detail);
        Ok(())
    }

    pub fn close_preference(&mut self) {
        if let Some(detail) = self.setting_detail.take() {
            detail.removeFromSuperview();
        }
    }

    pub fn show_history(
        &mut self,
        owner: &Controller,
        entries: &[crate::workspace_history::Entry],
    ) -> Result<()> {
        self.close_history();
        let host = self.window.contentView().ok_or("找不到主界面。")?;
        let history = crate::workspace_history::panel(owner, &host, entries);
        self.window.makeFirstResponder(None);
        history.setHidden(false);
        self.history = Some(history);
        self.history_targets = entries.iter().map(|entry| entry.target).collect();
        Ok(())
    }

    pub fn history_target(&self, index: usize) -> Option<crate::workspace_history::Target> {
        self.history_targets.get(index).copied()
    }

    pub fn close_history(&mut self) {
        self.history_targets.clear();
        if let Some(history) = self.history.take() {
            history.removeFromSuperview();
        }
    }

    pub fn close_settings(&self) {
        if let Some(settings) = &self.settings {
            settings.setHidden(true);
        }
    }

    pub fn show_zotero_consent(&mut self, owner: &Controller) -> Result<()> {
        let screen = self.window.contentView().ok_or("找不到主界面。")?;
        self.zotero_consent
            .get_or_insert_with(|| crate::workspace_settings::zotero(owner, &screen))
            .setHidden(false);
        self.window.makeFirstResponder(None);
        Ok(())
    }

    pub fn close_zotero_consent(&self) {
        if let Some(consent) = &self.zotero_consent {
            consent.setHidden(true);
        }
    }

    pub fn author_letter(&mut self, owner: &Controller) -> Result<()> {
        self.close_settings();
        if self.first_run.is_none() {
            let view = self.window.contentView().ok_or("找不到主界面。")?;
            self.first_run = Some(crate::first_run::FirstRun::new(owner, &view));
        }
        if let Some(flow) = &self.first_run {
            self.window.makeFirstResponder(None);
            flow.show_letter();
        }
        Ok(())
    }

    pub fn finish_author_letter(&self, store: &Store) -> Result<()> {
        crate::first_run::acknowledge_letter(store)?;
        if let Some(flow) = &self.first_run {
            flow.finish_letter(self.page_root.is_none());
        }
        Ok(())
    }

    pub fn hide_first_run_for_test(&self) {
        if let Some(flow) = &self.first_run {
            flow.close_setup();
        }
    }

    pub fn start_first_question(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        if let Some(flow) = &self.first_run {
            flow.close_setup();
        }
        self.create_top_level(owner, store)
    }

    pub fn library_picker(&self) -> &Retained<NSButton> {
        &self.library_picker
    }

    pub fn reader_shade(&self, visible: bool) {
        self.reader_shade.setHidden(!visible);
    }

    pub fn owns_window(&self, window: &NSWindow) -> bool {
        std::ptr::eq(&*self.window, window)
    }

    pub fn close_editor(&mut self, store: &Store) -> Result<()> {
        self.flush(store)?;
        self.hide_editor();
        self.window.makeKeyAndOrderFront(None);
        Ok(())
    }

    fn hide_editor(&self) {
        self.close_excerpt();
        if !self.editor_overlay.isHidden() {
            self.window.makeFirstResponder(None);
            self.editor_overlay.setHidden(true);
        }
    }

    pub fn window_closing(&self) {
        self.hide_editor();
    }

    pub fn open_parent(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let Some((id, _)) = &self.active else {
            return Ok(());
        };
        if let Some((parent, _)) = self.displayed_parent(store, *id)? {
            self.show_question(owner, store, parent)?;
        }
        Ok(())
    }

    pub fn present_editor(&self) {
        if self.editor_overlay.isHidden() {
            self.editor_overlay.setHidden(false);
            self.window.makeFirstResponder(None);
        }
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn zoom(&self, step: isize) {
        if step == 0 && self.fit_target.size.width > 0.0 {
            self.graph.magnifyToFitRect(self.fit_target);
        } else if step == 2 {
            self.graph.setMagnification(1.0);
        } else if step != 0 {
            let scale = if step > 0 { 1.15 } else { 1.0 / 1.15 };
            self.graph
                .setMagnification((self.graph.magnification() * scale).clamp(0.02, 2.5));
        }
        self.zoom_label
            .setStringValue(&ns(&format!("{:.0}%", self.graph.magnification() * 100.0)));
    }

    fn using_default_camera(&self, origin: NSPoint) -> bool {
        !self.pan_initialized
            || ((self.graph.magnification() - 1.0).abs() < 0.001
                && (origin.x - self.graph_default.x).abs() < 2.
                && (origin.y - self.graph_default.y).abs() < 2.)
    }

    pub fn toggle_cards(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let open = self.card_drawer.view.isHidden();
        let drawer_width = crate::card_drawer::Drawer::WIDTH;
        let adjustment = if open { -drawer_width } else { drawer_width };
        if open {
            self.card_drawer.reload(owner, store, false)?;
        }
        let mut controls = self.zoom_controls.frame();
        controls.origin.x += adjustment;
        self.zoom_controls.setFrame(controls);
        let clip = self.graph.contentView();
        let center = clip.bounds();
        let auto = self.using_default_camera(center.origin);
        let mut size = self.graph.frame().size;
        size.width += adjustment;
        self.graph.setFrameSize(size);
        self.card_drawer.view.setHidden(!open);
        if auto {
            self.pan_initialized = false;
        }
        self.reload(owner, store)?;
        if auto {
            return Ok(());
        }
        let next = clip.bounds();
        clip.scrollToPoint(NSPoint::new(
            center.origin.x + (center.size.width - next.size.width) * 0.5,
            center.origin.y + (center.size.height - next.size.height) * 0.5,
        ));
        self.graph.reflectScrolledClipView(&clip);
        Ok(())
    }

    pub fn toggle_card_capture(&self) {
        self.card_drawer.toggle_capture();
    }

    pub fn card_kind(&self) {
        self.card_drawer.change_kind();
    }

    pub fn filter_cards(&mut self, owner: &Controller, store: &Store, more: bool) -> Result<()> {
        self.card_drawer.reload(owner, store, more)
    }

    pub fn capture_card(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        if let Err(error) = self.card_drawer.capture(store) {
            self.card_drawer.message(&error.to_string());
            return Ok(());
        }
        self.update_card_count(store)?;
        self.filter_cards(owner, store, false)
    }

    fn update_card_count(&self, store: &Store) -> Result<()> {
        let count = store.card_count()?;
        self.card_button.setTitle(&ns(&format!("卡片集 {count}")));
        Ok(())
    }

    pub fn rehearse_card_drawer(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        self.toggle_cards(owner, store)?;
        self.toggle_card_capture();
        self.card_drawer.rehearsal_text("记录一个还没有归位的想法");
        self.capture_card(owner, store)?;
        self.toggle_card_capture();
        Ok(())
    }

    pub fn rehearsal_card_ids(&self) -> Vec<i64> {
        self.card_drawer.rehearsal_ids()
    }

    fn show_pages(&mut self, owner: &Controller, items: &[crate::questions::Question]) {
        let m = owner.mtm();
        let doc = NSView::initWithFrame(
            m.alloc(),
            rect(0.0, 0.0, self.page_strip.bounds().size.width, 38.0),
        );
        self.page_buttons.clear();
        let mut x = 0.0;
        for page in items.iter().filter(|page| page.parent.is_none()) {
            let width = (page.title.chars().count() as f64 * 13.0 + 28.0).clamp(96.0, 240.0);
            let tab = action_button(
                owner,
                &doc,
                &page.title,
                "",
                sel!(selectQuestionPage:),
                rect(x, 2.0, width, 35.0),
                (self.page_root == Some(page.id)).then_some(0xfffefa),
            );
            tab.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            tab.setTag(page.id as isize);
            tab.setToolTip(Some(&ns(&page.title)));
            self.page_buttons.push(tab);
            x += width + 4.0;
        }
        let plus = action_button(
            owner,
            &doc,
            "",
            "plus",
            sel!(createQuestionPage:),
            rect(x, 2.0, 33.0, 35.0),
            None,
        );
        plus.setAccessibilityLabel(Some(&ns("新建问题页")));
        plus.setToolTip(Some(&ns("新建问题页")));
        doc.setFrameSize(NSSize::new(
            (x + 36.0).max(self.page_strip.bounds().size.width),
            38.0,
        ));
        self.page_strip.setDocumentView(Some(&doc));
        if let Some(tab) = self
            .page_buttons
            .iter()
            .find(|tab| Some(tab.tag() as i64) == self.page_root)
        {
            if let Some(parent) = unsafe { tab.superview() } {
                doc.scrollRectToVisible(doc.convertRect_fromView(tab.frame(), Some(&parent)));
            }
        }
    }

    pub fn update_links(&mut self, store: &Store) -> Result<()> {
        let Some((id, _)) = &self.active else {
            return Ok(());
        };
        let id = *id;
        let mut rows = Vec::new();
        let children = if let Some(items) = &self.projection {
            items
                .iter()
                .filter(|item| item.parent == Some(id) && item.cross_number.is_none())
                .map(|item| (item.id, item.title.clone()))
                .collect()
        } else {
            store.question_children(id)?
        };
        for (child, title) in children {
            let number = self
                .node_numbers
                .get(&child)
                .map(String::as_str)
                .unwrap_or("");
            rows.push(Row::link(
                format!("{number}   {title}"),
                "",
                sel!(openDetailChild:),
                child,
                true,
            ));
        }
        let crosses = store.related_crosses(id)?;
        if !crosses.is_empty() {
            rows.push(Row::heading("关联主题", true));
            for (cross, ordinal, title) in crosses {
                rows.push(Row::link(
                    format!("X{ordinal}   {title}"),
                    "",
                    sel!(openDetailChild:),
                    cross,
                    false,
                ));
            }
        }
        self.linked_ids.clear();
        self.linked_boards.clear();
        let cards = store.question_cards(id)?;
        for card in &cards {
            self.linked_ids.push(Material::Card(card.id));
        }
        let readings = store.question_reading_links(id)?;
        self.linked_ids
            .extend(readings.iter().map(|record| Material::Reading(record.id)));
        if !self.branch_actions.isHidden() {
            let excerpts = store.question_excerpts(id)?;
            let boards = store.linked_reading_notes(id)?;
            let marker = if self.reading_expanded { "▾" } else { "▸" };
            let toggle = Row::link(
                format!(
                    "{marker} 阅读笔记 · {}",
                    readings.len() + excerpts.len() + boards.len()
                ),
                "",
                sel!(toggleQuestionReading:),
                0,
                true,
            );
            if self.reading_expanded {
                rows.push(toggle.with_accessory("摘录原文", sel!(addQuestionExcerpt:)));
                if readings.is_empty() && excerpts.is_empty() && boards.is_empty() {
                    rows.push(Row::heading("暂无阅读笔记", false));
                }
                let mut items = Vec::with_capacity(excerpts.len() + readings.len());
                for (id, excerpt) in excerpts {
                    let title = excerpt
                        .quote
                        .lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or_default();
                    items.push((
                        excerpt.book,
                        excerpt.author,
                        excerpt.chapter,
                        Row::link(
                            title,
                            excerpt.locator,
                            sel!(openQuestionExcerpt:),
                            id,
                            false,
                        ),
                    ));
                }
                for reading in readings {
                    let location = format!(
                        "第 {} {}",
                        reading.page + 1,
                        if reading.epub { "节" } else { "页" }
                    );
                    items.push((
                        reading.book,
                        reading.author,
                        reading.chapter,
                        Row::link(
                            format!("{}   {}", reading.label, reading.preview),
                            location,
                            sel!(openQuestionReading:),
                            reading.id,
                            false,
                        ),
                    ));
                }
                for link in boards {
                    let index = self.linked_boards.len();
                    self.linked_boards.push((link.book, link.id));
                    let title = if link.title.is_empty() {
                        "未命名笔记".into()
                    } else {
                        link.title
                    };
                    items.push((
                        link.book_title,
                        String::new(),
                        String::new(),
                        Row::link(
                            title,
                            "",
                            sel!(openReadingBoardFromQuestion:),
                            index as i64,
                            false,
                        ),
                    ));
                }
                items.sort_by_cached_key(|(book, author, chapter, _)| {
                    (
                        book.to_lowercase(),
                        author.to_lowercase(),
                        chapter.to_lowercase(),
                    )
                });
                let mut previous_book = None;
                let mut previous_chapter = None;
                for (book, author, chapter, row) in items {
                    let key = (book.to_lowercase(), author.to_lowercase());
                    if previous_book.as_ref() != Some(&key) {
                        rows.push(Row::heading(
                            if author.is_empty() {
                                book
                            } else {
                                format!("{book} · {author}")
                            },
                            true,
                        ));
                        previous_book = Some(key);
                        previous_chapter = None;
                    }
                    let chapter = if chapter.is_empty() {
                        "未标章节".into()
                    } else {
                        chapter
                    };
                    let key = chapter.to_lowercase();
                    if previous_chapter.as_ref() != Some(&key) {
                        rows.push(Row::heading(chapter, false));
                        previous_chapter = Some(key);
                    }
                    rows.push(row);
                }
            } else {
                rows.push(toggle);
            }
        }
        if !cards.is_empty() {
            rows.push(Row::heading("来自卡片", true));
            for (index, card) in cards.iter().enumerate() {
                rows.push(Row::link(
                    format!("{}   {}", card.kind.label(), card.preview),
                    "",
                    sel!(openLinkedCard:),
                    index as i64,
                    false,
                ));
            }
        }
        let history = self.versions.get(1..).unwrap_or_default();
        if !history.is_empty() {
            let marker = if self.history_expanded { "▾" } else { "▸" };
            rows.push(Row::link(
                format!("{marker} 此前的修订记录（{}）", history.len()),
                "",
                sel!(toggleQuestionHistory:),
                0,
                true,
            ));
            if self.history_expanded {
                for version in history {
                    rows.push(Row::link(
                        format!("版本 {} · {}", version.version, timestamp(version.saved_at)),
                        &version.reason,
                        sel!(reviewQuestionVersion:),
                        version.version,
                        false,
                    ));
                }
            }
        }
        let thoughts = store.question_thoughts(id)?;
        rows.push(Row::heading(
            format!("后来想到的 · {}", thoughts.len()),
            true,
        ));
        for thought in thoughts {
            let reason = if thought.reason.is_empty() {
                String::new()
            } else {
                format!(" · 修改原因 {}", thought.reason)
            };
            let reply = if thought.reply.is_some() {
                " · 已回答"
            } else {
                " · 回答"
            };
            let date = timestamp(thought.created_at);
            rows.push(Row::link(
                thought.body,
                format!("{date} · {}{reason}{reply}", thought.origin),
                sel!(replyQuestionThought:),
                thought.id,
                false,
            ));
        }
        let mut after = Vec::new();
        let connections = store.question_connections(id)?;
        let explicit = store.manual_question_links(id)?;
        let marker = if self.connections_expanded {
            "▾"
        } else {
            "▸"
        };
        let toggle = Row::link(
            format!("{marker} 联系 · {}", explicit.len() + connections.len()),
            "",
            sel!(toggleQuestionConnections:),
            0,
            true,
        );
        if self.connections_expanded {
            after.push(toggle.with_accessory("手动连接", sel!(addQuestionConnection:)));
            for link in explicit {
                after.push(
                    Row::link(
                        format!(
                            "{} {}    {}",
                            if link.outgoing { "→" } else { "←" },
                            link.relation,
                            link.title
                        ),
                        "",
                        sel!(openDetailChild:),
                        link.other,
                        false,
                    )
                    .with_accessory_id(
                        "解除联系",
                        sel!(removeQuestionConnection:),
                        link.id,
                    ),
                );
            }
            for (id, title) in connections {
                let index = self.linked_ids.len();
                self.linked_ids.push(Material::Connection(id));
                after.push(Row::link(
                    title,
                    "",
                    sel!(openLinkedCard:),
                    index as i64,
                    false,
                ));
            }
        } else {
            self.linked_ids.extend(
                connections
                    .into_iter()
                    .map(|(id, _)| Material::Connection(id)),
            );
            after.push(toggle);
        }
        let clip = self.editor_scroll.contentView();
        let viewport = clip.bounds();
        let from_top =
            (self.editor_document.bounds().size.height - viewport.size.height - viewport.origin.y)
                .max(0.0);
        let width = viewport.size.width;
        let height = self.followups.layout(rows, after, width);
        let record_height = self.resize_current_record(width, height);
        self.editor_document
            .setFrameSize(NSSize::new(width, height + record_height));
        clip.scrollToPoint(NSPoint::new(
            0.0,
            (height + record_height - viewport.size.height - from_top).max(0.0),
        ));
        self.editor_scroll.reflectScrolledClipView(&clip);
        Ok(())
    }

    fn resize_current_record(&self, width: f64, below: f64) -> f64 {
        let minimum: f64 = if self.body.isEditable() { 156.0 } else { 52.0 };
        let measured = if let Some(manager) = unsafe { self.body.layoutManager() }
            && let Some(text) = unsafe { self.body.textContainer() }
        {
            manager.ensureLayoutForTextContainer(&text);
            manager.usedRectForTextContainer(&text).size.height + 12.0
        } else {
            minimum
        };
        let body_height = measured.clamp(minimum, 850.0);
        let extra = body_height - 52.0;
        // Keep provenance above the actions, including while editing a long draft.
        let source_space = if self.provenance.isHidden() { 0.0 } else { 26.0 };
        let height = 177.0 + extra + source_space;
        self.record_panel.setFrame(rect(0.0, below, width, height));
        self.record_panel
            .setBoundsOrigin(NSPoint::new(0.0, 197.0 - extra - source_space));
        let set_y =
            |view: &NSView, y| view.setFrameOrigin(NSPoint::new(view.frame().origin.x, y - extra));
        self.body_scroll.setFrame(rect(
            159.0,
            271.0 - extra,
            (width - 320.0).max(300.0),
            body_height,
        ));
        set_y(&self.provenance, 247.0);
        set_y(&self.branch_actions, 222.0 - source_space);
        set_y(&self.edit_sources, 224.0 - source_space);
        set_y(&self.question_more, 224.0 - source_space);
        debug_assert!(
            self.provenance.isHidden()
                || self.branch_actions.isHidden()
                || self.provenance.frame().origin.y >= self.branch_actions.frame().origin.y
                    + self.branch_actions.frame().size.height
        );
        height
    }

    pub fn toggle_reading(&mut self, store: &Store) -> Result<()> {
        self.reading_expanded = !self.reading_expanded;
        self.update_links(store)
    }

    pub fn add_excerpt(&mut self, store: &Store) -> Result<()> {
        let Some((question, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let question = *question;
        self.flush(store)?;
        if let Some(excerpt) = question_excerpt_view::ask(self.window.mtm()) {
            let id = store.create_question_excerpt(question, &excerpt)?;
            self.update_links(store)?;
            self.open_excerpt(store, id)?;
        }
        Ok(())
    }

    pub fn open_excerpt(&self, store: &Store, id: i64) -> Result<()> {
        let Some((question, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let (excerpt, created) = store.question_excerpt(*question, id)?;
        self.excerpt_drawer.show(&excerpt, Some(created), None);
        Ok(())
    }

    pub fn open_question_reading(&self, store: &Store, id: i64) -> Result<()> {
        let Some((question, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let link = store
            .question_reading_links(*question)?
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or("找不到这条阅读笔记。")?;
        let mark = store.reading_mark(id)?.ok_or("找不到阅读原文。")?;
        let note = store.process_note(id)?;
        let created = note.as_ref().map(|note| note.created_at);
        let excerpt = Excerpt {
            book: link.book,
            author: link.author,
            chapter: link.chapter,
            locator: format!(
                "第 {} {}",
                link.page + 1,
                if link.epub { "节" } else { "页" }
            ),
            quote: mark.anchor.quote,
            interpretation: note.map(|note| note.body).unwrap_or_default(),
        };
        self.excerpt_drawer.show(&excerpt, created, Some(id));
        Ok(())
    }

    pub fn close_excerpt(&self) {
        self.excerpt_drawer.close();
    }

    pub fn toggle_connections(&mut self, store: &Store) -> Result<()> {
        self.connections_expanded = !self.connections_expanded;
        self.update_links(store)
    }

    pub fn add_manual_connection(&mut self, store: &Store) -> Result<()> {
        let Some((id, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        self.flush(store)?;
        let m = self.window.mtm();
        let others = store
            .questions()?
            .into_iter()
            .filter(|q| q.id != id)
            .collect::<Vec<_>>();
        if others.is_empty() {
            return Err("请先添加另一个可连接的问题。".into());
        }
        let pane = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 495.0, 97.0));
        let relation =
            NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 61.0, 495.0, 28.0), false);
        relation.setAccessibilityLabel(Some(&ns("关系")));
        for kind in crate::question_organization::RELATIONS {
            relation.addItemWithTitle(&ns(kind));
        }
        pane.addSubview(&relation);
        let target =
            NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 17.0, 495.0, 29.0), false);
        target.setAccessibilityLabel(Some(&ns("连接到")));
        for item in &others {
            target.addItemWithTitle(&ns(&format!(
                "{} · {}",
                self.node_numbers
                    .get(&item.id)
                    .map_or("核心", String::as_str),
                item.title
            )));
        }
        pane.addSubview(&target);
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("手动连接"));
        alert.setAccessoryView(Some(&pane));
        alert.addButtonWithTitle(&ns("连接"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() == NSAlertFirstButtonReturn {
            let target = others
                .get(target.indexOfSelectedItem().max(0) as usize)
                .ok_or("请选择连接的问题。")?;
            let kind = crate::question_organization::RELATIONS
                [relation.indexOfSelectedItem().clamp(0, 3) as usize];
            store.link_questions(id, target.id, kind)?;
            self.update_links(store)?;
        }
        Ok(())
    }

    pub fn remove_manual_connection(&mut self, store: &Store, link: i64) -> Result<()> {
        if let Some((id, _)) = &self.active {
            store.unlink_questions(*id, link)?;
            self.update_links(store)?;
        }
        Ok(())
    }

    pub fn archive_active(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let Some((id, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        self.flush(store)?;
        let Some((parent, _)) = store.question_parent(id)? else {
            return Ok(());
        };
        let title = store.question_detail(id)?.draft.title;
        let alert = NSAlert::new(owner.mtm());
        alert.setMessageText(&ns("归档原问题 · 1/2"));
        alert.setInformativeText(&ns(&format!(
            "将从问题图收起「{title}」及其分支。原文、修订和关联会保留。"
        )));
        alert.addButtonWithTitle(&ns("继续"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return Ok(());
        }
        if ask_text(owner.mtm(), "最后确认 · 2/2", "输入归档", "归档").as_deref() == Some("归档")
        {
            store.archive_question_branch(id)?;
            self.close_editor(store)?;
            self.reload(owner, store)?;
            self.select(store, parent)?;
        }
        Ok(())
    }

    pub fn update_delete(&self, store: &Store) {
        self.delete
            .setHidden(self.active.is_none() || !crate::plugins::enabled(store.root()));
    }

    pub fn delete_active(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let Some((id, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        if !crate::plugins::enabled(store.root()) {
            return Ok(());
        }
        self.flush(store)?;
        let title = store.question_detail(id)?.draft.title;
        if !crate::plugins::confirm_delete(
            owner.mtm(),
            &title,
            "当前内容及其原有分支会从问题图收起。",
        ) {
            return Ok(());
        }
        let next_page = store.archive_for_plugin(id)?;
        self.hide_editor();
        self.active = None;
        if self.page_root == Some(id)
            && let Some(next) = next_page
        {
            self.switch_page(owner, store, next)?;
        } else {
            self.reload(owner, store)?;
            self.update_selection();
        }
        Ok(())
    }

    pub fn recover_archives(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let rows = store.archived_questions()?;
        if rows.is_empty() {
            self.message("暂无归档的问题。");
            return Ok(());
        }
        let m = owner.mtm();
        let picker =
            NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 0.0, 425.0, 30.0), false);
        for (_, title) in &rows {
            picker.addItemWithTitle(&ns(title));
        }
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("已归档的问题"));
        alert.setAccessoryView(Some(&picker));
        alert.addButtonWithTitle(&ns("恢复"));
        alert.addButtonWithTitle(&ns("关闭"));
        if alert.runModal() == NSAlertFirstButtonReturn
            && let Some((id, _)) = rows.get(picker.indexOfSelectedItem().max(0) as usize)
        {
            store.restore_question_branch(*id)?;
            self.show_question(owner, store, *id)?;
        }
        Ok(())
    }

    pub fn toggle_history(&mut self, store: &Store) -> Result<()> {
        self.history_expanded = !self.history_expanded;
        self.update_links(store)
    }

    pub fn show_cards_from_editor(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        self.close_editor(store)?;
        if self.card_drawer.view.isHidden() {
            self.toggle_cards(owner, store)?;
        }
        Ok(())
    }

    pub fn linked_board_at(&self, index: usize) -> Option<(String, Option<i64>)> {
        self.linked_boards.get(index).cloned()
    }

    pub fn linked_material_at(&self, index: isize) -> Option<Material> {
        self.linked_ids.get(usize::try_from(index).ok()?).copied()
    }

    pub fn thought_options_changed(&mut self) {
        self.followups.update_options();
        self.changed();
    }

    pub fn save_thought(&mut self, store: &mut Store) -> Result<()> {
        let Some((id, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        self.flush(store)?;
        store.add_question_thought(id, &self.followups.draft())?;
        self.followups.load_draft(Default::default());
        self.update_links(store)?;
        self.message("思考已保存");
        Ok(())
    }

    pub fn focus_section(
        &mut self,
        store: &Store,
        part: crate::library_search::Section,
    ) -> Result<()> {
        match part {
            crate::library_search::Section::Thought(id) => self.reply_to_thought(store, id),
            crate::library_search::Section::Excerpt(id) => {
                self.reading_expanded = true;
                self.update_links(store)?;
                self.open_excerpt(store, id)
            }
        }
    }

    pub fn reply_to_thought(&mut self, store: &Store, thought_id: i64) -> Result<()> {
        let Some((id, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        self.flush(store)?;
        let thought = store
            .question_thoughts(id)?
            .into_iter()
            .find(|entry| entry.id == thought_id)
            .ok_or("找不到这条思考。")?;
        if let Some(body) = question_detail_flow::thought_reply(self.window.mtm(), &thought) {
            store.save_question_thought_reply(id, thought_id, &body)?;
            self.update_links(store)?;
        }
        Ok(())
    }

    pub fn message(&self, text: &str) {
        let text = ns(text);
        self.status.setStringValue(&text);
        self.status.setHidden(text.length() == 0);
        self.status.setToolTip(Some(&text));
        if self.editor_overlay.isHidden() && text.length() > 0 {
            self.graph_count.setStringValue(&text);
        }
    }

    fn set_revision_mode(&self, editing: bool) {
        self.title.setEditable(editing);
        if editing {
            self.title.setToolTip(None);
        } else {
            self.title.setToolTip(Some(&self.title.stringValue()));
        }
        self.title.setSelectable(true);
        self.body.setEditable(editing);
        self.body.setSelectable(true);
        self.reason.setHidden(!editing);
        self.save_surface.setHidden(!editing);
        self.revision_footer.setHidden(!editing);
        let clip = self.editor_scroll.contentView();
        let previous = clip.bounds();
        let height = self.editor_document.bounds().size.height;
        let from_top = (height - previous.size.height - previous.origin.y).max(0.0);
        let mut frame = self.editor_scroll.frame();
        let bottom = if editing { 55.0 } else { 0.0 };
        frame.size.height += frame.origin.y - bottom;
        frame.origin.y = bottom;
        self.editor_scroll.setFrame(frame);
        clip.scrollToPoint(NSPoint::new(
            0.0,
            (height - clip.bounds().size.height - from_top).max(0.0),
        ));
        self.editor_scroll.reflectScrolledClipView(&clip);
        self.empty_record
            .setHidden(editing || !self.body.string().to_string().trim().is_empty());
        self.revise.setEnabled(!editing);
        self.revise.setTitle(&ns(if editing {
            "正在修订"
        } else {
            "修订当前记录"
        }));
    }

    pub fn begin_revision(&self) {
        if self.active.is_some() {
            self.set_revision_mode(true);
            self.window.makeFirstResponder(Some(&self.body));
        }
    }

    pub(crate) fn reload(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let items = store.questions()?;
        if !items.iter().any(|item| Some(item.id) == self.page_root) {
            self.page_root = store.active_question_page()?.or_else(|| {
                items
                    .iter()
                    .find(|item| item.parent.is_none())
                    .map(|item| item.id)
            });
            if let Some(id) = self.page_root {
                self.expanded.clear();
                self.read_view(store,id);
            }
        }
        self.show_pages(owner, &items);
        self.update_card_count(store)?;
        self.projection = self
            .page_root
            .map(|page| store.collection_projection(page, &items))
            .transpose()?
            .flatten();
        let current = self.projection.as_deref().unwrap_or(&items);
        let nodes = self
            .page_root
            .map_or_else(Vec::new, |root| tree_for_page(current, root));
        let sources = store.cross_sources()?;
        let mut layout = cross_layout::arrange(&nodes, &sources, &self.expanded);
        let all_nodes = tree(&items);
        let names: HashMap<_, _> = all_nodes
            .iter()
            .chain(&nodes)
            .map(|node| (node.question.id, node_label(node)))
            .collect();
        let numbers: HashMap<_, _> = all_nodes
            .iter()
            .chain(&nodes)
            .map(|node| {
                (
                    node.question.id,
                    if node.number.is_empty() {
                        "核心".into()
                    } else {
                        node.number.clone()
                    },
                )
            })
            .collect();
        self.node_numbers.clone_from(&numbers);
        self.source_catalog = sources
            .iter()
            .map(|(&id, points)| {
                (
                    id,
                    points
                        .iter()
                        .filter_map(|source| {
                            Some((
                                *source,
                                numbers.get(source)?.clone(),
                                names.get(source)?.clone(),
                            ))
                        })
                        .collect(),
                )
            })
            .collect();
        let viewport = self.graph.bounds().size;
        let full_width = viewport.width
            + if self.card_drawer.view.isHidden() {
                0.
            } else {
                crate::card_drawer::Drawer::WIDTH
            };
        let padding = NSPoint::new(full_width * 0.75, viewport.height * 0.75);
        if let Some(frame) = self.page_root.and_then(|root| layout.frames.get(&root)) {
            let x = (full_width / 2.0 - frame.size.width / 2.0 - frame.origin.x).max(0.0);
            let y = (viewport.height * 0.614 - frame.size.height / 2.0 - frame.origin.y).max(0.0);
            layout.translate(x + padding.x, y + padding.y);
        }
        let size = layout.size();
        self.fit_target = layout.target_bounds();
        let clip = self.graph.contentView();
        let previous = clip.bounds().origin;
        self.canvas.setFrameSize(NSSize::new(
            size.width.max(viewport.width + padding.x) + padding.x,
            size.height.max(viewport.height + padding.y) + padding.y,
        ));
        let bounds = self.fit_target;
        let auto = NSPoint::new(
            bounds.origin.x + ((bounds.size.width - viewport.width) / 2.0).min(0.0),
            bounds.origin.y + (bounds.size.height - viewport.height) / 2.0,
        );
        let origin = if self.using_default_camera(previous) {
            auto
        } else {
            previous
        };
        clip.scrollToPoint(origin);
        self.graph.reflectScrolledClipView(&clip);
        self.graph_default = auto;
        self.pan_initialized = self.fit_target.size.width > 0.;
        for card in self
            .cards
            .drain()
            .chain(self.badges.drain())
            .chain(self.toggles.drain())
            .map(|(_, view)| view)
        {
            card.removeFromSuperview();
        }
        for label in self.node_labels.drain(..) {
            label.removeFromSuperview();
        }
        let crossed = appearance::color(0x754d92, 0xd7b9f1);
        // Share fonts and dynamic colours across the whole canvas.
        let root_font = NSFont::fontWithName_size(&ns("Songti SC Bold"), 18.0)
            .unwrap_or_else(|| NSFont::boldSystemFontOfSize(17.0));
        let node_font = NSFont::systemFontOfSize(16.0);
        let index_font = NSFont::systemFontOfSize_weight(12.0, unsafe { NSFontWeightMedium });
        let node_ink = appearance::color(0x30474c, 0xd5e1e5);
        let branch_ink = appearance::color(0x526c77, 0xa2b9c5);
        let root_ink = appearance::color(0x365949, 0xbddac6);
        let mut faces = Vec::with_capacity(layout.frames.len() + layout.badges.len());
        for node in &nodes {
            let id = node.question.id;
            let Some(frame) = layout.frames.get(&id) else {
                continue;
            };
            let label = &names[&id];
            let item = button(owner, "", sel!(selectQuestion:), *frame);
            item.setButtonType(NSButtonType::OnOff);
            item.setBordered(false);
            item.setAccessibilityLabel(Some(&ns(label)));
            item.setToolTip(Some(&ns(label)));
            item.setTag(id as isize);
            let style = if node.question.is_answer {
                CardStyle::Answer
            } else if node.cross.is_some() {
                CardStyle::Cross
            } else if node.depth == 0 {
                CardStyle::Root
            } else {
                CardStyle::Question
            };
            let kicker = node
                .number
                .is_empty()
                .then_some("核心问题")
                .unwrap_or(&node.number);
            let tag = NSTextField::labelWithString(&ns(kicker), owner.mtm());
            let accent = match style {
                CardStyle::Root | CardStyle::Answer => &root_ink,
                CardStyle::Cross => &crossed,
                _ => &branch_ink,
            };
            tag.setFont(Some(&index_font));
            tag.setTextColor(Some(accent));
            tag.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            let title =
                NSTextField::wrappingLabelWithString(&ns(&node.question.title), owner.mtm());
            let root = matches!(style, CardStyle::Root);
            title.setFont(Some(if root { &root_font } else { &node_font }));
            title.setTextColor(Some(if root { &root_ink } else { &node_ink }));
            title.setMaximumNumberOfLines(2);
            if let Some(cell) = title.cell() {
                cell.setTruncatesLastVisibleLine(true);
            }
            let width = frame.size.width - 32.0;
            let multiline = title.intrinsicContentSize().width > width
                || node.question.title.contains('\n');
            let top = frame.origin.y + if multiline { 6.0 } else { 16.0 };
            let left = frame.origin.x + 16.0;
            let reserved = if node.cross == Some(id) { 52.0 } else { 0.0 };
            tag.setFrame(rect(left, top, width - reserved, 18.0));
            title.setFrame(rect(left, top + 21.0, width, if multiline { 54.0 } else { 30.0 }));
            self.canvas.addSubview(&tag);
            self.canvas.addSubview(&title);
            self.node_labels.extend([tag, title]);
            faces.push((id, *frame, style));
            self.canvas.addSubview(&item);
            self.cards.insert(id, item);
            if node.cross == Some(id) {
                let control = button(
                    owner,
                    "收起",
                    sel!(toggleCrossBranch:),
                    rect(
                        frame.origin.x + frame.size.width - 65.0,
                        top - 3.0,
                        55.0,
                        24.0,
                    ),
                );
                appearance::toolbar_button(&control);
                control.setTag(id as isize);
                control.setContentTintColor(Some(&crossed));
                control.setAccessibilityLabel(Some(&ns(&format!("收起 {} 交叉分支", node.number))));
                self.canvas.addSubview(&control);
                self.toggles.insert(id, control);
            }
        }
        for badge in &layout.badges {
            let id = badge.id;
            let name = &names[&id];
            let number = name.split_whitespace().next().unwrap_or("X");
            let points = sources.get(&id).map_or(&[][..], Vec::as_slice);
            let labels = points
                .iter()
                .filter_map(|point| names.get(point).map(String::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            let tooltip = ns(&format!("{name}\n{labels}"));
            let x = badge.frame.origin.x;
            let y = badge.frame.origin.y;
            let width = badge.frame.size.width;
            let height = badge.frame.size.height;
            let (note, toggle) = if badge.vertical {
                (
                    rect(x, y, width, 23.0),
                    rect(x, y + 23.0, width, height - 23.0),
                )
            } else {
                (
                    rect(x, y, width - 51.0, height),
                    rect(x + width - 51.0, y, 51.0, height),
                )
            };
            let caption = if badge.vertical {
                number.to_owned()
            } else {
                format!("●  {number} 关联 {} 个问题", points.len())
            };
            let note = button(owner, &caption, sel!(selectQuestion:), note);
            appearance::toolbar_button(&note);
            note.setButtonType(NSButtonType::OnOff);
            note.setControlSize(NSControlSize::Small);
            note.setTag(id as isize);
            note.setToolTip(Some(&tooltip));
            note.setAccessibilityLabel(Some(&ns(name)));
            note.setContentTintColor(Some(&crossed));
            self.canvas.addSubview(&note);
            self.badges.insert(id, note);
            let open = self.expanded.contains(&id);
            let toggle = button(
                owner,
                if badge.vertical {
                    if open { "▾" } else { "▸" }
                } else if open {
                    "收起"
                } else {
                    "展开"
                },
                sel!(toggleCrossBranch:),
                toggle,
            );
            appearance::toolbar_button(&toggle);
            toggle.setControlSize(NSControlSize::Small);
            toggle.setTag(id as isize);
            toggle.setAccessibilityLabel(Some(&ns(&format!(
                "{} {number}",
                if open { "收起" } else { "展开" }
            ))));
            toggle.setContentTintColor(Some(&crossed));
            self.canvas.addSubview(&toggle);
            self.toggles.insert(id, toggle);
            faces.push((id, badge.frame, CardStyle::Badge));
        }
        self.cross_owners = layout.owners;
        self.canvas.ivars().cards.replace(faces);
        self.canvas.ivars().branches.replace(layout.edges);
        self.canvas.ivars().bands.replace(layout.bands);
        self.canvas.ivars().junctions.replace(layout.junctions);
        self.canvas.setNeedsDisplay(true);
        self.graph_count.setStringValue(&ns(&format!(
            "{} 个问题 · {} 个交叉板块 · {} 张已连接卡片",
            nodes
                .iter()
                .filter(|node| node.cross.is_none() && !node.question.is_answer)
                .count(),
            nodes
                .iter()
                .filter(|node| node.cross == Some(node.question.id))
                .count(),
            store.page_linked_card_count(self.page_root)?
        )));
        self.add.setTitle(&ns(if self.cards.is_empty() {
            "写下核心问题"
        } else {
            "添加一级问题"
        }));
        self.add
            .setEnabled(self.cards.is_empty() || self.active.is_some());
        self.add_cross.setEnabled(items.len() >= 2);
        self.update_selection();
        Ok(())
    }

    fn update_selection(&mut self) {
        let selected = self.active.as_ref().map(|(id, _)| *id);
        self.canvas.ivars().selected.set(selected);
        let branch = selected.and_then(|id| self.cross_owners.get(&id)).copied();
        for (&id, card) in &self.cards {
            card.setState(if selected == Some(id) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        for (&id, badge) in &self.badges {
            badge.setState(if branch == Some(id) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        self.edit_sources
            .setHidden(!selected.is_some_and(|id| branch == Some(id)));
        self.visible_sources.clear();
        self.source_menu.removeAllItems();
        let choices = branch.and_then(|id| self.source_catalog.get(&id));
        self.source_menu.setHidden(choices.is_none());
        if let Some(choices) = choices {
            let summary = choices
                .iter()
                .map(|(_, number, _)| number.as_str())
                .collect::<Vec<_>>()
                .join("、");
            self.source_menu
                .addItemWithTitle(&ns(&format!("来源 · {summary}")));
            self.source_menu.setToolTip(Some(&ns(&summary)));
            for (id, _, label) in choices {
                self.visible_sources.push(*id);
                self.source_menu.addItemWithTitle(&ns(label));
            }
            self.source_menu.selectItemAtIndex(0);
        }
        self.canvas.ivars().focused.set(branch);
        self.canvas.setNeedsDisplay(true);
    }

    pub fn toggle_branch(&mut self, owner: &Controller, store: &Store, id: i64) -> Result<()> {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.reload(owner, store)?;
        self.canvas.ivars().focused.set(Some(id));
        self.canvas.setNeedsDisplay(true);
        Ok(())
    }

    pub fn open_cross_source(&mut self, owner: &Controller, store: &Store) -> Result<()> {
        let id = self
            .source_menu
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|index| self.visible_sources.get(index as usize))
            .copied();
        self.source_menu.selectItemAtIndex(0);
        if let Some(id) = id {
            self.show_question(owner, store, id)?;
        }
        Ok(())
    }

    pub fn select(&mut self, store: &Store, id: i64) -> Result<()> {
        if store.is_question_archived(id)? {
            return Err("这个问题已归档。".into());
        }
        if self
            .active
            .as_ref()
            .is_some_and(|(active, _)| *active == id)
        {
            self.update_delete(store);
            self.update_selection();
            return self.update_links(store);
        }
        self.flush(store)?;
        let detail = store.question_detail(id)?;
        self.close_excerpt();
        let (is_answer, origin, source) = store.question_source(id)?;
        let versions = store.question_history(id)?;
        let parent = self.displayed_parent(store, id)?;
        self.parent_button.setHidden(parent.is_none());
        if let Some((_, title)) = &parent {
            self.parent_button
                .setTitle(&ns(&format!("返回上层 · {title}")));
        }
        let number = self
            .node_numbers
            .get(&id)
            .map(String::as_str)
            .unwrap_or("核心");
        let kind = if is_answer {
            "独立回答".to_owned()
        } else if Some(id) == self.page_root {
            "核心问题".to_owned()
        } else if self.cross_owners.get(&id) == Some(&id) {
            format!("{number} / 交叉思考")
        } else {
            format!("{number} / 子问题")
        };
        self.editor_caption.setStringValue(&ns(&kind));
        self.write_editors(&detail.draft);
        self.set_revision_mode(detail.unsaved);
        self.branch_actions.setHidden(is_answer);
        if source.is_empty() && origin == "自己的思考" {
            self.provenance.setHidden(true);
        } else {
            self.provenance.setStringValue(&ns(&if source.is_empty() {
                origin
            } else {
                format!("{origin} · {source}")
            }));
            self.provenance.setHidden(false);
        }
        self.provenance.setToolTip(Some(&self.provenance.stringValue()));
        self.followups.load_draft(store.question_thought_draft(id)?);
        self.reading_expanded = false;
        self.history_expanded = false;
        self.connections_expanded = false;
        self.question_more.setHidden(is_answer || parent.is_none());
        self.versions = versions;
        self.active = Some((id, detail.draft));
        self.update_delete(store);
        self.update_links(store)?;
        let clip = self.editor_scroll.contentView();
        if let Some(document) = self.editor_scroll.documentView() {
            let top = (document.bounds().size.height - clip.bounds().size.height).max(0.0);
            clip.scrollToPoint(NSPoint::new(0.0, top));
            self.editor_scroll.reflectScrolledClipView(&clip);
        }
        self.due.clear();
        self.add.setEnabled(true);
        self.update_selection();
        if let Some(card) = self.cards.get(&id).or_else(|| self.badges.get(&id)) {
            self.canvas.scrollRectToVisible(card.frame());
        }
        self.message(if detail.unsaved {
            "已恢复草稿"
        } else {
            ""
        });
        Ok(())
    }

    pub fn create(&mut self, owner: &Controller, store: &mut Store, title: &str) -> Result<i64> {
        self.flush(store)?;
        let parent = self.active.as_ref().map(|(id, _)| *id);
        let id = store.create_question(parent, title)?;
        if let Some(branch) = parent.and_then(|id| self.cross_owners.get(&id)) {
            self.expanded.insert(*branch);
        }
        self.reload(owner, store)?;
        self.select(store, id)?;
        Ok(id)
    }

    pub fn prompt_record(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        answer: bool,
    ) -> Result<()> {
        let Some((parent, _)) = self.active.as_ref() else {
            return Ok(());
        };
        let parent = *parent;
        self.flush(store)?;
        if let Some(record) = question_detail_flow::ask_record(owner, answer) {
            self.create_record(owner, store, parent, &record)?;
        }
        Ok(())
    }

    fn create_record(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        parent: i64,
        record: &NewRecord,
    ) -> Result<i64> {
        let id = if let Some(summary) = self.page_root.filter(|_| self.in_collection()) {
            store.create_collection_record(summary, parent, record)?
        } else {
            store.create_question_record(parent, record)?
        };
        if let Some(branch) = self.cross_owners.get(&parent) {
            self.expanded.insert(*branch);
        }
        self.show_question(owner, store, id)?;
        Ok(id)
    }

    pub fn prompt_cross(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(store)?;
        let all = store.questions()?;
        let candidates = if let (Some(items), Some(page)) = (&self.projection, self.page_root) {
            tree_for_page(items, page)
        } else {
            tree(&all)
        };
        let Some(sources) = cross_picker::choose(owner.mtm(), &candidates, &[], None) else {
            return Ok(());
        };
        let Some(title) = ask_text(owner.mtm(), "新建交叉思考", "交叉思考标题", "创建")
        else {
            return Ok(());
        };
        self.create_cross(owner, store, &title, &sources)?;
        self.present_editor();
        self.begin_revision();
        self.update_links(store)
    }

    pub fn create_cross(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        title: &str,
        sources: &[i64],
    ) -> Result<i64> {
        self.flush(store)?;
        let id = if let Some(root) = self.page_root {
            store.create_cross_on_page(root, title, sources)?
        } else {
            store.create_cross(title, sources)?
        };
        self.expanded.insert(id);
        self.reload(owner, store)?;
        self.select(store, id)?;
        Ok(id)
    }

    pub fn choose_new_sources(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        let Some((id, _)) = &self.active else {
            return Ok(());
        };
        let id = *id;
        let links = store.cross_sources()?;
        let Some(previous) = links.get(&id) else {
            return Ok(());
        };
        self.flush(store)?;
        let items = store.questions()?;
        let Some(next) = cross_picker::choose(owner.mtm(), &tree(&items), previous, Some(id))
        else {
            return Ok(());
        };
        if cross::same_sources(previous, &next) {
            return Ok(());
        }
        let Some(reason) = ask_text(owner.mtm(), "调整关联问题", "修改原因", "保存关联")
        else {
            return Ok(());
        };
        self.revise_cross(owner, store, id, &next, &reason)
    }

    pub fn revise_cross(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        id: i64,
        sources: &[i64],
        reason: &str,
    ) -> Result<()> {
        self.flush(store)?;
        if store.revise_cross(id, sources, reason)? {
            self.reload(owner, store)?;
            self.versions = store.question_history(id)?;
            self.update_links(store)?;
            self.message("关联已更新");
        }
        Ok(())
    }

    fn writing_ime(&self) -> bool {
        NSTextInputClient::hasMarkedText(&*self.body)
            || self.followups.is_composing()
            || [&*self.title, &*self.reason].iter().any(|field| {
                field
                    .currentEditor()
                    .and_then(|editor| editor.downcast::<NSTextView>().ok())
                    .is_some_and(|editor| NSTextInputClient::hasMarkedText(&*editor))
            })
    }

    fn read_editors(&self) -> QuestionDraft {
        // During typing the field editor has the newest text before the cell
        // receives its value through the usual end-editing notification.
        let read = |field: &NSTextField| {
            field
                .currentEditor()
                .map(|editor| editor.string())
                .unwrap_or_else(|| field.stringValue())
                .to_string()
        };
        QuestionDraft {
            title: read(&self.title),
            body: self.body.string().to_string(),
            reason: read(&self.reason),
        }
    }

    fn write_editors(&self, draft: &QuestionDraft) {
        self.window.makeFirstResponder(None);
        self.title.setStringValue(&ns(&draft.title));
        self.body.setAllowsUndo(false);
        self.body.setString(&ns(&draft.body));
        self.body.setSelectedRange(NSRange::new(0, 0));
        self.body.scrollRangeToVisible(NSRange::new(0, 0));
        self.body.setAllowsUndo(true);
        self.reason.setStringValue(&ns(&draft.reason));
    }

    pub fn changed(&mut self) {
        self.followups.update_placeholder();
        if self.active.is_some() {
            self.due.changed(Instant::now());
        }
    }

    pub fn poll(&mut self, store: &Store) {
        if self.due.ready(Instant::now())
            && !self.writing_ime()
            && let Err(error) = self.flush(store)
        {
            self.due.retry(Instant::now());
            self.message(&error.to_string());
        }
    }

    pub fn flush(&mut self, store: &Store) -> Result<()> {
        let Some((id, old)) = self.active.as_ref() else {
            return Ok(());
        };
        if self.writing_ime() {
            return Err("请先完成正在输入的文字。".into());
        }
        let draft = self.read_editors();
        let id = *id;
        if old != &draft {
            let unsaved = store.question_draft(id, &draft)?;
            self.active = Some((id, draft));
            self.message(if unsaved { "草稿已保存" } else { "" });
        }
        if let Some(draft) = self.followups.pending_draft() {
            store.keep_question_thought_draft(id, &draft)?;
            self.followups.acknowledge(draft);
        }
        self.due.clear();
        Ok(())
    }

    pub fn commit(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(store)?;
        let Some((id, draft)) = self.active.as_ref() else {
            return Ok(());
        };
        let id = *id;
        if !store.save_question(id, draft)? {
            self.set_revision_mode(false);
            self.message("内容没有变动。");
            return Ok(());
        }
        let detail = store.question_detail(id)?;
        // The body is already on screen. Keep the editing position and undo stack.
        if self.title.currentEditor().is_some() || self.reason.currentEditor().is_some() {
            self.window.makeFirstResponder(None);
        }
        self.title.setStringValue(&ns(&detail.draft.title));
        self.reason.setStringValue(&ns(""));
        self.active = Some((id, detail.draft));
        self.versions = store.question_history(id)?;
        self.reload(owner, store)?;
        self.set_revision_mode(false);
        self.update_links(store)?;
        self.message("版本已保存");
        Ok(())
    }

    pub fn review(&self, mtm: MainThreadMarker, store: &Store, number: i64) -> Result<()> {
        let Some((id, _)) = &self.active else {
            return Ok(());
        };
        let Some(version) = self.versions.iter().find(|item| item.version == number) else {
            return Ok(());
        };
        let old = store.question_revision(*id, Some(version.version))?;
        let mut detail = format!("{}\n{}", timestamp(version.saved_at), old.reason);
        if let Some(sources) = store.cross_source_version(*id, version.version)? {
            let source_set: HashSet<_> = sources.into_iter().collect();
            let items = store.questions()?;
            let labels = tree(&items)
                .iter()
                .filter(|node| source_set.contains(&node.question.id))
                .map(node_label)
                .collect::<Vec<_>>()
                .join("、");
            detail.push_str(&format!("\n关联：{labels}"));
        }
        review_text(mtm, &old.title, &detail, &old.body);
        Ok(())
    }

    pub fn rehearse_question_detail(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        root: i64,
        question: i64,
    ) -> Result<()> {
        let answer = self.create_record(
            owner,
            store,
            root,
            &NewRecord {
                title: "阅读改变视角".into(),
                body: "这是一份独立回答。".into(),
                is_answer: true,
                origin: "自己的思考".into(),
                source: String::new(),
            },
        )?;
        assert_eq!(self.editor_caption.stringValue().to_string(), "独立回答");
        assert!(self.branch_actions.isHidden());
        let sibling = self.create_record(
            owner,
            store,
            root,
            &NewRecord {
                title: "第二个子问题".into(),
                body: String::new(),
                is_answer: false,
                origin: "自己的思考".into(),
                source: String::new(),
            },
        )?;
        assert_eq!(
            self.node_numbers.get(&sibling).map(String::as_str),
            Some("2")
        );
        assert_eq!(
            self.node_numbers.get(&answer).map(String::as_str),
            Some("回答")
        );
        self.show_question(owner, store, question)?;
        assert!(!self.reading_expanded);
        let book = "阅读札记";
        let chapter = "经验";
        let extract = store.create_question_excerpt(
            question,
            &Excerpt {
                book: book.into(),
                chapter: chapter.into(),
                locator: "页 3".into(),
                quote: "书中原话。".into(),
                interpretation: "我目前的理解。".into(),
                ..Default::default()
            },
        )?;
        let second_extract = store.create_question_excerpt(
            question,
            &Excerpt {
                book: book.into(),
                chapter: chapter.into(),
                locator: "页 4".into(),
                quote: "同章另一段。".into(),
                interpretation: "把它们放在一起回看。".into(),
                ..Default::default()
            },
        )?;
        assert!(second_extract > extract);
        self.toggle_reading(store)?;
        self.open_excerpt(store, extract)?;
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR")
            && let Some(editor) = self.editor_content()
        {
            crate::app::capture_test_view(
                &editor,
                &std::path::PathBuf::from(directory).join("question-excerpt.png"),
            )?;
        }
        self.close_excerpt();
        let draft = crate::question_thoughts::Draft {
            body: "值得保留的另一个解释。".into(),
            origin: "材料触发的想法".into(),
            changed: true,
            reason: "新的段落补充了语境。".into(),
        };
        self.followups.rehearse_writing(&draft);
        self.show_question(owner, store, sibling)?;
        assert_eq!(store.question_thought_draft(question)?, draft);
        self.show_question(owner, store, question)?;
        assert_eq!(self.followups.draft(), draft);
        assert!(!self.reading_expanded);
        self.save_thought(store)?;
        let thought = store
            .question_thoughts(question)?
            .pop()
            .ok_or("missing later thought")?;
        assert_eq!(thought.reason, draft.reason);
        assert_eq!(thought.origin, draft.origin);
        assert!(thought.created_at > 0);
        assert_eq!(self.followups.draft(), Default::default());
        assert!(
            store
                .save_question_thought_reply(sibling, thought.id, "错误窗口")
                .is_err()
        );
        store.save_question_thought_reply(question, thought.id, "我现在的回答。")?;
        assert!(
            store
                .save_question_thought_reply(question, thought.id, "不能覆盖")
                .is_err()
        );
        self.update_links(store)?;
        Ok(())
    }

    pub fn rehearsal_text(&self, title: &str, body: &str, reason: &str) {
        self.title.setStringValue(&ns(title));
        self.body.setString(&ns(body));
        self.reason.setStringValue(&ns(reason));
        self.body.didChangeText();
    }

    pub fn rehearsal_label(&self, id: i64) -> Option<String> {
        self.cards
            .get(&id)
            .and_then(|card| card.toolTip().map(|label| label.to_string()))
    }

    pub fn rehearsal_linked(&self) -> Option<i64> {
        self.linked_ids.iter().find_map(|entry| match entry {
            Material::Card(id) => Some(*id),
            Material::Reading(_) | Material::Connection(_) => None,
        })
    }

    pub fn rehearsal_materials(&self) -> &[Material] {
        &self.linked_ids
    }

    pub fn show_match(&self, query: &str) {
        if let Some(range) = crate::library_search::match_range(&self.body.string(), query) {
            self.window.makeFirstResponder(Some(&self.body));
            self.body.setSelectedRange(range);
            self.body.scrollRangeToVisible(range);
        }
    }

    pub fn rehearsed_question_editor(&self, id: i64) -> bool {
        !self.editor_overlay.isHidden()
            && self
                .active
                .as_ref()
                .is_some_and(|(active, _)| *active == id)
    }

    pub fn rehearsed_toolbar_right_inset(&self) -> (f64, f64) {
        let host = self.window.contentView().expect("主窗口");
        let right_inset = |button: &NSButton| {
            let bounds = button.convertRect_toView(button.bounds(), Some(&host));
            host.bounds().size.width - bounds.origin.x - bounds.size.width
        };
        (right_inset(&self.add_cross), right_inset(&self.card_button))
    }

    pub fn rehearsal_node_frame(&self, id: i64) -> Option<NSRect> {
        self.cards.get(&id).map(|card| card.frame())
    }

    pub fn editor_content(&self) -> Option<Retained<NSView>> {
        Some(self.editor_panel.clone())
    }

    pub fn rehearsal_editor_state(&self) -> (bool, bool) {
        (!self.editor_overlay.isHidden(), self.body.isEditable())
    }

    pub fn rehearsal_expand_control(&self, id: i64) -> bool {
        self.toggles.contains_key(&id)
    }

    pub fn rehearsal_sources(&self) -> &[i64] {
        &self.visible_sources
    }
}

fn action_button(
    owner: &Controller,
    parent: &NSView,
    title: &str,
    icon: &str,
    action: objc2::runtime::Sel,
    frame: NSRect,
    fill: Option<u32>,
) -> Retained<NSButton> {
    let ink = appearance::color(0x506873, 0xc8dce0);
    let control = if let Some(fill) = fill {
        let background = appearance::bordered_surface(
            owner.mtm(),
            frame,
            &appearance::color(fill, 0x29342f),
            &appearance::color(0xdfe5e1, 0x41504a),
            7.0,
        );
        background.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        parent.addSubview(&background);
        let control = button(
            owner,
            title,
            action,
            rect(3.0, 1.0, frame.size.width - 6.0, frame.size.height - 2.0),
        );
        background.addSubview(&control);
        control
    } else {
        let control = button(owner, title, action, frame);
        parent.addSubview(&control);
        control
    };
    appearance::toolbar_button(&control);
    control.setContentTintColor(Some(&ink));
    if !icon.is_empty() {
        appearance::add_icon(&control, icon);
    }
    control
}

fn node_label(node: &crate::questions::Node<'_>) -> String {
    if node.number.is_empty() {
        node.question.title.clone()
    } else {
        format!("{}  {}", node.number, node.question.title)
    }
}

fn ask_text(mtm: MainThreadMarker, title: &str, hint: &str, confirm: &str) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(title));
    let field = NSTextField::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 345.0, 26.0));
    field.setPlaceholderString(Some(&ns(hint)));
    alert.setAccessoryView(Some(&field));
    alert.addButtonWithTitle(&ns(confirm));
    alert.addButtonWithTitle(&ns("取消"));
    alert.window().setInitialFirstResponder(Some(&field));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

pub(crate) fn review_text(mtm: MainThreadMarker, title: &str, detail: &str, text: &str) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(detail));
    let scroll = NSTextView::scrollableTextView(mtm);
    scroll.setFrame(rect(0.0, 0.0, 435.0, 270.0));
    scroll.setBorderType(NSBorderType::BezelBorder);
    if let Some(body) = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
    {
        body.setEditable(false);
        body.setFont(Some(&NSFont::systemFontOfSize(14.0)));
        body.setString(&ns(text));
    }
    alert.setAccessoryView(Some(&scroll));
    alert.addButtonWithTitle(&ns("完成"));
    alert.runModal();
}

pub(crate) fn timestamp(milliseconds: i64) -> String {
    let date = NSDate::dateWithTimeIntervalSince1970(milliseconds as f64 / 1000.0);
    let format = NSDateFormatter::new();
    format.setDateFormat(Some(&ns("yyyy-MM-dd HH:mm:ss")));
    format.stringFromDate(&date).to_string()
}
