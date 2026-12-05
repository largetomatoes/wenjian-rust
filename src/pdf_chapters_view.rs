use crate::app::{Controller, ns, popup, rect};
use crate::pdf_chapters::{self, Chapter};
use crate::store::Result;
use objc2::{MainThreadMarker, rc::Retained, runtime::Sel};
use objc2_app_kit::*;
use objc2_foundation::*;

pub enum Action {
    Add,
    Edit,
    Go(usize),
    None,
}

pub struct Menu {
    pub button: Retained<NSPopUpButton>,
    chapters: Vec<Chapter>,
    active: Option<i64>,
}

impl Menu {
    pub fn new(owner: &Controller, action: Sel, frame: NSRect) -> Self {
        let button = popup(owner, action, frame);
        button.setHidden(true);
        button.setAccessibilityLabel(Some(&ns("PDF 章节")));
        let mut value = Self {
            button,
            chapters: Vec::new(),
            active: None,
        };
        value.load(Vec::new(), 0);
        value
    }

    pub fn load(&mut self, chapters: Vec<Chapter>, page: usize) {
        self.chapters = chapters;
        self.button.removeAllItems();
        self.button.addItemWithTitle(&ns("章节"));
        self.button.addItemWithTitle(&ns("在本页新建章节…"));
        self.button.addItemWithTitle(&ns("编辑当前章节…"));
        for chapter in &self.chapters {
            self.button.addItemWithTitle(&ns(&format!(
                "第 {} 页 · {}",
                chapter.start + 1,
                chapter.title
            )));
        }
        if let Some(menu) = self.button.menu() {
            menu.setAutoenablesItems(false);
        }
        self.button.selectItemAtIndex(0);
        self.show_location(page);
    }

    pub fn update(&mut self, page: usize) {
        let active = pdf_chapters::at(&self.chapters, page).map(|chapter| chapter.id);
        if active != self.active {
            self.show_location(page);
        }
    }

    fn show_location(&mut self, page: usize) {
        let chapter = pdf_chapters::at(&self.chapters, page);
        self.active = chapter.map(|chapter| chapter.id);
        let full = chapter.map_or_else(
            || "PDF 章节".to_owned(),
            |chapter| format!("{} · 第 {} 页起", chapter.title, chapter.start + 1),
        );
        if let Some(display) = self.button.itemAtIndex(0) {
            display.setTitle(&ns(chapter.map_or("章节", |chapter| chapter.title.as_str())));
        }
        if let Some(edit) = self.button.itemAtIndex(2) {
            edit.setEnabled(chapter.is_some());
        }
        self.button.setToolTip(Some(&ns(&full)));
    }

    pub fn action(&self) -> Action {
        let index = self.button.indexOfSelectedItem();
        self.button.selectItemAtIndex(0);
        match index {
            1 => Action::Add,
            2 => Action::Edit,
            index if index >= 3 => self
                .chapters
                .get(index as usize - 3)
                .map_or(Action::None, |chapter| Action::Go(chapter.start)),
            _ => Action::None,
        }
    }

    pub fn display_title(&self) -> String {
        self.button
            .itemAtIndex(0)
            .map_or_else(String::new, |item| item.title().to_string())
    }

    pub fn rehearsed_pick_first(&self) -> Action {
        self.button.selectItemAtIndex(3);
        self.action()
    }
}

pub struct Edit {
    pub book: String,
    pub existing: Option<Chapter>,
    pub page: usize,
    pub page_count: usize,
}

impl Edit {
    pub fn validate(&self, value: &str) -> Result<usize> {
        match crate::reading_records::pdf_pages(value)? {
            Some(page) if page.start() == page.end() && *page.start() < self.page_count => {
                Ok(*page.start())
            }
            _ => Err(format!("起始页应在 1 到 {} 之间。", self.page_count).into()),
        }
    }
}

pub fn edit(mtm: MainThreadMarker, info: &Edit) -> Option<(String, String)> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(if info.existing.is_some() {
        "编辑 PDF 章节"
    } else {
        "新建 PDF 章节"
    }));
    alert.addButtonWithTitle(&ns("保存"));
    alert.addButtonWithTitle(&ns("取消"));
    let form = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 350.0, 75.0));
    let title_label = NSTextField::labelWithString(&ns("章名"), mtm);
    title_label.setFrame(rect(0.0, 44.0, 70.0, 20.0));
    form.addSubview(&title_label);
    let title = NSTextField::initWithFrame(mtm.alloc(), rect(72.0, 40.0, 278.0, 25.0));
    title.setAccessibilityLabel(Some(&ns("章名")));
    if let Some(chapter) = &info.existing {
        title.setStringValue(&ns(&chapter.title));
    }
    form.addSubview(&title);
    let page_label = NSTextField::labelWithString(&ns("起始页"), mtm);
    page_label.setFrame(rect(0.0, 9.0, 70.0, 20.0));
    form.addSubview(&page_label);
    let page = NSTextField::initWithFrame(mtm.alloc(), rect(72.0, 5.0, 105.0, 25.0));
    page.setAccessibilityLabel(Some(&ns("起始页")));
    page.setStringValue(&ns(&(info.page + 1).to_string()));
    form.addSubview(&page);
    alert.setAccessoryView(Some(&form));
    let read = |field: &NSTextField| {
        field
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| field.stringValue())
            .to_string()
    };
    loop {
        alert.window().setInitialFirstResponder(Some(&title));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let name = read(&title);
        let start = read(&page);
        match pdf_chapters::checked_title(&name).and_then(|_| info.validate(&start)) {
            Ok(_) => return Some((name, start)),
            Err(error) => {
                title.setStringValue(&ns(&name));
                page.setStringValue(&ns(&start));
                alert.setInformativeText(&ns(&error.to_string()));
            }
        }
    }
}
