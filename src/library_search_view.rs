use crate::app::{Controller, button, ns, rect};
use crate::library_search::{Hit, Job, Target};
use crate::store::Result;
use objc2::{MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::path::Path;

pub struct Finder {
    pub window: Retained<NSWindow>,
    query: Retained<NSTextField>,
    status: Retained<NSTextField>,
    results: Retained<NSScrollView>,
    job: Option<Job>,
    hits: Vec<Hit>,
    submitted: String,
    picking: bool,
}

impl Finder {
    pub fn new(owner: &Controller) -> Self {
        let m = owner.mtm();
        use NSAutoresizingMaskOptions as A;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                rect(0.0, 0.0, 655.0, 518.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 资料查找"));
        window.setContentMinSize(NSSize::new(455.0, 350.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 655.0, 518.0));
        window.setContentView(Some(&view));
        let query = NSTextField::initWithFrame(m.alloc(), rect(18.0, 473.0, 527.0, 27.0));
        query.setPlaceholderString(Some(&ns("问题、卡片、书籍和笔记")));
        query.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        unsafe {
            query.setTarget(Some(owner));
            query.setAction(Some(sel!(submitLibrarySearch:)));
        }
        view.addSubview(&query);
        let submit = button(
            owner,
            "查找",
            sel!(submitLibrarySearch:),
            rect(553.0, 471.0, 84.0, 31.0),
        );
        submit.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        view.addSubview(&submit);
        let status = NSTextField::labelWithString(&ns(""), m);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setFrame(rect(19.0, 437.0, 617.0, 24.0));
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        view.addSubview(&status);
        let results = NSScrollView::initWithFrame(m.alloc(), rect(12.0, 12.0, 630.0, 416.0));
        results.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        results.setHasVerticalScroller(true);
        results.setAutohidesScrollers(true);
        view.addSubview(&results);
        Self {
            window,
            query,
            status,
            results,
            job: None,
            hits: Vec::new(),
            submitted: String::new(),
            picking: false,
        }
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.query));
    }

    pub fn set_picking(&mut self, picking: bool) {
        if self.picking != picking {
            self.cancel();
            self.picking = picking;
            self.hits.clear();
            self.results.setDocumentView(None);
            self.query.setStringValue(&ns(""));
            self.message("");
        }
        self.window.setTitle(&ns(if picking {
            "问间 · 选择文稿资料"
        } else {
            "问间 · 资料查找"
        }));
    }

    pub fn message(&self, message: &str) {
        self.status.setStringValue(&ns(message));
    }

    pub fn submit(&mut self, root: &Path) -> Result<()> {
        let text = self
            .query
            .currentEditor()
            .map(|view| view.string())
            .unwrap_or_else(|| self.query.stringValue())
            .to_string();
        self.submit_text(root, &text)
    }

    pub fn submit_text(&mut self, root: &Path, text: &str) -> Result<()> {
        let job = Job::start(root.to_owned(), text, self.picking)?;
        self.job = Some(job);
        self.submitted = text.to_owned();
        self.hits.clear();
        self.results.setDocumentView(None);
        self.message("正在查找…");
        Ok(())
    }

    pub fn cancel(&mut self) {
        if self.job.take().is_some() {
            self.message("查找已停止。");
        }
    }

    pub fn poll(&mut self, owner: &Controller) {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        let result = match result {
            Ok(report) => report,
            Err(error) => {
                self.message(&error.to_string());
                return;
            }
        };
        self.hits = result.hits;
        if self.picking {
            self.hits
                .retain(|hit| !matches!(hit.target, Target::Article(_)));
        }
        let caption = if result.limited {
            format!("显示 {} 条结果，可用更具体的词缩小范围。", self.hits.len())
        } else if self.hits.is_empty() {
            "没有找到匹配内容。".into()
        } else {
            format!("找到 {} 条", self.hits.len())
        };
        self.message(&caption);
        let clip = self.results.contentView();
        let size = clip.bounds().size;
        let row_height = 43.0;
        let height = (self.hits.len() as f64 * row_height).max(size.height);
        let width = size.width;
        let view = NSView::initWithFrame(owner.mtm().alloc(), rect(0.0, 0.0, width, height));
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        for (index, hit) in self.hits.iter().enumerate() {
            let title = if hit.context.is_empty() || hit.context == hit.title {
                format!("{} · {}", hit.label, hit.title)
            } else {
                format!("{} · {}   {}", hit.label, hit.title, hit.context)
            };
            let row = button(
                owner,
                &title,
                sel!(openLibraryHit:),
                rect(
                    4.0,
                    height - (index + 1) as f64 * row_height,
                    width - 10.0,
                    37.0,
                ),
            );
            row.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
            row.setAlignment(NSTextAlignment::Left);
            row.setToolTip(Some(&ns(&title)));
            row.setTag(index as isize);
            view.addSubview(&row);
        }
        self.results.setDocumentView(Some(&view));
        clip.scrollToPoint(NSPoint::new(0.0, (height - size.height).max(0.0)));
        self.results.reflectScrolledClipView(&clip);
    }

    pub fn target(&self, index: isize) -> Option<(Target, String)> {
        Some((
            self.hits.get(index as usize)?.target.clone(),
            self.submitted.clone(),
        ))
    }

    pub fn rehearsal_ready(&self) -> bool {
        self.job.is_none()
    }

    pub fn rehearsal_hits(&self) -> &[Hit] {
        &self.hits
    }
}
