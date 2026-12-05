use crate::app::{Controller, button, ns, popup, rect};
use crate::appearance;
use crate::reading_shelf_rail::{self as shelf, CollectionRow, ScopeControl, ScopeHeading};
use crate::store::Result;
use crate::zotero::{Client, Folder, Imported, Item, Items};
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

enum Load {
    Catalog(Option<Vec<Folder>>, Items),
    Attachments(Item, Vec<Item>),
    Imported(Imported),
}

pub struct View {
    pub content: Retained<NSView>,
    client: Client,
    query: Retained<NSSearchField>,
    folder: Retained<NSPopUpButton>,
    status: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    previous: Retained<NSButton>,
    next: Retained<NSButton>,
    refresh: Retained<NSButton>,
    main_refresh: Retained<NSButton>,
    scope: ScopeControl,
    heading: ScopeHeading,
    reading_status: Retained<NSPopUpButton>,
    finished: HashSet<String>,
    folders: Vec<Folder>,
    items: Vec<Item>,
    parent: Option<Item>,
    offset: usize,
    more: bool,
    job: Option<Receiver<Result<Load>>>,
    importing: bool,
}

impl View {
    pub fn new(owner: &Controller, client: Client) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let frame = rect(0.0, 0.0, 1150.0, 712.0);
        let ink = appearance::color(0x3e555b, 0xc8dce0);
        let muted = appearance::color(0x768477, 0xb2bdab);
        let line = appearance::color(0xdbe1dc, 0x3a4238);
        let rail_tint = shelf::rail_paper();
        let paper = appearance::color(0xf5f6f2, 0x242923);
        let content = NSView::initWithFrame(m.alloc(), frame);
        let background = appearance::surface(m, frame, &paper);
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        content.addSubview(&background);
        let rail = appearance::surface(m, rect(0.0, 0.0, 220.0, 712.0), &rail_tint);
        rail.setAutoresizingMask(A::ViewHeightSizable);
        content.addSubview(&rail);
        let edge = appearance::surface(m, rect(219.0, 0.0, 1.0, 712.0), &line);
        edge.setAutoresizingMask(A::ViewHeightSizable);
        rail.addSubview(&edge);
        let back = button(
            owner,
            "",
            sel!(backFromZotero:),
            rect(6.0, 657.0, 34.0, 34.0),
        );
        appearance::toolbar_button(&back);
        appearance::add_icon(&back, "arrow.left");
        back.setAccessibilityLabel(Some(&ns("返回选择书库")));
        back.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&back);
        let brand = field(m, "Z", rect(42.0, 659.0, 21.0, 24.0), 19.0, &muted);
        brand.setFont(NSFont::fontWithName_size(&ns("Georgia"), 19.0).as_deref());
        brand.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&brand);
        let title = field(m, "Zotero", rect(68.0, 657.0, 128.0, 29.0), 19.0, &ink);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(19.0)));
        title.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&title);
        let status = field(m, "", rect(14.0, 631.0, 165.0, 22.0), 11.0, &muted);
        status.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&status);
        let refresh = button(
            owner,
            "",
            sel!(refreshZotero:),
            rect(180.0, 625.0, 33.0, 30.0),
        );
        appearance::toolbar_button(&refresh);
        appearance::add_icon(&refresh, "arrow.clockwise");
        refresh.setAccessibilityLabel(Some(&ns("刷新 Zotero")));
        refresh.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&refresh);
        let query = NSSearchField::initWithFrame(m.alloc(), rect(13.0, 588.0, 195.0, 33.0));
        query.setPlaceholderString(Some(&ns("搜索文献、作者或笔记")));
        query.setSendsSearchStringImmediately(false);
        query.setAutoresizingMask(A::ViewMinYMargin);
        unsafe {
            query.setTarget(Some(owner));
            query.setAction(Some(sel!(filterZotero:)));
        }
        let query_face = shelf::search_face(m, rect(12.0, 588.0, 195.0, 34.0), &query);
        query_face.setAutoresizingMask(A::ViewMinYMargin);
        query.setAutoresizingMask(A::empty());
        rail.addSubview(&query_face);
        let read_label = field(m, "阅读状态", rect(14.0, 549.0, 100.0, 23.0), 12.0, &muted);
        read_label.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&read_label);
        let (filter_face, reading_status) =
            shelf::state_filter(owner, sel!(filterZoteroReadingStatus:), 545.0);
        filter_face.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&filter_face);
        let folder = popup(owner, sel!(filterZotero:), NSRect::ZERO);
        folder.addItemWithTitle(&ns("全部文献"));
        let scope = ScopeControl::new(owner, sel!(openZoteroFolders:), 495.0);
        scope.face.setAutoresizingMask(A::ViewMinYMargin);
        scope.update("全部文献", "0 篇");
        rail.addSubview(&scope.face);
        let rule = appearance::surface(m, rect(0.0, 484.0, 219.0, 1.0), &shelf::rail_border());
        rule.setAutoresizingMask(A::ViewMinYMargin);
        rail.addSubview(&rule);
        let heading = ScopeHeading::new(m, &rail, 449.0);
        heading.update("全部文献", "0 篇");
        let scroll = shelf::list_scroll(m, rect(0.0, 34.0, 219.0, 412.0));
        scroll.setAutoresizingMask(A::ViewHeightSizable);
        rail.addSubview(&scroll);
        let previous = button(
            owner,
            "上一页",
            sel!(previousZotero:),
            rect(12.0, 4.0, 82.0, 29.0),
        );
        let next = button(
            owner,
            "下一页",
            sel!(nextZotero:),
            rect(126.0, 4.0, 82.0, 29.0),
        );
        for control in [&previous, &next] {
            appearance::toolbar_button(control);
            control.setEnabled(false);
            rail.addSubview(control);
        }
        let main = NSView::initWithFrame(m.alloc(), rect(220.0, 0.0, 930.0, 712.0));
        main.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        content.addSubview(&main);
        let exit_frame =
            appearance::bordered_surface(m, rect(839.0, 663.0, 73.0, 32.0), &paper, &line, 7.0);
        exit_frame.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        let exit = button(
            owner,
            "退出阅读",
            sel!(exitZoteroReading:),
            rect(1.0, 1.0, 71.0, 30.0),
        );
        appearance::toolbar_button(&exit);
        exit.setKeyEquivalent(&ns("\u{1b}"));
        exit_frame.addSubview(&exit);
        main.addSubview(&exit_frame);
        let center = NSView::initWithFrame(m.alloc(), rect(254.0, 266.0, 420.0, 183.0));
        center.setAutoresizingMask(
            A::ViewMinXMargin | A::ViewMaxXMargin | A::ViewMinYMargin | A::ViewMaxYMargin,
        );
        main.addSubview(&center);
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &ns("book"),
            None,
        )
        .and_then(|image| {
            image.imageWithSymbolConfiguration(
                &NSImageSymbolConfiguration::configurationWithPointSize_weight(34.0, unsafe {
                    NSFontWeightRegular
                }),
            )
        }) {
            let icon = NSImageView::imageViewWithImage(&image, m);
            icon.setFrame(rect(191.0, 131.0, 39.0, 39.0));
            icon.setContentTintColor(Some(&appearance::color(0x96afb9, 0xb0c5ce)));
            center.addSubview(&icon);
        }
        for (caption, y, size) in [
            ("这里显示 Zotero 文献", 83.0, 23.0),
            ("连接 Zotero 后，文献、分类和摘录会同步到这里。", 49.0, 13.0),
        ] {
            let label = field(m, caption, rect(0.0, y, 420.0, 30.0), size, &ink);
            if size > 20.0 {
                label.setFont(NSFont::fontWithName_size(&ns("Songti SC"), size).as_deref());
            }
            label.setAlignment(NSTextAlignment::Center);
            center.addSubview(&label);
        }
        let action_face =
            appearance::bordered_surface(m, rect(148.0, 0.0, 124.0, 36.0), &paper, &line, 8.0);
        let main_refresh = button(
            owner,
            "刷新 Zotero",
            sel!(refreshZotero:),
            rect(1.0, 1.0, 122.0, 34.0),
        );
        appearance::toolbar_button(&main_refresh);
        appearance::add_icon(&main_refresh, "arrow.clockwise");
        action_face.addSubview(&main_refresh);
        center.addSubview(&action_face);

        Self {
            content,
            client,
            query,
            folder,
            status,
            scroll,
            previous,
            next,
            refresh,
            main_refresh,
            scope,
            heading,
            reading_status,
            finished: HashSet::new(),
            folders: Vec::new(),
            items: Vec::new(),
            parent: None,
            offset: 0,
            more: false,
            job: None,
            importing: false,
        }
    }

    pub fn message(&self, text: &str) {
        self.status.setStringValue(&ns(text));
        self.status.setToolTip(Some(&ns(text)));
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn rehearsed_folder_index(&self, name: &str) -> Option<isize> {
        self.folders
            .iter()
            .position(|folder| folder.title == name)
            .map(|index| index as isize + 1)
    }

    pub fn rehearsed_titles(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|item| item.display().to_owned())
            .collect()
    }
    pub fn importing(&self) -> bool {
        self.importing
    }

    pub fn fetch(&mut self, folders: bool, offset: usize) -> Result<()> {
        let client = self.client;
        let query = self
            .query
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| self.query.stringValue())
            .to_string();
        let folder = usize::try_from(self.folder.indexOfSelectedItem())
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| self.folders.get(index))
            .map(|folder| folder.key.clone());
        self.launch("正在读取 Zotero…", move || {
            let folders = folders.then(|| client.folders()).transpose()?;
            let items = client.items(folder.as_deref(), &query, offset)?;
            Ok(Load::Catalog(folders, items))
        })
    }

    pub fn page(&mut self, step: i32) -> Result<()> {
        if self.parent.is_some() {
            return self.fetch(false, self.offset);
        }
        let offset = if step < 0 {
            self.offset.saturating_sub(80)
        } else if self.more {
            self.offset + 80
        } else {
            return Ok(());
        };
        self.fetch(false, offset)
    }

    pub fn choose(&mut self, root: &Path, index: usize) -> Result<()> {
        if self.busy() {
            return Ok(());
        }
        let item = self
            .items
            .get(index)
            .ok_or("这条 Zotero 文献已不可用。")?
            .clone();
        let parent = self.parent.clone();
        let root = root.to_owned();
        let client = self.client;
        self.launch("正在打开文献…", move || {
            let paper = parent.as_ref().unwrap_or(&item);
            if item.is_pdf() {
                return Ok(Load::Imported(client.import(
                    &root,
                    &item,
                    &paper.key,
                    paper.display(),
                    &paper.author(),
                )?));
            }
            let (children, _) = client.children(&item.key)?;
            let mut pdfs: Vec<_> = children.into_iter().filter(Item::is_pdf).collect();
            match pdfs.len() {
                0 => Err("这条文献没有 PDF 附件。".into()),
                1 => Ok(Load::Imported(client.import(
                    &root,
                    &pdfs.remove(0),
                    &item.key,
                    item.display(),
                    &item.author(),
                )?)),
                _ => Ok(Load::Attachments(item, pdfs)),
            }
        })?;
        self.importing = true;
        Ok(())
    }

    fn launch(
        &mut self,
        caption: &str,
        run: impl FnOnce() -> Result<Load> + Send + 'static,
    ) -> Result<()> {
        if self.busy() {
            return Ok(());
        }
        let (send, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wenjian-zotero".into())
            .spawn(move || {
                let _ = send.send(run());
            })?;
        self.job = Some(receiver);
        self.message(caption);
        self.controls();
        Ok(())
    }

    fn controls(&self) {
        let ready = !self.busy();
        self.previous.setTitle(&ns(if self.parent.is_some() {
            "返回列表"
        } else {
            "上一页"
        }));
        self.previous
            .setEnabled(ready && (self.parent.is_some() || self.offset > 0));
        self.next
            .setEnabled(ready && self.parent.is_none() && self.more);
        self.refresh.setEnabled(ready);
        self.main_refresh.setEnabled(ready);
        self.folder.setEnabled(ready);
    }

    pub fn poll(&mut self, owner: &Controller) -> Option<Imported> {
        let outcome = match self.job.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Zotero 读取中断，请重试。".into()),
            Ok(outcome) => outcome,
        };
        self.job = None;
        self.importing = false;
        let imported = match outcome {
            Ok(Load::Catalog(folders, items)) => {
                if let Some(folders) = folders {
                    let selected = self
                        .folders
                        .get(self.folder.indexOfSelectedItem().saturating_sub(1) as usize)
                        .filter(|_| self.folder.indexOfSelectedItem() > 0)
                        .map(|folder| folder.key.clone());
                    self.folders = folders;
                    self.folder.removeAllItems();
                    self.folder.addItemWithTitle(&ns("全部文献"));
                    let mut labels = HashSet::from(["全部文献".to_owned()]);
                    for folder in &self.folders {
                        let mut title = folder.title.clone();
                        for suffix in 2.. {
                            if labels.insert(title.clone()) {
                                break;
                            }
                            title = format!("{}（{}）", folder.title, suffix);
                        }
                        self.folder.addItemWithTitle(&ns(&title));
                    }
                    let selected =
                        selected.and_then(|key| self.folders.iter().position(|row| row.key == key));
                    self.folder
                        .selectItemAtIndex(selected.map_or(0, |index| index as isize + 1));
                }
                self.parent = None;
                self.offset = items.offset;
                self.more = items.more;
                self.items = items.rows;
                self.render(owner);
                self.message(&if self.items.is_empty() {
                    "没有找到文献。".into()
                } else {
                    format!(
                        "第 {}–{} 条",
                        self.offset + 1,
                        self.offset + self.items.len()
                    )
                });
                None
            }
            Ok(Load::Attachments(item, rows)) => {
                self.message(&format!("《{}》 · 选择 PDF", item.display()));
                self.parent = Some(item);
                self.items = rows;
                self.render(owner);
                None
            }
            Ok(Load::Imported(value)) => {
                self.message(&import_message(&value));
                Some(value)
            }
            Err(error) => {
                self.message(&error.to_string());
                None
            }
        };
        self.controls();
        imported
    }

    pub fn refresh_reading_status(
        &mut self,
        owner: &Controller,
        store: &crate::store::Store,
    ) -> Result<()> {
        self.finished = store.finished_zotero_items()?;
        self.render(owner);
        Ok(())
    }

    pub fn choose_category(&mut self, index: isize) -> Result<()> {
        if index < 0 || index as usize > self.folders.len() || self.busy() {
            return Ok(());
        }
        self.folder.selectItemAtIndex(index);
        self.fetch(false, 0)
    }

    pub fn folder_drawer(&self, owner: &Controller) -> Retained<NSBox> {
        let index = self.folder.indexOfSelectedItem();
        let rows = std::iter::once(CollectionRow {
            id: 0,
            name: "全部文献",
            count: None,
            icon: "books.vertical",
        })
        .chain(
            self.folders
                .iter()
                .enumerate()
                .map(|(ordinal, folder)| CollectionRow {
                    id: ordinal as i64 + 1,
                    name: &folder.title,
                    count: None,
                    icon: "folder",
                }),
        )
        .collect::<Vec<_>>();
        shelf::collection_drawer(
            owner,
            &format!("Zotero 分类 · {}", self.folders.len()),
            &rows,
            index as i64,
            sel!(chooseZoteroCategory:),
            false,
        )
    }

    fn render(&self, owner: &Controller) {
        let clip = self.scroll.contentView();
        let size = clip.bounds().size;
        let status = self.reading_status.indexOfSelectedItem();
        let rows = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                status == 0
                    || self.parent.is_some()
                    || self.finished.contains(&item.key) == (status == 2)
            })
            .collect::<Vec<_>>();
        let list = shelf::ShelfList::new(owner.mtm(), size);
        list.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let ink = appearance::color(0x3f4d43, 0xd2dcd4);
        let muted = appearance::color(0x92998d, 0xaebbac);
        let folder = self.folder.indexOfSelectedItem();
        let name = if folder > 0 {
            self.folders
                .get(folder as usize - 1)
                .map_or("全部文献", |folder| folder.title.trim())
        } else {
            "全部文献"
        };
        self.scope.update(name, &format!("{} 篇", self.items.len()));
        self.heading.update(name, &format!("{} 篇", rows.len()));
        if rows.is_empty() {
            let empty = field(
                owner.mtm(),
                "还没有同步的文献",
                rect(10.0, 88.0, size.width - 20.0, 24.0),
                12.0,
                &muted,
            );
            empty.setAlignment(NSTextAlignment::Center);
            list.addSubview(&empty);
        }
        let mut top = 2.0;
        for (index, item) in rows {
            let author = item.author();
            let (face, _) = shelf::shelf_entry(
                owner,
                size.width,
                top,
                shelf::Entry {
                    title: item.display(),
                    kind: if item.is_pdf() { "PDF" } else { "文献" },
                    byline: if author.is_empty() {
                        "作者未填写"
                    } else {
                        &author
                    },
                    finished: self.finished.contains(&item.key),
                    selected: false,
                    open: sel!(openZoteroRow:),
                    more: None,
                    index: index as isize,
                },
                &ink,
                &muted,
            );
            top += face.frame().size.height + 3.0;
            list.addSubview(&face);
        }
        let height = size.height.max(top + 10.0);
        list.setFrameSize(NSSize::new(size.width, height));
        shelf::show_shelf_document(&self.scroll, &list, height, 0.0);
    }
}

pub fn import_message(imported: &Imported) -> String {
    if let Some(error) = &imported.annotation_error {
        format!("已打开 PDF，批注暂未读取。{error}")
    } else if imported.skipped != 0 {
        format!(
            "已打开 PDF，读取 {} 条批注，另有 {} 条暂不支持。",
            imported.annotations, imported.skipped
        )
    } else {
        format!("已打开 PDF，读取 {} 条 Zotero 批注。", imported.annotations)
    }
}

fn field(
    m: objc2::MainThreadMarker,
    value: &str,
    frame: NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&ns(value), m);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    field.setTextColor(Some(color));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field
}
