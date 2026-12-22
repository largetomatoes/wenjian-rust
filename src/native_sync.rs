#[cfg(windows)]
#[path = "native_sync/credentials_windows.rs"]
mod credentials;
#[cfg(target_os = "android")]
#[path = "native_sync/credentials_android.rs"]
mod credentials;
#[cfg(any(target_os="macos",target_os="ios"))]
#[path = "native_sync/credentials.rs"]
pub(crate) mod credentials;
#[path = "native_sync/dav.rs"]
mod dav;
#[cfg(test)]
#[path = "native_sync/tests.rs"]
mod tests;

use crate::backup;
use crate::store::{DATABASE, Result, digest_file, is_book_id};
use dav::Dav;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

const MANIFEST_LIMIT: u64 = 8 * 1024 * 1024;

pub struct Request {
    connection: credentials::Credentials,
    remember: bool,
    pub action: Action,
}

pub enum Action {
    Check,
    Push,
    Pull(PathBuf),
    Review,
    PullVersion(PathBuf, String),
}

#[derive(Clone, Copy)]
#[repr(isize)]
pub(crate) enum Operation {
    Check,
    Upload,
    Download,
    Connect,
    Forget,
    #[cfg(target_os = "macos")]
    Review,
}

impl Operation {
    pub fn from_tag(tag: isize) -> Option<Self> {
        [
            Self::Check,
            Self::Upload,
            Self::Download,
            Self::Connect,
            Self::Forget,
            #[cfg(target_os = "macos")]
            Self::Review,
        ]
        .into_iter()
        .find(|operation| *operation as isize == tag)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Check => "检查连接",
            Self::Upload => "上传本机资料",
            Self::Download => "下载资料副本",
            Self::Connect => "更换坚果云连接…",
            Self::Forget => "清除已保存的连接…",
            #[cfg(target_os = "macos")]
            Self::Review => "查看云端版本…",
        }
    }
}

pub struct Report {
    pub uploaded: bool,
    pub message: String,
    pub downloaded: Option<PathBuf>,
    pub versions: Option<Vec<CloudVersion>>,
}

pub struct CloudVersion {
    pub id: String,
    pub books: usize,
    pub matches_local_base: bool,
}

impl Report {
    fn new(message: String, downloaded: Option<PathBuf>) -> Self {
        Self {
            uploaded: false,
            message,
            downloaded,
            versions: None,
        }
    }
}

pub type Job = Receiver<std::result::Result<Report, String>>;

#[cfg(target_os = "macos")]
pub fn prompt(m: objc2::MainThreadMarker, operation: Operation) -> Result<Option<Request>> {
    use crate::app::{ns, rect};
    use objc2_app_kit::*;
    let alert = NSAlert::new(m);
    if matches!(operation, Operation::Forget) {
        alert.setMessageText(&ns("清除已保存的坚果云连接？"));
        alert.setInformativeText(&ns("清除后，下次同步时需重新输入应用密码。"));
        alert.addButtonWithTitle(&ns("取消"));
        alert.addButtonWithTitle(&ns("清除连接"));
        if alert.runModal() == NSAlertSecondButtonReturn {
            credentials::forget()?;
        }
        return Ok(None);
    }
    let connection = if matches!(operation, Operation::Connect) {
        None
    } else {
        credentials::load()?
    };
    let remember = connection.is_none();
    let title = if matches!(operation, Operation::Connect) {
        "验证并保存连接"
    } else {
        operation.title()
    };
    alert.setMessageText(&ns(title));
    let detail = match operation {
        Operation::Check | Operation::Connect => "检查连接只读取账号和云端目录状态。",
        Operation::Upload => "将当前试用资料库的笔记、批注、草稿和书籍上传到独立的坚果云目录。",
        Operation::Download => "将云端资料下载到新的本机文件夹，供你单独打开。",
        Operation::Review => "查看当前可用的云端分支，可以选择一份下载到新文件夹。",
        Operation::Forget => unreachable!(),
    };
    let credentials_hint = connection.as_ref().map_or_else(
        || "请填写坚果云账号邮箱和第三方应用密码。验证通过后，连接会保存到 macOS 钥匙串。".into(),
        |saved| format!("使用已保存的坚果云账号 {}。", saved.account),
    );
    alert.setInformativeText(&ns(&format!("{detail}\n\n{credentials_hint}")));
    alert.addButtonWithTitle(&ns(title));
    alert
        .addButtonWithTitle(&ns("取消"))
        .setKeyEquivalent(&ns("\u{1b}"));
    let fields = connection.is_none().then(|| {
        let form = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 350.0, 98.0));
        let account = NSTextField::initWithFrame(m.alloc(), rect(0.0, 51.0, 350.0, 28.0));
        account.setAccessibilityLabel(Some(&ns("坚果云邮箱")));
        account.setPlaceholderString(Some(&ns("坚果云邮箱")));
        form.addSubview(&account);
        let password = NSSecureTextField::initWithFrame(m.alloc(), rect(0.0, 13.0, 350.0, 28.0));
        password.setAccessibilityLabel(Some(&ns("第三方应用密码")));
        password.setPlaceholderString(Some(&ns("第三方应用密码")));
        form.addSubview(&password);
        alert.setAccessoryView(Some(&form));
        alert.window().setInitialFirstResponder(Some(&account));
        (account, password)
    });
    if alert.runModal() != NSAlertFirstButtonReturn {
        return Ok(None);
    }
    let connection = match (connection, fields) {
        (Some(connection), _) => connection,
        (_, Some((account, password))) => {
            let secret = password.stringValue().to_string();
            password.setStringValue(&ns(""));
            credentials::Credentials {
                account: account.stringValue().to_string().trim().into(),
                password: secret.trim().into(),
            }
        }
        _ => return Ok(None),
    };
    let action = match operation {
        Operation::Check | Operation::Connect => Action::Check,
        Operation::Upload => Action::Push,
        Operation::Download => {
            let panel = NSSavePanel::savePanel(m);
            panel.setNameFieldStringValue(&ns("问间云端资料副本"));
            panel.setMessage(Some(&ns("选择云端副本的保存位置与新文件夹名称。")));
            if panel.runModal() != NSModalResponseOK {
                return Ok(None);
            }
            let Some(path) = panel.URL().and_then(|url| url.path()) else {
                return Ok(None);
            };
            Action::Pull(PathBuf::from(path.to_string()))
        }
        Operation::Review => Action::Review,
        Operation::Forget => unreachable!(),
    };
    Ok(Some(Request {
        connection,
        remember,
        action,
    }))
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Object {
    hash: String,
    bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Book {
    file: Object,
    format: String,
}

impl Book {
    fn path(&self, library: &Path) -> PathBuf {
        library.join(format!("{}.{}", self.file.hash, self.format))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    database: Object,
    books: Vec<Book>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    parent: Option<String>,
    snapshot: Snapshot,
}

#[derive(Debug, Eq, PartialEq, Clone, Ord, PartialOrd)]
struct Revision {
    id: String,
    parent: Option<String>,
}

impl Revision {
    fn key(&self) -> String {
        format!(
            "revisions/{}.{}.json",
            self.id,
            self.parent.as_deref().unwrap_or("root")
        )
    }

    fn from_name(name: &str) -> Result<Self> {
        let (id, parent) = name
            .strip_suffix(".json")
            .and_then(|name| name.split_once('.'))
            .ok_or("云端的版本文件名称无效。")?;
        if !is_book_id(id) || (parent != "root" && !is_book_id(parent)) || parent == id {
            return Err("云端的版本编号无效。".into());
        }
        Ok(Self {
            id: id.into(),
            parent: (parent != "root").then(|| parent.into()),
        })
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path =
            std::env::temp_dir().join(format!("wenjian-sync-{}-{stamp}", std::process::id()));
        crate::portable_fs::private_dir(&path, false)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn start(root: PathBuf, request: Request) -> Result<Job> {
    let client = Dav::new(
        request.connection.account.clone(),
        request.connection.password.clone(),
    )?;
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wenjian-nutstore".into())
        .spawn(move || {
            let result = run(
                &client,
                &root,
                request.action,
                request.remember.then_some(&request.connection),
            )
            .map_err(|error| error.to_string());
            let _ = sender.send(result);
        })?;
    Ok(receiver)
}

#[cfg(target_os = "macos")]
pub fn start_saved(root: PathBuf, action: Action) -> Result<Job> {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wenjian-nutstore-saved".into())
        .spawn(move || {
            let task = || -> Result<Report> {
                let connection = credentials::load()?.ok_or("请先连接坚果云账号。")?;
                let client = Dav::new(connection.account, connection.password)?;
                if matches!(action, Action::Push) {
                    let temp = Scratch::create()?;
                    return push(&client, &root, &temp.0, &temp.0.join("response"), true);
                }
                run(&client, &root, action, None)
            };
            let _ = sender.send(task().map_err(|error| error.to_string()));
        })?;
    Ok(receiver)
}

#[cfg(any(not(target_os="macos"),test))]
pub fn connect_saved(root: PathBuf, action: Action) -> Result<Job> {
    let connection = credentials::load()?.ok_or("请先连接坚果云账号。")?;
    start(
        root,
        Request {
            connection,
            remember: false,
            action,
        },
    )
}

#[cfg(any(not(target_os="macos"),test))]
pub fn connect_new(root: PathBuf, account: String, password: String) -> Result<Job> {
    let connection = credentials::Credentials { account, password };
    start(
        root,
        Request {
            connection,
            remember: true,
            action: Action::Check,
        },
    )
}

#[cfg(any(not(target_os="macos"),test))]
pub fn forget_saved() -> Result<()> {
    credentials::forget()
}

fn run(
    client: &Dav,
    root: &Path,
    action: Action,
    pending_connection: Option<&credentials::Credentials>,
) -> Result<Report> {
    // Mobile processes cannot assume a writable /tmp (notably Android).
    #[cfg(any(target_os="ios",target_os="android"))]
    let temp = {
        let path=root.join(format!(".sync-{}",uuid::Uuid::new_v4().simple()));
        crate::portable_fs::private_dir(&path,false)?;
        Scratch(path)
    };
    #[cfg(not(any(target_os="ios",target_os="android")))]
    let temp = Scratch::create()?;
    let response = temp.0.join("response");
    if matches!(action, Action::Check) || pending_connection.is_some() {
        client.verify_account(&response)?;
    }

    let mut report = match action {
        Action::Check => {
            let message=(||->Result<String>{
                let versions=heads(client.list_revisions(&response)?)?;
                Ok(match versions.as_slice(){
                    []=>"连接成功。云端尚未有问间 Rust 资料。".to_owned(),
                    [one]=>format!("连接成功。云端快照包含资料库及 {} 本书。",load(client,one,&response)?.snapshot.books.len()),
                    many=>format!("连接成功。发现 {} 个并行版本，请从「查看云端版本」中选择并下载独立副本。",many.len()),
                })
            })().map_err(|error|format!("坚果云账号已通过验证，问间云端目录检查失败。\n{error}"))?;
            Report::new(message, None)
        }
        Action::Push => push(client, root, &temp.0, &response, false)?,
        Action::Pull(destination) => {
            let revision = head(client, &response)?.ok_or("云端尚未有问间 Rust 资料可下载。")?;
            pull(client, root, &temp.0, &response, &revision, destination)?
        }
        Action::Review => {
            let heads = heads(client.list_revisions(&response)?)?;
            if heads.len() > 16 {
                return Err("云端分支过多，已暂停同步。".into());
            }
            let base = last_synced(root, &client.account)?;
            let versions = heads
                .into_iter()
                .map(|revision| {
                    let manifest = load(client, &revision, &response)?;
                    Ok(CloudVersion {
                        matches_local_base: base.as_ref() == Some(&revision.id),
                        id: revision.id,
                        books: manifest.snapshot.books.len(),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let mut report = Report::new("云端版本".into(), None);
            report.versions = Some(versions);
            report
        }
        Action::PullVersion(destination, id) => {
            let revision = heads(client.list_revisions(&response)?)?
                .into_iter()
                .find(|revision| revision.id == id)
                .ok_or("所选云端版本发生变化，请重新打开云端版本列表。")?;
            pull(client, root, &temp.0, &response, &revision, destination)?
        }
    };
    if let Some(error) = pending_connection.and_then(|connection| credentials::save(connection).err()) {
        report
            .message
            .push_str(&format!("\n{error} 此次连接未能保存。"));
    }
    Ok(report)
}

fn pull(
    client: &Dav,
    root: &Path,
    temp: &Path,
    response: &Path,
    revision: &Revision,
    destination: PathBuf,
) -> Result<Report> {
    let manifest = load(client, revision, response)?;
    let current_root = root.canonicalize()?;
    let parent = destination
        .parent()
        .ok_or("请选择新资料库的保存位置。")?
        .canonicalize()?;
    if parent.starts_with(&current_root) || destination.symlink_metadata().is_ok() {
        return Err("请选择当前资料库之外的一个新文件夹。".into());
    }
    let archive = temp.join("archive");
    let library = archive.join("library");
    fs::create_dir_all(&library)?;
    download_object(client, &manifest.snapshot.database, &archive.join(DATABASE))?;
    let db_books = backup::db_book_files(&archive.join(DATABASE))?;
    let declared_books = manifest
        .snapshot
        .books
        .iter()
        .map(|book| (book.file.hash.as_str(), book.format.as_str()))
        .collect::<BTreeSet<_>>();
    let expected_books = db_books
        .iter()
        .map(|(hash, format)| (hash.as_str(), format.extension()))
        .collect::<BTreeSet<_>>();
    if declared_books != expected_books {
        return Err("云端书籍清单与资料库内容不一致。".into());
    }
    for book in &manifest.snapshot.books {
        download_object(client, &book.file, &book.path(&library))?;
    }
    fs::write(
        archive.join(backup::CHECKSUM),
        format!("{}\n", manifest.snapshot.database.hash),
    )?;
    let count = backup::restore_new(&archive, &destination)?;
    let receipt = remember(&destination, &client.account, &revision.id);
    let message = if receipt.is_ok() {
        format!("已下载资料库和 {count} 本书。")
    } else {
        format!("已下载资料库和 {count} 本书。此目录的同步位置记录未能保存。")
    };
    Ok(Report::new(message, Some(destination)))
}

fn heads(names: Vec<String>) -> Result<Vec<Revision>> {
    let mut revisions = BTreeMap::new();
    for name in names {
        let revision = Revision::from_name(&name)?;
        if let Some(previous) = revisions.insert(revision.id.clone(), revision.clone())
            && previous != revision
        {
            return Err("云端存在互相矛盾的版本记录。".into());
        }
    }
    let mut parents = BTreeSet::new();
    for revision in revisions.values() {
        if let Some(parent) = &revision.parent {
            if !revisions.contains_key(parent) {
                return Err("云端的版本目录不完整，请稍后重试。".into());
            }
            parents.insert(parent.as_str());
        }
    }
    let heads = revisions
        .values()
        .filter(|revision| !parents.contains(revision.id.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if !revisions.is_empty() && heads.is_empty() {
        return Err("云端的版本历史存在循环。".into());
    }
    // A disconnected cycle is also invalid, even when another chain has a head.
    let mut connected = BTreeSet::new();
    for head in &heads {
        let mut cursor = Some(head);
        while let Some(revision) = cursor {
            if !connected.insert(revision.id.as_str()) {
                break;
            }
            cursor = revision.parent.as_ref().and_then(|id| revisions.get(id));
        }
    }
    if connected.len() != revisions.len() {
        return Err("云端的版本历史不完整。".into());
    }
    Ok(heads)
}

fn head(client: &Dav, response: &Path) -> Result<Option<Revision>> {
    let heads = heads(client.list_revisions(response)?)?;
    if heads.len() > 1 {
        return Err(
            "发现多个并行的云端版本，各版本均已保留。可以从「查看云端版本」下载副本。".into(),
        );
    }
    Ok(heads.into_iter().next())
}

fn load(client: &Dav, revision: &Revision, response: &Path) -> Result<Manifest> {
    client.download(&revision.key(), response, MANIFEST_LIMIT)?;
    if response.metadata()?.len() > MANIFEST_LIMIT || digest_file(response)? != revision.id {
        return Err("云端版本清单校验失败。".into());
    }
    let manifest: Manifest = serde_json::from_reader(fs::File::open(response)?)?;
    if manifest.version != 1
        || manifest.parent != revision.parent
        || !valid_object(&manifest.snapshot.database)
        || manifest.snapshot.books.iter().any(|book| {
            !valid_object(&book.file) || !matches!(book.format.as_str(), "pdf" | "epub")
        })
    {
        return Err("云端版本清单格式无效或版本不兼容。".into());
    }
    let mut ids = BTreeSet::new();
    if manifest
        .snapshot
        .books
        .iter()
        .any(|book| !ids.insert(&book.file.hash))
    {
        return Err("云端清单包含重复的书籍。".into());
    }
    Ok(manifest)
}

fn valid_object(object: &Object) -> bool {
    object.bytes > 0 && is_book_id(&object.hash)
}

fn download_object(client: &Dav, object: &Object, target: &Path) -> Result<()> {
    client.download(&format!("objects/{}", object.hash), target, object.bytes)?;
    if target.metadata()?.len() != object.bytes || digest_file(target)? != object.hash {
        return Err("云端资料校验失败，未载入下载内容。".into());
    }
    Ok(())
}

// Only an automatic upload may skip a request. The local fingerprint is a
// disposable hint, never evidence of the current state of the remote library.
#[cfg(target_os = "macos")]
fn fingerprint_key(account: &str) -> String {
    format!("sent-{:x}", Sha256::digest(account.as_bytes()))
}

fn record_sent(root: &Path, account: &str, revision: &str, digest: &str) -> Result<()> {
    remember(root, account, revision)?;
    #[cfg(target_os = "macos")]
    let _ = crate::local_ui::save(root, &fingerprint_key(account), &(revision, digest));
    #[cfg(not(target_os = "macos"))]
    let _ = digest;
    Ok(())
}

fn push(
    client: &Dav,
    root: &Path,
    temp: &Path,
    response: &Path,
    automatic: bool,
) -> Result<Report> {
    let receipt = last_synced(root, &client.account)?;
    let mut current = if automatic {
        None
    } else {
        head(client, response)?
    };
    let local = temp.join(DATABASE);
    backup::sqlite_snapshot(&root.join(DATABASE), &local)?;
    let mut books = Vec::new();
    for (hash, format) in backup::db_book_files(&local)? {
        let format = format.extension().to_owned();
        let path = root.join("library").join(format!("{hash}.{format}"));
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("本机有书籍文件缺失或无法校验。".into());
        }
        books.push(Book {
            file: Object {
                hash,
                bytes: metadata.len(),
            },
            format,
        });
    }
    let snapshot = Snapshot {
        database: Object {
            hash: digest_file(&local)?,
            bytes: local.metadata()?.len(),
        },
        books,
    };
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&snapshot)?));
    if automatic {
        #[cfg(target_os = "macos")]
        if let Some((base, sent)) =
            crate::local_ui::load::<(String, String)>(root, &fingerprint_key(&client.account))
        {
            if receipt.as_ref() == Some(&base) && digest == sent {
                return Ok(Report::new("本机无新增改动，未访问云端。".into(), None));
            }
        }
        current = head(client, response)?;
    }
    let parent = current.as_ref().map(|revision| revision.id.clone());
    let previous = current
        .as_ref()
        .map(|revision| load(client, revision, response))
        .transpose()?;
    if previous
        .as_ref()
        .is_some_and(|old| old.snapshot == snapshot)
    {
        record_sent(root, &client.account, parent.as_deref().unwrap(), &digest)?;
        return Ok(Report::new("本机与云端已一致。".into(), None));
    }
    if receipt != parent {
        return Err(
            "云端已有其他版本。本机与云端资料均已保留，可以先将云端资料下载到新的本机目录核对。"
                .into(),
        );
    }
    if current.is_none() {
        client.mkdirs(response)?;
    }
    let known: BTreeSet<_> = previous
        .iter()
        .flat_map(|old| old.snapshot.books.iter())
        .map(|b| (&b.file.hash, &b.format, b.file.bytes))
        .collect();
    let mut uploaded_books = 0;
    for book in &snapshot.books {
        if known.contains(&(&book.file.hash, &book.format, book.file.bytes)) {
            continue;
        }
        let key = format!("objects/{}", book.file.hash);
        if !client.exists(&key, response)? {
            let source = book.path(&root.join("library"));
            if digest_file(&source)? != book.file.hash {
                return Err("本机书籍没有通过完整性校验。".into());
            }
            client.upload(&key, &source, response)?;
            uploaded_books += 1;
        }
    }
    let key = format!("objects/{}", snapshot.database.hash);
    if !client.exists(&key, response)? {
        client.upload(&key, &local, response)?;
    }
    if head(client, response)? != current {
        return Err("上传期间云端出现了新版本，本机资料已保留。".into());
    }
    let manifest = Manifest {
        version: 1,
        parent: parent.clone(),
        snapshot,
    };
    let manifest_path = temp.join("manifest.json");
    let serialized = serde_json::to_vec(&manifest)?;
    if serialized.len() as u64 > MANIFEST_LIMIT {
        return Err("云端清单超出当前版本支持的大小，本机资料已保留。".into());
    }
    fs::write(&manifest_path, serialized)?;
    let revision = Revision {
        id: digest_file(&manifest_path)?,
        parent,
    };
    client.upload(&revision.key(), &manifest_path, response)?;
    if head(client, response)?.as_ref() != Some(&revision) {
        return Err("云端暂未确认新版本，请稍后重新检查。本机资料已保留。".into());
    }
    load(client, &revision, response)?;
    record_sent(root, &client.account, &revision.id, &digest)?;
    let mut report = Report::new(
        format!(
            "已上传资料库，共 {} 本书，本次上传 {uploaded_books} 个书籍文件。",
            manifest.snapshot.books.len()
        ),
        None,
    );
    report.uploaded = true;
    Ok(report)
}

fn receipt_path(root: &Path, account: &str) -> PathBuf {
    root.join(format!(
        ".wenjian-nutstore-{:x}",
        Sha256::digest(account.as_bytes())
    ))
}

fn last_synced(root: &Path, account: &str) -> Result<Option<String>> {
    match fs::read_to_string(receipt_path(root, account)) {
        Ok(value) if is_book_id(value.trim()) => Ok(Some(value.trim().into())),
        Ok(_) => Err("本机同步位置记录无效。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn remember(root: &Path, account: &str, revision: &str) -> Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temporary = root.join(format!(".wenjian-sync-{}-{stamp}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut output = crate::portable_fs::private_file(&temporary)?;
        writeln!(output, "{revision}")?;
        output.sync_all()?;
        drop(output);
        fs::rename(&temporary, receipt_path(root, account))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
