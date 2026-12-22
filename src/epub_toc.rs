use crate::app::{Controller, button, ns, rect};
use crate::appearance;
use crate::epub::TocEntry;
use crate::reading_shelf_rail::ShelfList;
use objc2::{
    MainThreadOnly,
    rc::{Retained, Weak},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSPoint, NSRect, NSSize};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

const WIDTH: f64 = 336.0;
const HEADER: f64 = 45.0;
const ROW: f64 = 32.0;

pub struct Drawer {
    pub view: Retained<NSBox>,
    scroll: Retained<NSScrollView>,
    owner: Weak<Controller>,
    search: Retained<NSSearchField>,
    rows: RefCell<Vec<usize>>,
    filtering: Cell<bool>,
    selected: Cell<Option<usize>>,
    rendered: Cell<(usize, usize)>,
}

impl Drop for Drawer {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.load() {
            unsafe {
                NSNotificationCenter::defaultCenter().removeObserver_name_object(
                    &owner,
                    Some(NSViewBoundsDidChangeNotification),
                    Some(&self.scroll.contentView()),
                );
            }
        }
    }
}

fn matches(entries: &[TocEntry], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let title = entry.title.to_lowercase();
            words
                .iter()
                .all(|word| title.contains(word))
                .then_some(index)
        })
        .collect()
}

fn visible(entries: &[TocEntry], folded: &HashSet<usize>) -> Vec<usize> {
    let mut hidden_below = None;
    let mut rows = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        if let Some(depth) = hidden_below {
            if entry.depth > depth {
                continue;
            }
            hidden_below = None;
        }
        rows.push(i);
        if folded.contains(&i) {
            hidden_below = Some(entry.depth);
        }
    }
    rows
}

pub fn unfold_active(entries: &[TocEntry], selected: usize, folded: &mut HashSet<usize>) {
    let mut depth = entries[selected].depth;
    for (i, entry) in entries[..selected].iter().enumerate().rev() {
        if depth == 0 {
            break;
        }
        if entry.depth < depth {
            folded.remove(&i);
            depth = entry.depth;
        }
    }
}

impl Drawer {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let ink = crate::reader_header::ink();
        let view = appearance::bordered_surface(
            m,
            rect(0.0, 0.0, WIDTH, 470.0),
            &crate::reader_header::header_paper(),
            &crate::reader_header::rule(),
            8.0,
        );
        let content = view.contentView().expect("directory content");
        let title = NSTextField::labelWithString(&ns("目录"), m);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        title.setTextColor(Some(&ink));
        title.setFrame(rect(14.0, 431.0, 43.0, 25.0));
        title.setAutoresizingMask(A::ViewMinYMargin);
        content.addSubview(&title);
        let search = NSSearchField::initWithFrame(m.alloc(), NSRect::ZERO);
        search.setPlaceholderString(Some(&ns("搜索章节")));
        search.setSendsSearchStringImmediately(false);
        search.setAccessibilityLabel(Some(&ns("搜索全部章节")));
        unsafe {
            search.setTarget(Some(owner));
            search.setAction(Some(sel!(filterEpubToc:)));
        }
        let field =
            crate::reading_shelf_rail::search_face(m, rect(60., 430., WIDTH - 110., 30.), &search);
        field.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        search.setAutoresizingMask(A::ViewWidthSizable);
        content.addSubview(&field);
        let close = button(
            owner,
            "",
            sel!(toggleEpubToc:),
            rect(WIDTH - 43.0, 430.0, 28.0, 27.0),
        );
        appearance::toolbar_button(&close);
        appearance::add_icon(&close, "xmark");
        close.setAccessibilityLabel(Some(&ns("关闭 EPUB 目录")));
        close.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        content.addSubview(&close);
        let scroll = NSScrollView::initWithFrame(
            m.alloc(),
            rect(5.0, 7.0, WIDTH - 10.0, 470.0 - HEADER - 7.0),
        );
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        content.addSubview(&scroll);
        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                owner,
                sel!(scrollEpubToc:),
                Some(NSViewBoundsDidChangeNotification),
                Some(&clip),
            );
        }
        Self {
            view,
            scroll,
            owner: Weak::new(owner),
            search,
            rows: RefCell::default(),
            filtering: Cell::new(false),
            selected: Cell::new(None),
            rendered: Cell::new((0, 0)),
        }
    }

    pub fn place(&self, width: f64, height: f64, left: f64) {
        let available = height - crate::reader_header::HEIGHT;
        let height = (available - 20.0).clamp(100.0, 470.0);
        let width = (width - left - 18.0).clamp(190.0, WIDTH);
        let frame = rect(
            left + 9.0,
            (available - height - 7.0).max(4.0),
            width,
            height,
        );
        if self.view.frame() != frame {
            self.view.setFrame(frame);
        }
    }

    pub fn reload(
        &self,
        owner: &Controller,
        entries: &[TocEntry],
        folded: &HashSet<usize>,
        selected: Option<usize>,
        reveal: bool,
    ) {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let viewport = self.scroll.contentView();
        let size = viewport.bounds().size;
        let query = self.search.stringValue().to_string();
        let filtering = !query.trim().is_empty();
        let reset = self.filtering.replace(filtering) && !filtering;
        let rows = if filtering {
            matches(entries, &query)
        } else {
            visible(entries, folded)
        };
        let body_height = (rows.len() as f64 * ROW + 8.0).max(size.height);
        let previous = viewport.bounds().origin.y;
        let position = if filtering {
            0.
        } else if reveal || reset {
            selected
                .and_then(|i| rows.iter().position(|&item| item == i))
                .map_or(0.0, |row| 3.0 + row as f64 * ROW - size.height * 0.33)
        } else {
            previous
        };
        let list = ShelfList::new(m, NSSize::new(size.width, body_height));
        list.setAutoresizingMask(A::ViewWidthSizable);
        if rows.is_empty() {
            let empty = NSTextField::labelWithString(&ns("没有匹配的章节"), m);
            empty.setTextColor(Some(&crate::reader_header::muted()));
            empty.setAlignment(NSTextAlignment::Center);
            empty.setFrame(rect(0., 22., size.width, 24.));
            empty.setAutoresizingMask(A::ViewWidthSizable);
            list.addSubview(&empty);
        }
        self.selected.set(selected);
        self.rows.replace(rows);
        self.rendered.set((0, 0));
        self.scroll.setDocumentView(Some(&list));
        viewport.scrollToPoint(NSPoint::new(
            0.,
            position.clamp(0., (body_height - size.height).max(0.)),
        ));
        self.scroll.reflectScrolledClipView(&viewport);
        self.render_visible(owner, entries, folded);
    }

    // Keep the full document height for native scrolling. Only nearby rows
    // need AppKit views. Keep a buffer so small wheel events are free.
    pub fn render_visible(
        &self,
        owner: &Controller,
        entries: &[TocEntry],
        folded: &HashSet<usize>,
    ) {
        use NSAutoresizingMaskOptions as A;
        let rows = self.rows.borrow();
        if rows.is_empty() {
            return;
        }
        let Some(list) = self.scroll.documentView() else {
            return;
        };
        let bounds = self.scroll.contentView().bounds();
        let first = ((bounds.origin.y.max(0.) / ROW) as usize).min(rows.len() - 1);
        let end = (first + (bounds.size.height / ROW).ceil() as usize + 1).min(rows.len());
        let (from, to) = self.rendered.get();
        if from <= first.saturating_sub(3) && to >= (end + 3).min(rows.len()) {
            return;
        }
        let start = first.saturating_sub(12);
        let stop = (end + 12).min(rows.len());
        self.rendered.set((start, stop));
        // Keep overlapping buttons, including the current first responder.
        for view in list.subviews().to_vec() {
            let row = (view.frame().origin.y / ROW) as usize;
            if !(start..stop).contains(&row) {
                view.removeFromSuperview();
            }
        }
        let m = owner.mtm();
        let size = list.bounds().size;
        for row in start..stop {
            if (from..to).contains(&row) {
                continue;
            }
            let i = rows[row];
            let entry = &entries[i];
            let frame = rect(
                3.0,
                3.0 + row as f64 * ROW,
                (size.width - 6.0).max(1.0),
                ROW - 2.0,
            );
            let current = self.selected.get() == Some(i);
            let face = if current {
                appearance::bordered_surface(
                    m,
                    frame,
                    &crate::reader_header::active(),
                    &NSColor::clearColor(),
                    5.0,
                )
            } else {
                appearance::surface(m, frame, &NSColor::clearColor())
            };
            face.setAutoresizingMask(A::ViewWidthSizable);
            let indent = if self.filtering.get() {
                7.0
            } else {
                7.0 + entry.depth.min(5) as f64 * 15.0
            };
            if !self.filtering.get()
                && entries
                    .get(i + 1)
                    .is_some_and(|next| next.depth > entry.depth)
            {
                let disclosure = button(
                    owner,
                    "",
                    sel!(foldEpubToc:),
                    rect(indent, 1.0, 23.0, ROW - 4.0),
                );
                appearance::toolbar_button(&disclosure);
                let closed = folded.contains(&i);
                appearance::add_icon(
                    &disclosure,
                    if closed {
                        "chevron.right"
                    } else {
                        "chevron.down"
                    },
                );
                disclosure.setAccessibilityLabel(Some(&ns(&format!(
                    "{} {}",
                    if closed { "展开" } else { "收起" },
                    entry.title,
                ))));
                disclosure.setTag(i as isize);
                face.addSubview(&disclosure);
            }
            let x = if self.filtering.get() {
                10.0
            } else {
                indent + 25.0
            };
            let item = button(
                owner,
                &entry.title,
                sel!(jumpEpubToc:),
                rect(x, 1.0, (frame.size.width - x - 8.0).max(1.0), ROW - 4.0),
            );
            appearance::toolbar_button(&item);
            let font = if current {
                NSFont::boldSystemFontOfSize(13.0)
            } else {
                NSFont::systemFontOfSize(13.0)
            };
            item.setFont(Some(&font));
            item.setAlignment(NSTextAlignment::Left);
            if let Some(cell) = item.cell() {
                cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            }
            item.setAutoresizingMask(A::ViewWidthSizable);
            item.setTag(i as isize);
            item.setToolTip(Some(&ns(&entry.title)));
            face.addSubview(&item);
            list.addSubview(&face);
        }
    }

    pub fn rehearse(&self, owner: &Controller) {
        let entries: Vec<_> = (0..5000)
            .map(|i| TocEntry {
                title: format!("第 {i} 节"),
                chapter: i,
                fragment: None,
                depth: 0,
            })
            .collect();
        let folded = HashSet::new();
        self.reload(owner, &entries, &folded, Some(2499), true);
        let list = self.scroll.documentView().unwrap();
        assert!(list.subviews().count() < 50);
        let clip = self.scroll.contentView();
        let position = clip.bounds().origin.y;
        for offset in [16., 24., 7., 0.] {
            clip.scrollToPoint(NSPoint::new(0., position + offset * ROW));
            self.render_visible(owner, &entries, &folded);
            let (start, stop) = self.rendered.get();
            assert_eq!(list.subviews().count(), stop - start);
        }
        clip.scrollToPoint(NSPoint::new(
            0.,
            list.bounds().size.height - clip.bounds().size.height,
        ));
        self.render_visible(owner, &entries, &folded);
        assert_eq!(self.rendered.get().1, 5000);
        self.search.setStringValue(&ns("4999"));
        self.reload(owner, &entries, &folded, None, false);
        assert_eq!(self.rows.borrow().as_slice(), &[4999]);
        self.search.setStringValue(&ns("未找到的章节"));
        self.reload(owner, &entries, &folded, None, false);
        assert!(self.rows.borrow().is_empty());
        self.search.setStringValue(&ns(""));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_includes_folded_children_without_changing_the_tree() {
        let mut entries = [0, 1, 2, 1].map(|depth| TocEntry {
            title: String::new(),
            chapter: 0,
            fragment: None,
            depth,
        });
        let folded = HashSet::from([0]);
        entries[2].title = "经验与世界 World".into();
        assert_eq!(matches(&entries, "WORLD 经验"), [2]);
        assert_eq!(visible(&entries, &folded), [0]);
    }

    #[test]
    fn folding_preserves_siblings_and_reveals_current_ancestors() {
        let entries = [0, 1, 2, 1, 0].map(|depth| TocEntry {
            title: String::new(),
            chapter: 0,
            fragment: None,
            depth,
        });
        let mut folded = HashSet::from([0, 1]);
        assert_eq!(visible(&entries, &folded), [0, 4]);
        unfold_active(&entries, 2, &mut folded);
        assert_eq!(visible(&entries, &folded), [0, 1, 2, 3, 4]);
        assert_eq!(visible(&entries, &HashSet::from([1])), [0, 1, 3, 4]);
    }
}
