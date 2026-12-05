use crate::app::{Controller, button, ns, rect};
use crate::{
    appearance,
    native_sync::Operation,
    workspace_overlay::{Overlay, Size},
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::Sel, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect};

pub fn settings(owner: &Controller, host: &NSView) -> Retained<Overlay> {
    use NSAutoresizingMaskOptions as A;
    let m = owner.mtm();
    let content = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 600.0, 678.0));
    let fill = appearance::color(0xf7f8f3, 0x262d28);
    let paper = appearance::color(0xfffefa, 0x2a322b);
    let line = appearance::color(0xdce3d6, 0x3d493c);
    let ink = appearance::color(0x40594c, 0xcbdcd2);
    let muted = appearance::color(0x718268, 0xb0bda7);
    let heading = appearance::surface(m, rect(0.0, 564.0, 600.0, 114.0), &fill);
    heading.setIdentifier(Some(&ns("workspace-settings-heading")));
    heading.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
    content.addSubview(&heading);
    let bar = appearance::surface(m, rect(0.0, 0.0, 600.0, 1.0), &line);
    bar.setAutoresizingMask(A::ViewWidthSizable);
    heading.addSubview(&bar);
    heading.addSubview(&label(
        m,
        "问 间",
        rect(32.0, 62.0, 105.0, 22.0),
        12.0,
        &muted,
    ));
    let title = label(m, "设置", rect(32.0, 24.0, 154.0, 32.0), 24.0, &ink);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(24.0)));
    heading.addSubview(&title);
    let close = button(
        owner,
        "",
        sel!(closeWorkspaceSettings:),
        rect(548.0, 68.0, 34.0, 32.0),
    );
    appearance::toolbar_button(&close);
    appearance::add_icon(&close, "xmark");
    close.setAccessibilityLabel(Some(&ns("关闭设置")));
    close.setKeyEquivalent(&ns("\u{1b}"));
    close.setAutoresizingMask(A::ViewMinXMargin);
    heading.addSubview(&close);
    let scroll = NSScrollView::initWithFrame(m.alloc(), rect(0.0, 0.0, 600.0, 564.0));
    scroll.setDrawsBackground(true);
    scroll.setBackgroundColor(&fill);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(false);
    scroll.setAutoresizingMask(A::ViewHeightSizable | A::ViewWidthSizable);
    content.addSubview(&scroll);
    let groups = [
        (
            "资料与连接",
            &[
                (
                    "同步与连接",
                    "查看本机保存与同步状态",
                    "cloud",
                    sel!(openWorkspacePreference:),
                    Preference::Sync,
                ),
                (
                    "自动同步",
                    "本机自动保存照常进行。当前试用版使用本机资料。",
                    "clock",
                    sel!(openWorkspacePreference:),
                    Preference::Sync,
                ),
                (
                    "完整本地备份",
                    "备份笔记、书籍原件与草稿",
                    "externaldrive",
                    sel!(openWorkspacePreference:),
                    Preference::Backups,
                ),
            ][..],
        ),
        (
            "使用与帮助",
            &[
                (
                    "共同过程笔记",
                    "分别选择两本书中的原文",
                    "keyboard",
                    sel!(openWorkspacePreference:),
                    Preference::Comparison,
                ),
                (
                    "插件",
                    "本机插件和资料归档管理",
                    "puzzlepiece.extension",
                    sel!(openWorkspacePreference:),
                    Preference::Plugins,
                ),
                (
                    "本次更新与功能演示",
                    "查看此版本的阅读、笔记与整理入口",
                    "book.closed",
                    sel!(openWorkspacePreference:),
                    Preference::Highlights,
                ),
                (
                    "使用说明",
                    "记录、阅读、重组与归档恢复",
                    "book",
                    sel!(showNativeGuide:),
                    Preference::Sync,
                ),
                (
                    "给使用者的信",
                    "西林（sirens） · 2026年10月16日",
                    "envelope",
                    sel!(openAuthorLetter:),
                    Preference::Sync,
                ),
                (
                    "版本与更新",
                    "查看当前版本与更新方式",
                    "arrow.triangle.2.circlepath",
                    sel!(openWorkspacePreference:),
                    Preference::Updates,
                ),
            ][..],
        ),
    ];
    let group_height = 92.0
        + groups
            .iter()
            .map(|(_, rows)| 55.0 + 78.0 * rows.len() as f64)
            .sum::<f64>();
    let doc = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 590.0, group_height));
    doc.setAutoresizingMask(A::ViewWidthSizable);
    let mut top = group_height - 24.0;
    for (group, rows) in groups {
        doc.addSubview(&label(
            m,
            group,
            rect(32.0, top - 24.0, 516.0, 22.0),
            13.0,
            &muted,
        ));
        top -= 28.0;
        let group_h = rows.len() as f64 * 78.0;
        let panel = appearance::bordered_surface(
            m,
            rect(27.0, top - group_h, 532.0, group_h),
            &paper,
            &line,
            11.0,
        );
        panel.setAutoresizingMask(A::ViewWidthSizable);
        doc.addSubview(&panel);
        for (index, &(title, detail, symbol, action, tag)) in rows.iter().enumerate() {
            let y = group_h - (index + 1) as f64 * 78.0;
            if index != 0 {
                panel.addSubview(&appearance::surface(
                    m,
                    rect(0.0, y + 77.0, 532.0, 1.0),
                    &line,
                ));
            }
            setting_row(owner, &panel, y, title, detail, symbol, action).setTag(tag as isize);
        }
        top -= group_h + 27.0;
    }
    let advanced =
        appearance::bordered_surface(m, rect(27.0, top - 48.0, 532.0, 48.0), &paper, &line, 10.0);
    let maintenance = button(
        owner,
        "资料维护",
        sel!(openWorkspacePreference:),
        rect(13.0, 5.0, 502.0, 38.0),
    );
    appearance::toolbar_button(&maintenance);
    appearance::add_icon(&maintenance, "chevron.right");
    maintenance.setAlignment(NSTextAlignment::Left);
    maintenance.setTag(Preference::Maintenance as isize);
    let hint = label(
        m,
        "归档与恢复",
        rect(368.0, 14.0, 144.0, 19.0),
        12.0,
        &muted,
    );
    hint.setAlignment(NSTextAlignment::Right);
    advanced.addSubview(&hint);
    advanced.addSubview(&maintenance);
    doc.addSubview(&advanced);
    scroll.setDocumentView(Some(&doc));
    let sheet = Overlay::new(
        m,
        host,
        &content,
        Size::Inset {
            max_width: 600.0,
            max_height: 850.0,
            margin_x: 26.0,
            margin_y: 32.0,
        },
    );
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(
        0.0,
        (group_height - clip.bounds().size.height).max(0.0),
    ));
    scroll.reflectScrolledClipView(&clip);
    sheet
}

fn setting_row(
    owner: &Controller,
    panel: &NSView,
    y: f64,
    title: &str,
    detail: &str,
    symbol: &str,
    action: Sel,
) -> Retained<NSButton> {
    let m = owner.mtm();
    let ink = appearance::color(0x40594c, 0xcbdcd2);
    let muted = appearance::color(0x718268, 0xb0bda7);
    let icon_bg = appearance::color(0xeef2e6, 0x374337);
    let square =
        appearance::bordered_surface(m, rect(18.0, y + 21.0, 36.0, 36.0), &icon_bg, &icon_bg, 8.0);
    panel.addSubview(&square);
    if let Some(image) =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), None)
    {
        let icon = NSImageView::imageViewWithImage(&image, m);
        icon.setFrame(rect(7.0, 7.0, 22.0, 22.0));
        icon.setContentTintColor(Some(&muted));
        square.addSubview(&icon);
    }
    let heading = label(m, title, rect(68.0, y + 43.0, 415.0, 20.0), 14.0, &ink);
    heading.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
    panel.addSubview(&heading);
    panel.addSubview(&label(
        m,
        detail,
        rect(68.0, y + 19.0, 415.0, 20.0),
        12.0,
        &muted,
    ));
    panel.addSubview(&label(
        m,
        "›",
        rect(500.0, y + 25.0, 18.0, 25.0),
        20.0,
        &muted,
    ));
    let row = button(owner, "", action, rect(0.0, y, 532.0, 77.0));
    appearance::toolbar_button(&row);
    row.setAccessibilityLabel(Some(&ns(title)));
    panel.addSubview(&row);
    row
}

pub fn zotero(owner: &Controller, host: &NSView) -> Retained<Overlay> {
    let m = owner.mtm();
    let content = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 512.0, 172.0));
    let sheet = Overlay::new(
        m,
        host,
        &content,
        Size::Inset {
            max_width: 512.0,
            max_height: 172.0,
            margin_x: 22.0,
            margin_y: 28.0,
        },
    );
    let ink = appearance::color(0x283347, 0xcbdcd2);
    let title = label(
        m,
        "连接本机 Zotero",
        rect(24.0, 122.0, 419.0, 30.0),
        19.0,
        &ink,
    );
    title.setFont(Some(&NSFont::boldSystemFontOfSize(19.0)));
    content.addSubview(&title);
    let link = NSTextField::wrappingLabelWithString(
        &ns(
            "读取本机 Zotero 的文献、分类、摘录和批注，并将可用原文复制到问间。\n本机 Zotero 打开时自动更新，不会修改 Zotero 中的内容。",
        ),
        m,
    );
    link.setFrame(rect(24.0, 65.0, 463.0, 50.0));
    link.setFont(Some(&NSFont::systemFontOfSize(14.0)));
    link.setTextColor(Some(&appearance::color(0x687777, 0xb0bdb9)));
    content.addSubview(&link);
    let close = button(
        owner,
        "",
        sel!(closeZoteroConsent:),
        rect(460.0, 122.0, 33.0, 31.0),
    );
    appearance::toolbar_button(&close);
    appearance::add_icon(&close, "xmark");
    close.setAccessibilityLabel(Some(&ns("关闭 Zotero 连接")));
    close.setKeyEquivalent(&ns("\u{1b}"));
    content.addSubview(&close);
    let blue = appearance::color(0x506c80, 0x42677b);
    let connect = appearance::bordered_surface(m, rect(24.0, 24.0, 462.0, 36.0), &blue, &blue, 8.0);
    let action = button(
        owner,
        "连接 Zotero",
        sel!(confirmZoteroConnection:),
        rect(2.0, 2.0, 458.0, 31.0),
    );
    appearance::toolbar_button(&action);
    action.setContentTintColor(Some(&NSColor::whiteColor()));
    connect.addSubview(&action);
    content.addSubview(&connect);
    sheet
}

fn label(
    m: MainThreadMarker,
    value: &str,
    frame: NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&ns(value), m);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    field.setTextColor(Some(color));
    field
}

#[derive(Clone, Copy)]
pub enum Preference {
    Sync,
    Backups,
    Comparison,
    Plugins,
    Highlights,
    Updates,
    Maintenance,
    Oss,
}

impl Preference {
    pub fn from_tag(tag: isize) -> Self {
        match tag {
            1 => Self::Backups,
            2 => Self::Comparison,
            3 => Self::Plugins,
            4 => Self::Highlights,
            5 => Self::Updates,
            6 => Self::Maintenance,
            7 => Self::Oss,
            _ => Self::Sync,
        }
    }
}

pub fn sync_menu(owner: &Controller, status: &str) -> Retained<NSView> {
    let m = owner.mtm();
    let content = appearance::surface(
        m,
        rect(0.0, 0.0, 300.0, 352.0),
        &appearance::color(0xfffefa, 0x262d28),
    );
    content.setAccessibilityLabel(Some(&ns("同步")));
    let ink = appearance::color(0x40594c, 0xcbdcd2);
    let muted = appearance::color(0x718268, 0xb0bda7);
    let heading = label(m, "坚果云同步", rect(17.0, 320.0, 160.0, 22.0), 15.0, &ink);
    heading.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
    content.addSubview(&heading);
    content.addSubview(&label(
        m,
        status,
        rect(17.0, 300.0, 266.0, 18.0),
        12.0,
        &muted,
    ));
    for (index, (operation, icon)) in [
        (Operation::Check, "arrow.triangle.2.circlepath"),
        (Operation::Upload, "arrow.up.to.line"),
        (Operation::Download, "arrow.down.to.line"),
    ]
    .into_iter()
    .enumerate()
    {
        let cloud = button(
            owner,
            operation.title(),
            sel!(openNativeDataSync:),
            rect(14.0, 263.0 - index as f64 * 34.0, 270.0, 31.0),
        );
        appearance::toolbar_button(&cloud);
        appearance::add_icon(&cloud, icon);
        cloud.setAlignment(NSTextAlignment::Left);
        cloud.setTag(operation as isize);
        content.addSubview(&cloud);
    }
    for (index, (title, detail, icon, tag)) in [
        ("同步与连接", "查看资料保存状态", "cloud", Preference::Sync),
        (
            "云端备份",
            "查看备份与恢复选项",
            "externaldrive",
            Preference::Backups,
        ),
        (
            "OSS 备份设置",
            "查看此版本的连接状态",
            "slider.horizontal.3",
            Preference::Oss,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 128.0 - index as f64 * 57.0;
        content.addSubview(&label(
            m,
            detail,
            rect(38.0, y + 5.0, 218.0, 17.0),
            11.0,
            &muted,
        ));
        let row = button(
            owner,
            title,
            sel!(openWorkspacePreference:),
            rect(14.0, y + 17.0, 257.0, 33.0),
        );
        appearance::toolbar_button(&row);
        appearance::add_icon(&row, icon);
        row.setAlignment(NSTextAlignment::Left);
        row.setTag(tag as isize);
        content.addSubview(&row);
    }
    content.into_super()
}

pub fn preference(
    owner: &Controller,
    host: &NSView,
    store: &crate::store::Store,
    preference: Preference,
) -> crate::store::Result<Retained<Overlay>> {
    let m = owner.mtm();
    let (name, detail, actions): (&str, &str, &[(&str, Sel, isize)]) = match preference {
        Preference::Sync => (
            "同步与连接",
            "坚果云可上传当前 Rust 资料库，也可以下载到新的本机文件夹。试用版使用独立云端目录。",
            &[
                (
                    Operation::Check.title(),
                    sel!(openNativeDataSync:),
                    Operation::Check as isize,
                ),
                (
                    Operation::Upload.title(),
                    sel!(openNativeDataSync:),
                    Operation::Upload as isize,
                ),
                (
                    Operation::Download.title(),
                    sel!(openNativeDataSync:),
                    Operation::Download as isize,
                ),
                (
                    Operation::Connect.title(),
                    sel!(openNativeDataSync:),
                    Operation::Connect as isize,
                ),
                (
                    Operation::Forget.title(),
                    sel!(openNativeDataSync:),
                    Operation::Forget as isize,
                ),
                ("打开本地资料库…", sel!(openLocalLibrary:), 0),
                ("导出完整本地备份…", sel!(exportBackup:), 0),
            ],
        ),
        Preference::Backups => (
            "完整本地备份",
            "试用版可将笔记、书籍原件和草稿完整备份到本机。恢复时写入一个新的资料目录。",
            &[
                ("导出完整本地备份…", sel!(exportBackup:), 0),
                ("从本地备份恢复…", sel!(restoreDatabase:), 0),
            ],
        ),
        Preference::Comparison => (
            "共同过程笔记",
            "在对照阅读里分别选择原文，再从阅读工具菜单点击「加入共同选文」。选好后点击「写共同过程笔记」，两本书都可打开同一条笔记。",
            &[],
        ),
        Preference::Plugins => {
            return Ok(crate::plugin_hub::show(
                owner,
                host,
                &crate::plugins::tiles(store.root())?,
            ));
        }
        Preference::Highlights => (
            "本次更新与功能演示",
            "从书库进入读书或 Zotero。阅读时打开笔记板，可以拖入选中的原文。修改记录里可点回所属笔记。",
            &[("打开使用说明", sel!(showNativeGuide:), 0)],
        ),
        Preference::Updates => (
            "版本与更新",
            "问间 · 原生 Rust 试用。试用版通过独立安装包交付。",
            &[],
        ),
        Preference::Maintenance => (
            "资料维护",
            "粗糙或暂时不用的想法，也可能是有价值的思考过程。归档后还可以找回原文与联系。",
            &[("已归档的问题", sel!(recoverArchivedQuestions:), 0)],
        ),
        Preference::Oss => (
            "OSS 备份设置",
            "OSS 连接暂未接入 Rust 试用版。",
            &[("导出完整本地备份…", sel!(exportBackup:), 0)],
        ),
    };
    let h = 169.0 + actions.len() as f64 * 39.0;
    let content = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 530.0, h));
    let sheet = Overlay::new(
        m,
        host,
        &content,
        Size::Inset {
            max_width: 530.0,
            max_height: h,
            margin_x: 24.0,
            margin_y: 24.0,
        },
    );
    let ink = appearance::color(0x40594c, 0xcbdcd2);
    let muted = appearance::color(0x718268, 0xb0bda7);
    let title = label(m, name, rect(24.0, h - 61.0, 429.0, 29.0), 21.0, &ink);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(21.0)));
    content.addSubview(&title);
    let body = label(m, detail, rect(24.0, h - 128.0, 464.0, 50.0), 14.0, &muted);
    body.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    body.setMaximumNumberOfLines(3);
    content.addSubview(&body);
    let close = button(
        owner,
        "",
        sel!(closeWorkspacePreference:),
        rect(481.0, h - 47.0, 32.0, 28.0),
    );
    appearance::toolbar_button(&close);
    appearance::add_icon(&close, "xmark");
    close.setAccessibilityLabel(Some(&ns("关闭设置详情")));
    content.addSubview(&close);
    for (index, &(title, action, tag)) in actions.iter().enumerate() {
        let row = button(
            owner,
            title,
            action,
            rect(22.0, h - 161.0 - index as f64 * 39.0, 465.0, 32.0),
        );
        row.setTag(tag);
        row.setAlignment(NSTextAlignment::Left);
        content.addSubview(&row);
    }
    Ok(sheet)
}
