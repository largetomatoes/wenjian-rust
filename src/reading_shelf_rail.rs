use crate::app::{Controller, button, ns, popup, rect};
use crate::appearance;
use crate::bookshelf::Folder;
use crate::store::{Book, BookFormat};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, rc::Retained,
    runtime::Sel, sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};
use std::collections::HashMap;

use NSAutoresizingMaskOptions as A;

define_class!(
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    pub(crate) struct ShelfList;
    impl ShelfList {
        #[unsafe(method(isFlipped))]
        fn from_top(&self) -> bool { true }
    }
);

impl ShelfList {
    pub(crate) fn new(m: MainThreadMarker, size: NSSize) -> Retained<Self> {
        unsafe {
            objc2::msg_send![super(m.alloc::<Self>().set_ivars(())), initWithFrame:NSRect::new(NSPoint::ZERO,size)]
        }
    }
}

struct ScrollerColors {
    track: Retained<NSColor>,
    thumb: Retained<NSColor>,
}

define_class!(
    #[unsafe(super(NSScroller, NSControl, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars=ScrollerColors]
    struct ShelfScroller;
    impl ShelfScroller {
        #[unsafe(method(drawKnobSlotInRect:highlight:))]
        fn draw_slot(&self, _slot:NSRect, _highlighted:bool) {
            let frame=self.bounds();
            self.ivars().track.setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 7.0, 7.0).fill();
        }
        #[unsafe(method(drawKnob))]
        fn draw_thumb(&self) {
            let frame=self.rectForPart(NSScrollerPart::Knob);
            if self.knobProportion() < 1.0 && frame.size.height > 0.0 && frame.size.width > 6.0 {
                self.ivars().thumb.setFill();
                let bounds=rect(frame.origin.x+3.0,frame.origin.y+3.0,frame.size.width-6.0,(frame.size.height-6.0).max(0.0));
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 5.0, 5.0).fill();
            }
        }
    }
);

pub(crate) fn list_scroll(m: MainThreadMarker, frame: NSRect) -> Retained<NSScrollView> {
    let list = NSScrollView::initWithFrame(m.alloc(), frame);
    list.setDrawsBackground(false);
    list.setHasVerticalScroller(true);
    list.setAutohidesScrollers(false);
    list.setScrollerStyle(NSScrollerStyle::Legacy);
    let scroller: Retained<ShelfScroller> = unsafe {
        objc2::msg_send![super(m.alloc::<ShelfScroller>().set_ivars(ScrollerColors {
            track:appearance::color(0xe5e9e2,0x333c35),thumb:appearance::color(0xa0af9a,0x6c806b),
        })), initWithFrame:rect(0.0,0.0,14.0,frame.size.height)]
    };
    list.setVerticalScroller(Some(&scroller));
    list.tile();
    list
}

pub(crate) fn rail_paper() -> Retained<NSColor> {
    appearance::color(0xf0f1ee, 0x252b26)
}
pub(crate) fn rail_border() -> Retained<NSColor> {
    appearance::color(0xdce2d8, 0x434e44)
}
fn rail_ink() -> Retained<NSColor> {
    appearance::color(0x4d5959, 0xc4d2cb)
}
fn rail_muted() -> Retained<NSColor> {
    appearance::color(0x7e897b, 0xa3b39f)
}

pub(crate) fn search_face(
    m: MainThreadMarker,
    frame: NSRect,
    search: &NSSearchField,
) -> Retained<NSBox> {
    let surface = appearance::bordered_surface(
        m,
        frame,
        &appearance::color(0xfafbf9, 0x2d3530),
        &appearance::color(0xdce1d8, 0x434e44),
        6.0,
    );
    let width = frame.size.width;
    let font = NSFont::systemFontOfSize(12.0);
    if let Some(placeholder) = search.placeholderString() {
        let muted = appearance::color(0x687572, 0xabb9ae);
        let caption = unsafe {
            objc2_foundation::NSAttributedString::initWithString_attributes(
                objc2_foundation::NSAttributedString::alloc(),
                &placeholder,
                Some(&NSDictionary::from_slices(
                    &[NSForegroundColorAttributeName, NSFontAttributeName],
                    &[muted.as_ref(), font.as_ref()],
                )),
            )
        };
        search.setPlaceholderAttributedString(Some(&caption));
    }
    if let Some(cell) = search
        .cell()
        .and_then(|cell| cell.downcast::<NSSearchFieldCell>().ok())
    {
        cell.setSearchButtonCell(None);
    }
    add_symbol(
        m,
        &surface,
        "magnifyingglass",
        rect(10.0, (frame.size.height - 14.0) / 2.0, 14.0, 14.0),
        &rail_muted(),
    );
    search.setFrame(rect(
        31.0,
        (frame.size.height - 20.0) / 2.0,
        width - 38.0,
        20.0,
    ));
    search.setFont(Some(&font));
    search.setBordered(false);
    search.setBezeled(false);
    search.setDrawsBackground(false);
    search.setFocusRingType(NSFocusRingType::None);
    surface.addSubview(search);
    surface
}

pub(crate) fn state_filter(
    owner: &Controller,
    action: Sel,
    y: f64,
) -> (Retained<NSBox>, Retained<NSPopUpButton>) {
    let m = owner.mtm();
    let surface = appearance::bordered_surface(
        m,
        rect(132.0, y, 74.0, 28.0),
        &appearance::color(0xfafbf7, 0x2c3630),
        &rail_border(),
        6.0,
    );
    let menu = popup(owner, action, rect(6.0, 0.0, 65.0, 28.0));
    appearance::quiet_menu(&menu);
    menu.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    menu.setAccessibilityLabel(Some(&ns("筛选阅读状态")));
    for status in ["全部", "未读完", "已读完"] {
        menu.addItemWithTitle(&ns(status));
    }
    surface.addSubview(&menu);
    (surface, menu)
}

pub(crate) struct ScopeControl {
    pub face: Retained<NSBox>,
    pub action: Retained<NSButton>,
    name: Retained<NSTextField>,
    count: Retained<NSTextField>,
}

impl ScopeControl {
    pub fn new(owner: &Controller, selector: Sel, y: f64) -> Self {
        let m = owner.mtm();
        let ink = appearance::color(0x3f5742, 0xc2d5c1);
        let face = appearance::bordered_surface(
            m,
            rect(12.0, y, 195.0, 38.0),
            &appearance::color(0xe8ede4, 0x333f35),
            &rail_border(),
            7.0,
        );
        add_symbol(m, &face, "folder", rect(10.0, 11.0, 14.0, 16.0), &ink);
        add_symbol(
            m,
            &face,
            "chevron.down",
            rect(172.0, 13.0, 11.0, 11.0),
            &rail_muted(),
        );
        let name = label(m, "", rect(30.0, 5.0, 108.0, 23.0), 12.0, &ink);
        face.addSubview(&name);
        let count = label(m, "", rect(121.0, 7.0, 43.0, 22.0), 10.0, &rail_muted());
        count.setAlignment(NSTextAlignment::Right);
        face.addSubview(&count);
        let action = button(owner, "", selector, face.bounds());
        appearance::toolbar_button(&action);
        face.addSubview(&action);
        Self {
            face,
            action,
            name,
            count,
        }
    }
    pub fn update(&self, name: &str, count: &str) {
        self.name.setStringValue(&ns(name));
        self.count.setStringValue(&ns(count));
        self.action.setToolTip(Some(&ns(name)));
        self.action
            .setAccessibilityLabel(Some(&ns(&format!("切换文件夹，当前{name}"))));
    }
}

pub(crate) struct ScopeHeading {
    name: Retained<NSTextField>,
    count: Retained<NSTextField>,
}

impl ScopeHeading {
    pub fn new(m: MainThreadMarker, host: &NSView, y: f64) -> Self {
        let name = label(m, "", rect(16.0, y, 135.0, 27.0), 11.0, &rail_muted());
        let count = label(m, "", rect(146.0, y, 58.0, 27.0), 10.0, &rail_muted());
        count.setAlignment(NSTextAlignment::Right);
        for field in [&name, &count] {
            field.setAutoresizingMask(A::ViewMinYMargin);
            host.addSubview(field);
        }
        Self { name, count }
    }
    pub fn update(&self, name: &str, count: &str) {
        self.name.setStringValue(&ns(name));
        self.count.setStringValue(&ns(count));
    }
}

struct Card {
    face: Retained<NSBox>,
    byline: Retained<NSTextField>,
}

pub struct Rail {
    pub view: Retained<NSBox>,
    search: Retained<NSSearchField>,
    scope: ScopeControl,
    reading_status: Retained<NSPopUpButton>,
    list: Retained<NSScrollView>,
    empty: Retained<NSView>,
    empty_text: Retained<NSTextField>,
    empty_action: Retained<NSButton>,
    empty_action_face: Retained<NSBox>,
    collection: i64,
    ids: Vec<String>,
    cards: Vec<Card>,
    selected: Option<String>,
    last_filter: Option<(i64, isize, String)>,
}

impl Rail {
    pub const WIDTH: f64 = 220.0;

    pub fn folder_anchor(&self, host: Option<&NSView>) -> NSRect {
        self.scope
            .face
            .convertRect_toView(self.scope.face.bounds(), host)
    }

    pub fn set_folder_drawer_open(&self, open: bool) {
        let fill = if open {
            appearance::color(0xdfe7d9, 0x3a4b3e)
        } else {
            appearance::color(0xe8ede4, 0x333f35)
        };
        self.scope.face.setFillColor(&fill);
    }

    pub fn new(owner: &Controller, height: f64) -> Self {
        let m = owner.mtm();
        let ink = rail_ink();
        let quiet = rail_muted();
        let view = appearance::surface(m, rect(0.0, 0.0, Self::WIDTH, height), &rail_paper());
        view.setAutoresizingMask(A::ViewHeightSizable);
        view.setAccessibilityLabel(Some(&ns("读书书架")));
        let edge = appearance::surface(
            m,
            rect(219.0, 0.0, 1.0, height),
            &appearance::color(0xd7e0e2, 0x3e4844),
        );
        edge.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&edge);
        let header =
            NSView::initWithFrame(m.alloc(), rect(0.0, height - 201.0, Self::WIDTH, 201.0));
        header.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&header);
        let heading = label(m, "读书", rect(67.0, 150.0, 84.0, 28.0), 18.0, &ink);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(18.0)));
        header.addSubview(&heading);
        add_symbol(m, &header, "book", rect(40.0, 156.0, 18.0, 18.0), &quiet);
        for (x, icon, tip, action) in [
            (
                7.0,
                "arrow.left",
                "返回选择书库",
                sel!(backToLibraryPicker:),
            ),
            (177.0, "doc.badge.plus", "导入书籍", sel!(importRailBook:)),
        ] {
            let control = icon_button(owner, action, rect(x, 151.0, 27.0, 27.0), icon, tip, &quiet);
            header.addSubview(&control);
        }
        let search = NSSearchField::initWithFrame(m.alloc(), NSRect::ZERO);
        search.setPlaceholderString(Some(&ns("搜索书名、作者或笔记")));
        // Let AppKit coalesce rapid typing and input method composition.
        search.setSendsSearchStringImmediately(false);
        unsafe {
            search.setTarget(Some(owner));
            search.setAction(Some(sel!(filterReadingShelf:)));
        }
        header.addSubview(&search_face(m, rect(12.0, 103.0, 195.0, 34.0), &search));
        header.addSubview(&label(
            m,
            "阅读状态",
            rect(14.0, 62.0, 100.0, 25.0),
            11.0,
            &quiet,
        ));
        let (filter_face, reading_status) = state_filter(owner, sel!(filterReadingShelf:), 61.0);
        header.addSubview(&filter_face);
        let scope = ScopeControl::new(owner, sel!(openReadingFolders:), 10.0);
        header.addSubview(&scope.face);
        header.addSubview(&appearance::surface(
            m,
            rect(0.0, 0.0, 219.0, 1.0),
            &rail_border(),
        ));
        let list = list_scroll(m, rect(0.0, 0.0, 219.0, height - 210.0));
        list.setAutoresizingMask(A::ViewHeightSizable);
        view.addSubview(&list);
        let empty = NSView::initWithFrame(m.alloc(), rect(12.0, height - 368.0, 196.0, 112.0));
        empty.setAutoresizingMask(A::ViewMinYMargin);
        add_symbol(m, &empty, "folder", rect(86.0, 78.0, 24.0, 24.0), &quiet);
        let empty_text = label(
            m,
            "还没有导入书籍",
            rect(0.0, 43.0, 196.0, 24.0),
            12.0,
            &quiet,
        );
        empty_text.setAlignment(NSTextAlignment::Center);
        empty.addSubview(&empty_text);
        let empty_action_face = appearance::bordered_surface(
            m,
            rect(63.0, 6.0, 70.0, 32.0),
            &appearance::color(0xfffefa, 0x323a32),
            &rail_border(),
            7.0,
        );
        let empty_action = button(
            owner,
            "导入书籍",
            sel!(importRailBook:),
            empty_action_face.bounds(),
        );
        appearance::toolbar_button(&empty_action);
        empty_action.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        empty_action.setContentTintColor(Some(&ink));
        empty_action_face.addSubview(&empty_action);
        empty.addSubview(&empty_action_face);
        view.addSubview(&empty);
        view.setHidden(true);
        Self {
            view,
            search,
            scope,
            reading_status,
            list,
            empty,
            empty_text,
            empty_action,
            empty_action_face,
            collection: 0,
            ids: Vec::new(),
            cards: Vec::new(),
            selected: None,
            last_filter: None,
        }
    }

    pub fn rehearsed_contains_book(&self, book: &str) -> bool {
        self.ids.iter().any(|entry| entry == book) && self.empty.isHidden()
    }

    pub fn rehearsed_first_card_visible(&self) -> bool {
        self.cards.first().is_some_and(|card| {
            let frame = card.face.frame();
            let visible = self
                .list
                .documentView()
                .map(|doc| doc.visibleRect())
                .unwrap_or_default();
            frame.origin.y >= visible.origin.y
                && frame.origin.y + frame.size.height <= visible.origin.y + visible.size.height
        })
    }
    pub fn rehearsed_selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }
    pub fn rehearsed_scroll(&self) -> &NSScrollView {
        &self.list
    }
    pub fn filter(&self) -> (i64, isize, String) {
        (
            self.collection,
            self.reading_status.indexOfSelectedItem(),
            self.search.stringValue().to_string(),
        )
    }
    pub fn folder(&self) -> Option<i64> {
        (self.collection > 0).then_some(self.collection)
    }
    pub fn select_collection(&mut self, id: i64) {
        self.collection = id;
    }
    pub fn clear_query(&self) {
        self.search.setStringValue(&ns(""));
    }
    pub fn book(&self, index: usize) -> Option<&str> {
        self.ids.get(index).map(String::as_str)
    }
    pub fn record_position(&self, book: &Book) {
        if let Some(index) = self.ids.iter().position(|id| id == &book.id)
            && let Some(card) = self.cards.get(index)
        {
            card.byline.setStringValue(&ns(&book_byline(book)));
        }
    }
    pub fn mark_selected(&mut self, book: Option<&str>) {
        if self.selected.as_deref() == book {
            return;
        }
        for id in [self.selected.as_deref(), book].into_iter().flatten() {
            if let Some(index) = self.ids.iter().position(|entry| entry == id)
                && let Some(card) = self.cards.get(index)
            {
                set_selected(&card.face, Some(id) == book);
            }
        }
        self.selected = book.map(str::to_owned);
    }

    pub fn reload(
        &mut self,
        owner: &Controller,
        books: &[Book],
        folders: &[Folder],
        selected: Option<&str>,
        matching: &[String],
    ) {
        if self.collection > 0 && !folders.iter().any(|folder| folder.id == self.collection) {
            self.collection = 0;
        }
        let (folder, status, query) = self.filter();
        let old_y = self.list.contentView().bounds().origin.y;
        let filter = (folder, status, query.clone());
        let keep_scroll = self.last_filter.as_ref() == Some(&filter);
        self.last_filter = Some(filter);
        let text = query.trim().to_lowercase();
        let in_folder: Vec<_> = books
            .iter()
            .filter(|book| match folder {
                0 => true,
                -1 => book.folder.is_none(),
                id => book.folder == Some(id),
            })
            .collect();
        let found: Vec<_> = in_folder
            .iter()
            .copied()
            .filter(|book| {
                (status <= 0 || book.finished == (status == 2))
                    && (text.is_empty()
                        || book.title.to_lowercase().contains(&text)
                        || book.author.to_lowercase().contains(&text)
                        || matching.contains(&book.id))
            })
            .collect();
        let name = match folder {
            0 => "全部图书",
            -1 => "未分类",
            id => folders
                .iter()
                .find(|folder| folder.id == id)
                .map_or("全部图书", |folder| folder.name.as_str()),
        };
        let count = if found.len() == in_folder.len() {
            format!("{} 本", in_folder.len())
        } else {
            format!("{} / {} 本", found.len(), in_folder.len())
        };
        self.scope.update(name, &count);
        self.list.setHidden(found.is_empty());
        self.empty.setHidden(!found.is_empty());
        let empty_text = if !text.is_empty() {
            "没有找到匹配的书籍"
        } else if status > 0 {
            "没有符合阅读状态的书籍"
        } else if folder == 0 {
            "还没有导入书籍"
        } else {
            "这个文件夹还没有书籍"
        };
        self.empty_text.setStringValue(&ns(empty_text));
        let searchable = !text.is_empty();
        self.empty_action.setTitle(&ns(if searchable {
            "清除搜索"
        } else {
            "导入书籍"
        }));
        unsafe {
            self.empty_action.setAction(Some(if searchable {
                sel!(clearReadingShelfSearch:)
            } else {
                sel!(importRailBook:)
            }));
        }
        self.empty_action_face.setHidden(!searchable && status > 0);
        self.ids = found.iter().map(|book| book.id.clone()).collect();
        self.cards.clear();
        self.selected = selected.map(str::to_owned);
        let m = owner.mtm();
        let viewport = self.list.contentView().bounds();
        let width = viewport.size.width;
        let doc = ShelfList::new(m, viewport.size);
        let mut top = 2.0;
        let title_ink = appearance::color(0x3f4d43, 0xd2dcd4);
        let metadata_ink = appearance::color(0x657365, 0xb7c4b4);
        for (index, book) in found.into_iter().enumerate() {
            let (face, byline) = shelf_entry(
                owner,
                width,
                top,
                Entry {
                    title: &book.title,
                    kind: book.format.extension(),
                    byline: &book_byline(book),
                    finished: book.finished,
                    selected: Some(book.id.as_str()) == selected,
                    open: sel!(openReadingShelfBook:),
                    more: Some(sel!(openReadingBookMenu:)),
                    index: index as isize,
                },
                &title_ink,
                &metadata_ink,
            );
            top += face.frame().size.height + 3.0;
            doc.addSubview(&face);
            self.cards.push(Card { face, byline });
        }
        let height = viewport.size.height.max(top + 10.0);
        doc.setFrameSize(NSSize::new(width, height));
        show_shelf_document(
            &self.list,
            &doc,
            height,
            if keep_scroll { old_y } else { 0.0 },
        );
    }

    pub fn folder_drawer(
        &self,
        owner: &Controller,
        books: &[Book],
        folders: &[Folder],
    ) -> Retained<NSBox> {
        let mut counts: HashMap<Option<i64>, usize> = HashMap::new();
        for book in books {
            *counts.entry(book.folder).or_default() += 1;
        }
        let groups = [
            (0, "全部图书", books.len(), "books.vertical"),
            (-1, "未分类", *counts.get(&None).unwrap_or(&0), "book"),
        ];
        let groups = groups
            .into_iter()
            .chain(folders.iter().map(|folder| {
                (
                    folder.id,
                    folder.name.as_str(),
                    *counts.get(&Some(folder.id)).unwrap_or(&0),
                    "folder",
                )
            }))
            .map(|(id, name, count, icon)| CollectionRow {
                id,
                name,
                count: Some(count),
                icon,
            })
            .collect::<Vec<_>>();
        collection_drawer(
            owner,
            &format!("文件夹 · {}", folders.len()),
            &groups,
            self.collection,
            sel!(chooseReadingCollection:),
            true,
        )
    }
}

pub(crate) struct CollectionRow<'a> {
    pub id: i64,
    pub name: &'a str,
    pub count: Option<usize>,
    pub icon: &'a str,
}

pub(crate) fn collection_drawer(
    owner: &Controller,
    heading: &str,
    groups: &[CollectionRow<'_>],
    selected: i64,
    choose: Sel,
    editable: bool,
) -> Retained<NSBox> {
    let m = owner.mtm();
    let width = 310.0;
    let rows = groups.len();
    let height = (48.0 + rows as f64 * 36.0).min(420.0);
    let face = appearance::bordered_surface(
        m,
        rect(0.0, 0.0, width, height),
        &appearance::color(0xf7f9f4, 0x2d372e),
        &rail_border(),
        7.0,
    );
    let quiet = rail_muted();
    let title = label(
        m,
        heading,
        rect(17.0, height - 34.0, 205.0, 18.0),
        11.0,
        &appearance::color(0x8a9287, 0xa3b39f),
    );
    title.setAutoresizingMask(A::ViewMinYMargin);
    face.addSubview(&title);
    for (selector, icon, tip, x) in [
        (
            sel!(createReadingFolder:),
            "folder.badge.plus",
            "新建图书文件夹",
            237.0,
        ),
        (
            sel!(dismissReadingPopover:),
            "xmark",
            "收起文件夹抽屉",
            267.0,
        ),
    ] {
        if !editable && selector == sel!(createReadingFolder:) {
            continue;
        }
        let action = icon_button(
            owner,
            selector,
            rect(x, height - 38.0, 27.0, 26.0),
            icon,
            tip,
            &appearance::color(0x7c8877, 0xa7b6a3),
        );
        action.setAutoresizingMask(A::ViewMinYMargin);
        face.addSubview(&action);
    }
    let list = list_scroll(m, rect(10.0, 9.0, width - 20.0, height - 52.0));
    list.setAutoresizingMask(A::ViewHeightSizable);
    let mut viewport = list.contentView().bounds().size;
    viewport.width = viewport.width.min(width - 36.0);
    let full_height = (rows as f64 * 36.0).max(viewport.height);
    let doc = ShelfList::new(m, NSSize::new(viewport.width, full_height));
    for (
        index,
        &CollectionRow {
            id,
            name,
            count,
            icon,
        },
    ) in groups.iter().enumerate()
    {
        let background = if selected == id {
            appearance::color(0xe3e9df, 0x3d4e40)
        } else {
            NSColor::clearColor()
        };
        let row = appearance::bordered_surface(
            m,
            rect(0.0, index as f64 * 36.0, viewport.width - 1.0, 34.0),
            &background,
            &NSColor::clearColor(),
            6.0,
        );
        let tools_width = if editable { 50.0 } else { 0.0 };
        add_symbol(m, &row, icon, rect(8.0, 10.0, 14.0, 14.0), &quiet);
        let name_color = if selected == id {
            appearance::color(0x344d38, 0xd0dfcc)
        } else {
            appearance::color(0x606e5e, 0xc4d2c0)
        };
        let title = label(
            m,
            name,
            rect(29.0, 8.0, viewport.width - 85.0 - tools_width, 18.0),
            12.0,
            &name_color,
        );
        if selected == id {
            title.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
        }
        row.addSubview(&title);
        let number = label(
            m,
            &count.map(|value| value.to_string()).unwrap_or_default(),
            rect(viewport.width - 42.0 - tools_width, 8.0, 35.0, 18.0),
            11.0,
            &appearance::color(0x62755f, 0xb4c4ae),
        );
        number.setIdentifier(Some(&ns("folder-book-count")));
        number.setAlignment(NSTextAlignment::Right);
        row.addSubview(&number);
        let select = button(
            owner,
            "",
            choose,
            rect(
                0.0,
                0.0,
                viewport.width - if id > 0 { tools_width } else { 0.0 } - 1.0,
                34.0,
            ),
        );
        appearance::toolbar_button(&select);
        select.setTag(id as isize);
        select.setAccessibilityLabel(Some(&ns(name)));
        select.setToolTip(Some(&ns(name)));
        row.addSubview(&select);
        if editable && id > 0 {
            for (selector, icon, tip, x) in [
                (sel!(renameReadingFolder:), "pencil", "重命名文件夹", -49.0),
                (sel!(removeReadingFolder:), "trash", "移除文件夹", -26.0),
            ] {
                let action_tint = if selected == id {
                    appearance::color(0x7c8877, 0xa7b6a3)
                } else {
                    appearance::color(0xaab4a7, 0x889685)
                };
                let action = icon_button(
                    owner,
                    selector,
                    rect(viewport.width + x, 3.0, 22.0, 28.0),
                    icon,
                    &format!("{tip} {name}"),
                    &action_tint,
                );
                action.setTag(id as isize);
                row.addSubview(&action);
            }
        }
        doc.addSubview(&row);
    }
    show_shelf_document(&list, &doc, full_height, 0.0);
    face.addSubview(&list);
    face
}

pub(crate) struct Entry<'a> {
    pub title: &'a str,
    pub kind: &'a str,
    pub byline: &'a str,
    pub finished: bool,
    pub selected: bool,
    pub open: Sel,
    pub more: Option<Sel>,
    pub index: isize,
}

pub(crate) fn shelf_entry(
    owner: &Controller,
    width: f64,
    top: f64,
    entry: Entry<'_>,
    ink: &NSColor,
    muted: &NSColor,
) -> (Retained<NSBox>, Retained<NSTextField>) {
    let m = owner.mtm();
    let row_width = (width - 14.0).max(1.0);
    let text_width = (row_width - if entry.more.is_some() { 43.0 } else { 21.0 }).max(1.0);
    let title_value = ns(entry.title);
    let font = NSFont::fontWithName_size(&ns("Songti SC Bold"), 13.0)
        .or_else(|| NSFont::fontWithName_size(&ns("Songti SC"), 13.0))
        .unwrap_or_else(|| NSFont::systemFontOfSize(13.0));
    let title_width = unsafe {
        title_value.sizeWithAttributes(Some(&NSDictionary::from_slices(
            &[NSFontAttributeName],
            &[font.as_ref()],
        )))
    }
    .width;
    let title_height = if title_width + 2.0 > text_width {
        40.0
    } else {
        20.0
    };
    let height = 59.0 + title_height;
    let face = appearance::bordered_surface(
        m,
        rect(7.0, top, row_width, height),
        &NSColor::clearColor(),
        &NSColor::clearColor(),
        7.0,
    );
    face.setAutoresizingMask(A::ViewWidthSizable);
    set_selected(&face, entry.selected);
    let width = face.bounds().size.width;
    let fmt = if entry.finished {
        format!("{}   ✓", entry.kind.to_uppercase())
    } else {
        entry.kind.to_uppercase()
    };
    face.addSubview(&label(
        m,
        &fmt,
        rect(10.0, height - 28.0, text_width, 17.0),
        9.0,
        muted,
    ));
    let title = NSTextField::wrappingLabelWithString(&title_value, m);
    title.setFrame(rect(10.0, 25.0, text_width, title_height));
    title.setMaximumNumberOfLines(2);
    title.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    if let Some(cell) = title.cell() {
        cell.setTruncatesLastVisibleLine(true);
    }
    title.setFont(Some(&font));
    title.setTextColor(Some(ink));
    title.setAutoresizingMask(A::ViewWidthSizable);
    face.addSubview(&title);
    let byline = label(
        m,
        entry.byline,
        rect(10.0, 9.0, text_width, 17.0),
        10.0,
        muted,
    );
    byline.setAutoresizingMask(A::ViewWidthSizable);
    face.addSubview(&byline);
    let item = button(
        owner,
        "",
        entry.open,
        rect(
            0.0,
            0.0,
            width - if entry.more.is_some() { 29.0 } else { 0.0 },
            height,
        ),
    );
    appearance::toolbar_button(&item);
    item.setTag(entry.index);
    item.setAccessibilityLabel(Some(&ns(entry.title)));
    item.setToolTip(Some(&ns(entry.title)));
    item.setAutoresizingMask(A::ViewWidthSizable);
    face.addSubview(&item);
    if let Some(action) = entry.more {
        let control = icon_button(
            owner,
            action,
            rect(width - 28.0, (height - 28.0) / 2.0, 23.0, 28.0),
            "ellipsis",
            &format!("书籍操作：《{}》", entry.title),
            muted,
        );
        control.setTag(entry.index);
        control.setAutoresizingMask(A::ViewMinXMargin);
        face.addSubview(&control);
    }
    (face, byline)
}

fn set_selected(face: &NSBox, active: bool) {
    if active {
        face.setFillColor(&appearance::color(0xffffff, 0x343e35));
        face.setBorderColor(&appearance::color(0xb7c9b4, 0x698464));
    } else {
        face.setFillColor(&NSColor::clearColor());
        face.setBorderColor(&NSColor::clearColor());
    }
}

fn book_byline(book: &Book) -> String {
    let author = book.author.trim();
    if book.format == BookFormat::Pdf {
        let position = format!("第 {} 页", book.page + 1);
        if author.is_empty() {
            position
        } else {
            format!("{author} · {position}")
        }
    } else {
        author.to_owned()
    }
}

pub(crate) fn show_shelf_document(scroll: &NSScrollView, doc: &NSView, height: f64, offset: f64) {
    scroll.setDocumentView(Some(doc));
    let clip = scroll.contentView();
    let extent = (height - clip.bounds().size.height).max(0.0);
    clip.scrollToPoint(NSPoint::new(0.0, offset.clamp(0.0, extent)));
    scroll.reflectScrolledClipView(&clip);
}

pub(crate) fn label(
    m: MainThreadMarker,
    value: &str,
    frame: NSRect,
    size: f64,
    ink: &NSColor,
) -> Retained<NSTextField> {
    let result = NSTextField::labelWithString(&ns(value), m);
    result.setFrame(frame);
    result.setFont(Some(&NSFont::systemFontOfSize(size)));
    result.setTextColor(Some(ink));
    result.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    result
}

fn add_symbol(m: MainThreadMarker, host: &NSView, name: &str, frame: NSRect, ink: &NSColor) {
    if let Some(image) =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)
    {
        let icon = NSImageView::imageViewWithImage(&image, m);
        icon.setFrame(frame);
        icon.setContentTintColor(Some(ink));
        host.addSubview(&icon);
    }
}

pub(crate) fn icon_button(
    owner: &Controller,
    selector: Sel,
    frame: NSRect,
    icon: &str,
    tip: &str,
    ink: &NSColor,
) -> Retained<NSButton> {
    let control = button(owner, "", selector, frame);
    appearance::toolbar_button(&control);
    if let Some(image) =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(icon), None).and_then(
            |image| {
                image.imageWithSymbolConfiguration(
                    &NSImageSymbolConfiguration::configurationWithPointSize_weight(13.0, unsafe {
                        NSFontWeightRegular
                    }),
                )
            },
        )
    {
        control.setImage(Some(&image));
        control.setImagePosition(NSCellImagePosition::ImageOnly);
    }
    control.setContentTintColor(Some(ink));
    control.setAccessibilityLabel(Some(&ns(tip)));
    control.setToolTip(Some(&ns(tip)));
    control
}
