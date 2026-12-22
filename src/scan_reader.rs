use crate::ocr::{Cursor, Engine, OcrPage};
use crate::pdf;
use crate::pdf_selection_overlay::Overlay;
use crate::store::{Anchor, Result, Store};
use objc2::rc::Retained;
use objc2_foundation::NSPoint;
use objc2_pdf_kit::{PDFDocument, PDFView};
use std::cell::Cell;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const VISION_TIMEOUT: Duration = Duration::from_secs(16);
const OFFLINE_TIMEOUT: Duration = Duration::from_secs(15);
const VISION_BACKOFF_TIME: Duration = Duration::from_secs(90);
const TIMEOUT_BACKOFF: Duration = Duration::from_secs(5);
const RESULT_LIMIT: usize = 4 * 1024 * 1024;

thread_local! {
    static VISION_BACKOFF: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[derive(Clone, PartialEq)]
struct Page {
    book: String,
    number: usize,
}

struct VisiblePage {
    key: Page,
    result: Option<Rc<OcrPage>>,
    use_cached_text: bool,
    should_read: bool,
    retry_engine: Option<Engine>,
}

struct ReadingJob {
    key: Page,
    engine: Engine,
    rx: Receiver<Result<OcrPage>>,
    child: Child,
    started: Instant,
}

impl Drop for ReadingJob {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct Selection {
    start: Cursor,
    end: Cursor,
    anchor: Anchor,
    text: Rc<OcrPage>,
}

#[derive(Default)]
pub struct ScanReader {
    visible: Option<VisiblePage>,
    job: Option<ReadingJob>,
    retry_after: Option<Instant>,
    selection: Option<Selection>,
    highlighted: Option<Retained<Overlay>>,
    revealed_page: Option<usize>,
}

impl ScanReader {
    pub fn selected_line(&self) -> Option<(usize, usize, usize)> {
        let s = self.selection.as_ref()?;
        let (lo, hi) = (s.start.min(s.end), s.start.max(s.end));
        (lo.line == hi.line).then_some((lo.line, lo.glyph, hi.glyph))
    }

    pub fn replace_page(&mut self, book: &str, number: usize, text: OcrPage) {
        self.clear_selection();
        if self.reading(book, number) {
            self.job = None;
        }
        if let Some(visible) = self
            .visible
            .as_mut()
            .filter(|p| p.key.number == number && p.key.book == book)
        {
            visible.result = Some(Rc::new(text));
            visible.use_cached_text = true;
            visible.should_read = false;
            visible.retry_engine = None;
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn pending(&self) -> bool {
        self.busy() || self.visible.as_ref().is_some_and(|page| page.should_read)
    }

    pub fn scheduled_page(&self) -> Option<usize> {
        self.visible.as_ref().map(|page| page.key.number)
    }

    pub fn reading(&self, book: &str, number: usize) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.key.book == book && job.key.number == number)
    }

    pub fn update_scheduled(
        &mut self,
        store: &Store,
        book: &str,
        number: usize,
        view: &PDFView,
        force: bool,
        allow_start: bool,
    ) -> Result<Option<&'static str>> {
        if force {
            self.retry_after = None;
        }
        let key = Page {
            book: book.to_owned(),
            number,
        };
        if (force || self.visible.as_ref().is_none_or(|page| page.key != key))
            && let Some(saved) = store.corrected_page(book, number)?
        {
            self.clear_selection();
            self.visible = Some(VisiblePage {
                key,
                result: Some(Rc::new(saved)),
                use_cached_text: true,
                should_read: false,
                retry_engine: None,
            });
            return Ok(force.then_some("保留了手动校正的文字。撤销本页校正后可以重新识别。"));
        }
        if self.visible.as_ref().is_none_or(|page| page.key != key) {
            let Some(document) = (unsafe { view.document() }) else {
                return Ok(None);
            };
            if self
                .visible
                .as_ref()
                .is_none_or(|page| page.key.book != key.book)
                || (self.visible_anchor(view).is_none()
                    && self
                        .revealed_page
                        .is_none_or(|page| !page_visible(view, page)))
            {
                self.clear_selection();
            }
            let native_text = unsafe {
                document
                    .pageAtIndex(number)
                    .is_some_and(|page| crate::search::has_native_text(page.string().as_deref()))
            };
            let result = if native_text && !force {
                None
            } else {
                store.cached_ocr(book, number)?.map(Rc::new)
            };
            let should_read = force || (!native_text && result.is_none());
            self.visible = Some(VisiblePage {
                key,
                result,
                use_cached_text: !native_text || force,
                should_read,
                retry_engine: None,
            });
        } else if force {
            self.clear_selection();
            if let Some(page) = &mut self.visible {
                page.should_read = true;
                page.use_cached_text = true;
                page.retry_engine = None;
            }
        }
        if allow_start {
            self.start_next(store)
        } else {
            Ok(None)
        }
    }

    fn start_next(&mut self, store: &Store) -> Result<Option<&'static str>> {
        if self.retry_after.is_some_and(|time| Instant::now() < time) {
            return Ok(None);
        }
        let Some(visible) = self.visible.as_mut().filter(|page| page.should_read) else {
            return Ok(None);
        };
        if let Some(job) = &self.job {
            if job.key == visible.key {
                visible.should_read = false;
            }
            return Ok(None);
        }
        let key = visible.key.clone();
        let path = store.pdf_path(&key.book)?;
        let engine = visible.retry_engine.unwrap_or_else(|| {
            let backed_off = VISION_BACKOFF.get().is_some_and(|end| Instant::now() < end);
            if backed_off && Engine::offline_available() {
                Engine::Offline
            } else {
                Engine::Vision
            }
        });
        let child = Command::new(std::env::current_exe()?)
            .arg("--ocr-worker")
            .arg(path)
            .arg(key.number.to_string())
            .arg(engine.name())
            .arg("--watch-parent")
            .arg(std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(if std::env::var_os("WENJIAN_OCR_TRACE").is_some() {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let mut job = ReadingJob {
            key,
            engine,
            rx,
            child,
            started: Instant::now(),
        };
        let output = job.child.stdout.take().ok_or("识别进程未提供结果。")?;
        std::thread::Builder::new()
            .name("wenjian-ocr".into())
            .spawn(move || {
                let result = (|| -> Result<OcrPage> {
                    let mut buffer = Vec::new();
                    output
                        .take((RESULT_LIMIT + 1) as u64)
                        .read_to_end(&mut buffer)?;
                    if buffer.is_empty() {
                        return Err("识别进程没有返回结果。".into());
                    }
                    if buffer.len() > RESULT_LIMIT {
                        return Err("这一页识别结果超出存储范围。".into());
                    }
                    Ok(serde_json::from_slice(&buffer)?)
                })();
                let _ = tx.send(result);
            })?;
        visible.should_read = false;
        visible.retry_engine = None;
        self.job = Some(job);
        Ok(Some(match engine {
            Engine::Vision => "正在识别本页文字…",
            Engine::Offline => "正在离线识别本页文字…",
        }))
    }

    pub fn poll_scheduled(
        &mut self,
        store: &Store,
        book: Option<&str>,
        page: Option<usize>,
        allow_start: bool,
    ) -> Result<Option<String>> {
        let Some(job) = &self.job else {
            return if allow_start {
                Ok(self.start_next(store)?.map(str::to_owned))
            } else {
                Ok(None)
            };
        };
        let engine = job.engine;
        let deadline = match engine {
            Engine::Vision if Engine::offline_available() => VISION_TIMEOUT,
            _ => OFFLINE_TIMEOUT,
        };
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) if job.started.elapsed() < deadline => return Ok(None),
            Err(TryRecvError::Empty) => {
                if engine == Engine::Offline || !Engine::offline_available() {
                    self.retry_after = Some(Instant::now() + TIMEOUT_BACKOFF);
                }
                Err("文字识别超时，可点「识别文字」重试。".into())
            }
            Err(TryRecvError::Disconnected) => Err("文字识别已中断。".into()),
        };
        let key = job.key.clone();
        self.job = None;
        let same_page = book == Some(key.book.as_str()) && page == Some(key.number);
        if engine == Engine::Vision
            && Engine::offline_available()
            && !result.as_ref().is_ok_and(|page| page.usable())
        {
            if result.is_err() {
                VISION_BACKOFF.set(Some(Instant::now() + VISION_BACKOFF_TIME));
            }
            if same_page && let Some(visible) = self.visible.as_mut().filter(|p| p.key == key) {
                visible.should_read = true;
                visible.retry_engine = Some(Engine::Offline);
                if allow_start {
                    return Ok(self.start_next(store)?.map(str::to_owned));
                }
                return Ok(None);
            }
            // If a failed request is already off screen, don't retry that page.
            return if allow_start {
                Ok(self.start_next(store)?.map(str::to_owned))
            } else {
                Ok(None)
            };
        }
        match result {
            Ok(result) => {
                if !result.usable()
                    && let Some(cached) = store.cached_ocr(&key.book, key.number)?
                    && cached.usable()
                {
                    return Ok(
                        same_page.then_some("本次没有识别到新内容，已保留原来的选字结果。".into())
                    );
                }
                // Cache only the original request's page, even if the user turned a page.
                let write = store.cache_ocr(&key.book, key.number, &result);
                if same_page && let Some(visible) = self.visible.as_mut().filter(|p| p.key == key) {
                    let usable = result.usable();
                    visible.result = Some(Rc::new(result));
                    return Ok(Some(
                        match write {
                            Err(_) => "本页可选字，识别结果未存入缓存。",
                            Ok(()) if usable && engine == Engine::Offline => {
                                "已离线识别，本页可以选字"
                            }
                            Ok(()) if usable => "本页可以选字",
                            Ok(()) => "本页未识别到文字",
                        }
                        .into(),
                    ));
                }
                write?;
            }
            Err(error) if same_page => return Ok(Some(format!("本页识别失败：{error}"))),
            Err(error) => {
                if std::env::var_os("WENJIAN_OCR_TRACE").is_some() {
                    eprintln!("OCR error from departed page: {error}");
                }
            }
        }
        if allow_start {
            Ok(self.start_next(store)?.map(str::to_owned))
        } else {
            Ok(None)
        }
    }

    pub fn rehearse_vision_timeout(
        &mut self,
        store: &Store,
        book: &str,
        page: usize,
    ) -> Result<()> {
        let job = self
            .job
            .as_mut()
            .filter(|job| job.engine == Engine::Vision)
            .ok_or("expected a Vision request for the scanned fixture")?;
        let (_keep_open, stalled) = mpsc::sync_channel(1);
        job.rx = stalled;
        job.started = Instant::now() - VISION_TIMEOUT;
        self.poll_scheduled(store, Some(book), Some(page), true)?;
        if self
            .job
            .as_ref()
            .is_none_or(|job| job.engine != Engine::Offline)
        {
            return Err("a stalled Vision request did not start the offline worker".into());
        }
        Ok(())
    }

    pub fn begin(
        &mut self,
        document: &PDFDocument,
        view: &PDFView,
        window_point: NSPoint,
        cached: impl FnOnce(usize) -> Option<OcrPage>,
    ) -> bool {
        let Some((page, point)) = reader_point(document, view, window_point) else {
            return false;
        };
        self.clear_selection();
        // The pointer can be on another visible page in continuous and facing layouts.
        let visible = self
            .visible
            .as_ref()
            .filter(|visible| visible.key.number == page);
        let result = visible
            .and_then(|visible| visible.result.clone())
            .or_else(|| {
                if visible.is_some_and(|visible| !visible.use_cached_text)
                    || (visible.is_none()
                        && unsafe {
                            document.pageAtIndex(page).is_some_and(|page| {
                                crate::search::has_native_text(page.string().as_deref())
                            })
                        })
                {
                    return None;
                }
                cached(page).map(Rc::new)
            });
        let Some(result) = result else {
            return false;
        };
        let Some(cursor) = result.hit(point) else {
            return false;
        };
        let Some(anchor) = result.anchor(page, cursor, cursor) else {
            return false;
        };
        unsafe { view.setCurrentSelection(None) };
        self.select(document, view, cursor, cursor, anchor, result);
        true
    }

    pub fn extend(&mut self, document: &PDFDocument, view: &PDFView, window_point: NSPoint) {
        let Some(selection) = &self.selection else {
            return;
        };
        let Some((page, point)) = reader_point(document, view, window_point) else {
            return;
        };
        if page != selection.anchor.page {
            return;
        }
        let result = &selection.text;
        let Some(last) = result.hit(point) else {
            return;
        };
        if last == selection.end {
            return;
        }
        let start = selection.start;
        let Some(anchor) = result.anchor(page, start, last) else {
            return;
        };
        self.select(document, view, start, last, anchor, result.clone());
    }

    fn select(
        &mut self,
        document: &PDFDocument,
        view: &PDFView,
        start: Cursor,
        end: Cursor,
        anchor: Anchor,
        text: Rc<OcrPage>,
    ) {
        self.paint(document, view, &anchor);
        self.selection = Some(Selection {
            start,
            end,
            anchor,
            text,
        });
    }

    fn paint(&mut self, document: &PDFDocument, view: &PDFView, anchor: &Anchor) {
        if let Some(page) = unsafe { document.pageAtIndex(anchor.page) } {
            self.highlighted
                .get_or_insert_with(|| Overlay::new(view))
                .show(page, anchor);
        }
    }

    pub fn redraw_selection(&self) {
        if let Some(layer) = self.highlighted.as_ref().filter(|layer| !layer.isHidden()) {
            layer.refresh_if_moved();
        }
    }

    pub fn source_at(
        &self,
        document: &PDFDocument,
        view: &PDFView,
        point: NSPoint,
    ) -> Option<Anchor> {
        let anchor = self.anchor()?;
        let (page, point) = reader_point(document, view, point)?;
        (page == anchor.page && anchor.rects.iter().any(|rect| contains(rect.rect(), point)))
            .then(|| anchor.clone())
    }

    pub fn anchor(&self) -> Option<&Anchor> {
        self.selection.as_ref().map(|selected| &selected.anchor)
    }

    pub fn visible_anchor(&self, view: &PDFView) -> Option<&Anchor> {
        let anchor = self.anchor()?;
        page_visible(view, anchor.page).then_some(anchor)
    }

    pub fn select_mark(&mut self, document: &PDFDocument, view: &PDFView, anchor: &Anchor) -> bool {
        self.clear_selection();
        let native;
        let visible = if anchor.rects.is_empty() {
            let Some(geometry) = pdf::select_native_mark(document, view, anchor) else {
                return false;
            };
            native = geometry;
            &native
        } else {
            unsafe { view.setCurrentSelection(None) };
            anchor
        };
        self.paint(document, view, visible);
        self.revealed_page = Some(anchor.page);
        true
    }

    pub fn reveal(
        &mut self,
        document: &PDFDocument,
        view: &PDFView,
        anchor: &Anchor,
    ) -> Result<()> {
        self.clear_selection();
        pdf::reveal(view, document, anchor)?;
        if !anchor.rects.is_empty() {
            self.paint(document, view, anchor);
            self.revealed_page = Some(anchor.page);
        }
        Ok(())
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.revealed_page = None;
        if let Some(layer) = &self.highlighted {
            layer.clear();
        }
    }

    pub fn close_book(&mut self) {
        self.clear_selection();
        self.visible = None;
    }

    pub fn stop(&mut self) {
        self.job = None;
    }
}

fn page_visible(view: &PDFView, index: usize) -> bool {
    let page = unsafe { view.document().and_then(|doc| doc.pageAtIndex(index)) };
    page.is_some_and(|page| {
        unsafe { view.visiblePages() }
            .iter()
            .any(|visible| visible == page)
    })
}

fn contains(bounds: objc2_foundation::NSRect, point: NSPoint) -> bool {
    point.x >= bounds.origin.x
        && point.x <= bounds.origin.x + bounds.size.width
        && point.y >= bounds.origin.y
        && point.y <= bounds.origin.y + bounds.size.height
}

pub(crate) fn reader_point(
    document: &PDFDocument,
    view: &PDFView,
    window_point: NSPoint,
) -> Option<(usize, NSPoint)> {
    let point = view.convertPoint_fromView(window_point, None);
    if !contains(view.visibleRect(), point) {
        return None;
    }
    unsafe {
        let page = view.pageForPoint_nearest(point, false)?;
        let index = document.indexForPage(&page);
        (index < document.pageCount()).then(|| (index, view.convertPoint_toPage(point, &page)))
    }
}
