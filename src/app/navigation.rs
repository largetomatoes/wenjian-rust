use super::*;
use crate::{local_ui, reader_header::PdfLayout};
use objc2_pdf_kit::PDFDestination;

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Place {
    Text(usize, usize),
    Pdf {
        page: usize,
        x: f64,
        y: f64,
        scale: f64,
        zoom: PdfZoomMode,
        layout: Option<PdfLayout>,
    },
}

#[derive(Default)]
pub(super) struct Trail {
    pub(super) back: Vec<Place>,
    pub(super) next: Vec<Place>,
}

impl State {
    fn place(&self) -> Option<Place> {
        if let Some(s) = &self.epub {
            return Some(Place::Text(s.chapter, self.epub_view.scroll_offset()));
        }
        let doc = self.document.as_ref()?;
        unsafe {
            let dest = self.reader.currentDestination()?;
            let page = doc.indexForPage(&*dest.page()?);
            if page >= doc.pageCount() {
                return None;
            }
            let p = dest.point();
            Some(Place::Pdf {
                page,
                x: p.x,
                y: p.y,
                scale: self.reader.scaleFactor(),
                zoom: self.pdf_zoom_mode,
                layout: self.pdf_layout_choice,
            })
        }
    }

    pub(super) fn remember_pdf(&self) {
        if let Some(b) = &self.current
            && b.format == BookFormat::Pdf
            && let Some(place) = self.place()
        {
            let _ = local_ui::save(&self.root, &format!("pdf-{}", b.id), &(b.page, place));
        }
    }

    pub(super) fn resume_pdf(&mut self, book: &Book) {
        if let Some((page, p @ Place::Pdf { .. })) =
            local_ui::load::<(usize, Place)>(&self.root, &format!("pdf-{}", book.id))
            && page == book.page
            && self.visit(p).is_ok()
        {
            return;
        }
        self.pdf_layout_choice = None;
        self.pdf_zoom_mode = PdfZoomMode::Width;
        self.pdf_zoom_menu.selectItemAtIndex(0);
        self.layout_pdf_view(book.page);
    }

    fn visit(&mut self, place: Place) -> Result<()> {
        self.hide_selection_actions();
        match place {
            Place::Text(ch, off) => self.move_epub(ch, EpubTarget::Offset(off))?,
            Place::Pdf {
                page,
                x,
                y,
                scale,
                zoom,
                layout,
            } => {
                let doc = self.document.as_ref().ok_or("当前没有打开 PDF。")?;
                if page >= unsafe { doc.pageCount() }
                    || ![x, y, scale].iter().all(|v| v.is_finite() && v.abs() < 1e7)
                    || scale <= 0.0
                {
                    return Err("已忽略失效的阅读位置。".into());
                }
                let target = unsafe { doc.pageAtIndex(page) }.ok_or("找不到原页。")?;
                self.pdf_layout_choice = layout;
                if zoom == PdfZoomMode::Custom {
                    unsafe { self.reader.setScaleFactor(scale.clamp(0.05, 16.0)) }
                }
                self.apply_pdf_zoom_mode(page, zoom)?;
                unsafe {
                    let dest = PDFDestination::initWithPage_atPoint(
                        PDFDestination::alloc(),
                        &target,
                        NSPoint::new(x, y),
                    );
                    self.reader.goToDestination(&dest);
                }
                self.update_pdf_navigation(page);
            }
        }
        Ok(())
    }

    pub(super) fn track_jump(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let origin = self.place();
        f(self)?;
        if let Some(from) = origin
            && Some(from) != self.place()
        {
            if self.trail.back.last() != Some(&from) {
                self.trail.back.push(from)
            }
            if self.trail.back.len() > 64 {
                self.trail.back.remove(0);
            }
            self.trail.next.clear();
        }
        Ok(())
    }

    pub(super) fn navigate(&mut self, owner: &Controller, forward: bool) -> Result<()> {
        if !self.reader_visible() {
            return Ok(());
        }
        let Some(now) = self.place() else {
            return Ok(());
        };
        let dest = if forward {
            self.trail.next.last()
        } else {
            self.trail.back.last()
        };
        if let Some(&dest) = dest {
            self.visit(dest)?;
            if forward {
                self.trail.next.pop();
                self.trail.back.push(now);
            } else {
                self.trail.back.pop();
                self.trail.next.push(now);
            }
            self.update_page()?;
            self.refresh_process_margins(owner)?;
            self.refresh_following_process_notes(owner)?;
        }
        Ok(())
    }
}
