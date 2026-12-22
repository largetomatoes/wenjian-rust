use crate::app::Controller;
use crate::drag::ReaderWindow;
use crate::store::Result;
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_foundation::*;

pub use crate::board_format::*;

define_class!(
    #[unsafe(super(NSTextAttachment))]
    #[ivars = Citation]
    struct InlineCitation;
);

define_class!(
    #[unsafe(super(NSTextAttachmentCell, NSCell, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Retained<NSAttributedString>]
    struct CitationCell;

    impl CitationCell {
        #[unsafe(method(cellFrameForTextContainer:proposedLineFragment:glyphPosition:characterIndex:))]
        fn frame(&self, container: &NSTextContainer, line: NSRect, _position: NSPoint, _index: usize) -> NSRect {
            let width = line.size.width.min(container.containerSize().width).max(16.0);
            let size = self.measured(width);
            NSRect::new(NSPoint::new(0.0, -3.0), size)
        }

        #[unsafe(method(cellSize))]
        fn size(&self) -> NSSize { self.measured(320.0) }

        #[unsafe(method(drawWithFrame:inView:characterIndex:layoutManager:))]
        fn paint(&self, frame: NSRect, _view: Option<&NSView>, _index: usize, _layout: &NSLayoutManager) {
            self.draw_label(frame);
        }

        #[unsafe(method(drawWithFrame:inView:))]
        fn paint_cell(&self, frame: NSRect, _view: Option<&NSView>) {
            self.draw_label(frame);
        }
    }
);

impl CitationCell {
    fn measured(&self, width: f64) -> NSSize {
        let fitted = self.ivars().boundingRectWithSize_options_context(
            NSSize::new((width - 8.0).max(8.0), 1.0e7),
            NSStringDrawingOptions::UsesLineFragmentOrigin
                | NSStringDrawingOptions::UsesFontLeading,
            None,
        );
        NSSize::new(
            (fitted.size.width.ceil() + 8.0).min(width),
            fitted.size.height.ceil() + 4.0,
        )
    }

    fn draw_label(&self, frame: NSRect) {
        let background = crate::appearance::color(0xeaf0e8, 0x344338);
        background.setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 3.0, 3.0).fill();
        self.ivars().drawWithRect_options_context(
            NSRect::new(
                NSPoint::new(frame.origin.x + 4.0, frame.origin.y + 2.0),
                NSSize::new(
                    (frame.size.width - 8.0).max(1.0),
                    (frame.size.height - 2.0).max(1.0),
                ),
            ),
            NSStringDrawingOptions::UsesLineFragmentOrigin
                | NSStringDrawingOptions::UsesFontLeading,
            None,
        );
    }
}

pub struct EditorState {
    owner: Weak<Controller>,
    storage: Retained<NSTextStorage>,
    change: std::cell::Cell<u64>,
    drop_caret: std::cell::Cell<Option<NSRect>>,
    placeholder: std::cell::Cell<Option<&'static str>>,
}

define_class!(
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = EditorState]
    pub(crate) struct BoardView;

    impl BoardView {
        #[unsafe(method(drawRect:))]
        fn draw_editor(&self, dirty: NSRect) {
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
            if let Some(frame) = self.ivars().drop_caret.get() {
                crate::appearance::color(0x426745,0xb5d2a3).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame,1.,1.).fill();
            }
            if let Some(placeholder) = self.ivars().placeholder.get()
                && self.isEditable() && self.storage().length() == 0
            {
                let origin=self.textContainerOrigin();
                let color=crate::appearance::color(0x99a18e,0xaab4a4);
                let font=NSFont::systemFontOfSize(16.0);
                unsafe {
                    NSString::from_str(placeholder).drawAtPoint_withAttributes(
                        NSPoint::new(origin.x+5.0,origin.y),
                        Some(&NSDictionary::from_slices(&[NSFontAttributeName,NSForegroundColorAttributeName],&[font.as_ref(),color.as_ref()])),
                    );
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.clickCount() == 1
                && let Some(owner) = self.ivars().owner.load()
                && let Some((citation, range, frame)) = self.citation_at_point(event.locationInWindow())
            {
                if let Some(crate::library_search::Target::Connection(id)) = citation.target {
                    owner.inspect_connection(id, frame);
                } else if citation.target.is_some() {
                    owner.inspect_article_reference(citation, range, frame);
                } else {
                    owner.inspect_citation(citation, range, frame);
                }
                return;
            }
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
        }

        #[unsafe(method(didChangeText))]
        fn did_change_text(&self) {
            let change = &self.ivars().change;
            change.set(change.get().wrapping_add(1));
            let _: () = unsafe { msg_send![super(self), didChangeText] };
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if self.our_drag(drag).is_some() {
                self.preview_drop(drag);
                return NSDragOperation::Copy;
            }
            self.set_drop_caret(None);
            unsafe { msg_send![super(self), draggingEntered: drag] }
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if self.our_drag(drag).is_some() {
                self.preview_drop(drag);
                return NSDragOperation::Copy;
            }
            self.set_drop_caret(None);
            unsafe { msg_send![super(self), draggingUpdated: drag] }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, drag: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            if self.ivars().drop_caret.get().is_some() { self.set_drop_caret(None); }
            else { let _:()=unsafe { msg_send![super(self),draggingExited: drag] }; }
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_drag(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> objc2::runtime::Bool {
            if self.our_drag(drag).is_some() { return objc2::runtime::Bool::YES; }
            unsafe { msg_send![super(self), prepareForDragOperation: drag] }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> objc2::runtime::Bool {
            self.set_drop_caret(None);
            if let Some((source, token)) = self.our_drag(drag) {
                let point = self.convertPoint_fromView(drag.draggingLocation(), None);
                let offset = self.characterIndexForInsertionAtPoint(point).min(self.storage().length());
                return objc2::runtime::Bool::new(self.accept_excerpt(&source, &token, offset));
            }
            unsafe { msg_send![super(self), performDragOperation: drag] }
        }
    }
);

impl BoardView {
    pub(crate) fn new_for_scroll(owner: &Controller, frame: NSRect) -> Retained<Self> {
        let storage = NSTextStorage::new();
        let layout = NSLayoutManager::new();
        let container = NSTextContainer::initWithSize(
            NSTextContainer::alloc(),
            NSSize::new(frame.size.width, 1.0e7),
        );
        container.setWidthTracksTextView(true);
        storage.addLayoutManager(&layout);
        layout.addTextContainer(&container);
        let allocated = owner.mtm().alloc::<Self>().set_ivars(EditorState {
            owner: Weak::new(owner),
            storage,
            change: std::cell::Cell::new(0),
            drop_caret: Default::default(),
            placeholder: std::cell::Cell::new(None),
        });
        let editor: Retained<Self> = unsafe {
            msg_send![super(allocated), initWithFrame: frame, textContainer: &*container]
        };
        editor.setMinSize(NSSize::ZERO);
        editor.setMaxSize(NSSize::new(1.0e6, 1.0e7));
        editor.setVerticallyResizable(true);
        editor.setHorizontallyResizable(false);
        editor.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        editor
    }

    pub(crate) fn set_placeholder(&self, caption: &'static str) {
        self.ivars().placeholder.set(Some(caption));
        self.setNeedsDisplay(true);
    }

    pub(crate) fn register_excerpt_drops(&self) {
        self.registerForDraggedTypes(&NSArray::from_retained_slice(&[
            crate::drag::pasteboard_type(),
        ]));
    }

    fn set_drop_caret(&self, next: Option<NSRect>) {
        let old=self.ivars().drop_caret.replace(next);
        if old!=next {
            if let Some(frame)=old {self.setNeedsDisplayInRect(frame);}
            if let Some(frame)=next {self.setNeedsDisplayInRect(frame);}
        }
    }

    fn preview_drop(&self,drag: &ProtocolObject<dyn NSDraggingInfo>) {
        let Some(window)=self.window() else {return};
        let point=self.convertPoint_fromView(drag.draggingLocation(),None);
        let offset=self.characterIndexForInsertionAtPoint(point).min(self.storage().length());
        let screen=unsafe { NSTextInputClient::firstRectForCharacterRange_actualRange(
            self.as_super(), NSRange::new(offset,0),std::ptr::null_mut()) };
        let mut caret=self.convertRect_fromView(window.convertRectFromScreen(screen),None);
        if caret.size.height<1. || !caret.origin.x.is_finite() || !caret.origin.y.is_finite() {
            let origin=self.textContainerOrigin();
            caret=NSRect::new(NSPoint::new(origin.x+5.,origin.y),NSSize::new(2.,20.));
        }
        caret.size.width=2.;
        self.set_drop_caret(Some(caret));
    }

    fn our_drag(
        &self,
        drag: &ProtocolObject<dyn NSDraggingInfo>,
    ) -> Option<(Retained<ReaderWindow>, Retained<NSString>)> {
        if !self.isEditable() || NSTextInputClient::hasMarkedText(self.as_super()) {
            return None;
        }
        let source = drag.draggingSource()?.downcast::<ReaderWindow>().ok()?;
        if !std::ptr::eq(&*self.window()?, source.as_super()) {
            return None;
        }
        let token = drag
            .draggingPasteboard()
            .stringForType(&crate::drag::pasteboard_type())?;
        source.has_quote(&token).then_some((source, token))
    }

    pub(crate) fn storage(&self) -> &NSTextStorage {
        &self.ivars().storage
    }

    pub fn edit_generation(&self) -> u64 {
        self.ivars().change.get()
    }

    pub(crate) fn accept_excerpt(
        &self,
        source: &ReaderWindow,
        token: &NSString,
        offset: usize,
    ) -> bool {
        if !self.isEditable()
            || !self
                .window()
                .is_some_and(|window| std::ptr::eq(&*window, source.as_super()))
        {
            return false;
        }
        let Some(quote) = source.take_quote(token) else {
            return false;
        };
        self.ivars()
            .owner
            .load()
            .is_some_and(|owner| owner.receive_quote(quote, offset))
    }

    fn citation_at_point(&self, point: NSPoint) -> Option<(Citation, NSRange, NSRect)> {
        let local = self.convertPoint_fromView(point, None);
        let origin = self.textContainerOrigin();
        let p = NSPoint::new(local.x - origin.x, local.y - origin.y);
        unsafe {
            let manager = self.layoutManager()?;
            let container = self.textContainer()?;
            manager.ensureLayoutForTextContainer(&container);
            let glyph = manager.glyphIndexForPoint_inTextContainer_fractionOfDistanceThroughGlyph(
                p,
                &container,
                std::ptr::null_mut(),
            );
            if glyph >= manager.numberOfGlyphs() {
                return None;
            }
            let index = manager.characterIndexForGlyphAtIndex(glyph);
            let (cite, range) = citation_at(self.storage(), index)?;
            let glyphs = manager
                .glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut());
            let mut bounds = manager.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
            if p.x < bounds.origin.x
                || p.x >= bounds.origin.x + bounds.size.width
                || p.y < bounds.origin.y
                || p.y >= bounds.origin.y + bounds.size.height
            {
                return None;
            }
            bounds.origin.x += origin.x;
            bounds.origin.y += origin.y;
            Some((cite, range, bounds))
        }
    }
}

const NOUNS: &str = "疑问 条件 判断 理解 问题 世界 语言 言语 结构 动机 关系 思想 思路 思考 经验 事实 意义 认识 行为 行动 生活 人生 自我 主体 客体 社会 历史 资本 资本主义 诚实 自由 责任 权力 身体 感知 情感 记忆 逻辑 观念 信念 知识 价值 文化 制度 可能性 过程 理论 实践 位置 内容 概念 标准 语境 证据 表达方式 时间 空间 方法 人类 他人 个人 目的 原因 结果 文本 命题 thought thoughts question questions world language structure motive relationship meaning condition judgment history experience knowledge idea ideas theory practice evidence context";
const VERBS: &str = "保留 辨认 修正 修改 理解 认识 思考 处理 观察 发生 构成 表达 影响 形成 改变 产生 建立 解释 说明 发现 选择 判断 记录 阅读 连接 联系 区分 寻找 讨论 研究 分析 使用 创造 实现 反思 接受 拒绝 维持 调整 发展 证明 理清 确定 限定 追问 回应 询问 承认 要求 表现 体现 组织 呈现 导致 决定 依赖 指向 代表 意味着 涉及 包含 允许 提出 保存 突破 理解为 联系到 understand understands understanding think thinks thinking read reads reading write writes writing connect connects connecting change changes changing revise revises revising preserve preserves preserving start starts starting question questions questioning define defines explain explains explaining observe observes observing create creates creating form forms forming develop develops developing relate relates relating consider considers find finds choose chooses record records";

pub(crate) fn keyword_candidates(quote: &str) -> (Vec<String>, Vec<String>) {
    let quote: String = quote.chars().take(2600).collect();
    let lower = quote.to_lowercase();
    let latin = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .collect::<std::collections::HashSet<_>>();
    let find = |dictionary: &str| {
        let mut found = dictionary
            .split_whitespace()
            .filter_map(|word| {
                let location = lower.find(word)?;
                if word.is_ascii() && !latin.contains(word) {
                    return None;
                }
                Some((location, word))
            })
            .collect::<Vec<_>>();
        found.sort_by_key(|&(start, word)| (start, std::cmp::Reverse(word.chars().count())));
        let mut end = 0;
        found
            .into_iter()
            .filter_map(|(start, word)| {
                if start < end {
                    return None;
                }
                end = start + word.len();
                Some(quote.get(start..end).unwrap_or(word).to_owned())
            })
            .take(8)
            .collect()
    };
    (find(NOUNS), find(VERBS))
}

pub(crate) fn first_label(quote: &str) -> String {
    let (nouns, verbs) = keyword_candidates(quote);
    if let Some(noun) = nouns.first() {
        if let Some(verb) = verbs.iter().find(|verb| *verb != noun) {
            return format!("{noun}·{verb}");
        }
        return noun.clone();
    }
    if let Some(verb) = verbs.first() {
        return verb.clone();
    }
    let clean = quote
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric());
    let phrase = clean
        .split(|c: char| "。！？；，、：!?;:".contains(c))
        .next()
        .unwrap_or_default();
    let line = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
    let label = line.chars().take(14).collect::<String>();
    if label.is_empty() {
        "原文".into()
    } else {
        label
    }
}

pub(crate) fn attachment(
    citation: Citation,
    mtm: MainThreadMarker,
) -> Retained<NSAttributedString> {
    let label = NSString::from_str(&format!("〔{}〕", citation.label));
    let att: Retained<InlineCitation> =
        unsafe { msg_send![super(InlineCitation::alloc().set_ivars(citation)), init] };
    let font = NSFont::systemFontOfSize(14.0);
    let ink = crate::appearance::color(0x3e5747, 0xcfdbcc);
    let paragraph = NSMutableParagraphStyle::new();
    paragraph.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    let text = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &label,
            Some(&NSDictionary::from_slices(
                &[
                    NSFontAttributeName,
                    NSForegroundColorAttributeName,
                    NSParagraphStyleAttributeName,
                ],
                &[font.as_ref(), ink.as_ref(), paragraph.as_ref()],
            )),
        )
    };
    let cell: Retained<CitationCell> = unsafe {
        msg_send![super(mtm.alloc::<CitationCell>().set_ivars(text)), initTextCell: &*label]
    };
    att.setAttachmentCell(Some(ProtocolObject::from_ref(cell.as_super())));
    NSAttributedString::attributedStringWithAttachment(&att)
}

pub(crate) fn citation_at(value: &NSAttributedString, index: usize) -> Option<(Citation, NSRange)> {
    if index >= value.length() {
        return None;
    }
    let mut range = NSRange::new(0, 0);
    let attribute = unsafe {
        value.attribute_atIndex_effectiveRange(NSAttachmentAttributeName, index, &mut range)
    }?;
    let citation = attribute.downcast::<InlineCitation>().ok()?;
    Some((citation.ivars().clone(), NSRange::new(index, 1)))
}

pub(crate) fn reading_occurrences(value: &NSAttributedString) -> Vec<(Citation, usize)> {
    let mut references = Vec::new();
    // Iterate by attributed runs so a long passage without citations needn't be
    // inspected character by character.
    let mut index = 0;
    while index < value.length() {
        let mut run = NSRange::new(0, 0);
        if let Some(attribute) = unsafe {
            value.attribute_atIndex_effectiveRange(NSAttachmentAttributeName, index, &mut run)
        } && let Ok(citation) = attribute.downcast::<InlineCitation>()
            && citation.ivars().target.is_none()
        {
            references.push((citation.ivars().clone(), index));
        }
        index = (run.location + run.length).max(index + 1);
    }
    references
}

pub(crate) fn reading_citations(value: &NSAttributedString) -> Vec<(i64, usize)> {
    let mut citations = Vec::new();
    let mut index = 0;
    while index < value.length() {
        let mut range = NSRange::new(0, 0);
        let attachment = unsafe {
            value.attribute_atIndex_effectiveRange(NSAttachmentAttributeName, index, &mut range)
        };
        if let Some(citation) = attachment.and_then(|item| item.downcast::<InlineCitation>().ok()) {
            if citation.ivars().target.is_none() {
                citations.push((citation.ivars().id, index));
            }
            index += 1;
        } else {
            index = (range.location + range.length).max(index + 1);
        }
    }
    citations
}

pub(crate) fn encode(value: &NSAttributedString) -> Result<String> {
    let mut parts = Vec::new();
    let string = value.string();
    let mut index = 0;
    while index < value.length() {
        let mut range = NSRange::new(0, 0);
        let raw = unsafe {
            value.attribute_atIndex_effectiveRange(NSAttachmentAttributeName, index, &mut range)
        };
        if let Some(citation) = raw.and_then(|item| item.downcast::<InlineCitation>().ok()) {
            parts.push(Part::Citation(citation.ivars().clone()));
            index += 1;
            continue;
        }
        let end = (range.location + range.length).min(value.length());
        if end <= index {
            return Err("笔记板文本范围无效。".into());
        }
        parts.push(Part::Text(
            string
                .substringWithRange(NSRange::new(index, end - index))
                .to_string(),
        ));
        index = end;
    }
    Ok(format!("{FORMAT}{}", serde_json::to_string(&parts)?))
}

pub(crate) fn decode(
    body: &str,
    font: &NSFont,
    mtm: MainThreadMarker,
) -> Result<(Retained<NSMutableAttributedString>, Vec<i64>)> {
    let parts: Vec<Part> = if let Some(body) = body.strip_prefix(FORMAT) {
        serde_json::from_str(body)?
    } else {
        vec![Part::Text(body.to_owned())]
    };
    let document = NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(""),
    );
    let mut references = Vec::new();
    for part in parts {
        match part {
            Part::Text(text) => {
                let value = NSAttributedString::initWithString(
                    NSAttributedString::alloc(),
                    &NSString::from_str(&text),
                );
                document.appendAttributedString(&value);
            }
            Part::Citation(mut cite) => {
                if cite.target.is_none() {
                    references.push(cite.id);
                    if cite.instance.is_none() {
                        cite.instance = Some(format!("legacy-{}-{}", cite.id, references.len()));
                    }
                }
                document.appendAttributedString(&attachment(cite, mtm));
            }
        }
    }
    if document.length() > 0 {
        unsafe {
            document.addAttribute_value_range(
                NSFontAttributeName,
                font,
                NSRange::new(0, document.length()),
            );
        }
    }
    Ok((document, references))
}

pub(crate) fn proposed_edit(
    value: &NSAttributedString,
    range: NSRange,
    replacement: &NSAttributedString,
) -> Result<String> {
    let copy = NSMutableAttributedString::initWithAttributedString(
        NSMutableAttributedString::alloc(),
        value,
    );
    copy.replaceCharactersInRange_withAttributedString(range, replacement);
    encode(&copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_search::Target;

    #[test]
    fn exported_footnotes_distinguish_source_types_and_reuse_identical_sources() -> Result<()> {
        let chip = |target| {
            Part::Citation(Citation {
                instance: None,
                selected_text: None,
                id: 0,
                label: "来源".into(),
                target: Some(target),
            })
        };
        let parts = vec![
            Part::Text("自己的判断".into()),
            chip(Target::Question(4)),
            Part::Text("与卡片有关".into()),
            chip(Target::Card(4)),
            Part::Text("回到问题".into()),
            chip(Target::Question(4)),
        ];
        let encoded = format!("{FORMAT}{}", serde_json::to_string(&parts)?);
        let markdown = footnotes(&encoded, |target| {
            Ok(match target {
                Target::Question(4) => "问题四".into(),
                Target::Card(4) => "卡片四".into(),
                _ => return Err("unexpected fixture source".into()),
            })
        })?;
        assert_eq!(
            markdown,
            "自己的判断[^wj-1]与卡片有关[^wj-2]回到问题[^wj-1]\n\n[^wj-1]: 问题四\n[^wj-2]: 卡片四\n"
        );
        Ok(())
    }
}
