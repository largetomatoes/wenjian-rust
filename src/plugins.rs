use crate::app::{ns, rect};
use crate::plugin_archive::{self as archive, KINDS};
use crate::store::{Result, Store};
use objc2::MainThreadMarker;
use objc2_app_kit::*;
use objc2_foundation::NSURL;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const STATE: &str = "rust-plugin-state.json";
const PACKAGE_BYTES: u64 = 1_048_576;
const STATE_BYTES: u64 = 16 * PACKAGE_BYTES;
pub(crate) const MANAGE_BUILTIN: isize = 0;
pub(crate) const INSTALL: isize = 2;
pub(crate) const IMPORT: isize = 3;
pub(crate) const FIRST_PACKAGE: isize = 4;

pub(crate) struct Tile {
    pub title: String,
    pub detail: String,
    pub enabled: bool,
    pub action: isize,
}

pub(crate) fn tiles(root: &Path) -> Result<Vec<Tile>> {
    let state = read_state(root)?;
    let mut tiles = vec![Tile {
        title: "万用删除".into(),
        detail: "原处删除与恢复".into(),
        enabled: state.maintenance,
        action: MANAGE_BUILTIN,
    }];
    tiles.extend(
        state
            .packages
            .into_iter()
            .enumerate()
            .map(|(index, pkg)| Tile {
                title: pkg.manifest.name,
                detail: pkg.manifest.author,
                enabled: pkg.enabled,
                action: FIRST_PACKAGE + index as isize,
            }),
    );
    Ok(tiles)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    maintenance: bool,
    packages: Vec<Package>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Legacy {
    schema: u8,
    #[serde(default)]
    universal_delete: bool,
    installed: Vec<serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
struct Package {
    format: String,
    schema: u8,
    manifest: Manifest,
    #[serde(default)]
    readme: String,
    #[serde(default)]
    enabled: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    id: String,
    name: String,
    author: String,
    description: String,
    version: String,
    license: String,
    api_version: u8,
    min_app_build: u32,
    kind: String,
    platforms: Vec<String>,
    permissions: Vec<String>,
    launch: Launch,
}

#[derive(Deserialize, Serialize)]
struct Launch {
    mode: String,
    url: String,
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let handle = File::open(path)?;
    if !handle.metadata()?.is_file() {
        return Err("请选择普通的插件文件。".into());
    }
    let mut file = handle.take(limit + 1);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("插件文件过大。".into());
    }
    Ok(bytes)
}

fn read_state(root: &Path) -> Result<State> {
    let path = root.join(STATE);
    match path.try_exists()? {
        true => Ok(serde_json::from_slice(&bounded(&path, STATE_BYTES)?)?),
        false => Ok(State::default()),
    }
}

fn save_state(root: &Path, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec(state)?;
    if bytes.len() as u64 > STATE_BYTES {
        return Err("本机插件记录已达到大小限制。".into());
    }
    let temp = root.join(format!(
        ".plugins-write-{}-{}",
        std::process::id(),
        crate::store::clock_ms()
    ));
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temp, root.join(STATE))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn clean(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn launch_url(manifest: &Manifest) -> Result<objc2::rc::Retained<NSURL>> {
    let raw = &manifest.launch.url;
    let url = NSURL::URLWithString(&ns(raw)).ok_or("插件的工具地址无效。")?;
    let scheme = url
        .scheme()
        .map(|value| value.to_string())
        .unwrap_or_default();
    let host = url
        .host()
        .map(|value| value.to_string())
        .unwrap_or_default();
    let local = ["127.0.0.1", "localhost", "::1", "[::1]"].contains(&host.as_str());
    if raw.len() > 2048
        || raw.contains('\\')
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || host.is_empty()
        || url.user().is_some()
        || url.password().is_some()
        || !(scheme == "https" || (scheme == "http" && local))
    {
        return Err("插件工具地址需要使用 HTTPS 或本机 HTTP。".into());
    }
    Ok(url)
}

fn validate(value: serde_json::Value) -> Result<Package> {
    if value.get("schema").and_then(|s| s.as_u64()) == Some(2) {
        return Err("这个接入包使用原版的可编程沙箱接口，当前 Rust 版还不能运行。".into());
    }
    if ["code", "view", "files"]
        .iter()
        .any(|key| value.get(key).is_some())
        || value.get("manifest").and_then(|m| m.get("entry")).is_some()
    {
        return Err("此类外部工具接入包只允许声明网址。".into());
    }
    let pkg: Package = serde_json::from_value(value)?;
    let m = &pkg.manifest;
    if pkg.format != "wenjian-plugin"
        || pkg.schema != 1
        || m.api_version != 1
        || m.kind != "external-tool"
        || !clean(&m.name, 80)
        || !clean(&m.author, 100)
        || !clean(&m.description, 500)
        || !clean(&m.license, 100)
        || !clean(&m.version, 60)
        || m.id.len() > 100
        || !m.id.contains(['.', '-'])
        || !m
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
        || !(332..=348).contains(&m.min_app_build)
        || !m.platforms.iter().any(|p| p == "mac")
        || pkg.readme.len() > 64_000
        || !m.permissions.iter().any(|p| p == "external.open")
        || m.permissions.iter().any(|p| {
            !matches!(
                p.as_str(),
                "external.open" | "selection.read" | "clipboard.write"
            )
        })
        || !matches!(m.launch.mode.as_str(), "open" | "copy-selection-and-open")
        || (m.launch.mode == "copy-selection-and-open"
            && !["selection.read", "clipboard.write"]
                .iter()
                .all(|needed| m.permissions.iter().any(|p| p == needed)))
    {
        return Err("插件的类型、兼容版本、平台或权限声明不符合接入要求。".into());
    }
    launch_url(m)?;
    Ok(pkg)
}

pub(crate) const CATALOG: &str =
    "https://raw.githubusercontent.com/largetomatoes/wenjian-software/main/plugins/catalog.json";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketEntry {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    min_app_build: u32,
    platforms: Vec<String>,
    sha256: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    schema: u8,
    api_version: u8,
    plugins: Vec<MarketEntry>,
}

pub(crate) enum MarketOutcome {
    Catalog(Vec<MarketEntry>),
    Preview(Vec<u8>, MarketEntry),
}

pub(crate) type MarketJob = std::sync::mpsc::Receiver<std::result::Result<MarketOutcome, String>>;

fn allowed_artifact(url: &str) -> bool {
    let Some((host, path)) = url
        .strip_prefix("https://")
        .and_then(|url| url.split_once('/'))
    else {
        return false;
    };
    matches!(
        host,
        "github.com"
            | "raw.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    ) && !path.is_empty()
        && url.len() < 4096
        && !url.contains(['\\', '#'])
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn compatible_catalog(data: &[u8]) -> Result<Vec<MarketEntry>> {
    let catalog: Catalog =
        serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))?;
    if catalog.schema != 1 || !matches!(catalog.api_version, 1 | 2) || catalog.plugins.len() > 500 {
        return Err("插件目录格式不受支持。".into());
    }
    let mut ids = std::collections::HashSet::new();
    for entry in &catalog.plugins {
        if !clean(&entry.id, 100)
            || !ids.insert(&entry.id)
            || !clean(&entry.name, 80)
            || !clean(&entry.author, 100)
            || !clean(&entry.version, 60)
            || !crate::store::is_book_id(&entry.sha256)
            || !allowed_artifact(&entry.url)
        {
            return Err("插件目录中有无效的条目。".into());
        }
    }
    Ok(catalog
        .plugins
        .into_iter()
        .filter(|entry| {
            entry.platforms.iter().any(|platform| platform == "mac")
                && (332..=348).contains(&entry.min_app_build)
        })
        .collect())
}

fn market_get(url: &str) -> Result<Vec<u8>> {
    use std::process::Command;
    let mut address = url.to_string();
    for _ in 0..5 {
        if !allowed_artifact(&address) {
            return Err("插件下载地址不属于支持的 GitHub 发布源。".into());
        }
        let result = Command::new("/usr/bin/curl")
            .args([
                "-q",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--connect-timeout",
                "5",
                "--max-time",
                "15",
                "--max-filesize",
                &PACKAGE_BYTES.to_string(),
                "--write-out",
                "\n%{http_code}\n%{redirect_url}",
                "--url",
                &address,
            ])
            .output()?;
        if !result.status.success() {
            return Err("暂时无法访问插件市场，请稍后再试。".into());
        }
        let mut chunks = result.stdout.rsplitn(3, |byte| *byte == b'\n');
        let next = chunks.next().ok_or("插件市场未返回下载位置。")?;
        let code = chunks.next().ok_or("插件市场未返回状态。")?;
        let body = chunks.next().ok_or("插件市场未返回内容。")?;
        match code {
            b"200" if body.len() as u64 <= PACKAGE_BYTES => return Ok(body.to_vec()),
            b"301" | b"302" | b"303" | b"307" | b"308" => {
                address = std::str::from_utf8(next)?.into()
            }
            _ => return Err("插件市场暂不可用。".into()),
        }
    }
    Err("插件市场下载地址重定向次数过多。".into())
}

pub(crate) fn browse_market(entry: Option<MarketEntry>) -> Result<MarketJob> {
    use sha2::{Digest, Sha256};
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wenjian-plugin-market".into())
        .spawn(move || {
            let result = match entry {
                Some(entry) => market_get(&entry.url).and_then(|bytes| {
                    if format!("{:x}", Sha256::digest(&bytes)) != entry.sha256 {
                        return Err("插件文件与市场登记的 SHA256 不一致。".into());
                    }
                    Ok(MarketOutcome::Preview(bytes, entry))
                }),
                None => market_get(CATALOG)
                    .and_then(|bytes| compatible_catalog(&bytes).map(MarketOutcome::Catalog)),
            };
            let _ = sender.send(result.map_err(|error| error.to_string()));
        })?;
    Ok(receiver)
}

pub(crate) fn install_market(
    m: MainThreadMarker,
    root: &Path,
    bytes: &[u8],
    entry: &MarketEntry,
) -> Result<bool> {
    let package = validate(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
    )?)?;
    if package.manifest.id != entry.id
        || package.manifest.version != entry.version
        || package.manifest.author != entry.author
        || package.manifest.name != entry.name
    {
        return Err("插件作者、名称或版本与市场登记不一致。".into());
    }
    install_package(m, root, read_state(root)?, package)
}

fn install_package(
    m: MainThreadMarker,
    root: &Path,
    mut state: State,
    mut package: Package,
) -> Result<bool> {
    let url = launch_url(&package.manifest)?;
    let host = url.host().map(|host| host.to_string()).unwrap_or_default();
    let permissions = package.manifest.permissions.join("、");
    let detail = format!(
        "{} · {}
{}

打开网址的主机为 {host}。权限为 {permissions}。",
        package.manifest.author, package.manifest.version, package.manifest.description
    );
    if !ask(
        m,
        &format!("安装「{}」？", package.manifest.name),
        &detail,
        "安装",
    ) {
        return Ok(false);
    }
    package.enabled = state
        .packages
        .iter()
        .find(|old| old.manifest.id == package.manifest.id)
        .is_none_or(|old| old.enabled);
    state
        .packages
        .retain(|old| old.manifest.id != package.manifest.id);
    state.packages.push(package);
    save_state(root, &state)?;
    Ok(true)
}

fn file(m: MainThreadMarker, legacy: bool) -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(m);
    panel.setCanChooseDirectories(false);
    panel.setCanChooseFiles(true);
    if legacy && let Some(home) = std::env::var_os("HOME") {
        let root = PathBuf::from(home).join("Library/Application Support/问间");
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&ns(&root.to_string_lossy()))));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()?
        .path()
        .map(|path| PathBuf::from(path.to_string()))
}

fn ask(m: MainThreadMarker, title: &str, detail: &str, yes: &str) -> bool {
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(detail));
    alert.addButtonWithTitle(&ns("取消"));
    alert.addButtonWithTitle(&ns(yes));
    alert.runModal() == NSAlertSecondButtonReturn
}

fn notice(m: MainThreadMarker, title: &str) {
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns(title));
    alert.addButtonWithTitle(&ns("好"));
    alert.runModal();
}

pub(crate) fn enabled(root: &Path) -> bool {
    read_state(root).is_ok_and(|state| state.maintenance)
}

pub(crate) fn confirm_delete(m: MainThreadMarker, title: &str, detail: &str) -> bool {
    let title = title.trim();
    let prompt = if title.is_empty() {
        "删除当前内容？".to_owned()
    } else {
        format!("删除「{}」？", title.chars().take(70).collect::<String>())
    };
    ask(
        m,
        &prompt,
        &format!("{detail}\n可在「插件 → 万用删除 → 恢复资料」找回。"),
        "删除",
    )
}

pub(crate) fn manage(
    m: MainThreadMarker,
    store: &Store,
    root: &Path,
    action: isize,
) -> Result<bool> {
    let mut state = read_state(root)?;
    match action {
        MANAGE_BUILTIN => {
            let alert = NSAlert::new(m);
            alert.setMessageText(&ns("万用删除"));
            alert.setInformativeText(&ns(if state.maintenance {
                "已启用。选中内容后可在原处删除，已删除的内容可以在这里恢复。"
            } else {
                "启用后，选中内容时会出现删除入口。"
            }));
            alert.addButtonWithTitle(&ns(if state.maintenance {
                "恢复资料"
            } else {
                "启用"
            }));
            alert.addButtonWithTitle(&ns("关闭"));
            if state.maintenance {
                alert.addButtonWithTitle(&ns("停用"));
            }
            match alert.runModal() {
                value if value == NSAlertFirstButtonReturn => {
                    if !state.maintenance {
                        state.maintenance = true;
                        save_state(root, &state)?;
                    } else {
                        return restore_archives(m, store);
                    }
                }
                value if value == NSAlertThirdButtonReturn && state.maintenance => {
                    state.maintenance = false;
                    save_state(root, &state)?;
                }
                _ => {}
            }
        }
        INSTALL => {
            let Some(path) = file(m, false) else {
                return Ok(false);
            };
            let bytes = bounded(&path, PACKAGE_BYTES)?;
            let pkg = validate(serde_json::from_slice(
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
            )?)?;
            install_package(m, root, state, pkg)?;
        }
        IMPORT => {
            let Some(path) = file(m, true) else {
                return Ok(false);
            };
            let legacy: Legacy = serde_json::from_slice(&bounded(&path, STATE_BYTES)?)?;
            if legacy.schema != 1 {
                return Err("原版插件记录的格式不兼容。".into());
            }
            let count = legacy.installed.len();
            let mut ready = Vec::new();
            for value in legacy.installed {
                if let Ok(pkg) = validate(value) {
                    ready.push(pkg);
                }
            }
            let detail = format!(
                "可导入 {} 个外部工具，{} 个接入包待兼容。仅导入插件设置。",
                ready.len(),
                count - ready.len()
            );
            if ask(m, "导入原版插件记录？", &detail, "导入") {
                state.maintenance |= legacy.universal_delete;
                for mut pkg in ready {
                    if state
                        .packages
                        .iter()
                        .any(|old| old.manifest.id == pkg.manifest.id)
                    {
                        continue;
                    }
                    pkg.enabled = false;
                    state.packages.push(pkg);
                }
                save_state(root, &state)?;
            }
        }
        slot if slot >= FIRST_PACKAGE => {
            manage_package(m, root, &mut state, usize::try_from(slot - FIRST_PACKAGE)?)?
        }
        _ => return Err("这个插件操作无法识别。".into()),
    }
    Ok(false)
}

fn manage_package(m: MainThreadMarker, root: &Path, state: &mut State, slot: usize) -> Result<()> {
    let pkg = state.packages.get_mut(slot).ok_or("未找到插件。")?;
    let effect =
        NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 0.0, 340.0, 27.0), false);
    if pkg.enabled {
        effect.addItemWithTitle(&ns("打开工具"));
    }
    effect.addItemWithTitle(&ns(if pkg.enabled {
        "停用插件"
    } else {
        "启用插件"
    }));
    effect.addItemWithTitle(&ns("卸载插件"));
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns(&pkg.manifest.name));
    alert.setInformativeText(&ns(&format!(
        "{} · {}\n{}",
        pkg.manifest.author, pkg.manifest.version, pkg.manifest.description
    )));
    alert.setAccessoryView(Some(&effect));
    alert.addButtonWithTitle(&ns("继续"));
    alert.addButtonWithTitle(&ns("关闭"));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return Ok(());
    }
    match effect.indexOfSelectedItem() + isize::from(!pkg.enabled) {
        0 => {
            if !pkg.enabled {
                return Err("请先启用这个插件。".into());
            }
            let pkg = validate(serde_json::to_value(pkg)?)?;
            let url = launch_url(&pkg.manifest)?;
            if pkg.manifest.launch.mode == "copy-selection-and-open" {
                let field = NSTextField::initWithFrame(m.alloc(), rect(0.0, 0.0, 380.0, 26.0));
                field.setPlaceholderString(Some(&ns("粘贴要交给工具的选文")));
                let confirm = NSAlert::new(m);
                confirm.setMessageText(&ns("复制选文并打开工具"));
                confirm.setInformativeText(&ns("这段文字会复制到系统剪贴板。"));
                confirm.setAccessoryView(Some(&field));
                confirm.addButtonWithTitle(&ns("复制并打开"));
                confirm.addButtonWithTitle(&ns("取消"));
                if confirm.runModal() != NSAlertFirstButtonReturn {
                    return Ok(());
                }
                let text = field.stringValue();
                if text.length() == 0 || text.length() > 64_000 {
                    return Err("请输入 1 到 64,000 字的选文。".into());
                }
                let clipboard = NSPasteboard::generalPasteboard();
                clipboard.clearContents();
                unsafe { clipboard.setString_forType(&text, NSPasteboardTypeString) };
            }
            if !NSWorkspace::sharedWorkspace().openURL(&url) {
                return Err("系统无法打开插件工具。".into());
            }
        }
        1 => {
            pkg.enabled = !pkg.enabled;
            save_state(root, state)?;
        }
        2 => {
            if ask(
                m,
                &format!("卸载「{}」？", pkg.manifest.name),
                "将移除本机的插件入口。",
                "卸载",
            ) {
                state.packages.remove(slot);
                save_state(root, state)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn restore_archives(m: MainThreadMarker, store: &Store) -> Result<bool> {
    let form = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 440.0, 78.0));
    let kind =
        NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 44.0, 440.0, 27.0), false);
    for category in KINDS {
        kind.addItemWithTitle(&ns(category.title()));
    }
    form.addSubview(&kind);
    let filter = NSTextField::initWithFrame(m.alloc(), rect(0.0, 7.0, 440.0, 26.0));
    filter.setPlaceholderString(Some(&ns("按标题、书名或原文查找")));
    form.addSubview(&filter);
    let alert = NSAlert::new(m);
    alert.setMessageText(&ns("恢复资料"));
    alert.setAccessoryView(Some(&form));
    alert.addButtonWithTitle(&ns("查找"));
    alert.addButtonWithTitle(&ns("关闭"));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return Ok(false);
    }
    let kind = *KINDS
        .get(usize::try_from(kind.indexOfSelectedItem())?)
        .ok_or("请选择资料类别。")?;
    let query = filter.stringValue().to_string();
    let mut offset = 0;
    loop {
        let rows = archive::find(store, kind, true, &query, offset)?;
        if rows.is_empty() {
            notice(m, "没有找到符合条件的资料。");
            return Ok(false);
        }
        let next = rows.len() > archive::PAGE;
        let picker =
            NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 0.0, 460.0, 28.0), false);
        for row in rows.iter().take(archive::PAGE) {
            let title = if row.parent.is_empty() {
                row.title.clone()
            } else {
                format!("{} · {}", row.parent, row.title)
            };
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            picker.addItemWithTitle(&ns(&title.chars().take(90).collect::<String>()));
        }
        let verb = "恢复";
        let page = NSAlert::new(m);
        page.setMessageText(&ns(&format!("{verb} · {}", kind.title())));
        page.setAccessoryView(Some(&picker));
        page.addButtonWithTitle(&ns(verb));
        page.addButtonWithTitle(&ns("关闭"));
        if next {
            page.addButtonWithTitle(&ns("下一页"));
        }
        match page.runModal() {
            response if response == NSAlertFirstButtonReturn => {
                let row = rows
                    .get(usize::try_from(picker.indexOfSelectedItem())?)
                    .ok_or("请选择一条资料。")?;
                if ask(
                    m,
                    &format!(
                        "{verb}「{}」？",
                        row.title.chars().take(70).collect::<String>()
                    ),
                    "恢复后会重新显示在资料库中。",
                    verb,
                ) {
                    archive::change(store, kind, &row.key, false)?;
                    return Ok(true);
                }
                return Ok(false);
            }
            response if response == NSAlertThirdButtonReturn && next => offset += archive::PAGE,
            _ => return Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_import_accepts_legacy_explicit_launch_and_rejects_executable_packages() {
        let mut package = json!({"format":"wenjian-plugin","schema":1,"manifest":{
            "id":"org.example.tool","name":"本机工具","author":"Example","description":"测试说明",
            "version":"1.0.0","license":"MIT","apiVersion":1,"minAppBuild":332,"kind":"external-tool",
            "platforms":["mac"],"permissions":["external.open"],"launch":{"mode":"open","url":"http://localhost:8080/"}
        }});
        assert!(validate(package.clone()).is_ok());
        package["manifest"]["launch"]["url"] = json!("file:///private/tmp/script.sh");
        assert!(validate(package.clone()).is_err());
        package["manifest"]["launch"]["url"] = json!("https://example.invalid/");
        package["view"] = json!({"js":"console.log('test')"});
        assert!(validate(package).is_err());
    }
    #[test]
    fn market_catalog_only_accepts_checked_github_assets() {
        let mut catalog = serde_json::json!({
            "schema": 1, "apiVersion": 2, "plugins": [{
                "id": "test.tool", "name": "工具", "author": "测试作者", "version": "1.0.0",
                "minAppBuild": 348, "platforms": ["mac"],
                "sha256": "a".repeat(64),
                "url": "https://github.com/example/example/releases/download/v1/tool.json"
            }]
        });
        let read =
            |value: &serde_json::Value| compatible_catalog(&serde_json::to_vec(value).unwrap());
        assert_eq!(read(&catalog).unwrap().len(), 1);
        catalog["plugins"][0]["platforms"] = serde_json::json!(["windows"]);
        assert!(read(&catalog).unwrap().is_empty());
        catalog["plugins"][0]["url"] = "https://github.com.example.invalid/tool.json".into();
        assert!(read(&catalog).is_err());
    }
}
