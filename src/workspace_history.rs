use crate::app::{Controller, button, ns, rect};
use crate::appearance;
use crate::store::{Result, Store};
use crate::workspace_overlay::{Overlay, Size};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSDate, NSDateFormatter, NSPoint};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Question(i64),
    Card(i64),
    ReadingBoard(i64, i64),
    Connection(i64),
    ProcessNote(i64, i64),
    Article(i64, i64),
}

pub struct Entry {
    pub target: Target,
    kind: String,
    owner: String,
    text: String,
    reason: String,
    at: i64,
}

pub fn entries(store: &Store) -> Result<Vec<Entry>> {
    let mut query = store.db.prepare(
        "WITH owners AS (
             SELECT q.id, q.version, q.parent_id, v.title, x.question_id AS cross
             FROM questions q JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             LEFT JOIN cross_questions x ON x.question_id=q.id
             WHERE NOT EXISTS(SELECT 1 FROM archived_questions a WHERE a.id=q.id)
         ), changes AS (
             SELECT 0 AS target, q.id, CASE WHEN c.version IS NOT NULL AND c.source_ids IS NOT (SELECT source_ids FROM cross_source_versions WHERE question_id=q.id AND version=v.version-1) THEN '调整关联'
                 WHEN q.cross IS NOT NULL THEN '交叉思考修改'
                 WHEN q.parent_id IS NULL AND v.title<>previous.title THEN '核心问题修改' ELSE '修订记录' END AS kind,
                 q.title AS owner,
                 CASE WHEN previous.title<>v.title THEN previous.title || char(10) || v.title
                      ELSE previous.body END AS body,
                 v.reason, v.saved_at AS at, v.version AS sequence
             FROM owners q JOIN question_versions v ON v.question_id=q.id
             JOIN question_versions previous ON previous.question_id=q.id AND previous.version=v.version-1
             LEFT JOIN cross_source_versions c ON c.question_id=v.question_id AND c.version=v.version
             UNION ALL
             SELECT 0,q.id,CASE WHEN trim(t.reason)='' THEN '追加思考' ELSE '改变判断' END,q.title,t.body,t.reason,t.created_at,t.id
             FROM owners q JOIN question_thoughts t ON t.question_id=q.id
             UNION ALL
             SELECT 0,q.id,'思考回答',q.title,r.body,'',r.created_at,t.id
             FROM owners q JOIN question_thoughts t ON t.question_id=q.id JOIN question_thought_replies r ON r.thought_id=t.id
             UNION ALL
             SELECT 1,c.id,'卡片修改','卡片 · ' || COALESCE(NULLIF(json_extract(c.data,'$.thought'),''),json_extract(c.data,'$.quote'),''),
                 COALESCE(NULLIF(json_extract(h.data,'$.thought'),''),json_extract(h.data,'$.quote'),''),h.reason,h.saved_at,h.id
             FROM cards c JOIN card_history h ON h.card_id=c.id
             WHERE c.plugin_archived_at IS NULL
             UNION ALL
             SELECT 2,b.id,'笔记板修改',books.title || ' · ' || COALESCE(NULLIF(b.title,''),'未命名笔记'),
                 h.body,'',h.saved_at,h.id
             FROM reading_boards b JOIN reading_board_history h ON h.board_id=b.id JOIN books ON books.id=b.book_id
             WHERE b.plugin_archived_at IS NULL AND books.plugin_archived_at IS NULL
             UNION ALL
             SELECT 3,c.id,'摘录联系修改',v.title,v.body,v.reason,v.saved_at,v.version
             FROM board_connections c JOIN board_connection_versions v ON v.connection_id=c.id
             WHERE v.version>1
             UNION ALL
             SELECT 4,m.id,'过程笔记修改',b.title || ' · 第 ' || (m.page+1) ||
                    CASE WHEN b.format='epub' THEN ' 节' ELSE ' 页' END,
                    p.body,p.reason,p.revised_at,p.id
             FROM process_note_versions p JOIN marks m ON m.id=p.mark_id JOIN books b ON b.id=m.book_id
             WHERE m.plugin_archived_at IS NULL AND b.plugin_archived_at IS NULL
             UNION ALL
             SELECT 5, article_id,'文稿版本',COALESCE(NULLIF(title,''),'未命名文稿'),body,'',saved_at,id
             FROM article_versions v WHERE EXISTS(SELECT 1 FROM articles a WHERE a.id=v.article_id AND a.plugin_archived_at IS NULL)
         )
         SELECT target,id,kind,substr(owner,1,100),CASE WHEN target IN (2,5) THEN body ELSE substr(body,1,1200) END,substr(reason,1,400),at,sequence
         FROM changes ORDER BY at DESC, target, id DESC, sequence DESC",
    )?;
    let rows = query.query_map([], |row| {
        let id = row.get(1)?;
        let target = match row.get::<_, i64>(0)? {
            1 => Target::Card(id),
            2 => Target::ReadingBoard(id, row.get(7)?),
            3 => Target::Connection(id),
            4 => Target::ProcessNote(id, row.get(7)?),
            5 => Target::Article(id, row.get(7)?),
            _ => Target::Question(id),
        };
        let kind: String = row.get(2)?;
        let text: String = row.get(4)?;
        Ok(Entry {
            target,
            kind,
            owner: row.get(3)?,
            text: if matches!(target, Target::ReadingBoard(..) | Target::Article(..)) {
                crate::board::searchable_text(&text)
                    .chars()
                    .take(1200)
                    .collect()
            } else {
                text
            },
            reason: row.get(5)?,
            at: row.get(6)?,
        })
    })?;
    let mut entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    if store
        .db
        .prepare(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='legacy_migration_records'",
        )?
        .exists([])?
    {
        let mut layouts = store.db.prepare(
            "SELECT q.id,v.title,COALESCE(json_extract(a.value,'$.label'),'整理问题页'),
                    COALESCE(CAST(round((julianday(json_extract(a.value,'$.at'))-2440587.5)*86400000) AS INTEGER),0)
             FROM legacy_migration_records r JOIN questions q ON q.id=CAST(r.native_id AS INTEGER)
             JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             JOIN json_each(r.original,'$.arrangements') a
             WHERE r.collection='questionPages' AND NOT EXISTS(SELECT 1 FROM archived_questions WHERE id=q.id)",
        )?;
        let rows = layouts.query_map([], |r| {
            Ok(Entry {
                target: Target::Question(r.get(0)?),
                kind: "结构整理".into(),
                owner: r.get(1)?,
                text: r.get(2)?,
                reason: String::new(),
                at: r.get(3)?,
            })
        })?;
        entries.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        entries.sort_by_key(|row| std::cmp::Reverse(row.at));
    }
    Ok(entries)
}

pub fn panel(owner: &Controller, host: &NSView, entries: &[Entry]) -> Retained<Overlay> {
    use NSAutoresizingMaskOptions as A;
    let m = owner.mtm();
    let content = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 760.0, 660.0));
    let overlay = Overlay::new(
        m,
        host,
        &content,
        Size::Inset {
            max_width: 760.0,
            max_height: 760.0,
            margin_x: 16.0,
            margin_y: 44.0,
        },
    );
    let frame = content.bounds();
    let ink = appearance::color(0x344957, 0xd1dfe4);
    let muted = appearance::color(0x718491, 0xa4b8c5);
    let rule = appearance::color(0xe7ecef, 0x3d4b50);
    let width = frame.size.width;
    let header = frame.size.height;
    let title = label(
        m,
        "修改记录",
        rect(25.0, header - 55.0, 380.0, 28.0),
        19.0,
        &ink,
    );
    title.setFont(Some(&NSFont::boldSystemFontOfSize(19.0)));
    title.setAutoresizingMask(A::ViewMinYMargin);
    content.addSubview(&title);
    let desc = label(
        m,
        &format!("{} 条记录，最近的在前面", entries.len()),
        rect(25.0, header - 79.0, 380.0, 23.0),
        13.0,
        &muted,
    );
    desc.setAutoresizingMask(A::ViewMinYMargin);
    content.addSubview(&desc);
    let close = button(
        owner,
        "",
        sel!(closeWorkspaceHistory:),
        rect(width - 53.0, header - 52.0, 33.0, 30.0),
    );
    appearance::toolbar_button(&close);
    appearance::add_icon(&close, "xmark");
    close.setAccessibilityLabel(Some(&ns("关闭修改记录")));
    close.setKeyEquivalent(&ns("\u{1b}"));
    close.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
    content.addSubview(&close);

    let scroll =
        NSScrollView::initWithFrame(m.alloc(), rect(25.0, 16.0, width - 50.0, header - 107.0));
    scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setAccessibilityLabel(Some(&ns("修改记录列表")));
    content.addSubview(&scroll);
    let clip = scroll.contentView();
    let w = clip.bounds().size.width;
    let height = entries
        .iter()
        .map(row_height)
        .sum::<f64>()
        .max(clip.bounds().size.height);
    let list = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, w, height));
    list.setAutoresizingMask(A::ViewWidthSizable);
    let mut y = height;
    let dates = NSDateFormatter::new();
    dates.setDateFormat(Some(&ns("yyyy/MM/dd HH:mm:ss")));
    if entries.is_empty() {
        let empty = label(
            m,
            "还没有修改记录",
            rect(0.0, height - 83.0, w, 25.0),
            14.0,
            &muted,
        );
        empty.setAlignment(NSTextAlignment::Center);
        list.addSubview(&empty);
    }
    for (i, entry) in entries.iter().enumerate() {
        let h = row_height(entry);
        y -= h;
        if i > 0 {
            list.addSubview(&appearance::surface(
                m,
                rect(3.0, y + h - 1.0, w - 10.0, 1.0),
                &rule,
            ));
        }
        let badge = appearance::bordered_surface(
            m,
            rect(4.0, y + h - 36.0, 99.0, 21.0),
            &appearance::color(0xedf3f6, 0x35464e),
            &NSColor::clearColor(),
            10.0,
        );
        badge.addSubview(&label(
            m,
            &entry.kind,
            rect(8.0, 2.0, 86.0, 17.0),
            11.0,
            &muted,
        ));
        list.addSubview(&badge);
        let date = NSDate::dateWithTimeIntervalSince1970(entry.at as f64 / 1000.0);
        let time = label(
            m,
            &dates.stringFromDate(&date).to_string(),
            rect(w - 199.0, y + h - 36.0, 188.0, 19.0),
            11.0,
            &muted,
        );
        time.setAlignment(NSTextAlignment::Right);
        list.addSubview(&time);
        let title = label(
            m,
            &entry.owner,
            rect(4.0, y + h - 62.0, w - 15.0, 21.0),
            14.0,
            &ink,
        );
        title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        list.addSubview(&title);
        let excerpt = label(
            m,
            &entry.text,
            rect(4.0, y + h - 108.0, w - 16.0, 42.0),
            14.0,
            &ink,
        );
        excerpt.setMaximumNumberOfLines(2);
        excerpt.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        list.addSubview(&excerpt);
        if !entry.reason.trim().is_empty() {
            let reason = appearance::surface(
                m,
                rect(4.0, y + 33.0, w - 15.0, 39.0),
                &appearance::color(0xf5f7f8, 0x303b3e),
            );
            reason.addSubview(&label(
                m,
                &format!("修改原因　{}", entry.reason),
                rect(9.0, 9.0, w - 39.0, 21.0),
                12.0,
                &muted,
            ));
            list.addSubview(&reason);
        }
        let open = label(
            m,
            "打开所属笔记 ↗",
            rect(w - 142.0, y + 7.0, 131.0, 19.0),
            12.0,
            &muted,
        );
        open.setAlignment(NSTextAlignment::Right);
        list.addSubview(&open);
        let hit = button(
            owner,
            "",
            sel!(openWorkspaceHistoryEntry:),
            rect(4.0, y + 2.0, w - 14.0, h - 4.0),
        );
        appearance::toolbar_button(&hit);
        hit.setTag(i as isize);
        hit.setAccessibilityLabel(Some(&ns(&format!(
            "打开所属笔记，{}，{}",
            entry.kind, entry.owner
        ))));
        list.addSubview(&hit);
    }
    scroll.setDocumentView(Some(&list));
    clip.scrollToPoint(NSPoint::new(
        0.0,
        (height - clip.bounds().size.height).max(0.0),
    ));
    scroll.reflectScrolledClipView(&clip);
    overlay
}

fn row_height(entry: &Entry) -> f64 {
    if entry.reason.trim().is_empty() {
        141.0
    } else {
        184.0
    }
}

fn label(
    m: MainThreadMarker,
    text: &str,
    frame: objc2_foundation::NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&ns(text), m);
    label.setFrame(frame);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    label.setTextColor(Some(color));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label
}
