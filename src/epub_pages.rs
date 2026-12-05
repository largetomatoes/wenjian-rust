use crate::epub::{MAX_PAGE_MARKS, Publication};
use crate::store::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Location {
    pub chapter: usize,
    pub offset: usize,
}

struct PrintedPage {
    label: String,
    target: Location,
}

pub struct PageMap {
    printed: Vec<PrintedPage>,
    estimated: Vec<Location>,
}

impl PageMap {
    pub fn printed(&self) -> bool {
        !self.printed.is_empty()
    }

    pub fn progress(&self, page: &str) -> String {
        if page.is_empty() {
            String::new()
        } else if self.printed() {
            format!("原书第 {page} 页")
        } else {
            format!("约第 {page} / {} 页", self.estimated.len())
        }
    }

    pub fn current(&self, at: Location) -> (String, String) {
        if self.printed() {
            let label = self
                .printed
                .partition_point(|page| page.target <= at)
                .checked_sub(1)
                .map(|index| self.printed[index].label.clone())
                .unwrap_or_default();
            let tooltip = if label.is_empty() {
                "当前位置在书内第一个页码之前。输入书内页码并回车。".into()
            } else {
                format!("书内第 {label} 页。输入书内页码并回车。")
            };
            (label, tooltip)
        } else {
            let page = self
                .estimated
                .partition_point(|&target| target <= at)
                .max(1);
            let total = self.estimated.len();
            (
                page.to_string(),
                format!("估算页 {page} / {total}。输入页码并回车。"),
            )
        }
    }

    pub fn target(&self, value: &str, at: Location) -> Result<Location> {
        let value = normalize(value);
        if value.is_empty() {
            return Err("请输入页码。".into());
        }
        if !self.printed() {
            return value
                .parse::<usize>()
                .ok()
                .and_then(|page| self.estimated.get(page.checked_sub(1)?))
                .copied()
                .ok_or_else(|| {
                    format!("请输入 1 到 {} 之间的页码。", self.estimated.len()).into()
                });
        }
        let mut matches = self
            .printed
            .iter()
            .filter(|page| normalize(&page.label) == value)
            .map(|page| page.target);
        let Some(first) = matches.next() else {
            return Err("书内没有这个页码。".into());
        };
        let Some(second) = matches.next() else {
            return Ok(first);
        };
        [first, second]
            .into_iter()
            .chain(matches)
            .filter(|target| target.chapter == at.chapter)
            .min_by_key(|target| target.offset.abs_diff(at.offset))
            .ok_or_else(|| "这本书有重复页码。请先用目录打开对应章节，再输入页码。".into())
    }
}

pub struct Job {
    result: Receiver<Result<PageMap>>,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    pub fn start(path: PathBuf) -> Result<Self> {
        let (output, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("epub-page-index".into())
            .spawn(move || {
                let _ = output.send(build(&path, &worker_cancelled));
            })?;
        Ok(Self { result, cancelled })
    }

    pub fn poll(&self) -> Option<Result<PageMap>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("书内页码整理中断。".into())),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn build(path: &Path, cancelled: &AtomicBool) -> Result<PageMap> {
    let started = Instant::now();
    let checkpoint = || -> Result<()> {
        if cancelled.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(25) {
            return Err("未能整理这本书的页码，可以使用目录跳转。".into());
        }
        Ok(())
    };
    let mut book = Publication::open(path)?;
    let mut printed = Vec::new();
    let mut estimated = Vec::new();
    let mut estimation_over_limit = false;
    if !book.page_links.is_empty() {
        let mut links = std::mem::take(&mut book.page_links);
        links.sort_by_key(|link| link.chapter);
        for group in links.chunk_by(|a, b| a.chapter == b.chapter) {
            checkpoint()?;
            let index = group[0].chapter;
            let Ok(chapter) = book.chapter_text(index) else {
                continue;
            };
            for link in group {
                let offset = match &link.fragment {
                    Some(fragment) => {
                        let Some(offset) = chapter.fragments.get(fragment) else {
                            continue;
                        };
                        *offset
                    }
                    None => 0,
                };
                // A break at the very end can still be a valid page marker.
                printed.push(PrintedPage {
                    label: link.label.clone(),
                    target: Location {
                        chapter: index,
                        offset,
                    },
                });
            }
        }
    }
    if printed.is_empty() {
        for index in 0..book.chapters.len() {
            checkpoint()?;
            let Ok(chapter) = book.chapter_text(index) else {
                continue;
            };
            printed.extend(
                chapter
                    .page_breaks
                    .into_iter()
                    .map(|(label, offset)| PrintedPage {
                        label,
                        target: Location {
                            chapter: index,
                            offset,
                        },
                    }),
            );
            if printed.len() > MAX_PAGE_MARKS {
                return Err("这本书的页码超过整理上限，可以使用目录跳转。".into());
            }
            if printed.is_empty() && !estimation_over_limit {
                estimated.extend(estimated_starts(&chapter.text).into_iter().map(|offset| {
                    Location {
                        chapter: index,
                        offset,
                    }
                }));
                if estimated.len() > MAX_PAGE_MARKS {
                    estimated.clear();
                    estimation_over_limit = true;
                }
            }
        }
    }
    if !printed.is_empty() {
        printed.sort_by_key(|page| page.target);
        printed.dedup_by(|a, b| a.target == b.target && a.label == b.label);
        estimated.clear();
    } else if estimation_over_limit {
        return Err("这本书的页码超过整理上限，可以使用目录跳转。".into());
    } else if estimated.is_empty() {
        return Err("这本书没有可跳转的页码。".into());
    }
    Ok(PageMap { printed, estimated })
}

fn estimated_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let mut total = 0;
    let mut on_page = 0;
    let mut last = '\0';
    for c in text.trim_end().chars() {
        on_page += 1;
        total += c.len_utf16();
        let paragraph = last == '\n' && c == '\n';
        let word_end = c.is_whitespace() || matches!(c, '。' | '；' | '！' | '？' | '，');
        if (on_page >= 760 && paragraph) || (on_page >= 920 && word_end) || on_page >= 1050 {
            starts.push(total);
            on_page = 0;
        }
        last = c;
    }
    if starts.len() > 1 && on_page < 100 {
        starts.pop();
    }
    starts
}

fn normalize(label: &str) -> String {
    let text: String = label
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            _ => c.to_ascii_lowercase(),
        })
        .collect();
    let clean = text
        .strip_prefix('第')
        .and_then(|s| s.strip_suffix('页'))
        .map_or(text.as_str(), str::trim);
    if clean.chars().all(|c| c.is_ascii_digit())
        && let Ok(number) = clean.parse::<usize>()
    {
        return number.to_string();
    }
    clean.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimated_offsets_do_not_split_surrogate_pairs() {
        let starts = estimated_starts(&"🙂".repeat(2500));
        assert_eq!(starts, [0, 2100, 4200]);
        assert_eq!(estimated_starts(&"字".repeat(1060)), [0]);
        assert_eq!(normalize("第 ０１２ 页"), "12");
    }
}
