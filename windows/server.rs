use crate::{
    backend,
    store::{BookFormat, Result, Store},
};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use uuid::Uuid;

const UI: &[(&str, &str, &[u8])] = &[
    (
        "",
        "text/html; charset=utf-8",
        include_bytes!("ui/index.html"),
    ),
    (
        "style.css",
        "text/css; charset=utf-8",
        include_bytes!("ui/style.css"),
    ),
    (
        "app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("ui/app.js"),
    ),
    ("navigation.js","text/javascript; charset=utf-8",include_bytes!("ui/navigation.js")),
    (
        "reading.js",
        "text/javascript; charset=utf-8",
        include_bytes!("ui/reading.js"),
    ),
];
const MAX_UPLOAD: usize = 700 * 1024 * 1024;
const MAX_COMMAND: usize = 3 * 1024 * 1024;
type Body = Box<dyn Read + Send>;
type Reply = Response<Body>;

pub struct Service {
    pub url: String,
    pub root: PathBuf,
    pub store: Arc<Mutex<Store>>,
    _profile: File,
    _server: Arc<Server>,
}

impl Service {
    pub fn start(root: PathBuf, resources: PathBuf) -> Result<Self> {
        crate::portable_fs::private_dir(&root, true)?;
        let root = root.canonicalize()?;
        let profile = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".window-lock"))?;
        profile.try_lock().map_err(|_| "问间已经打开这份资料库。")?;
        #[cfg(not(any(target_os="ios",target_os="android")))]
        let initial=root.clone();
        #[cfg(any(target_os="ios",target_os="android"))]
        let initial=crate::mobile_cloud::selected(&root)?;
        let store = Arc::new(Mutex::new(Store::open(&initial)?));
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(|e| e.to_string())?);
        let host = server
            .server_addr()
            .to_ip()
            .ok_or("无法启动本机界面。")?
            .to_string();
        let prefix = format!("/{}/", Uuid::new_v4().simple());
        let origin = format!("http://{host}");
        let url = format!("{origin}{prefix}");
        let router = Arc::new(Router {
            root: root.clone(),
            resources,
            #[cfg(any(target_os="ios",target_os="android"))]
            cloud: Default::default(),
            host,
            origin,
            prefix,
            store: Arc::clone(&store),
        });
        for index in 0..4 {
            let (server, router) = (Arc::clone(&server), Arc::clone(&router));
            std::thread::Builder::new()
                .name(format!("wenjian-ui-{index}"))
                .spawn(move || {
                    while let Ok(mut request) = server.recv() {
                        let response = router.route(&mut request);
                        let _ = request.respond(response);
                    }
                })?;
        }
        Ok(Self {
            url,
            root,
            store,
            _profile: profile,
            _server: server,
        })
    }
}

struct Router {
    root: PathBuf,
    resources: PathBuf,
    #[cfg(any(target_os="ios",target_os="android"))]
    cloud: Arc<crate::mobile_cloud::Connection>,
    host: String,
    origin: String,
    prefix: String,
    store: Arc<Mutex<Store>>,
}

impl Router {
    fn route(&self, request: &mut Request) -> Reply {
        let url = request.url().to_owned();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let same_origin = header(request, "Origin").is_none_or(|value| value == self.origin);
        let Some(path) = path.strip_prefix(&self.prefix) else {
            return empty(404);
        };
        if header(request, "Host") != Some(self.host.as_str())
            || !same_origin
            || header(request, "Sec-Fetch-Site")
                .is_some_and(|v| matches!(v, "cross-site" | "same-site"))
        {
            return empty(403);
        }
        let result = if request.method() == &Method::Get {
            self.get(path, query, request)
        } else if request.method() == &Method::Post
            && header(request, "X-Wenjian-Request") == Some("1")
        {
            self.post(path, request)
        } else {
            return empty(405);
        };
        result.unwrap_or_else(|error| json_reply(400, json!({"error":error.to_string()})))
    }

    fn get(&self, path: &str, query: &str, request: &Request) -> Result<Reply> {
        if let Some((_, mime, text)) = UI.iter().find(|(name, _, _)| *name == path) {
            let data = (**text).to_vec();
            return Ok(response(200, mime, Cursor::new(data), Some(text.len())));
        }
        if let Some(relative) = path.strip_prefix("pdf/") {
            return self.pdf_asset(relative);
        }
        let args = path.split('/').collect::<Vec<_>>();
        match args.as_slice() {
            ["api","pages",id] => {
                let (root,file)={
                    let store=self.store.lock().map_err(|_|"本机资料库暂不可用。")?;
                    (store.root().to_owned(),backend::location_path(&store,id,BookFormat::Epub)?)
                };
                let pages=crate::epub_pages::cached_index(&root,&file,&std::sync::atomic::AtomicBool::new(false))?;
                Ok(json_reply(200,serde_json::to_value(pages)?))
            }
            ["file", id] => {
                let file = self
                    .store
                    .lock()
                    .map_err(|_| "本机资料库暂不可用。")
                    .and_then(|store| {
                        backend::location_path(&store, id, BookFormat::Pdf)
                            .map_err(|_| "找不到 PDF。")
                    })?;
                file_reply(&file, "application/pdf", header(request, "Range"))
            }
            ["image", id, number, index] | ["chapter", id, number, index @ "text"] => {
                let file = backend::location_path(
                    &*self.store.lock().map_err(|_| "本机资料库暂不可用。")?,
                    id,
                    BookFormat::Epub,
                )?;
                let number = number.parse()?;
                if *index == "text" {
                    Ok(json_reply(200, backend::chapter(&file, number)?))
                } else {
                    let data = backend::illustration(&file, number, index.parse()?)?;
                    let mime = if data.starts_with(b"\x89PNG") {
                        "image/png"
                    } else if data.starts_with(b"\xff\xd8") {
                        "image/jpeg"
                    } else if data.starts_with(b"GIF8") {
                        "image/gif"
                    } else if data.starts_with(b"RIFF") {
                        "image/webp"
                    } else {
                        return Ok(empty(415));
                    };
                    let length = data.len();
                    Ok(response(200, mime, Cursor::new(data), Some(length)))
                }
            }
            #[cfg(windows)]
            ["api", "zotero", "folders"] => {
                let folders = crate::zotero::Client::default().folders()?;
                Ok(json_reply(
                    200,
                    json!(
                        folders
                            .into_iter()
                            .map(|folder| json!({"key":folder.key, "title":folder.title}))
                            .collect::<Vec<_>>()
                    ),
                ))
            }
            #[cfg(windows)]
            ["api", "zotero", "items", folder, offset] => {
                let phrase = percent_encoding::percent_decode_str(query).decode_utf8()?;
                let client = crate::zotero::Client::default();
                let entries = client.items(
                    (*folder != "all").then_some(*folder),
                    &phrase,
                    offset.parse()?,
                )?;
                let rows = entries.rows.into_iter().map(|row|
                    json!({"key":row.key, "title":row.display(), "author":row.author(), "pdf":row.is_pdf()})
                ).collect::<Vec<_>>();
                Ok(json_reply(
                    200,
                    json!({"rows":rows, "offset":entries.offset, "more":entries.more}),
                ))
            }
            #[cfg(windows)]
            ["api", "zotero", "attachments", key] => {
                let (attachments, _) = crate::zotero::Client::default().children(key)?;
                Ok(json_reply(
                    200,
                    json!(
                        attachments
                            .into_iter()
                            .filter(|item| item.is_pdf())
                            .map(|item| json!({"key":item.key, "title":item.display()}))
                            .collect::<Vec<_>>()
                    ),
                ))
            }
            _ => {
                let store = self.store.lock().map_err(|_| "本机资料库暂不可用。")?;
                let json = match args.as_slice() {
                    ["api","backlinks",id] => json!(crate::backlinks::find(&store,id.parse()?,||Ok(()))?),
                    ["api", "catalog"] => backend::catalog(&store)?,
                    ["api", "settings"] => {
                        #[cfg(not(any(target_os="ios",target_os="android")))]
                        let profile="";
                        #[cfg(any(target_os="ios",target_os="android"))]
                        let profile=crate::mobile_cloud::key(&self.root,store.root());
                        json!({"profile":profile,
                        "letter":crate::first_run::read_letter(&store)?,
                        "nativeOcr": cfg!(windows),
                        "mobile": cfg!(any(target_os = "ios", target_os = "android")),
                        "colors":[crate::mark_colors::preference(&store.db,false)?,crate::mark_colors::preference(&store.db,true)?],
                        "palette":crate::mark_colors::SWATCHES,
                    })},
                    ["api", "letter"] => json!(include_str!("../src/author_letter_text.txt")),
                    ["api", "book", id] => backend::open_book(&store, id)?,
                    ["api", "marks", id, page] => backend::annotations(&store, id, page.parse()?)?,
                    ["api", "notes", id] => backend::note_choices(&store, id)?,
                    ["api", "notes", book, id] => backend::note_body(
                        &store,
                        book,
                        if *id == "default" {
                            None
                        } else {
                            Some(id.parse()?)
                        },
                    )?,
                    ["api", "process-draft"] => json!(store.process_draft()?),
                    ["api", "quote", id] => {
                        let mark = store
                            .reading_mark(id.parse()?)?
                            .ok_or("这条原文定位已经不存在。")?;
                        json!({"book":mark.book_id,"anchor":mark.anchor})
                    }
                    ["api", "questions"] => backend::questions(&store)?,
                    ["api", "question", id] => backend::question(&store, id.parse()?, None)?,
                    ["api", "question", id, version] => {
                        backend::question(&store, id.parse()?, Some(version.parse()?))?
                    }
                    ["api", "cards"] => backend::card_list(
                        &store,
                        percent_encoding::percent_decode_str(query)
                            .decode_utf8()?
                            .into_owned(),
                    )?,
                    ["api", "card", id] => {
                        let id = id.parse()?;
                        let card = store.card(id)?;
                        json!({"id":id,"content":card.content,"links":store.card_questions(id)?})
                    }
                    ["api", "articles"] => json!(
                        store
                            .article_headings()?
                            .into_iter()
                            .map(|a| json!({"id":a.id,"title":a.title}))
                            .collect::<Vec<_>>()
                    ),
                    ["api", "article", id] => {
                        let a = store.article(id.parse()?)?;
                        json!({"id":a.id,"title":a.title,"body":a.body})
                    }
                    ["api", "markdown", id] => json!(store.article_markdown(id.parse()?)?),
                    _ => return Ok(empty(404)),
                };
                Ok(json_reply(200, json))
            }
        }
    }

    fn post(&self, path: &str, request: &mut Request) -> Result<Reply> {
        #[cfg(any(target_os="ios",target_os="android"))]
        if path=="api/cloud" {
            let expected=header(request,"X-Wenjian-Profile").unwrap_or_default().to_owned();
            let mut data=Vec::new();
            request.as_reader().take(16385).read_to_end(&mut data)?;
            if data.len()>16384 {return Err("同步请求过长。".into());}
            return Ok(json_reply(200,self.cloud.handle(&self.root,&self.store,&data,&expected)?));
        }
        #[cfg(windows)]
        if let ["api", "zotero", "import", item, attachment] =
            path.split('/').collect::<Vec<_>>().as_slice()
        {
            let client = crate::zotero::Client::default();
            let item = client.item(item)?;
            let attachment = if item.is_pdf() && item.key == *attachment {
                item.clone()
            } else {
                client
                    .children(&item.key)?
                    .0
                    .into_iter()
                    .find(|entry| entry.is_pdf() && entry.key == *attachment)
                    .ok_or("找不到这条文献的 PDF 附件。")?
            };
            let result = client.import(
                &self.root,
                &attachment,
                &item.key,
                item.display(),
                &item.author(),
            )?;
            return Ok(json_reply(
                200,
                json!({"book":result.id, "warning":result.annotation_error}),
            ));
        }
        #[cfg(windows)]
        if path == "api/recognize-pdf" {
            const MAX_IMAGE: usize = 8 * 1024 * 1024;
            if header(request, "Content-Type") != Some("image/png")
                || request
                    .body_length()
                    .is_none_or(|n| !(24..=MAX_IMAGE).contains(&n))
            {
                return Err("扫描页超出可识别的尺寸。".into());
            }
            let mut image = Vec::new();
            request
                .as_reader()
                .take(MAX_IMAGE as u64 + 1)
                .read_to_end(&mut image)?;
            let recognition = crate::scanned_pdf::recognize(&image)?;
            return Ok(json_reply(200, json!(recognition)));
        }
        if path == "api/import" {
            let name = header(request, "X-Wenjian-Book").ok_or("缺少书籍名。")?;
            let decoded = percent_encoding::percent_decode_str(name).decode_utf8()?;
            let format = BookFormat::from_path(Path::new(decoded.as_ref()))
                .ok_or("请选择 PDF 或 EPUB 文件。")?;
            let filename: String = decoded
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or("未命名")
                .chars()
                .take(180)
                .map(|ch| {
                    if ch.is_control() || "\\/:*?\"<>|".contains(ch) {
                        '_'
                    } else {
                        ch
                    }
                })
                .collect();
            let folder = header(request, "X-Wenjian-Folder")
                .map(str::parse)
                .transpose()?;
            if request
                .body_length()
                .is_none_or(|length| length == 0 || length > MAX_UPLOAD)
            {
                return Err("请选择小于 700 MB 的书籍文件。".into());
            }
            let stage = backend::Upload::new(&self.root)?;
            let stem = filename.trim_matches(|c| c == '.' || c == ' ');
            let reserved = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
            let reserved = matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (reserved.starts_with("COM") || reserved.starts_with("LPT"))
                    && reserved.len() == 4;
            let stem = if stem.is_empty() || reserved {
                format!("书籍 {stem}")
            } else {
                stem.to_string()
            };
            let file = stage.0.join(format!("{stem}.{}", format.extension()));
            let mut dest = crate::portable_fs::private_file(&file)?;
            let saved = io::copy(
                &mut request.as_reader().take(MAX_UPLOAD as u64 + 1),
                &mut dest,
            )?;
            if saved == 0 || saved > MAX_UPLOAD as u64 {
                return Err("书籍大小超出范围。".into());
            }
            drop(dest);
            let store = self.store.lock().map_err(|_| "本机资料库暂不可用。")?;
        #[cfg(any(target_os="ios",target_os="android"))]
        if header(request,"X-Wenjian-Profile")!=Some(crate::mobile_cloud::key(&self.root,store.root()).as_str()){
            return Err("已切换资料库，旧界面不能继续写入。".into());
        }
            return Ok(json_reply(
                200,
                json!(backend::import(&store, &file, folder)?),
            ));
        }
        if path != "api/change" {
            return Ok(empty(404));
        }
        let mut data = Vec::new();
        request
            .as_reader()
            .take(MAX_COMMAND as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() > MAX_COMMAND {
            return Err("当前输入超出保存长度。".into());
        }
        let update = serde_json::from_slice(&data)?;
        let mut store = self.store.lock().map_err(|_| "本机资料库暂不可用。")?;
        #[cfg(any(target_os="ios",target_os="android"))]
        if header(request,"X-Wenjian-Profile")!=Some(crate::mobile_cloud::key(&self.root,store.root()).as_str()){
            return Err("已切换资料库，旧界面不能继续写入。".into());
        }
        Ok(json_reply(200, backend::change(&mut store, update)?))
    }

    fn pdf_asset(&self, relative: &str) -> Result<Reply> {
        if relative.split('/').any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }) {
            return Ok(empty(404));
        }
        let base = self.resources.join("pdf").canonicalize()?;
        let path = base.join(relative).canonicalize()?;
        if !path.starts_with(&base) {
            return Ok(empty(403));
        }
        let mime = match path.extension().and_then(|v| v.to_str()) {
            Some("mjs") | Some("js") => "text/javascript; charset=utf-8",
            Some("wasm") => "application/wasm",
            Some("ttf") | Some("otf") => "application/octet-stream",
            Some("bcmap") | Some("pfb") => "application/octet-stream",
            _ => return Ok(empty(404)),
        };
        file_reply(&path, mime, None)
    }
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn tag(name: &[u8], value: &[u8]) -> Header {
    Header::from_bytes(name, value).expect("valid HTTP header")
}

fn response<R: Read + Send + 'static>(
    status: u16,
    mime: &str,
    reader: R,
    length: Option<usize>,
) -> Reply {
    Response::new(StatusCode(status),vec![
        tag(b"Content-Type",mime.as_bytes()),
        tag(b"Cache-Control",b"no-store"),
        tag(b"X-Content-Type-Options",b"nosniff"),
        tag(b"Referrer-Policy",b"no-referrer"),
        tag(b"Content-Security-Policy",b"default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; font-src 'self' data: blob:; img-src 'self' data: blob:; connect-src 'self'; worker-src 'self' blob:; frame-ancestors 'none'; form-action 'none'; base-uri 'none'"),
    ],Box::new(reader) as Body,length,None)
}

fn empty(status: u16) -> Reply {
    response(status, "text/plain", io::empty(), Some(0))
}

fn json_reply(status: u16, json: Value) -> Reply {
    let data = serde_json::to_vec(&json).expect("JSON serialization");
    let length = data.len();
    response(
        status,
        "application/json; charset=utf-8",
        Cursor::new(data),
        Some(length),
    )
}

fn file_reply(path: &Path, mime: &str, range: Option<&str>) -> Result<Reply> {
    let mut input = File::open(path)?;
    let size = input.metadata()?.len();
    if let Some(range) = range {
        let valid = (|| {
            let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
            let from = start.parse::<u64>().ok()?;
            let to = if end.is_empty() {
                size.checked_sub(1)?
            } else {
                end.parse::<u64>().ok()?.min(size.checked_sub(1)?)
            };
            (from <= to).then_some((from, to))
        })();
        let Some((from, to)) = valid else {
            return Ok(
                empty(416).with_header(tag(b"Content-Range", format!("bytes */{size}").as_bytes()))
            );
        };
        input.seek(SeekFrom::Start(from))?;
        let length = to - from + 1;
        Ok(
            response(206, mime, input.take(length), Some(length.try_into()?))
                .with_header(tag(b"Accept-Ranges", b"bytes"))
                .with_header(tag(
                    b"Content-Range",
                    format!("bytes {from}-{to}/{size}").as_bytes(),
                )),
        )
    } else {
        Ok(response(200, mime, input, Some(size.try_into()?))
            .with_header(tag(b"Accept-Ranges", b"bytes")))
    }
}
