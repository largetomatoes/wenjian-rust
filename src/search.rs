use crate::epub::Publication;
use crate::pdf;
use crate::store::{Anchor, BookFormat, Result, Store};
use objc2::{MainThreadMarker, rc::autoreleasepool};
use objc2_foundation::{NSRange, NSString, NSStringCompareOptions};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const MAX_RESULTS: usize = 120;
const MAX_INPUT: usize = 32 * 1024;
const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_QUERY: usize = 160;
const SCAN_BUDGET: Duration = Duration::from_secs(34);
const TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub path: PathBuf,
    pub profile: PathBuf,
    pub book: String,
    pub query: String,
}

#[derive(Serialize, Deserialize)]
pub struct Hit {
    pub anchor: Anchor,
    pub context: String,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub hits: Vec<Hit>,
    pub truncated: bool,
    pub deadline_reached: bool,
    pub skipped: usize,
}

pub struct Job {
    child: Child,
    output: Receiver<Result<Report>>,
    deadline: Instant,
}

impl Job {
    pub fn start(mut request: Request) -> Result<Self> {
        request.query = request.query.trim().to_owned();
        if request.query.is_empty() || request.query.chars().count() > MAX_QUERY {
            return Err("请输入 1 到 160 个字的搜索内容。".into());
        }
        let payload = serde_json::to_vec(&request)?;
        if payload.len() >= MAX_INPUT {
            return Err("查找请求过长。".into());
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--search-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().expect("piped search input");
        let stdout = child.stdout.take().expect("piped search output");
        let (send, output) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let result = (|| -> Result<Report> {
                let mut input = input;
                input.write_all(&payload)?;
                input.write_all(b"\n")?;
                drop(input);
                let mut bytes = Vec::new();
                stdout
                    .take((MAX_OUTPUT + 1) as u64)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > MAX_OUTPUT {
                    return Err("搜索结果过大。".into());
                }
                serde_json::from_slice(&bytes).map_err(|_| "书内查找中断，请重试。".into())
            })();
            let _ = send.send(result);
        });
        Ok(Self {
            child,
            output,
            deadline: Instant::now() + TIMEOUT,
        })
    }

    pub fn poll(&self) -> Option<Result<Report>> {
        match self.output.try_recv() {
            Ok(output) => Some(output),
            Err(TryRecvError::Disconnected) => Some(Err("书内查找中断，请重试。".into())),
            Err(TryRecvError::Empty) if Instant::now() >= self.deadline => {
                Some(Err("查找超时，请试试更具体的词。".into()))
            }
            Err(TryRecvError::Empty) => None,
        }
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
    // Leave more CPU time for the reader and the interactive OCR worker.
    unsafe { libc::nice(7) };
    let mut input = Vec::new();
    BufReader::new(io::stdin().lock())
        .take(MAX_INPUT as u64)
        .read_until(b'\n', &mut input)?;
    if input.len() >= MAX_INPUT {
        return Err("查找请求过长。".into());
    }
    let request = serde_json::from_slice(&input)?;
    let report = find(&request, mtm)?;
    serde_json::to_writer(io::stdout().lock(), &report)?;
    Ok(())
}

fn find(request: &Request, mtm: MainThreadMarker) -> Result<Report> {
    if request.query.trim().is_empty() || request.query.chars().count() > MAX_QUERY {
        return Err("查找词无效。".into());
    }
    let needle = NSString::from_str(&request.query);
    let started = Instant::now();
    let mut deadline_reached = false;
    let mut hits = Vec::new();
    let mut skipped = 0;
    match BookFormat::from_path(&request.path).ok_or("无法搜索此书籍格式。")? {
        BookFormat::Epub => {
            let mut epub = Publication::open(&request.path)?;
            for page in 0..epub.chapters.len() {
                autoreleasepool(|_| {
                    if let Ok(chapter) = epub.chapter_text(page) {
                        let body = NSString::from_str(&chapter.text);
                        for range in ranges(&body, &needle).take(MAX_RESULTS + 1 - hits.len()) {
                            let quote = body.substringWithRange(range).to_string();
                            hits.push(Hit {
                                anchor: Anchor {
                                    page,
                                    start: range.location,
                                    len: range.length,
                                    quote,
                                    rects: Vec::new(),
                                },
                                context: context(&body, range),
                            });
                        }
                    } else {
                        skipped += 1;
                    }
                });
                if hits.len() > MAX_RESULTS {
                    break;
                }
                if started.elapsed() >= SCAN_BUDGET && page + 1 < epub.chapters.len() {
                    deadline_reached = true;
                    break;
                }
            }
        }
        BookFormat::Pdf => {
            let doc = pdf::open(&request.path, mtm)?;
            let store=Store::open_existing_read_only(&request.profile)?;
            store.db.busy_timeout(Duration::from_millis(300))?;
            let page_count = unsafe { doc.pageCount() };
            for index in 0..page_count {
                autoreleasepool(|_| {
                    let Some(page) = (unsafe { doc.pageAtIndex(index) }) else {
                        skipped += 1;
                        return;
                    };
                    let before = hits.len();
                    let native = unsafe { page.string() };
                    if let Some(body) = native.as_ref() {
                        for range in ranges(body, &needle) {
                            let Some(selection) = (unsafe { page.selectionForRange(range) }) else {
                                continue;
                            };
                            let Some(quote) = (unsafe { selection.string() }) else {
                                continue;
                            };
                            if quote != body.substringWithRange(range) {
                                continue;
                            }
                            hits.push(Hit {
                                anchor: Anchor {
                                    page: index,
                                    start: range.location,
                                    len: range.length,
                                    quote: quote.to_string(),
                                    rects: Vec::new(),
                                },
                                context: context(body, range),
                            });
                            if hits.len() > MAX_RESULTS {
                                return;
                            }
                        }
                    }
                    if hits.len() == before {
                        match store.cached_ocr(&request.book, index) {
                            Ok(Some(ocr)) if ocr.usable() => {
                                let limit = MAX_RESULTS + 1 - hits.len();
                                hits.extend(ocr.search(index, &needle, limit));
                            }
                            Ok(None) | Err(_) if !has_native_text(native.as_deref()) => {
                                skipped += 1
                            }
                            _ => {}
                        }
                    }
                });
                if hits.len() > MAX_RESULTS {
                    break;
                }
                if started.elapsed() >= SCAN_BUDGET && index + 1 < page_count {
                    deadline_reached = true;
                    break;
                }
            }
        }
    }
    let truncated = hits.len() > MAX_RESULTS;
    hits.truncate(MAX_RESULTS);
    Ok(Report {
        hits,
        truncated,
        deadline_reached,
        skipped,
    })
}

pub(crate) fn has_native_text(body: Option<&NSString>) -> bool {
    body.is_some_and(|body| {
        body.length() >= 10 && plausible_native_text(&body.to_string())
    })
}

fn plausible_native_text(body:&str)->bool {
    let mut useful=0;
    let mut invalid=0;
    for c in body.chars().filter(|c|!c.is_whitespace()).take(1024) {
        if matches!(c, '\u{fffd}'|'\u{e000}'..='\u{f8ff}'|'\u{0}') { invalid+=1; }
        else if c.is_alphanumeric() { useful+=1; }
    }
    useful >= 5 && invalid*3 < useful
}

#[test]
fn broken_native_layers_trigger_scan() {
    assert!(!plausible_native_text("。，，，。；。。。？　％"));
    assert!(!plausible_native_text(&"\u{fffd}".repeat(40)));
    assert!(plausible_native_text("这里是一段中文论文的正文。"));
}

pub(crate) fn ranges<'a>(
    body: &'a NSString,
    needle: &'a NSString,
) -> impl Iterator<Item = NSRange> + 'a {
    let end = body.length();
    let mut offset = 0;
    std::iter::from_fn(move || {
        if offset >= end {
            return None;
        }
        let hit = body.rangeOfString_options_range(
            needle,
            NSStringCompareOptions::CaseInsensitiveSearch,
            NSRange::new(offset, end - offset),
        );
        if hit.length == 0 {
            offset = end;
            return None;
        }
        offset = hit.location + hit.length;
        Some(hit)
    })
}

pub(crate) fn context(body: &NSString, range: NSRange) -> String {
    let left = range.location.saturating_sub(26);
    let right = (range.location + range.length + 34).min(body.length());
    let span = body.rangeOfComposedCharacterSequencesForRange(NSRange::new(left, right - left));
    body.substringWithRange(span)
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_use_the_readers_utf16_offsets() {
        let body = NSString::from_str("🙂 Read 问题 read");
        let needle = NSString::from_str("READ");
        let matches: Vec<_> = ranges(&body, &needle).collect();
        assert_eq!(matches, [NSRange::new(3, 4), NSRange::new(11, 4)]);
        assert_eq!(body.substringWithRange(matches[0]).to_string(), "Read");
        assert_eq!(body.substringWithRange(matches[1]).to_string(), "read");
        assert!(context(&body, matches[1]).starts_with('🙂'));
    }
}
