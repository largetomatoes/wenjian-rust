use crate::app::{ns, rect};
use crate::questions::Node;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject, sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::collections::HashSet;

struct Row {
    id: i64,
    parent: Option<i64>,
    depth: usize,
    title: String,
    expandable: bool,
}

struct Selection {
    rows: Vec<Row>,
    picks: RefCell<HashSet<i64>>,
    folded: RefCell<HashSet<i64>>,
    scroll: Retained<NSScrollView>,
    search: Retained<NSSearchField>,
    status: Retained<NSTextField>,
    accept: Retained<NSButton>,
    minimum: usize,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Selection]
    struct Picker;

    impl Picker {
        #[unsafe(method(toggleCrossChoice:))]
        fn toggle_choice(&self, sender: &NSButton) {
            let id = sender.tag() as i64;
            let mut picks = self.ivars().picks.borrow_mut();
            if sender.state() == NSControlStateValueOn { picks.insert(id); } else { picks.remove(&id); }
            drop(picks);
            self.update_status();
        }

        #[unsafe(method(toggleCrossGroup:))]
        fn toggle_group(&self, sender: &NSButton) {
            let id = sender.tag() as i64;
            let mut folded = self.ivars().folded.borrow_mut();
            if !folded.remove(&id) { folded.insert(id); }
            drop(folded);
            self.redraw(false);
        }

        #[unsafe(method(filterCrossChoices:))]
        fn filter(&self, _sender: &AnyObject) {
            self.redraw(true);
        }
    }
);

pub fn choose(
    mtm: MainThreadMarker,
    nodes: &[Node<'_>],
    existing: &[i64],
    editing: Option<i64>,
) -> Option<Vec<i64>> {
    choose_items(mtm, nodes, existing, editing, 2)
}

pub fn choose_links(
    mtm: MainThreadMarker,
    nodes: &[Node<'_>],
    existing: &[i64],
) -> Option<Vec<i64>> {
    choose_items(mtm, nodes, existing, None, 0)
}

fn choose_items(
    mtm: MainThreadMarker,
    nodes: &[Node<'_>],
    existing: &[i64],
    editing: Option<i64>,
    minimum: usize,
) -> Option<Vec<i64>> {
    let rows: Vec<_> = nodes
        .iter()
        .filter(|node| minimum == 0 || !node.question.is_answer)
        .filter(|node| editing.is_none() || node.cross != editing)
        .map(|node| {
            let parent = if node.question.cross_number.is_some() {
                None
            } else {
                node.question.parent
            };
            Row {
                id: node.question.id,
                parent,
                depth: node.depth,
                title: if node.number.is_empty() {
                    node.question.title.clone()
                } else {
                    format!("{}  {}", node.number, node.question.title)
                },
                expandable: false,
            }
        })
        .collect();
    let has_children: HashSet<_> = rows.iter().filter_map(|row| row.parent).collect();
    let rows: Vec<_> = rows
        .into_iter()
        .map(|mut row| {
            row.expandable = has_children.contains(&row.id);
            row
        })
        .collect();
    let folded = if existing.is_empty() || minimum == 0 {
        rows.iter()
            .filter(|row| row.expandable && (minimum == 0 || row.depth > 0))
            .map(|row| row.id)
            .collect()
    } else {
        HashSet::new()
    };
    let pane = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 510.0, 354.0));
    let search = NSSearchField::initWithFrame(mtm.alloc(), rect(0.0, 322.0, 510.0, 27.0));
    search.setPlaceholderString(Some(&ns("查找问题")));
    pane.addSubview(&search);
    let scroll = NSScrollView::initWithFrame(mtm.alloc(), rect(0.0, 29.0, 510.0, 284.0));
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setBorderType(NSBorderType::BezelBorder);
    pane.addSubview(&scroll);
    let status = NSTextField::labelWithString(&ns(""), mtm);
    status.setTextColor(Some(&NSColor::secondaryLabelColor()));
    status.setFrame(rect(1.0, 1.0, 510.0, 21.0));
    pane.addSubview(&status);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(if minimum == 0 {
        "关联问题"
    } else if editing.is_some() {
        "调整关联问题"
    } else {
        "选择关联问题"
    }));
    alert.setAccessoryView(Some(&pane));
    let accept = alert.addButtonWithTitle(&ns(if minimum == 0 {
        "保存关联"
    } else if editing.is_some() {
        "确认选择"
    } else {
        "继续"
    }));
    alert.addButtonWithTitle(&ns("取消"));
    let picker: Retained<Picker> = unsafe {
        let allocated = mtm.alloc::<Picker>().set_ivars(Selection {
            rows,
            picks: RefCell::new(existing.iter().copied().collect()),
            folded: RefCell::new(folded),
            scroll,
            search,
            status,
            accept,
            minimum,
        });
        msg_send![super(allocated), init]
    };
    unsafe {
        picker.ivars().search.setTarget(Some(&picker));
        picker
            .ivars()
            .search
            .setAction(Some(sel!(filterCrossChoices:)));
    }
    picker.ivars().search.setSendsWholeSearchString(false);
    picker.redraw(true);
    alert
        .window()
        .setInitialFirstResponder(Some(&picker.ivars().search));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    let picks = picker.ivars().picks.borrow();
    let result: Vec<_> = picker
        .ivars()
        .rows
        .iter()
        .filter_map(|row| picks.contains(&row.id).then_some(row.id))
        .collect();
    (result.len() >= minimum).then_some(result)
}

impl Picker {
    fn update_status(&self) {
        let state = self.ivars();
        let count = state.picks.borrow().len();
        let caption = if count < state.minimum {
            format!("已选 {count} 个，请至少选择 2 个问题")
        } else {
            format!("已选 {count} 个问题")
        };
        state.status.setStringValue(&ns(&caption));
        state.accept.setEnabled(count >= state.minimum);
    }

    fn redraw(&self, reset: bool) {
        let state = self.ivars();
        let query = state.search.stringValue().to_string().trim().to_lowercase();
        let folded = state.folded.borrow();
        let picks = state.picks.borrow();
        let mut hidden = HashSet::new();
        let rows: Vec<_> = state
            .rows
            .iter()
            .filter(|row| {
                if !query.is_empty() {
                    return row.title.to_lowercase().contains(&query);
                }
                if row
                    .parent
                    .is_some_and(|parent| folded.contains(&parent) || hidden.contains(&parent))
                {
                    hidden.insert(row.id);
                    return false;
                }
                true
            })
            .collect();
        let clip = state.scroll.contentView();
        let bounds = clip.bounds();
        let previous = state.scroll.documentView().map_or(0.0, |document| {
            (document.frame().size.height - bounds.origin.y - bounds.size.height).max(0.0)
        });
        let height = (rows.len() as f64 * 30.0).max(bounds.size.height);
        let width = bounds.size.width;
        let view = NSView::initWithFrame(self.mtm().alloc(), rect(0.0, 0.0, width, height));
        for (index, row) in rows.into_iter().enumerate() {
            let y = height - (index + 1) as f64 * 30.0;
            let indent = 13.0 + 14.0 * row.depth.min(16) as f64;
            let checkbox = self.control(
                "",
                sel!(toggleCrossChoice:),
                rect(indent, y + 3.0, 22.0, 24.0),
                row.id,
            );
            checkbox.setButtonType(NSButtonType::Switch);
            checkbox.setAccessibilityLabel(Some(&ns(&format!("选择 {}", row.title))));
            checkbox.setState(if picks.contains(&row.id) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            view.addSubview(&checkbox);
            if row.expandable && query.is_empty() {
                let arrow = if folded.contains(&row.id) {
                    "▸"
                } else {
                    "▾"
                };
                let title = self.control(
                    &format!("{arrow}  {}", row.title),
                    sel!(toggleCrossGroup:),
                    rect(indent + 23.0, y + 2.0, width - indent - 27.0, 27.0),
                    row.id,
                );
                title.setBordered(false);
                title.setAlignment(NSTextAlignment::Left);
                view.addSubview(&title);
            } else {
                let title = NSTextField::labelWithString(&ns(&row.title), self.mtm());
                title.setFrame(rect(indent + 28.0, y + 5.0, width - indent - 32.0, 20.0));
                title.setToolTip(Some(&ns(&row.title)));
                view.addSubview(&title);
            }
        }
        drop(picks);
        drop(folded);
        state.scroll.setDocumentView(Some(&view));
        clip.scrollToPoint(NSPoint::new(
            0.0,
            (height - bounds.size.height - if reset { 0.0 } else { previous }).max(0.0),
        ));
        state.scroll.reflectScrolledClipView(&clip);
        self.update_status();
    }

    fn control(
        &self,
        title: &str,
        action: objc2::runtime::Sel,
        frame: NSRect,
        id: i64,
    ) -> Retained<NSButton> {
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &ns(title),
                Some(self),
                Some(action),
                self.mtm(),
            )
        };
        button.setFrame(frame);
        button.setTag(id as isize);
        button
    }
}

pub fn choose_backlinks(m: objc2::MainThreadMarker, s: &crate::store::Store, owner: crate::backlinks::Owner) -> crate::store::Result<bool> {
    let all = s.questions()?;
    if all.is_empty() {
        return Err("请先写下一个问题。".into());
    }
    let Some(picked) =
        choose_links(m, &crate::questions::tree(&all), &owner.linked(s)?)
    else {
        return Ok(false);
    };
    owner.replace(s, &picked)?;
    Ok(true)
}
