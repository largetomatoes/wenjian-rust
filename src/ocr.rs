use crate::store::{Anchor, Result};
use objc2::{
    AnyThread, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGAffineTransformInvert, CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace,
    CGContext, CGImage, CGPDFBox, CGPDFDocument, CGPDFPage, CGRectApplyAffineTransform,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString, NSURL};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRectangleObservation, VNRequest,
    VNRequestTextRecognitionLevel,
};
use std::path::Path;

mod offline;

pub use crate::ocr_data::{CACHE_REVISION, OcrPage, PageRect};
use crate::ocr_data::{Glyph, Line};
const MAX_LINES: usize = 2000;
const MAX_GLYPHS: usize = 8000;
const MAX_EDGE: f64 = 2100.0;

impl PageRect {
    pub fn rect(self) -> CGRect {
        CGRect::new(
            CGPoint::new(self.x, self.y),
            CGSize::new(self.width, self.height),
        )
    }

    pub(crate) fn from_rect(rect: CGRect) -> Self {
        Self {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    fn distance(self, point: CGPoint) -> f64 {
        let dx = (self.x - point.x)
            .max(point.x - self.x - self.width)
            .max(0.0);
        let dy = (self.y - point.y)
            .max(point.y - self.y - self.height)
            .max(0.0);
        dx * dx + dy * dy
    }

    pub fn union(self, other: Self) -> Self {
        let left = self.x.min(other.x);
        let bottom = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let top = (self.y + self.height).max(other.y + other.height);
        Self {
            x: left,
            y: bottom,
            width: right - left,
            height: top - bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Vision,
    Offline,
}

impl Engine {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "vision" => Some(Self::Vision),
            "offline" => Some(Self::Offline),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Vision => "vision",
            Self::Offline => "offline",
        }
    }

    pub fn offline_available() -> bool {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            offline::bundle_paths().is_ok_and(|(library, models)| {
                library.is_file()
                    && ["chi_sim.traineddata", "eng.traineddata"]
                        .iter()
                        .all(|name| models.join(name).is_file())
            })
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    line: usize,
    glyph: usize,
}

impl OcrPage {
    pub fn hit(&self, point: CGPoint) -> Option<Cursor> {
        let (line, text) = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.bounds.distance(point) <= 9.0)
            .min_by(|(_, a), (_, b)| {
                a.bounds
                    .distance(point)
                    .total_cmp(&b.bounds.distance(point))
            })?;
        let (glyph, _) = text.glyphs.iter().enumerate().min_by(|(_, a), (_, b)| {
            let da = center_distance(a.bounds, point);
            let db = center_distance(b.bounds, point);
            da.total_cmp(&db)
        })?;
        Some(Cursor { line, glyph })
    }

    pub fn anchor(&self, page: usize, a: Cursor, b: Cursor) -> Option<Anchor> {
        let (start, end) = (a.min(b), a.max(b));
        if end.line - start.line >= 180 {
            return None;
        }
        let first = self.lines.get(start.line)?.horizontal;
        let last = self.lines.get(end.line)?.horizontal;
        if !same_column(first, last) {
            return None;
        }
        let mut rects = Vec::new();
        let mut text = Vec::new();
        for index in start.line..=end.line {
            let line = self.lines.get(index)?;
            if index > start.line
                && index < end.line
                && !same_column(line.horizontal, first)
                && !same_column(line.horizontal, last)
            {
                continue;
            }
            let from = if index == start.line { start.glyph } else { 0 };
            let until = if index == end.line {
                end.glyph + 1
            } else {
                line.glyphs.len()
            };
            let glyphs = line.glyphs.get(from..until)?;
            let first = glyphs.first()?;
            let last = glyphs.last()?;
            let content = line.text.get(first.start..last.end)?;
            let bounds = glyphs
                .iter()
                .map(|glyph| glyph.bounds)
                .reduce(PageRect::union)?;
            text.push(content);
            rects.push(bounds);
        }
        let quote = text.join("\n");
        let len = quote.encode_utf16().count();
        if quote.trim().is_empty() {
            return None;
        }
        Some(Anchor {
            page,
            start: 0,
            len,
            quote,
            rects,
        })
    }

    pub fn search(&self, page: usize, needle: &NSString, limit: usize) -> Vec<crate::search::Hit> {
        let mut hits = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let body = NSString::from_str(&line.text);
            for range in crate::search::ranges(&body, needle) {
                let start = body.substringToIndex(range.location).to_string().len();
                let end = start + body.substringWithRange(range).to_string().len();
                let first = line.glyphs.iter().position(|glyph| glyph.end > start);
                let last = line.glyphs.iter().rposition(|glyph| glyph.start < end);
                let (Some(first), Some(last)) = (first, last) else {
                    continue;
                };
                if first > last {
                    continue;
                }
                let Some(anchor) = self.anchor(
                    page,
                    Cursor {
                        line: index,
                        glyph: first,
                    },
                    Cursor {
                        line: index,
                        glyph: last,
                    },
                ) else {
                    continue;
                };
                hits.push(crate::search::Hit {
                    anchor,
                    context: crate::search::context(&body, range),
                });
                if hits.len() >= limit {
                    return hits;
                }
            }
        }
        hits
    }

    pub(crate) fn rehearsal_line(&self, known_text: &str) -> Option<(PageRect, PageRect)> {
        let line = self
            .lines
            .iter()
            .find(|line| line.text.contains(known_text))?;
        Some((line.glyphs.first()?.bounds, line.glyphs.last()?.bounds))
    }
}

fn same_column(a: [f64; 2], b: [f64; 2]) -> bool {
    a[0].max(b[0]) <= a[1].min(b[1]) + 0.025
}

fn center_distance(rect: PageRect, p: CGPoint) -> f64 {
    let x = rect.x + rect.width / 2.0 - p.x;
    let y = rect.y + rect.height / 2.0 - p.y;
    x * x + y * y
}

pub fn recognize(path: &Path, page_number: usize, engine: Engine) -> Result<OcrPage> {
    let pdf = open_source(path)?;
    recognize_page(&pdf, page_number, engine)
}

pub(crate) fn open_source(path: &Path) -> Result<CFRetained<CGPDFDocument>> {
    trace("opening page");
    let url = NSURL::fileURLWithPath(&NSString::from_str(
        path.to_str().ok_or("书籍路径无法读取。")?,
    ));
    let pdf = CGPDFDocument::with_url(Some(url.as_ref())).ok_or("无法读取扫描页。")?;
    trace("PDF opened");
    Ok(pdf)
}

pub(crate) fn recognize_page(
    pdf: &CGPDFDocument,
    page_number: usize,
    engine: Engine,
) -> Result<OcrPage> {
    autoreleasepool(|_| {
        // Limit image allocation before asking Vision to detect lines.
        let page = CGPDFDocument::page(Some(pdf), page_number + 1).ok_or("找不到扫描页。")?;
        let crop = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
        let (mut width, mut height) = (crop.size.width, crop.size.height);
        if CGPDFPage::rotation_angle(Some(&page)).rem_euclid(180) == 90 {
            std::mem::swap(&mut width, &mut height);
        }
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            return Err("扫描页尺寸无效。".into());
        }
        let ratio = MAX_EDGE / width.max(height);
        let w = (width * ratio).ceil() as usize;
        let h = (height * ratio).ceil() as usize;
        let canvas = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64));
        let gray = CGColorSpace::new_device_gray().ok_or("无法初始化图像色彩空间。")?;
        let context =
            unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, Some(&gray), 0) }
                .ok_or("无法分配扫描页图像。")?;
        CGContext::set_gray_fill_color(Some(&context), 1.0, 1.0);
        CGContext::fill_rect(Some(&context), canvas);
        let transform =
            CGPDFPage::drawing_transform(Some(&page), CGPDFBox::CropBox, canvas, 0, true);
        let inverse = CGAffineTransformInvert(transform);
        CGContext::concat_ctm(Some(&context), transform);
        trace("drawing PDF page");
        CGContext::draw_pdf_page(Some(&context), Some(&page));
        let to_page = |normalized: PageRect| {
            let box_pixels = CGRect::new(
                CGPoint::new(normalized.x * w as f64, normalized.y * h as f64),
                CGSize::new(normalized.width * w as f64, normalized.height * h as f64),
            );
            PageRect::from_rect(CGRectApplyAffineTransform(box_pixels, inverse))
        };
        if engine == Engine::Offline {
            return offline::recognize(&context, w, h, to_page);
        }
        let image = CGBitmapContextCreateImage(Some(&context)).ok_or("无法生成扫描页图像。")?;

        detect_text(&image, to_page)
    })
}

fn detect_text(image: &CGImage, to_page: impl Fn(PageRect) -> PageRect) -> Result<OcrPage> {
    trace("raster ready");
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(false);
    let supported = unsafe { request.supportedRecognitionLanguagesAndReturnError() }
        .map_err(|e| e.localizedDescription().to_string())?;
    let languages: Vec<_> = ["zh-Hans", "en-US"]
        .into_iter()
        .map(NSString::from_str)
        .filter(|language| supported.to_vec().iter().any(|item| item == language))
        .collect();
    if !languages.is_empty() {
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&languages));
    }
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            image,
            &NSDictionary::<NSString, AnyObject>::new(),
        )
    };
    trace("performing Vision request");
    let base: &VNRequest = &request;
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|e| e.localizedDescription().to_string())?;

    trace("Vision results ready");
    let mut recognized = Vec::new();
    let mut count = 0;
    for item in request
        .results()
        .map(|results| results.to_vec())
        .unwrap_or_default()
        .into_iter()
        .take(MAX_LINES)
    {
        let Some(word) = item.topCandidates(1).to_vec().into_iter().next() else {
            continue;
        };
        let content = word.string();
        let text = content.to_string();
        if text.trim().is_empty()
            || content.length() > 2048
            || count + text.chars().count() > MAX_GLYPHS
        {
            continue;
        }
        let normalized = PageRect::from_rect(unsafe { item.boundingBox() });
        if !normalized.valid() {
            continue;
        }
        let mut spans = Vec::new();
        let mut index = 0;
        let mut byte = 0;
        while index < content.length() {
            let range = content.rangeOfComposedCharacterSequenceAtIndex(index);
            if range.length == 0 || range.location != index {
                break;
            }
            let part = content.substringWithRange(range).to_string();
            let found: Option<Retained<VNRectangleObservation>> = unsafe {
                msg_send![&*word, boundingBoxForRange: range, error: std::ptr::null_mut::<*mut NSError>()]
            };
            let bounds = found
                .map(|value| PageRect::from_rect(unsafe { value.boundingBox() }))
                .filter(|b| b.valid());
            spans.push((byte, byte + part.len(), bounds));
            index += range.length;
            byte += part.len();
        }
        if spans.is_empty() || byte != text.len() {
            continue;
        }
        // Vision can report one word box for several characters. Divide only
        // those identical positions rather than guessing across the whole line.
        fill_shared_boxes(&mut spans, normalized);
        let glyphs: Vec<_> = spans
            .into_iter()
            .filter_map(|(start, end, bounds)| {
                let bounds = to_page(bounds?);
                bounds.valid().then_some(Glyph { start, end, bounds })
            })
            .collect();
        let bounds = to_page(normalized);
        if !glyphs.is_empty() && bounds.valid() {
            count += glyphs.len();
            let horizontal = [normalized.x, normalized.x + normalized.width];
            recognized.push((
                normalized,
                Line {
                    text,
                    bounds,
                    horizontal,
                    glyphs,
                },
            ));
        }
    }
    trace("positions mapped");
    Ok(finish(recognized))
}

fn gray_pgm(bytes: &[u8]) -> Result<(usize, usize, &[u8])> {
    let header = bytes.get(..bytes.len().min(80)).unwrap_or_default();
    let mut lines = header.splitn(4, |byte| *byte == b'\n');
    if lines.next() != Some(b"P5") {
        return Err("识别图像格式不正确。".into());
    }
    let dimensions = lines.next().ok_or("识别图像尺寸缺失。")?;
    let (width, height) = std::str::from_utf8(dimensions)?
        .split_once(' ')
        .ok_or("识别图像尺寸不正确。")?;
    let width = width.parse::<usize>()?;
    let height = height.parse::<usize>()?;
    if width > 5000 || height > 5000 {
        return Err("识别图像尺寸超限。".into());
    }
    let size = width
        .checked_mul(height)
        .filter(|size| (1..=12_000_000).contains(size))
        .ok_or("识别图像尺寸超限。")?;
    if lines.next() != Some(b"255") {
        return Err("识别图像需要 8 位灰度。".into());
    }
    let start = 3 + dimensions.len() + 1 + 4;
    let pixels = bytes
        .get(start..)
        .filter(|pixels| pixels.len() == size)
        .ok_or("识别图像数据不完整。")?;
    Ok((width, height, pixels))
}

pub fn recognize_browser_image(bytes: &[u8]) -> Result<serde_json::Value> {
    let (width, height, source) = gray_pgm(bytes)?;
    autoreleasepool(|_| {
        let gray = CGColorSpace::new_device_gray().ok_or("无法初始化图像色彩空间。")?;
        let mut pixels = source.to_vec();
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width,
                height,
                8,
                width,
                Some(&gray),
                0,
            )
        }
        .ok_or("无法分配扫描页图像。")?;
        let image = CGBitmapContextCreateImage(Some(&context)).ok_or("无法生成扫描页图像。")?;
        let recognized = detect_text(&image, |position| position)?;
        let box_json = |text: &str, bounds: PageRect| {
            serde_json::json!({
                "text": text,
                "x0": bounds.x,
                "y0": 1.0 - bounds.y - bounds.height,
                "x1": bounds.x + bounds.width,
                "y1": 1.0 - bounds.y,
            })
        };
        let lines: Vec<_> = recognized
            .lines
            .into_iter()
            .map(|line| {
                let characters: Vec<_> = line
                    .glyphs
                    .iter()
                    .filter_map(|glyph| {
                        line.text
                            .get(glyph.start..glyph.end)
                            .map(|text| box_json(text, glyph.bounds))
                    })
                    .collect();
                let mut result = box_json(&line.text, line.bounds);
                result["characters"] = serde_json::Value::Array(characters);
                result
            })
            .collect();
        Ok(serde_json::json!({"engine":"macOS Vision","lines":lines}))
    })
}

fn finish(mut recognized: Vec<(PageRect, Line)>) -> OcrPage {
    recognized.sort_by(|(a, _), (b, _)| {
        let ay = ((a.y + a.height / 2.0) * 150.0).round();
        let by = ((b.y + b.height / 2.0) * 150.0).round();
        by.total_cmp(&ay).then(a.x.total_cmp(&b.x))
    });
    OcrPage {
        revision: CACHE_REVISION,
        lines: recognized.into_iter().map(|(_, line)| line).collect(),
    }
}

fn fill_shared_boxes(spans: &mut [(usize, usize, Option<PageRect>)], line: PageRect) {
    let mut start = 0;
    let count = spans.len() as f64;
    while start < spans.len() {
        let original = spans[start].2;
        let mut end = start + 1;
        while end < spans.len() && spans[end].2 == original {
            end += 1;
        }
        if let Some(rect) = original {
            if end - start > 1 {
                let width = rect.width / (end - start) as f64;
                for (index, span) in spans[start..end].iter_mut().enumerate() {
                    span.2 = Some(PageRect {
                        x: rect.x + index as f64 * width,
                        width,
                        ..rect
                    });
                }
            }
        } else {
            let unit = line.width / count;
            for (offset, span) in spans[start..end].iter_mut().enumerate() {
                span.2 = Some(PageRect {
                    x: line.x + (start + offset) as f64 * unit,
                    width: unit,
                    ..line
                });
            }
        }
        start = end;
    }
}

fn trace(stage: &str) {
    if std::env::var_os("WENJIAN_OCR_TRACE").is_some() {
        eprintln!("OCR {stage}");
    }
}
