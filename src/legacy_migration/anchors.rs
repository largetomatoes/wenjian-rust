use super::{first, text};
use crate::ocr::PageRect;
use crate::store::{Anchor, BookFormat, Result};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSRange;
use objc2_pdf_kit::{PDFDisplayBox, PDFDocument, PDFPage};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

pub(super) struct Resolved {
    pub anchor: Anchor,
    pub quality: &'static str,
}
enum Body {
    Pdf(Retained<PDFDocument>),
    Epub(crate::epub::Publication),
}
pub(super) struct Resolver {
    main: MainThreadMarker,
    files: HashMap<String, (PathBuf, BookFormat)>,
    open: Option<(String, Body)>,
    params: HashMap<usize, IndexedText>,
    cached_ocr: HashMap<String, HashMap<usize, Vec<Value>>>,
}

impl Resolver {
    pub fn new(
        main: MainThreadMarker,
        files: HashMap<String, (PathBuf, BookFormat)>,
        ocr: &Path,
    ) -> Result<Self> {
        let mut cached_ocr: HashMap<String, HashMap<usize, Vec<Value>>> = HashMap::new();
        match File::open(ocr) {
            Ok(file) => {
                for line in BufReader::new(file).lines() {
                    let value: Value = serde_json::from_str(&line?)?;
                    if value["rotation"].as_u64().unwrap_or(0) != 0 {
                        continue;
                    }
                    let Some(page) = value["page"].as_u64().and_then(|n| n.checked_sub(1)) else {
                        continue;
                    };
                    let lines = super::items(&value["lines"]).to_vec();
                    cached_ocr
                        .entry(text(&value["libraryBookId"]).into())
                        .or_default()
                        .insert(page as usize, lines);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(Self {
            main,
            files,
            open: None,
            params: HashMap::new(),
            cached_ocr,
        })
    }

    pub fn resolve(&mut self, book: &str, entry: &Value, fallback: &Value) -> Option<Resolved> {
        if self.open.as_ref().is_none_or(|(id, _)| id != book) {
            let (path, format) = self.files.get(book)?;
            self.params.clear();
            self.open = Some((
                book.into(),
                match format {
                    BookFormat::Pdf => Body::Pdf(crate::pdf::open(path, self.main).ok()?),
                    BookFormat::Epub => Body::Epub(crate::epub::Publication::open(path).ok()?),
                },
            ));
        }
        let (_, document) = self.open.as_mut()?;
        let loc = first(
            text(&entry["sourceLocation"]),
            text(&fallback["sourceLocation"]),
        );
        let quote = first(text(&entry["quote"]), text(&fallback["quote"]));
        let raw = first(
            text(&entry["rawQuote"]),
            first(text(&fallback["rawQuote"]), quote),
        );
        let mut anchor = Anchor {
            page: 0,
            start: 0,
            len: quote.encode_utf16().count().max(1),
            quote: quote.into(),
            rects: Vec::new(),
        };
        match document {
            Body::Pdf(pdf) => {
                let page = loc
                    .strip_prefix("pdf:")
                    .and_then(|v| v.split(['#', ':']).next())
                    .and_then(|s| s.parse::<usize>().ok())
                    .or_else(|| entry["page"].as_u64().map(|p| p as usize + 1))?
                    .checked_sub(1)?;
                let view = unsafe { pdf.pageAtIndex(page) }?;
                anchor.page = page;
                let rectangles = entry["rects"]
                    .as_array()
                    .or_else(|| fallback["rects"].as_array());
                if let Some(rectangles) = rectangles {
                    anchor.rects = rectangles
                        .iter()
                        .filter_map(|v| project(&view, v))
                        .collect();
                    if !anchor.rects.is_empty() {
                        return Some(Resolved {
                            anchor,
                            quality: "pdf_saved_geometry",
                        });
                    }
                }
                if quote.is_empty() {
                    return Some(Resolved {
                        anchor,
                        quality: "page_only",
                    });
                }
                let page_text = self.params.entry(page).or_insert_with(|| {
                    IndexedText::new(
                        unsafe { view.string() }
                            .map(|s| s.to_string())
                            .unwrap_or_default(),
                    )
                });
                if let Some((start, len, _)) = page_text.find(raw).or_else(|| page_text.find(quote))
                {
                    if let Some(selection) =
                        unsafe { view.selectionForRange(NSRange::new(start, len)) }
                    {
                        anchor.rects = unsafe { selection.selectionsByLine() }
                            .iter()
                            .filter_map(|row| {
                                let rect = PageRect::from_rect(unsafe { row.boundsForPage(&view) });
                                rect.valid().then_some(rect)
                            })
                            .collect();
                        if !anchor.rects.is_empty() {
                            anchor.start = start;
                            anchor.len = len;
                            return Some(Resolved {
                                anchor,
                                quality: "pdf_matched_text",
                            });
                        }
                    }
                }
                let old_book = first(
                    text(&entry["libraryBookId"]),
                    text(&fallback["libraryBookId"]),
                );
                if let Some(lines) = self.cached_ocr.get(old_book).and_then(|v| v.get(&page)) {
                    anchor.rects = ocr_rects(&view, lines, raw, quote);
                    if !anchor.rects.is_empty() {
                        return Some(Resolved {
                            anchor,
                            quality: "pdf_ocr_matched_lines",
                        });
                    }
                }
                Some(Resolved {
                    anchor,
                    quality: "page_only",
                })
            }
            Body::Epub(epub) => {
                let chapter = epub.section_from_cfi(loc)?;
                anchor.page = chapter;
                let chapter_text = self.params.entry(chapter).or_insert_with(|| {
                    IndexedText::new(
                        epub.chapter_text(chapter)
                            .map(|c| c.text)
                            .unwrap_or_default(),
                    )
                });
                if let Some((start, len, exact)) =
                    chapter_text.find(raw).or_else(|| chapter_text.find(quote))
                {
                    anchor.start = start;
                    anchor.len = len;
                    anchor.quote = exact.into();
                    return Some(Resolved {
                        anchor,
                        quality: "epub_matched_text",
                    });
                }
                Some(Resolved {
                    anchor,
                    quality: "chapter_only",
                })
            }
        }
    }
}

fn ocr_rects(page: &PDFPage, lines: &[Value], raw: &str, quote: &str) -> Vec<PageRect> {
    let mut combined = String::new();
    let ranges = lines
        .iter()
        .map(|line| {
            let start = combined.encode_utf16().count();
            combined.push_str(text(&line["text"]));
            let end = combined.encode_utf16().count();
            combined.push('\n');
            (start, end, line)
        })
        .collect::<Vec<_>>();
    let indexed = IndexedText::new(combined);
    let Some((start, len, _)) = indexed.find(raw).or_else(|| indexed.find(quote)) else {
        return Vec::new();
    };
    ranges
        .into_iter()
        .filter(|(a, b, _)| *a < start + len && *b > start)
        .filter_map(|(_, _, line)| {
            let (x, y, r, b) = (
                line["x0"].as_f64()?,
                line["y0"].as_f64()?,
                line["x1"].as_f64()?,
                line["y1"].as_f64()?,
            );
            normalized_rect(page, x, y, r - x, b - y)
        })
        .collect()
}

fn project(page: &PDFPage, value: &Value) -> Option<PageRect> {
    let x = value["x"].as_f64()?;
    let y = value["y"].as_f64()?;
    let w = value["width"].as_f64()?;
    let h = value["height"].as_f64()?;
    normalized_rect(page, x, y, w, h)
}

fn normalized_rect(page: &PDFPage, x: f64, y: f64, w: f64, h: f64) -> Option<PageRect> {
    if [x, y, w, h].into_iter().any(|v| !(0.0..=1.01).contains(&v))
        || w <= 0.0
        || h <= 0.0
        || x + w > 1.021
        || y + h > 1.021
    {
        return None;
    }
    let bounds = unsafe { page.boundsForBox(PDFDisplayBox::CropBox) };
    let rect = PageRect::from_rect(CGRect::new(
        CGPoint::new(
            bounds.origin.x + x * bounds.size.width,
            bounds.origin.y + (1.0 - y - h) * bounds.size.height,
        ),
        CGSize::new(w * bounds.size.width, h * bounds.size.height),
    ));
    rect.valid().then_some(rect)
}

struct IndexedText {
    original: String,
    searchable: String,
    positions: Vec<(usize, usize, usize)>,
}

fn significant(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '\u{00ad}' | '\u{200b}' | '\u{feff}')
}

impl IndexedText {
    fn new(original: String) -> Self {
        let mut searchable = String::new();
        let mut positions = Vec::new();
        let mut offset = 0;
        for (byte, c) in original.char_indices() {
            if significant(c) {
                positions.push((searchable.len(), byte, offset));
                searchable.push(c);
            }
            offset += c.len_utf16();
        }
        Self {
            original,
            searchable,
            positions,
        }
    }
    fn find(&self, quote: &str) -> Option<(usize, usize, &str)> {
        let q: String = quote.chars().filter(|&c| significant(c)).collect();
        if q.is_empty() {
            return None;
        }
        let mut found = self.searchable.match_indices(&q);
        let (begin, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        let first = self.positions.binary_search_by_key(&begin, |v| v.0).ok()?;
        let last = self
            .positions
            .partition_point(|v| v.0 < begin + q.len())
            .checked_sub(1)?;
        let (_, byte, start) = self.positions[first];
        let (_, end, end_utf16) = self.positions[last];
        let final_c = self.original[end..].chars().next()?;
        Some((
            start,
            end_utf16 + final_c.len_utf16() - start,
            &self.original[byte..end + final_c.len_utf8()],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::IndexedText;

    #[test]
    fn resolves_old_whitespace_without_shifting_utf16_offsets() {
        let book = IndexedText::new(
            "🙂正文
里的 字句"
                .into(),
        );
        assert_eq!(
            book.find("文里的字"),
            Some((
                3,
                6,
                "文
里的 字"
            ))
        );
    }

    #[test]
    fn repeated_passages_are_not_guessed() {
        let book = IndexedText::new("标题相同。后文标题相同。".into());
        assert!(book.find("标题相同").is_none());
    }
}
