use crate::ocr::{CACHE_REVISION, Engine, open_source, recognize_page};
use crate::pdf;
use crate::store::{BookFormat, Result, Store};
use objc2::{MainThreadMarker, rc::autoreleasepool};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REQUEST_LIMIT: usize = 16 * 1024;
const EVENT_LIMIT: usize = 4096;
const IDLE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Serialize, Deserialize)]
struct Request {
    profile: PathBuf,
    book: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Progress {
    checked: usize,
    pages: usize,
    queued: usize,
    processed: usize,
    recognized: usize,
    empty: usize,
    failed: usize,
    planning: bool,
}

impl Progress {
    pub fn running(self) -> String {
        if self.pages == 0 {
            "正在打开 PDF…".into()
        } else if self.planning {
            format!("检查页码 {}/{}", self.checked, self.pages)
        } else {
            format!("识别扫描页 {}/{}", self.processed, self.queued)
        }
    }

    pub fn completed(self) -> String {
        if self.queued == 0 {
            return "没有需要补识别的页面。".into();
        }
        let mut parts = vec![format!("新增 {} 页可查文字", self.recognized)];
        if self.empty > 0 {
            parts.push(format!("{} 页未读出文字", self.empty));
        }
        if self.failed > 0 {
            parts.push(format!("{} 页识别失败", self.failed));
        }
        parts.join(" · ")
    }
}

#[derive(Serialize, Deserialize)]
enum Event {
    Progress(Progress),
    Complete(Progress),
    Error(String),
}

struct Snapshot {
    progress: Progress,
    completed: Option<std::result::Result<Progress, String>>,
    last: Instant,
}

pub struct Job {
    pub book: String,
    pub title: String,
    child: Child,
    state: Arc<Mutex<Snapshot>>,
}

impl Job {
    pub fn start(profile: PathBuf, book: String, title: String) -> Result<Self> {
        if !Engine::offline_available() {
            return Err("这份安装包缺少离线识别组件。".into());
        }
        let request = serde_json::to_vec(&Request {
            profile,
            book: book.clone(),
        })?;
        if request.len() + 1 >= REQUEST_LIMIT {
            return Err("扫描请求过长。".into());
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--scan-book-worker")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().expect("piped book OCR input");
        let output = child.stdout.take().expect("piped book OCR output");
        let state = Arc::new(Mutex::new(Snapshot {
            progress: Progress::default(),
            completed: None,
            last: Instant::now(),
        }));
        let shared = Arc::clone(&state);
        let job = Self {
            book,
            title,
            child,
            state,
        };
        std::thread::Builder::new()
            .name("wenjian-book-ocr-events".into())
            .spawn(move || {
                let transport = (|| -> Result<()> {
                    input.write_all(&request)?;
                    input.write_all(b"\n")?;
                    drop(input);
                    let mut output = BufReader::new(output);
                    let mut frame = Vec::new();
                    loop {
                        frame.clear();
                        let length = output
                            .by_ref()
                            .take(EVENT_LIMIT as u64)
                            .read_until(b'\n', &mut frame)?;
                        if length == 0 {
                            return Err("扫描识别提前中断。已完成的页面仍可查找。".into());
                        }
                        if length == EVENT_LIMIT {
                            return Err("扫描识别的进度消息过长。".into());
                        }
                        let event: Event = serde_json::from_slice(&frame)?;
                        let mut snapshot = shared.lock().unwrap();
                        snapshot.last = Instant::now();
                        match event {
                            Event::Progress(progress) => snapshot.progress = progress,
                            Event::Complete(progress) => {
                                snapshot.progress = progress;
                                snapshot.completed = Some(Ok(progress));
                                return Ok(());
                            }
                            Event::Error(error) => {
                                snapshot.completed = Some(Err(error));
                                return Ok(());
                            }
                        }
                    }
                })();
                if let Err(error) = transport {
                    shared.lock().unwrap().completed = Some(Err(error.to_string()));
                }
            })?;
        Ok(job)
    }

    pub fn progress(&self) -> Progress {
        self.state.lock().unwrap().progress
    }

    pub fn outcome(&self) -> Option<std::result::Result<Progress, String>> {
        let snapshot = self.state.lock().unwrap();
        snapshot.completed.clone().or_else(|| {
            (snapshot.last.elapsed() >= IDLE_TIMEOUT)
                .then(|| Err("扫描识别已超时。已完成的页面已保留，可以继续识别。".into()))
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn worker(mtm: MainThreadMarker) -> Result<()> {
    // Give the editor and single-page recognition scheduling priority.
    unsafe { libc::nice(10) };
    let mut request = Vec::new();
    BufReader::new(io::stdin().lock())
        .take(REQUEST_LIMIT as u64)
        .read_until(b'\n', &mut request)?;
    if request.len() == REQUEST_LIMIT {
        return Err("扫描请求过长。".into());
    }
    let request: Request = serde_json::from_slice(&request)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut send = |event: Event| -> Result<()> {
        serde_json::to_writer(&mut out, &event)?;
        out.write_all(b"\n")?;
        out.flush()?;
        Ok(())
    };
    match scan(request, mtm, &mut send) {
        Ok(progress) => send(Event::Complete(progress)),
        Err(error) => send(Event::Error(error.to_string())),
    }
}

fn scan(
    request: Request,
    mtm: MainThreadMarker,
    send: &mut impl FnMut(Event) -> Result<()>,
) -> Result<Progress> {
    let store = Store::open(&request.profile)?;
    let path = store.book_path(&request.book, BookFormat::Pdf)?;
    let pdf = pdf::open(&path, mtm)?;
    let pages = unsafe { pdf.pageCount() };
    let mut progress = Progress {
        pages,
        planning: true,
        ..Progress::default()
    };
    send(Event::Progress(progress))?;
    let mut candidates = Vec::new();
    let has_cache = |page| -> rusqlite::Result<bool> {
        let sql="SELECT 1 FROM ocr_pages WHERE book_id=?1 AND page=?2 AND revision=?3";
        if let Ok(Some(cache)) = store.page_cache(false)
            && cache.prepare_cached(sql)?.exists(rusqlite::params![request.book,page,CACHE_REVISION])? {
            return Ok(true);
        }
        store.db.prepare_cached(sql)?
            .exists(rusqlite::params![request.book, page, CACHE_REVISION])
    };
    for index in 0..pages {
        let already_read = has_cache(index)? || store.has_corrections(&request.book,index)?;
        let is_scanned = !already_read
            && autoreleasepool(|_| {
                unsafe { pdf.pageAtIndex(index) }.is_some_and(|page| {
                    !crate::search::has_native_text(unsafe { page.string() }.as_deref())
                })
            });
        if is_scanned {
            candidates.push(index);
        }
        progress.checked = index + 1;
        if index % 16 == 15 {
            send(Event::Progress(progress))?;
        }
    }
    drop(pdf);
    progress.planning = false;
    progress.queued = candidates.len();
    send(Event::Progress(progress))?;
    if candidates.is_empty() {
        return Ok(progress);
    }
    let original = open_source(&path)?;
    for index in candidates {
        if !has_cache(index)? {
            match recognize_page(&original, index, Engine::Offline) {
                Ok(page) => {
                    store.cache_scanned_page(&request.book, index, &page)?;
                    if page.usable() {
                        progress.recognized += 1;
                    } else {
                        progress.empty += 1;
                    }
                }
                Err(_) => progress.failed += 1,
            }
        }
        progress.processed += 1;
        send(Event::Progress(progress))?;
    }
    Ok(progress)
}
