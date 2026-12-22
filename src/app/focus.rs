use super::*;

impl State {
    pub(super) fn focus_number(&self, page: usize) {
        if self.focus_shelf.is_none() {
            return;
        }
        let Some(doc) = self.document.as_ref() else {
            return;
        };
        let count = unsafe { doc.pageCount() };
        let first = page & !1;
        let label =
            if unsafe { self.reader.displayMode() } == PDFDisplayMode::TwoUp && first + 1 < count {
                format!("{}–{}  /  {count}", first + 1, first + 2)
            } else {
                format!("{}  /  {count}", page + 1)
            };
        self.focus_page.setStringValue(&ns(&label));
    }

    pub(super) fn set_focus(&mut self, enabled: bool) {
        if enabled == self.focus_shelf.is_some() {
            return;
        }
        let page = self.reader_page();
        let offset = self.epub.as_ref().map(|_| self.epub_view.scroll_offset());
        let dest = self
            .document
            .as_ref()
            .and_then(|_| unsafe { self.reader.currentDestination() });
        self.close_epub_toc();
        self.close_reading_folders();
        let restore = self.focus_shelf.take().unwrap_or(false);
        if enabled {
            self.focus_shelf = Some(!self.reading_shelf.view.isHidden());
        }
        self.set_shelf_rail_visible(!enabled && restore);
        if let Some(column) = self.workspace_split.arrangedSubviews().firstObject() {
            let mut frame = column.bounds();
            if !enabled {
                frame.size.height = (frame.size.height - crate::reader_header::HEIGHT).max(1.);
            }
            self.reading_split.setFrame(frame);
        }
        self.reader_header.setHidden(enabled);
        self.reader_workspace.layoutSubtreeIfNeeded();
        self.layout_process_readers();
        if let Some(anchor) = offset {
            self.epub_view.scroll_to(anchor);
            self.update_epub_page_field();
        } else if let Some(dest) = dest {
            unsafe { self.reader.goToDestination(&dest) };
            if let Some(page) = page {
                self.update_pdf_navigation(page);
            }
        }
        self.reader_host().makeFirstResponder(None);
    }

    // Overlay the toolbar instead of moving the text under the pointer.
    pub(super) fn reveal_focus_header(&self) {
        let point = self
            .reader_header
            .convertPoint_fromView(self.reader_host().mouseLocationOutsideOfEventStream(), None);
        let size = self.reader_header.bounds().size;
        let low = if self.reader_header.isHidden() {
            size.height - 18.0
        } else {
            -8.0
        };
        let show =
            point.x >= 0. && point.x <= size.width && point.y >= low && point.y <= size.height + 3.;
        if show == self.reader_header.isHidden()
            && (show
                || self
                    .reader_host()
                    .firstResponder()
                    .and_then(|v| v.downcast::<NSTextView>().ok())
                    .is_none_or(|v| !v.isFieldEditor()))
        {
            self.reader_header.setHidden(!show);
        }
    }

    pub(super) fn apply_reader_theme(&self) {
        let night = self.epub.is_some() && self.epub_view.style.get().normalized().0[4] == 4;
        let dark = night
            .then(|| NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }))
            .flatten();
        self.reader_workspace.setAppearance(dark.as_deref());
    }

    pub(super) fn remember_board_position(&self) {
        let Some(book) = &self.current else { return };
        if self.board_panel.isHidden() {
            return;
        }
        if !self.compare.attached() {
            let _ = crate::local_ui::save(
                &self.root,
                &format!("width-{}", book.id),
                &self.board_panel.frame().size.width,
            );
        }
        let Ok(active) = crate::reading_boards::active(&self.store.db, &book.id) else {
            return;
        };
        let caret = NSTextInputClient::selectedRange(self.editor.as_super()).location;
        if caret <= self.editor.storage().length() {
            let _ = crate::local_ui::save(
                &self.root,
                &format!("caret-{}-{}", book.id, active.unwrap_or(0)),
                &caret,
            );
        }
    }

    pub(super) fn restore_board_caret(&self, note: Option<i64>) {
        let Some(book) = &self.current else { return };
        let offset = crate::local_ui::load::<usize>(
            &self.root,
            &format!("caret-{}-{}", book.id, note.unwrap_or(0)),
        )
        .unwrap_or(0)
        .min(self.editor.storage().length());
        let range = NSRange::new(offset, 0);
        self.editor.setSelectedRange(range);
        self.editor.scrollRangeToVisible(range);
    }
}
