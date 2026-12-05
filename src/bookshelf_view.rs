use crate::app::{Controller, button, ns, popup, rect};
use crate::bookshelf::Folder;
use crate::store::Book;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Collection {
    All,
    Unfiled,
    Folder(i64),
}

struct Row {
    book: Book,
    folder_name: String,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Vec<Row>>]
    struct BookRows;

    unsafe impl NSObjectProtocol for BookRows {}

    unsafe impl NSTableViewDataSource for BookRows {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> isize {
            self.ivars().borrow().len() as isize
        }

        #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
        fn cell_value(
            &self,
            _table: &NSTableView,
            column: Option<&NSTableColumn>,
            index: isize,
        ) -> Option<Retained<AnyObject>> {
            self.cell(column, index)
        }
    }
);

impl BookRows {
    fn cell(&self, column: Option<&NSTableColumn>, index: isize) -> Option<Retained<AnyObject>> {
        let rows = self.ivars().borrow();
        let row = rows.get(index as usize)?;
        let value = match column?.identifier().to_string().as_str() {
            "title" => &row.book.title,
            "author" => &row.book.author,
            "folder" => &row.folder_name,
            "format" => match row.book.format {
                crate::store::BookFormat::Pdf => "PDF",
                crate::store::BookFormat::Epub => "EPUB",
            },
            "finished" if row.book.finished => "✓",
            _ => "",
        };
        Some(ns(value).into())
    }
}

pub struct Shelf {
    pub window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    rows: Retained<BookRows>,
    folder_menu: Retained<NSPopUpButton>,
    reading_filter: Retained<NSPopUpButton>,
    query: Retained<NSSearchField>,
    status: Retained<NSTextField>,
    import: Retained<NSButton>,
    edit: Retained<NSButton>,
    finish: Retained<NSButton>,
    open: Retained<NSButton>,
    rename: Retained<NSButton>,
    folders: Vec<Folder>,
}

impl Shelf {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                rect(0.0, 0.0, 750.0, 520.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 读书"));
        window.setContentMinSize(NSSize::new(658.0, 345.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 750.0, 520.0));
        window.setContentView(Some(&view));
        let zotero = button(
            owner,
            "Zotero",
            sel!(openZotero:),
            rect(17.0, 471.0, 86.0, 31.0),
        );
        zotero.setAutoresizingMask(A::ViewMinYMargin);
        view.addSubview(&zotero);
        let query = NSSearchField::initWithFrame(m.alloc(), rect(110.0, 473.0, 266.0, 27.0));
        query.setPlaceholderString(Some(&ns("查找书名或作者")));
        query.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        query.setSendsSearchStringImmediately(true);
        unsafe {
            query.setTarget(Some(owner));
            query.setAction(Some(sel!(filterShelf:)));
        }
        view.addSubview(&query);
        let folder_menu = popup(owner, sel!(filterShelf:), rect(385.0, 473.0, 135.0, 27.0));
        folder_menu.setAccessibilityLabel(Some(&ns("书库文件夹")));
        folder_menu.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        view.addSubview(&folder_menu);
        let reading_filter = popup(owner, sel!(filterShelf:), rect(524.0, 473.0, 96.0, 27.0));
        reading_filter.setAccessibilityLabel(Some(&ns("阅读状态")));
        reading_filter.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        for title in ["全部状态", "未读完", "已读完"] {
            reading_filter.addItemWithTitle(&ns(title));
        }
        view.addSubview(&reading_filter);
        let import = button(
            owner,
            "导入书籍…",
            sel!(importShelfBook:),
            rect(627.0, 471.0, 105.0, 31.0),
        );
        import.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        view.addSubview(&import);

        let status = NSTextField::labelWithString(&ns(""), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(18.0, 53.0, 714.0, 18.0));
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        view.addSubview(&status);
        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(18.0, 78.0, 714.0, 382.0));
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(false);
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        view.addSubview(&scroll);
        let table = NSTableView::initWithFrame(m.alloc(), scroll.contentView().bounds());
        table.setRowHeight(27.0);
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setAllowsColumnReordering(false);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle,
        );
        for (id, title, width) in [
            ("title", "书名", 313.0),
            ("author", "作者", 154.0),
            ("folder", "文件夹", 133.0),
            ("format", "格式", 55.0),
            ("finished", "读完", 43.0),
        ] {
            let column = NSTableColumn::initWithIdentifier(m.alloc(), &ns(id));
            column.headerCell().setStringValue(&ns(title));
            column.setEditable(false);
            column.setWidth(width);
            table.addTableColumn(&column);
        }
        let rows: Retained<BookRows> = unsafe {
            msg_send![
                super(m.alloc::<BookRows>().set_ivars(RefCell::default())),
                init
            ]
        };
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*rows)));
            table.setTarget(Some(owner));
            table.setDoubleAction(Some(sel!(openShelfBook:)));
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                owner,
                sel!(selectShelfRow:),
                Some(NSTableViewSelectionDidChangeNotification),
                Some(&table),
            );
        }
        scroll.setDocumentView(Some(&table));
        let new_folder = button(
            owner,
            "新建文件夹…",
            sel!(newShelfFolder:),
            rect(17.0, 13.0, 104.0, 30.0),
        );
        let rename = button(
            owner,
            "重命名文件夹…",
            sel!(renameShelfFolder:),
            rect(125.0, 13.0, 127.0, 30.0),
        );
        for control in [&new_folder, &rename] {
            control.setAutoresizingMask(A::ViewMaxXMargin | A::ViewMaxYMargin);
            view.addSubview(control);
        }
        let edit = button(
            owner,
            "编辑书目信息…",
            sel!(editShelfBook:),
            rect(375.0, 13.0, 131.0, 30.0),
        );
        let finish = button(
            owner,
            "标为已读",
            sel!(finishShelfBook:),
            rect(511.0, 13.0, 110.0, 30.0),
        );
        let open = button(
            owner,
            "打开阅读",
            sel!(openShelfBook:),
            rect(626.0, 13.0, 106.0, 30.0),
        );
        for control in [&edit, &finish, &open] {
            control.setAutoresizingMask(A::ViewMinXMargin | A::ViewMaxYMargin);
            view.addSubview(control);
        }
        let result = Self {
            window,
            table,
            rows,
            folder_menu,
            reading_filter,
            query,
            status,
            import,
            edit,
            finish,
            open,
            rename,
            folders: Vec::new(),
        };
        result.update_actions();
        result
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.query));
    }

    pub fn message(&self, value: &str) {
        self.status.setStringValue(&ns(value));
        self.status.setToolTip(Some(&ns(value)));
    }

    pub fn importing(&self, pending: bool) {
        self.import.setEnabled(!pending);
        if pending {
            self.message("正在导入书籍…");
        }
    }

    pub fn selected(&self) -> Option<Book> {
        let index = usize::try_from(self.table.selectedRow()).ok()?;
        self.rows
            .ivars()
            .borrow()
            .get(index)
            .map(|row| row.book.clone())
    }

    pub fn update_actions(&self) {
        let selected = self.selected();
        self.open.setEnabled(selected.is_some());
        self.edit.setEnabled(selected.is_some());
        self.finish.setEnabled(selected.is_some());
        self.finish
            .setTitle(&ns(if selected.is_some_and(|book| book.finished) {
                "标为未读完"
            } else {
                "标为已读"
            }));
        self.rename.setEnabled(self.active_folder().is_some());
    }

    fn collection(&self) -> Collection {
        match self.folder_menu.indexOfSelectedItem() {
            1 => Collection::Unfiled,
            index if index >= 2 => self
                .folders
                .get(index as usize - 2)
                .map_or(Collection::All, |folder| Collection::Folder(folder.id)),
            _ => Collection::All,
        }
    }

    pub fn active_folder(&self) -> Option<Folder> {
        let Collection::Folder(id) = self.collection() else {
            return None;
        };
        self.folders.iter().find(|folder| folder.id == id).cloned()
    }

    pub fn folders(&self) -> Vec<Folder> {
        self.folders.clone()
    }

    pub fn choose_folder(&self, id: i64, books: &[Book]) {
        if let Some(index) = self.folders.iter().position(|folder| folder.id == id) {
            self.folder_menu.selectItemAtIndex(index as isize + 2);
            self.filter(books);
        }
    }

    pub fn rehearse_filter(&self, state: isize, query: &str, books: &[Book]) -> usize {
        self.reading_filter.selectItemAtIndex(state);
        self.query.setStringValue(&ns(query));
        self.filter(books);
        self.table.numberOfRows() as usize
    }

    pub fn rehearse_selected_title(&self) -> Option<String> {
        self.table
            .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
        self.selected().map(|book| book.title)
    }

    pub fn reload(&mut self, books: &[Book], folders: Vec<Folder>) {
        let current = self.collection();
        self.folders = folders;
        self.folder_menu.removeAllItems();
        self.folder_menu.addItemWithTitle(&ns("全部书籍"));
        self.folder_menu.addItemWithTitle(&ns("未分类"));
        for folder in &self.folders {
            add_folder_item(&self.folder_menu, folder);
        }
        let index = match current {
            Collection::All => 0,
            Collection::Unfiled => 1,
            Collection::Folder(id) => self
                .folders
                .iter()
                .position(|folder| folder.id == id)
                .map_or(0, |index| index as isize + 2),
        };
        self.folder_menu.selectItemAtIndex(index);
        self.filter(books);
    }

    pub fn filter(&self, books: &[Book]) {
        let previous = self.selected().map(|book| book.id);
        let query = self.query.stringValue().to_string().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let collection = self.collection();
        let finished = match self.reading_filter.indexOfSelectedItem() {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        };
        let names: HashMap<_, _> = self
            .folders
            .iter()
            .map(|folder| (folder.id, folder.name.as_str()))
            .collect();
        let rows: Vec<_> = books
            .iter()
            .filter(|book| {
                match collection {
                    Collection::Folder(id) if book.folder != Some(id) => return false,
                    Collection::Unfiled if book.folder.is_some() => return false,
                    _ => {}
                }
                if finished.is_some_and(|wanted| book.finished != wanted) {
                    return false;
                }
                if terms.is_empty() {
                    return true;
                }
                let title = book.title.to_lowercase();
                let author = book.author.to_lowercase();
                terms
                    .iter()
                    .all(|term| title.contains(term) || author.contains(term))
            })
            .map(|book| Row {
                book: book.clone(),
                folder_name: book
                    .folder
                    .and_then(|id| names.get(&id))
                    .copied()
                    .unwrap_or("")
                    .into(),
            })
            .collect();
        let selected = previous.and_then(|id| rows.iter().position(|row| row.book.id == id));
        let count = rows.len();
        *self.rows.ivars().borrow_mut() = rows;
        self.table.reloadData();
        let selection = selected.map_or_else(NSIndexSet::new, NSIndexSet::indexSetWithIndex);
        self.table
            .selectRowIndexes_byExtendingSelection(&selection, false);
        if let Some(index) = selected {
            self.table.scrollRowToVisible(index as isize);
        }
        self.message(&if count == 0 {
            if books.is_empty() {
                "书库为空，可导入 PDF 或 EPUB。".into()
            } else {
                "没有符合筛选条件的书籍。".into()
            }
        } else {
            format!("{count} 本书")
        });
        self.update_actions();
    }
}

fn add_folder_item(menu: &NSPopUpButton, folder: &Folder) {
    menu.addItemWithTitle(&ns(&format!("▸ {}", folder.name)));
}

pub fn edit_book(
    mtm: MainThreadMarker,
    book: &Book,
    folders: &[Folder],
) -> Option<(String, String, Option<i64>)> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns("编辑书目信息"));
    alert.addButtonWithTitle(&ns("保存"));
    alert.addButtonWithTitle(&ns("取消"));
    let form = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 365.0, 110.0));
    let title = field(mtm, &form, "书名", &book.title, 75.0);
    let author = field(mtm, &form, "作者", &book.author, 41.0);
    let label = NSTextField::labelWithString(&ns("文件夹"), mtm);
    label.setFrame(rect(0.0, 9.0, 60.0, 23.0));
    form.addSubview(&label);
    let menu =
        NSPopUpButton::initWithFrame_pullsDown(mtm.alloc(), rect(65.0, 6.0, 300.0, 27.0), false);
    menu.setAccessibilityLabel(Some(&ns("文件夹")));
    menu.addItemWithTitle(&ns("未分类"));
    for folder in folders {
        add_folder_item(&menu, folder);
    }
    menu.selectItemAtIndex(
        book.folder
            .and_then(|id| folders.iter().position(|folder| folder.id == id))
            .map_or(0, |index| index as isize + 1),
    );
    form.addSubview(&menu);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&title));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    let folder = (menu.indexOfSelectedItem() > 0)
        .then(|| menu.indexOfSelectedItem() as usize - 1)
        .and_then(|index| folders.get(index))
        .map(|folder| folder.id);
    Some((value(&title), value(&author), folder))
}

pub fn folder_name(mtm: MainThreadMarker, folder: Option<&Folder>) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(if folder.is_some() {
        "重命名文件夹"
    } else {
        "新建文件夹"
    }));
    alert.addButtonWithTitle(&ns(if folder.is_some() { "保存" } else { "新建" }));
    alert.addButtonWithTitle(&ns("取消"));
    let form = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 365.0, 31.0));
    let name = field(mtm, &form, "名称", folder.map_or("", |f| &f.name), 3.0);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&name));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| value(&name))
}

pub(crate) fn book_destination(
    owner: &Controller,
    book: &Book,
    folders: &[Folder],
) -> Option<Option<i64>> {
    let m = owner.mtm();
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns("移动到文件夹"));
    alert.setInformativeText(&ns(&format!("《{}》", book.title)));
    alert.addButtonWithTitle(&ns("移动"));
    alert.addButtonWithTitle(&ns("取消"));
    let form = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 305.0, 38.0));
    let menu =
        NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 4.0, 305.0, 30.0), false);
    menu.setAccessibilityLabel(Some(&ns("目标文件夹")));
    menu.addItemWithTitle(&ns("未分类"));
    for folder in folders {
        menu.addItemWithTitle(&ns(&folder.name));
    }
    let selected = folders
        .iter()
        .position(|folder| Some(folder.id) == book.folder)
        .map_or(0, |index| index as isize + 1);
    menu.selectItemAtIndex(selected);
    form.addSubview(&menu);
    alert.setAccessoryView(Some(&form));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    let dest = menu.indexOfSelectedItem();
    Some(
        (dest > 0)
            .then(|| folders.get(dest as usize - 1).map(|folder| folder.id))
            .flatten(),
    )
}

fn field(
    m: MainThreadMarker,
    form: &NSView,
    label: &str,
    value: &str,
    y: f64,
) -> Retained<NSTextField> {
    let caption = NSTextField::labelWithString(&ns(label), m);
    caption.setFrame(rect(0.0, y, 60.0, 24.0));
    form.addSubview(&caption);
    let field = NSTextField::initWithFrame(m.alloc(), rect(65.0, y, 300.0, 24.0));
    field.setStringValue(&ns(value));
    field.setAccessibilityLabel(Some(&ns(label)));
    form.addSubview(&field);
    field
}

fn value(field: &NSTextField) -> String {
    field
        .currentEditor()
        .map(|editor| editor.string())
        .unwrap_or_else(|| field.stringValue())
        .to_string()
}
