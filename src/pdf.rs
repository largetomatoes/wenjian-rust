use crate::store::{Anchor, Result, Store};
use objc2::{AnyThread, MainThreadMarker, rc::Retained};
use objc2_app_kit::NSColor;
use objc2_foundation::{NSArray, NSPoint, NSRange, NSRect, NSSize, NSString, NSURL, NSValue};
use objc2_pdf_kit::{
    PDFAnnotation, PDFAnnotationSubtypeHighlight, PDFDocument, PDFPage, PDFSelection, PDFView,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub fn open(path: &Path, mtm: MainThreadMarker) -> Result<Retained<PDFDocument>> {
    let _ = mtm;
    open_document(path)
}

fn open_document(path: &Path) -> Result<Retained<PDFDocument>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(
        path.to_str().ok_or("这个 PDF 的路径无法读取。")?,
    ));
    let document = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }
        .ok_or("PDFKit 未能打开这本书。")?;
    if unsafe { document.isLocked() } {
        return Err("这本 PDF 需要密码，当前版本暂未支持解锁。".into());
    }
    if unsafe { document.pageCount() } == 0 {
        return Err("这本 PDF 没有可阅读的页面。".into());
    }
    Ok(document)
}

pub fn open_for_view(
    path: &Path,
    mtm: MainThreadMarker,
    view: &PDFView,
) -> Result<Retained<PDFDocument>> {
    // The native view keeps its last PDF attached when EPUB is in front.
    if let Some(document) = unsafe { view.document() }
        && unsafe { document.documentURL() }
            .and_then(|url| url.path())
            .is_some_and(|loaded| Path::new(&loaded.to_string()) == path)
    {
        return Ok(document);
    }
    open(path, mtm)
}

pub fn show_at(view: &PDFView, document: &PDFDocument, index: usize) {
    unsafe {
        if view
            .document()
            .is_none_or(|old| !std::ptr::eq(&*old, document))
        {
            view.setDocument(Some(document));
        }
        view.setCurrentSelection(None);
        if let Some(page) = document.pageAtIndex(index.min(document.pageCount() - 1)) {
            view.goToPage(&page);
        }
    }
}

pub fn anchor(document: &PDFDocument, selection: &PDFSelection) -> Result<Anchor> {
    unsafe {
        let pages = selection.pages();
        if pages.count() != 1 {
            return Err("请在同一页内选中文字。".into());
        }
        let page = pages.objectAtIndex(0);
        if selection.numberOfTextRangesOnPage(&page) != 1 {
            return Err("请选择一段连续的原文。".into());
        }
        let range = selection.rangeAtIndex_onPage(0, &page);
        let quote = selection
            .string()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let page = document.indexForPage(&page);
        if range.length == 0 || quote.trim().is_empty() || page >= document.pageCount() {
            return Err("没有找到可保存的选中文字。".into());
        }
        Ok(Anchor {
            page,
            start: range.location,
            len: range.length,
            quote,
            rects: Vec::new(),
        })
    }
}

pub(crate) fn anchor_segments(
    document: &PDFDocument,
    selection: &PDFSelection,
) -> Result<Vec<Anchor>> {
    let pages = unsafe { selection.pages() };
    if pages.count() <= 1 {
        return Ok(vec![anchor(document, selection)?]);
    }
    let mut result = Vec::new();
    for page in pages.iter() {
        unsafe {
            let count = selection.numberOfTextRangesOnPage(&page);
            if count == 0 {
                continue;
            }
            let first = selection.rangeAtIndex_onPage(0, &page);
            let last = selection.rangeAtIndex_onPage(count - 1, &page);
            let end = last
                .location
                .checked_add(last.length)
                .ok_or("选区超出这页的文字范围。")?;
            let range = NSRange::new(
                first.location,
                end.checked_sub(first.location)
                    .ok_or("选择的原文顺序无效。")?,
            );
            let Some(slice) = page.selectionForRange(range) else {
                continue;
            };
            let candidate = anchor(document, &slice)?;
            result.push(candidate);
        }
    }
    if result.is_empty() {
        return Err("没有找到可保存的选中文字。".into());
    }
    result.sort_by_key(|part| part.page);
    Ok(result)
}

pub(crate) fn select_segments(view: &PDFView, document: &PDFDocument, anchors: &[&Anchor]) -> bool {
    let mut combined: Option<Retained<PDFSelection>> = None;
    for anchor in anchors {
        let Some((_, part)) = resolve(document, anchor) else {
            return false;
        };
        if let Some(all) = &combined {
            unsafe {
                all.addSelection(&part);
            }
        } else {
            combined = Some(part);
        }
    }
    if let Some(selected) = combined {
        let position = Viewport::capture(view);
        unsafe {
            view.setCurrentSelection(Some(&selected));
        }
        if let Some(position) = position {
            position.restore();
        }
        true
    } else {
        false
    }
}

fn resolve(
    document: &PDFDocument,
    anchor: &Anchor,
) -> Option<(Retained<PDFPage>, Retained<PDFSelection>)> {
    let page = unsafe { document.pageAtIndex(anchor.page) }?;
    resolve_on_page(&page, anchor).map(|selection| (page, selection))
}

fn resolve_on_page(page: &PDFPage, anchor: &Anchor) -> Option<Retained<PDFSelection>> {
    unsafe {
        if anchor.start.checked_add(anchor.len)? > page.numberOfCharacters() {
            return None;
        }
        let selection = page.selectionForRange(NSRange::new(anchor.start, anchor.len))?;
        if selection.string()?.to_string() != anchor.quote {
            return None;
        }
        Some(selection)
    }
}

pub struct PageHighlights {
    page: Retained<PDFPage>,
    painted: Vec<Retained<PDFAnnotation>>,
    rects: HashMap<[u64; 4], usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Unpositioned,
    Drawn,
    Rebuild,
}

impl PageHighlights {
    fn new(page: Retained<PDFPage>) -> Self {
        Self {
            page,
            painted: Vec::new(),
            rects: HashMap::new(),
        }
    }

    fn collect(&mut self, source: &Anchor, color: usize, pending: &mut Vec<NSRect>) -> Paint {
        let rects = if source.rects.is_empty() {
            let Some(selection) = resolve_on_page(&self.page, source) else {
                return Paint::Unpositioned;
            };
            unsafe { selection.selectionsByLine() }
                .to_vec()
                .iter()
                .map(|line| unsafe { line.boundsForPage(&self.page) })
                .collect::<Vec<_>>()
        } else {
            source
                .rects
                .iter()
                .copied()
                .filter(|rect| rect.valid())
                .map(|rect| rect.rect())
                .collect()
        };
        let mut result = Paint::Unpositioned;
        for rect in rects {
            let dimensions = [
                rect.origin.x,
                rect.origin.y,
                rect.size.width,
                rect.size.height,
            ];
            if !dimensions.into_iter().all(f64::is_finite)
                || rect.size.width <= 0.0
                || rect.size.height <= 0.0
            {
                continue;
            }
            use std::collections::hash_map::Entry;
            match self.rects.entry(dimensions.map(f64::to_bits)) {
                Entry::Vacant(entry) => {
                    entry.insert(color);
                    pending.push(rect);
                }
                Entry::Occupied(entry) if *entry.get() != color => result = Paint::Rebuild,
                Entry::Occupied(_) => {}
            }
            if result == Paint::Unpositioned {
                result = Paint::Drawn;
            }
        }
        result
    }

    fn draw(&mut self, pending: &[NSRect], color: usize) {
        let tint = crate::mark_colors::tint(color, crate::mark_colors::READER_OPACITY);
        for batch in pending.chunks(256) {
            self.painted.push(draw_highlights(&self.page, batch, &tint));
        }
    }

    pub fn add(&mut self, source: &Anchor, color: usize) -> Paint {
        let mut pending = Vec::new();
        let result = self.collect(source, color, &mut pending);
        if result == Paint::Drawn {
            self.draw(&pending, color);
        }
        result
    }

    pub fn is_empty(&self) -> bool {
        self.painted.is_empty()
    }

    pub fn rehearsal_counts(&self) -> (usize, usize, usize) {
        let corners = self
            .painted
            .iter()
            .map(|layer| unsafe { layer.quadrilateralPoints() }.map_or(0, |values| values.count()))
            .sum();
        (self.painted.len(), self.rects.len(), corners)
    }
}

impl Drop for PageHighlights {
    fn drop(&mut self) {
        for annotation in &self.painted {
            unsafe { self.page.removeAnnotation(annotation) };
        }
    }
}

fn draw_highlights(page: &PDFPage, rects: &[NSRect], color: &NSColor) -> Retained<PDFAnnotation> {
    let min_x = rects.iter().map(|r| r.origin.x).reduce(f64::min).unwrap();
    let min_y = rects.iter().map(|r| r.origin.y).reduce(f64::min).unwrap();
    let max_x = rects
        .iter()
        .map(|r| r.origin.x + r.size.width)
        .reduce(f64::max)
        .unwrap();
    let max_y = rects
        .iter()
        .map(|r| r.origin.y + r.size.height)
        .reduce(f64::max)
        .unwrap();
    let bounds = NSRect::new(
        NSPoint::new(min_x, min_y),
        NSSize::new(max_x - min_x, max_y - min_y),
    );
    let corners: Vec<_> = rects
        .iter()
        .flat_map(|rect| {
            let left = rect.origin.x - min_x;
            let lower = rect.origin.y - min_y;
            let right = left + rect.size.width;
            let upper = lower + rect.size.height;
            [
                NSPoint::new(left, upper),
                NSPoint::new(right, upper),
                NSPoint::new(left, lower),
                NSPoint::new(right, lower),
            ]
            .map(|point| unsafe { NSValue::valueWithPoint(point) })
        })
        .collect();
    unsafe {
        let annotation = PDFAnnotation::initWithBounds_forType_withProperties(
            PDFAnnotation::alloc(),
            bounds,
            PDFAnnotationSubtypeHighlight,
            None,
        );
        annotation.setQuadrilateralPoints(Some(&NSArray::from_retained_slice(&corners)));
        annotation.setColor(color);
        page.addAnnotation(&annotation);
        annotation
    }
}

pub fn refresh_highlights(
    store: &Store,
    book: &str,
    document: &PDFDocument,
    current: usize,
    shown: &mut HashMap<usize, PageHighlights>,
) -> Result<()> {
    let end = (current + 2).min(unsafe { document.pageCount() } - 1);
    let range = current.saturating_sub(2)..=end;
    shown.retain(|page, _| range.contains(page));
    for page in range {
        if let std::collections::hash_map::Entry::Vacant(entry) = shown.entry(page) {
            let Some(handle) = (unsafe { document.pageAtIndex(page) }) else {
                continue;
            };
            let marks = store.page_highlights(book, page)?;
            let mut layer = PageHighlights::new(handle);
            let mut native_ranges = HashSet::new();
            let mut batches: Vec<(usize, Vec<NSRect>)> = Vec::new();
            for mark in marks.iter().rev() {
                let anchor = &mark.anchor;
                if anchor.rects.is_empty()
                    && !native_ranges.insert((anchor.start, anchor.len, anchor.quote.as_str()))
                {
                    continue;
                }
                if let Some((_, pending)) =
                    batches.last_mut().filter(|(color, _)| *color == mark.color)
                {
                    layer.collect(anchor, mark.color, pending);
                } else {
                    let mut pending = Vec::new();
                    layer.collect(anchor, mark.color, &mut pending);
                    if !pending.is_empty() {
                        batches.push((mark.color, pending));
                    }
                }
            }
            for (color, batch) in batches.into_iter().rev() {
                layer.draw(&batch, color);
            }
            entry.insert(layer);
        }
    }
    Ok(())
}

pub(crate) fn export_annotated(root: &Path, book: &str, output: &Path) -> Result<usize> {
    use crate::store::BookFormat;
    use std::os::unix::fs::OpenOptionsExt;
    let store = Store::open_existing_read_only(root)?;
    let source = store.book_path(book, BookFormat::Pdf)?;
    if output
        .canonicalize()
        .ok()
        .is_some_and(|path| source.canonicalize().is_ok_and(|origin| origin == path))
    {
        return Err("请选择新文件，保留书库中的原始 PDF。".into());
    }
    let document = open_document(&source)?;
    let pages = unsafe { document.pageCount() };
    let mut skipped = 0;
    // Work on a fresh document. The live reader's annotations remain attached
    // to its own PDFDocument and never become part of the source file.
    for index in 0..pages {
        objc2::rc::autoreleasepool(|_| -> Result<()> {
            let marks = store.page_highlights(book, index)?;
            let Some(page) = (unsafe { document.pageAtIndex(index) }) else {
                return Ok(());
            };
            for mark in marks {
                let comment = store.process_note(mark.id)?;
                let mut shape = PageHighlights::new(page.clone());
                let mut rects = Vec::new();
                if shape.collect(&mark.anchor, mark.color, &mut rects) == Paint::Unpositioned {
                    if let Some(note) = comment {
                        let bounds =
                            unsafe { page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox) };
                        let pin = NSRect::new(
                            NSPoint::new(
                                bounds.origin.x + 14.0,
                                bounds.origin.y + bounds.size.height - 38.0,
                            ),
                            NSSize::new(20.0, 20.0),
                        );
                        let annotation = unsafe {
                            PDFAnnotation::initWithBounds_forType_withProperties(
                                PDFAnnotation::alloc(),
                                pin,
                                &NSString::from_str("Text"),
                                None,
                            )
                        };
                        unsafe {
                            annotation.setContents(Some(&NSString::from_str(&format!(
                                "{}\n\n{}",
                                mark.anchor.quote, note.body
                            ))));
                            page.addAnnotation(&annotation);
                        }
                    } else {
                        skipped += 1;
                    }
                    continue;
                }
                let color =
                    crate::mark_colors::tint(mark.color, crate::mark_colors::READER_OPACITY);
                for batch in rects.chunks(256) {
                    let annotation = draw_highlights(&page, batch, &color);
                    if let Some(note) = &comment {
                        unsafe {
                            annotation.setContents(Some(&NSString::from_str(&note.body)));
                        }
                    }
                }
            }
            Ok(())
        })?;
    }
    let directory = output.parent().ok_or("请选择批注版 PDF 的保存目录。")?;
    let temporary = directory.join(format!(
        ".wenjian-{}.pdf",
        objc2_foundation::NSUUID::UUID().UUIDString()
    ));
    let result = (|| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(
            temporary.to_str().ok_or("无法读取导出路径。")?,
        ));
        if !unsafe { document.writeToURL(&url) } {
            return Err("批注版 PDF 写入失败。".into());
        }
        std::fs::File::open(&temporary)?.sync_all()?;
        std::fs::rename(&temporary, output)?;
        Ok(skipped)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

pub fn select_native_mark(
    document: &PDFDocument,
    view: &PDFView,
    anchor: &Anchor,
) -> Option<Anchor> {
    let (page, selection) = resolve(document, anchor)?;
    unsafe { view.setCurrentSelection(Some(&selection)) };
    let mut visible = anchor.clone();
    visible.rects = unsafe { selection.selectionsByLine() }
        .iter()
        .map(|line| crate::ocr::PageRect::from_rect(unsafe { line.boundsForPage(&page) }))
        .filter(|rect| rect.valid())
        .collect();
    Some(visible)
}

pub fn anchor_rects(document: &PDFDocument, view: &PDFView, anchor: &Anchor) -> Vec<NSRect> {
    let Some(page) = (unsafe { document.pageAtIndex(anchor.page) }) else {
        return Vec::new();
    };
    let rects: Vec<NSRect> = if anchor.rects.is_empty() {
        let Some(selection) = resolve_on_page(&page, anchor) else {
            return Vec::new();
        };
        unsafe { selection.selectionsByLine() }
            .iter()
            .map(|line| unsafe { line.boundsForPage(&page) })
            .collect()
    } else {
        anchor
            .rects
            .iter()
            .copied()
            .filter(|r| r.valid())
            .map(|r| r.rect())
            .collect()
    };
    rects
        .into_iter()
        .map(|r| {
            let local = unsafe { view.convertRect_fromPage(r, &page) };
            view.convertRect_toView(local, None)
        })
        .filter(|frame| frame.size.width > 0.0 && frame.size.height > 0.0)
        .collect()
}

pub struct Viewport {
    clip: Retained<objc2_app_kit::NSClipView>,
    scroll: Retained<objc2_app_kit::NSScrollView>,
    point: NSPoint,
}

impl Viewport {
    pub fn capture(view: &PDFView) -> Option<Self> {
        let scroll = unsafe { view.documentView() }?.enclosingScrollView()?;
        let clip = scroll.contentView();
        let point = clip.bounds().origin;
        Some(Self {
            clip,
            scroll,
            point,
        })
    }

    pub fn restore(self) {
        if self.clip.bounds().origin != self.point {
            self.clip.scrollToPoint(self.point);
            self.scroll.reflectScrolledClipView(&self.clip);
        }
    }
}

pub fn reveal(view: &PDFView, document: &PDFDocument, anchor: &Anchor) -> Result<()> {
    if let Some(bounds) = anchor
        .rects
        .iter()
        .copied()
        .filter(|r| r.valid())
        .reduce(crate::ocr::PageRect::union)
    {
        let page = unsafe { document.pageAtIndex(anchor.page) }.ok_or("找不到原文页面。")?;
        unsafe {
            view.setCurrentSelection(None);
            view.goToPage(&page);
            view.goToRect_onPage(bounds.rect(), &page);
        }
        return Ok(());
    }
    let (page, selection) =
        resolve(document, anchor).ok_or("原文选区暂时无法定位。摘录仍保留。")?;
    unsafe {
        view.goToRect_onPage(selection.boundsForPage(&page), &page);
        view.setCurrentSelection(Some(&selection));
    }
    Ok(())
}
