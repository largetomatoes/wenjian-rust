use crate::app::{Controller, button, ns, popup, rect};
use crate::autosave::Autosave;
use crate::card_drawer::{CARD_SPACING, list_card};
use crate::cards::{Content, Filter, Kind, PAGE_SIZE, Summary, Version, tags};
use crate::question_view::{review_text, timestamp};
use crate::questions::tree;
use crate::reading_shelf_rail::{ShelfList, list_scroll, show_shelf_document};
use crate::store::{Result, Store};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::ProtocolObject, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::time::Instant;

struct Edit {
    id: Option<i64>,
    content: Content,
    reason: String,
    tracked: bool,
}

pub struct Cards {
    pub window: Retained<NSWindow>,
    list: Retained<NSScrollView>,
    more: Retained<NSButton>,
    search: Retained<NSTextField>,
    filter_kind: Retained<NSPopUpButton>,
    filter_tag: Retained<NSPopUpButton>,
    tag_choices: Vec<String>,
    rows: Vec<Summary>,
    has_more: bool,
    kind: Retained<NSPopUpButton>,
    source: Retained<NSTextField>,
    quote: Retained<NSTextView>,
    thought: Retained<NSTextView>,
    tag_edit: Retained<NSTextField>,
    reason: Retained<NSTextField>,
    time: Retained<NSTextField>,
    state: Retained<NSTextField>,
    attach: Retained<NSPopUpButton>,
    promote: Retained<NSPopUpButton>,
    linked: Retained<NSPopUpButton>,
    history: Retained<NSPopUpButton>,
    save: Retained<NSButton>,
    delete: Retained<NSButton>,
    targets: Vec<i64>,
    attachment_targets: Vec<i64>,
    linked_targets: Vec<i64>,
    versions: Vec<Version>,
    active: Option<Edit>,
    due: Autosave,
}

impl Cards {
    pub fn new(owner: &Controller) -> Self {
        use NSAutoresizingMaskOptions as A;
        let m = owner.mtm();
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                m.alloc(),
                rect(0.0, 0.0, 1070.0, 725.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 卡片集"));
        window.setContentMinSize(NSSize::new(850.0, 618.0));
        window.setDelegate(Some(ProtocolObject::from_ref(owner)));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let split = NSSplitView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1070.0, 725.0));
        split.setVertical(true);
        split.setDividerStyle(NSSplitViewDividerStyle::Thin);
        split.setDelegate(Some(ProtocolObject::from_ref(owner)));
        window.setContentView(Some(&split));
        let left = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 355.0, 725.0));
        let right = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 714.0, 725.0));
        split.addArrangedSubview(&left);
        split.addArrangedSubview(&right);
        split.setPosition_ofDividerAtIndex(355.0, 0);
        let search = field(
            m,
            &left,
            rect(15.0, 677.0, 218.0, 29.0),
            "查找卡片…",
            A::ViewWidthSizable | A::ViewMinYMargin,
        );
        unsafe {
            search.setTarget(Some(owner));
            search.setAction(Some(sel!(filterCards:)));
        }
        let new = button(
            owner,
            "新卡片",
            sel!(newCard:),
            rect(244.0, 675.0, 93.0, 33.0),
        );
        new.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        left.addSubview(&new);
        let filter_kind = popup(owner, sel!(filterCards:), rect(15.0, 639.0, 100.0, 28.0));
        filter_kind.setAutoresizingMask(A::ViewMinYMargin);
        for label in ["全部类型", "想法", "问题"] {
            filter_kind.addItemWithTitle(&ns(label));
        }
        left.addSubview(&filter_kind);
        let filter_tag = popup(owner, sel!(filterCards:), rect(120.0, 639.0, 217.0, 28.0));
        filter_tag.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        left.addSubview(&filter_tag);
        let list = list_scroll(m, rect(10.0, 49.0, 333.0, 580.0));
        list.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        left.addSubview(&list);
        let more = button(
            owner,
            "更多卡片",
            sel!(moreCards:),
            rect(15.0, 14.0, 100.0, 28.0),
        );
        crate::appearance::toolbar_button(&more);
        more.setHidden(true);
        left.addSubview(&more);

        let kind = popup(
            owner,
            sel!(cardKindChanged:),
            rect(19.0, 677.0, 104.0, 28.0),
        );
        kind.setAutoresizingMask(A::ViewMinYMargin);
        for label in ["想法", "问题"] {
            kind.addItemWithTitle(&ns(label));
        }
        right.addSubview(&kind);
        let source = field(
            m,
            &right,
            rect(134.0, 677.0, 559.0, 28.0),
            "来源",
            A::ViewWidthSizable | A::ViewMinYMargin,
        );
        let tag_edit = field(
            m,
            &right,
            rect(19.0, 642.0, 674.0, 28.0),
            "标签，逗号分隔",
            A::ViewWidthSizable | A::ViewMinYMargin,
        );
        label(
            m,
            &right,
            "原话",
            rect(19.0, 614.0, 450.0, 21.0),
            A::ViewMinYMargin,
        );
        let quote = editor(
            m,
            &right,
            rect(19.0, 477.0, 674.0, 130.0),
            "原话",
            A::ViewWidthSizable | A::ViewMinYMargin,
        );
        label(
            m,
            &right,
            "自己的思考",
            rect(19.0, 449.0, 450.0, 21.0),
            A::ViewMinYMargin,
        );
        let thought = editor(
            m,
            &right,
            rect(19.0, 154.0, 674.0, 289.0),
            "自己的思考",
            A::ViewWidthSizable | A::ViewHeightSizable,
        );
        let attach = popup(owner, sel!(attachCard:), rect(19.0, 116.0, 122.0, 27.0));
        let promote = popup(owner, sel!(promoteCard:), rect(146.0, 116.0, 144.0, 27.0));
        let linked = popup(
            owner,
            sel!(openCardQuestion:),
            rect(296.0, 116.0, 181.0, 27.0),
        );
        for control in [&attach, &promote, &linked] {
            right.addSubview(control);
        }
        let reason = field(
            m,
            &right,
            rect(19.0, 81.0, 674.0, 28.0),
            "修改原因",
            A::ViewWidthSizable,
        );
        let history = popup(
            owner,
            sel!(reviewCardVersion:),
            rect(19.0, 45.0, 352.0, 27.0),
        );
        history.setAutoresizingMask(A::ViewWidthSizable);
        right.addSubview(&history);
        let save = button(
            owner,
            "保存",
            sel!(saveCard:),
            rect(580.0, 43.0, 113.0, 30.0),
        );
        save.setAutoresizingMask(A::ViewMinXMargin);
        right.addSubview(&save);
        let delete = button(
            owner,
            "删除",
            sel!(deleteCurrentCard:),
            rect(497.0, 43.0, 74.0, 30.0),
        );
        crate::appearance::toolbar_button(&delete);
        crate::appearance::add_icon(&delete, "trash");
        delete.setAutoresizingMask(A::ViewMinXMargin);
        delete.setAccessibilityLabel(Some(&ns("删除当前卡片")));
        delete.setHidden(true);
        right.addSubview(&delete);
        let time = label(m, &right, "", rect(19.0, 13.0, 180.0, 20.0), A::empty());
        let state = label(
            m,
            &right,
            "",
            rect(202.0, 13.0, 491.0, 20.0),
            A::ViewWidthSizable,
        );
        for label in [&time, &state] {
            label.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        unsafe {
            let notices = NSNotificationCenter::defaultCenter();
            for text in [&*quote, &*thought] {
                notices.addObserver_selector_name_object(
                    owner,
                    sel!(cardTextChanged:),
                    Some(NSTextDidChangeNotification),
                    Some(text),
                );
            }
            for field in [&*source, &*tag_edit, &*reason] {
                notices.addObserver_selector_name_object(
                    owner,
                    sel!(cardTextChanged:),
                    Some(NSControlTextDidChangeNotification),
                    Some(field),
                );
            }
        }
        let mut view = Self {
            window,
            list,
            more,
            search,
            filter_kind,
            filter_tag,
            tag_choices: Vec::new(),
            rows: Vec::new(),
            has_more: false,
            kind,
            source,
            quote,
            thought,
            tag_edit,
            reason,
            time,
            state,
            attach,
            promote,
            linked,
            history,
            save,
            delete,
            targets: Vec::new(),
            attachment_targets: Vec::new(),
            linked_targets: Vec::new(),
            versions: Vec::new(),
            active: None,
            due: Autosave::default(),
        };
        view.set_enabled();
        view
    }

    pub fn show(&mut self, owner: &Controller, store: &mut Store, card: Option<i64>) -> Result<()> {
        self.reload_tags(store)?;
        self.list_cards(owner, store, false)?;
        if let Some(card) = card {
            self.select(owner, store, card)?;
        } else if self.active.is_none() {
            if let Some(card) = self.rows.first() {
                self.select(owner, store, card.id)?;
            } else {
                self.new_card(owner, store)?;
            }
        } else {
            self.relations(store)?;
        }
        self.update_delete(store);
        self.window.makeKeyAndOrderFront(None);
        Ok(())
    }

    pub fn message(&self, text: &str) {
        let value = ns(text);
        self.state.setStringValue(&value);
        self.state.setToolTip(Some(&value));
    }

    fn selected_id(&self) -> Option<i64> {
        self.active.as_ref()?.id
    }

    pub fn update_delete(&self, store: &Store) {
        self.delete
            .setHidden(self.selected_id().is_none() || !crate::plugins::enabled(store.root()));
    }

    pub fn delete_selected(&mut self, owner: &Controller, store: &mut Store) -> Result<bool> {
        let Some(id) = self.selected_id() else {
            return Ok(false);
        };
        if !crate::plugins::enabled(store.root()) {
            return Ok(false);
        }
        self.flush(owner, store)?;
        let item = store.card(id)?.content;
        let title = if item.thought.trim().is_empty() {
            &item.quote
        } else {
            &item.thought
        };
        if !crate::plugins::confirm_delete(owner.mtm(), title, "卡片原文、思考和关联仍可恢复。")
        {
            return Ok(false);
        }
        crate::plugin_archive::change(
            store,
            crate::plugin_archive::Kind::Card,
            &id.to_string(),
            true,
        )?;
        self.active = None;
        self.reload_tags(store)?;
        self.list_cards(owner, store, false)?;
        if let Some(card) = self.rows.first() {
            self.select(owner, store, card.id)?;
        } else {
            self.new_card(owner, store)?;
        }
        Ok(true)
    }

    fn set_enabled(&mut self) {
        let editing = self.active.is_some();
        let traced = self.active.as_ref().is_some_and(|edit| edit.tracked);
        self.kind.setEnabled(editing);
        self.source.setEnabled(editing);
        self.tag_edit.setEnabled(editing);
        self.quote.setEditable(editing);
        self.thought.setEditable(editing);
        self.save.setEnabled(editing);
        self.save
            .setTitle(&ns(if traced { "保存版本" } else { "保存" }));
        self.reason.setHidden(!traced);
        self.history.setHidden(!traced);
        self.promote
            .setHidden(self.kind.indexOfSelectedItem() != 1 || !editing);
    }

    pub fn changed(&mut self) {
        if self.active.is_some() {
            self.due.changed(Instant::now());
        }
        self.set_enabled();
    }

    fn has_ime(&self) -> bool {
        [&*self.quote, &*self.thought]
            .into_iter()
            .any(NSTextInputClient::hasMarkedText)
            || [&*self.source, &*self.tag_edit, &*self.reason]
                .into_iter()
                .any(|field| {
                    field
                        .currentEditor()
                        .and_then(|editor| editor.downcast::<NSTextView>().ok())
                        .is_some_and(|editor| NSTextInputClient::hasMarkedText(&*editor))
                })
    }

    fn read(&self) -> (Content, String) {
        (
            Content {
                kind: if self.kind.indexOfSelectedItem() == 1 {
                    Kind::Question
                } else {
                    Kind::Idea
                },
                quote: self.quote.string().to_string(),
                thought: self.thought.string().to_string(),
                source: value(&self.source),
                tags: tags(&value(&self.tag_edit)),
            },
            value(&self.reason),
        )
    }

    fn write(&self, content: &Content, reason: &str) {
        self.window.makeFirstResponder(None);
        self.kind
            .selectItemAtIndex(if content.kind == Kind::Question { 1 } else { 0 });
        self.source.setStringValue(&ns(&content.source));
        self.tag_edit.setStringValue(&ns(&content.tags.join("，")));
        self.reason.setStringValue(&ns(reason));
        for (editor, text) in [
            (&self.quote, &content.quote),
            (&self.thought, &content.thought),
        ] {
            editor.setAllowsUndo(false);
            editor.setString(&ns(text));
            let start = NSRange::new(0, 0);
            editor.setSelectedRange(start);
            editor.scrollRangeToVisible(start);
            editor.setAllowsUndo(true);
        }
    }

    pub fn new_card(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(owner, store)?;
        let content = Content::default();
        self.write(&content, "");
        self.active = Some(Edit {
            id: None,
            content,
            reason: String::new(),
            tracked: false,
        });
        self.time.setStringValue(&ns(""));
        self.update_delete(store);
        self.set_enabled();
        self.relations(store)?;
        self.list_cards(owner, store, false)?;
        self.message("");
        self.window.makeFirstResponder(Some(&self.thought));
        Ok(())
    }

    pub fn select(&mut self, owner: &Controller, store: &mut Store, id: i64) -> Result<()> {
        if self.selected_id() == Some(id) {
            self.update_delete(store);
            return self.relations(store);
        }
        self.flush(owner, store)?;
        let detail = store.card(id)?;
        self.write(&detail.content, &detail.reason);
        self.active = Some(Edit {
            id: Some(id),
            content: detail.content,
            reason: detail.reason,
            tracked: detail.tracked,
        });
        self.time.setStringValue(&ns(&timestamp(detail.created_at)));
        self.update_delete(store);
        self.message(if detail.draft { "已恢复草稿" } else { "" });
        self.set_enabled();
        self.relations(store)?;
        self.render_list(owner, false);
        Ok(())
    }

    pub fn poll(&mut self, owner: &Controller, store: &mut Store) {
        if self.due.ready(Instant::now())
            && !self.has_ime()
            && let Err(error) = self.flush(owner, store)
        {
            self.due.retry(Instant::now());
            self.message(&error.to_string());
        }
    }

    pub fn flush(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        let Some(active) = &self.active else {
            return Ok(());
        };
        if self.has_ime() {
            return Err("请先完成正在输入的文字。".into());
        }
        let (content, reason) = self.read();
        if content == active.content && reason == active.reason {
            self.due.clear();
            return Ok(());
        }
        let tags_changed = content.tags != active.content.tags;
        let created = active.id.is_none();
        let (id, draft) = match active.id {
            Some(id) => (id, store.edit_card(id, &content, &reason)?),
            None if content.is_blank() => {
                self.due.clear();
                return Ok(());
            }
            None => (store.create_card(&content)?, false),
        };
        self.active = Some(Edit {
            id: Some(id),
            content,
            reason,
            tracked: active.tracked,
        });
        self.due.clear();
        if created {
            self.update_delete(store);
            self.time
                .setStringValue(&ns(&timestamp(store.card(id)?.created_at)));
            self.relations(store)?;
        }
        if tags_changed {
            self.reload_tags(store)?;
        }
        self.list_cards(owner, store, false)?;
        self.message(if draft {
            "草稿已保存"
        } else {
            "卡片已保存"
        });
        Ok(())
    }

    pub fn save(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(owner, store)?;
        let Some(id) = self.selected_id() else {
            return Err("先写下一点内容再保存。".into());
        };
        if self.active.as_ref().is_some_and(|edit| edit.tracked) {
            let changed = store.commit_card(id)?;
            let detail = store.card(id)?;
            if self.reason.currentEditor().is_some() {
                self.window.makeFirstResponder(Some(&self.thought));
            }
            self.reason.setStringValue(&ns(&detail.reason));
            self.active.as_mut().unwrap().reason = detail.reason;
            self.relations(store)?;
            self.list_cards(owner, store, false)?;
            self.message(if changed {
                "版本已保存"
            } else {
                "内容没有变动。"
            });
        }
        Ok(())
    }

    fn reload_tags(&mut self, store: &Store) -> Result<()> {
        let old = self
            .filter_tag
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|index| self.tag_choices.get(index as usize))
            .cloned();
        self.tag_choices = store.card_tags()?;
        self.filter_tag.removeAllItems();
        self.filter_tag.addItemWithTitle(&ns("全部标签"));
        for tag in &self.tag_choices {
            self.filter_tag.addItemWithTitle(&ns(&format!("#{tag}")));
        }
        let selection = old.and_then(|old| {
            self.tag_choices
                .iter()
                .position(|tag| tag.eq_ignore_ascii_case(&old))
        });
        self.filter_tag
            .selectItemAtIndex(selection.map_or(0, |i| i as isize + 1));
        Ok(())
    }

    pub fn filter(&mut self, owner: &Controller, store: &mut Store) -> Result<()> {
        self.flush(owner, store)?;
        self.list_cards(owner, store, false)
    }

    pub fn list_cards(&mut self, owner: &Controller, store: &Store, more: bool) -> Result<()> {
        let filters = Filter {
            kind: match self.filter_kind.indexOfSelectedItem() {
                1 => Some(Kind::Idea),
                2 => Some(Kind::Question),
                _ => None,
            },
            tag: self
                .filter_tag
                .indexOfSelectedItem()
                .checked_sub(1)
                .and_then(|index| self.tag_choices.get(index as usize))
                .cloned(),
            text: value(&self.search),
            linked: None,
        };
        let before = if more {
            self.rows.last().map(|last| (last.updated_at, last.id))
        } else {
            None
        };
        let mut new = store.card_list(&filters, before)?;
        self.has_more = new.len() > PAGE_SIZE;
        new.truncate(PAGE_SIZE);
        if more {
            self.rows.extend(new);
        } else {
            self.rows = new;
        }
        self.render_list(owner, !more);
        Ok(())
    }

    fn render_list(&self, owner: &Controller, reset_scroll: bool) {
        let bounds = self.list.contentView().bounds();
        let height = self.rows.len() as f64 * CARD_SPACING + 2.0;
        let width = bounds.size.width;
        let page = ShelfList::new(owner.mtm(), NSSize::new(width, height));
        for (index, item) in self.rows.iter().enumerate() {
            let row = list_card(
                owner,
                index,
                width,
                item,
                sel!(selectCard:),
                self.selected_id() == Some(item.id),
            );
            page.addSubview(&row);
        }
        let top = if reset_scroll { 0.0 } else { bounds.origin.y };
        show_shelf_document(&self.list, &page, height, top);
        self.more.setHidden(!self.has_more);
    }

    pub fn relations(&mut self, store: &Store) -> Result<()> {
        self.targets.clear();
        self.attachment_targets.clear();
        self.linked_targets.clear();
        self.versions.clear();
        for (menu, caption) in [
            (&self.attach, "关联问题"),
            (&self.promote, "作为子问题"),
            (&self.linked, "已关联问题"),
            (&self.history, "修改历史"),
        ] {
            menu.removeAllItems();
            menu.addItemWithTitle(&ns(caption));
        }
        if let Some(id) = self.selected_id() {
            let linked = store.card_questions(id)?;
            let questions = store.questions()?;
            let nodes = tree(&questions);
            let detail = store.card(id)?;
            let evidence = format!(
                "{} {} {}",
                detail.content.thought,
                detail.content.quote,
                detail.content.tags.join(" ")
            )
            .to_lowercase();
            let mut suggestions = std::collections::HashSet::new();
            for node in &nodes {
                let label = format!("{}  {}", node.number, node.question.title);
                self.targets.push(node.question.id);
                self.promote.addItemWithTitle(&ns(&label));
                if linked.contains(&node.question.id) {
                    self.linked_targets.push(node.question.id);
                    self.linked.addItemWithTitle(&ns(&label));
                    continue;
                }
                let title = node.question.title.trim();
                if title.chars().count() >= 2
                    && evidence.contains(&title.to_lowercase())
                    && suggestions.len() < 5
                {
                    self.attach
                        .addItemWithTitle(&ns(&format!("建议 · {label}")));
                    if let Some(item) = self.attach.lastItem() {
                        item.setToolTip(Some(&ns(&format!("卡片文本或标签提到了「{title}」"))));
                    }
                    self.attachment_targets.push(node.question.id);
                    suggestions.insert(node.question.id);
                }
            }
            for node in nodes
                .iter()
                .filter(|node| !suggestions.contains(&node.question.id))
            {
                let prefix = if linked.contains(&node.question.id) {
                    "✓ "
                } else {
                    ""
                };
                self.attach.addItemWithTitle(&ns(&format!(
                    "{prefix}{}  {}",
                    node.number, node.question.title
                )));
                self.attachment_targets.push(node.question.id);
            }
            self.versions = store.card_history(id)?;
            for version in &self.versions {
                self.history.addItemWithTitle(&ns(&format!(
                    "{} · {}",
                    timestamp(version.saved_at),
                    version.reason
                )));
            }
        }
        self.attach.setEnabled(!self.targets.is_empty());
        self.promote.setEnabled(!self.targets.is_empty());
        self.linked.setEnabled(!self.linked_targets.is_empty());
        self.history.setEnabled(!self.versions.is_empty());
        Ok(())
    }

    pub fn attach_selected(&mut self, owner: &Controller, store: &mut Store) -> Result<bool> {
        let target = self
            .attach
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|i| self.attachment_targets.get(i as usize))
            .copied();
        self.attach.selectItemAtIndex(0);
        let Some(target) = target else {
            return Ok(false);
        };
        self.flush(owner, store)?;
        let id = self.selected_id().ok_or("请先写下卡片内容。")?;
        let linked = store.attach_card(id, target)?;
        self.active.as_mut().unwrap().tracked = true;
        self.set_enabled();
        self.relations(store)?;
        self.message(if linked {
            "已关联问题"
        } else {
            "已经关联这个问题"
        });
        Ok(linked)
    }

    pub fn promote_selected(
        &mut self,
        owner: &Controller,
        store: &mut Store,
    ) -> Result<Option<i64>> {
        let parent = self
            .promote
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|i| self.targets.get(i as usize))
            .copied();
        self.promote.selectItemAtIndex(0);
        let Some(parent) = parent else {
            return Ok(None);
        };
        self.flush(owner, store)?;
        let id = self.selected_id().ok_or("请先写下问题。")?;
        let detail = store.card(id)?;
        if detail.draft {
            return Err("请先保存卡片的新版本，再创建子问题。".into());
        }
        let m = owner.mtm();
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("子问题标题"));
        let title = NSTextField::initWithFrame(m.alloc(), rect(0.0, 0.0, 366.0, 27.0));
        title.setStringValue(&ns(&detail.content.suggested_title()));
        alert.setAccessoryView(Some(&title));
        alert.addButtonWithTitle(&ns("创建"));
        alert.addButtonWithTitle(&ns("取消"));
        alert.window().setInitialFirstResponder(Some(&title));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return Ok(None);
        }
        self.promote_to(store, parent, &value(&title)).map(Some)
    }

    fn promote_to(&mut self, store: &mut Store, parent: i64, title: &str) -> Result<i64> {
        let id = self.selected_id().ok_or("请先写下问题。")?;
        let question = store.promote_card(id, parent, title)?;
        self.active.as_mut().unwrap().tracked = true;
        self.set_enabled();
        self.relations(store)?;
        self.message("已加入问题图");
        Ok(question)
    }

    pub fn linked_question(&self) -> Option<i64> {
        let id = self
            .linked
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|i| self.linked_targets.get(i as usize))
            .copied();
        self.linked.selectItemAtIndex(0);
        id
    }

    pub fn review(&self, m: MainThreadMarker, store: &Store) -> Result<()> {
        let version = self
            .history
            .indexOfSelectedItem()
            .checked_sub(1)
            .and_then(|i| self.versions.get(i as usize));
        self.history.selectItemAtIndex(0);
        if let (Some(card), Some(version)) = (self.selected_id(), version) {
            let stored = store.card_version(card, version.id)?;
            review_text(
                m,
                stored.kind.label(),
                &format!("{}\n{}", timestamp(version.saved_at), version.reason),
                &format!(
                    "原话\n{}\n\n来源\n{}\n\n自己的思考\n{}\n\n标签\n{}",
                    stored.quote,
                    stored.source,
                    stored.thought,
                    stored.tags.join("，")
                ),
            );
        }
        Ok(())
    }

    pub fn rehearsal_edit(
        &self,
        kind: Kind,
        quote: &str,
        source: &str,
        thought: &str,
        tags: &str,
        reason: &str,
    ) {
        self.kind
            .selectItemAtIndex(if kind == Kind::Question { 1 } else { 0 });
        self.quote.setString(&ns(quote));
        self.source.setStringValue(&ns(source));
        self.thought.setString(&ns(thought));
        self.tag_edit.setStringValue(&ns(tags));
        self.reason.setStringValue(&ns(reason));
        self.thought.didChangeText();
    }

    pub fn rehearsal_attach(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        question: i64,
    ) -> Result<i64> {
        let index = self
            .attachment_targets
            .iter()
            .position(|&id| id == question)
            .ok_or("question missing from card link menu")?;
        self.attach.selectItemAtIndex(index as isize + 1);
        self.attach_selected(owner, store)?;
        self.selected_id().ok_or("card missing after link".into())
    }

    pub fn rehearsal_promote(
        &mut self,
        store: &mut Store,
        parent: i64,
        title: &str,
    ) -> Result<i64> {
        self.promote_to(store, parent, title)
    }

    pub fn rehearsal_filter(
        &mut self,
        owner: &Controller,
        store: &mut Store,
        text: &str,
        tag: &str,
    ) -> Result<Vec<i64>> {
        self.search.setStringValue(&ns(text));
        self.filter_kind.selectItemAtIndex(2);
        let index = self
            .tag_choices
            .iter()
            .position(|value| value == tag)
            .ok_or("tag missing from filter menu")?;
        self.filter_tag.selectItemAtIndex(index as isize + 1);
        self.filter(owner, store)?;
        Ok(self.rows.iter().map(|item| item.id).collect())
    }
}

fn field(
    m: MainThreadMarker,
    view: &NSView,
    frame: NSRect,
    hint: &str,
    resize: NSAutoresizingMaskOptions,
) -> Retained<NSTextField> {
    let field = NSTextField::initWithFrame(m.alloc(), frame);
    field.setPlaceholderString(Some(&ns(hint)));
    field.setAccessibilityLabel(Some(&ns(hint)));
    field.setAutoresizingMask(resize);
    view.addSubview(&field);
    field
}

fn label(
    m: MainThreadMarker,
    view: &NSView,
    text: &str,
    frame: NSRect,
    resize: NSAutoresizingMaskOptions,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&ns(text), m);
    label.setFrame(frame);
    label.setAutoresizingMask(resize);
    view.addSubview(&label);
    label
}

fn editor(
    m: MainThreadMarker,
    view: &NSView,
    frame: NSRect,
    title: &str,
    resize: NSAutoresizingMaskOptions,
) -> Retained<NSTextView> {
    let scroll = NSTextView::scrollableTextView(m);
    scroll.setFrame(frame);
    scroll.setAutoresizingMask(resize);
    scroll.setBorderType(NSBorderType::BezelBorder);
    let text = scroll
        .documentView()
        .and_then(|doc| doc.downcast::<NSTextView>().ok())
        .expect("card editor has a text view");
    text.setRichText(false);
    text.setAllowsUndo(true);
    let paper = crate::reader_header::note_paper();
    text.setFont(Some(&NSFont::systemFontOfSize(15.0)));
    text.setTextColor(Some(&crate::reader_header::ink()));
    text.setBackgroundColor(&paper);
    scroll.setBackgroundColor(&paper);
    text.setTextContainerInset(NSSize::new(11.0, 11.0));
    text.setAccessibilityLabel(Some(&ns(title)));
    view.addSubview(&scroll);
    text
}

fn value(field: &NSTextField) -> String {
    field
        .currentEditor()
        .map(|editor| editor.string())
        .unwrap_or_else(|| field.stringValue())
        .to_string()
}
