use crate::store::Result;
use percent_encoding::percent_decode_str;
use roxmltree::Document;
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::str;
use zip::ZipArchive;

const META_LIMIT: u64 = 2 * 1024 * 1024;
const CHAPTER_LIMIT: u64 = 3 * 1024 * 1024;
const MAX_CHAPTERS: usize = 5000;
const MAX_TEXT: usize = 1_500_000;
const IMAGE_LIMIT: u64 = 6 * 1024 * 1024;
const CHAPTER_IMAGES_LIMIT: u64 = 20 * 1024 * 1024;
const MAX_IMAGES: usize = 16;
pub(crate) const MAX_PAGE_MARKS: usize = 30_000;

#[derive(Clone)]
pub struct ChapterInfo {
    path: String,
    pub title: String,
}

#[derive(Clone)]
pub struct TocEntry {
    pub title: String,
    pub chapter: usize,
    pub fragment: Option<String>,
    pub depth: usize,
}

pub struct PageLink {
    pub label: String,
    pub chapter: usize,
    pub fragment: Option<String>,
}

impl PageLink {
    fn resolve(
        base: &str,
        href: &str,
        paths: &HashMap<String, usize>,
        label: String,
    ) -> Option<Self> {
        let (path, fragment) = resolve(base, href)?;
        if label.is_empty()
            || (fragment.is_none()
                && href
                    .split_once('#')
                    .is_some_and(|(_, suffix)| !suffix.is_empty()))
        {
            return None;
        }
        Some(Self {
            label,
            chapter: *paths.get(&path)?,
            fragment,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Text,
    Heading,
    Bold,
    Italic,
    Code,
}

pub struct Run {
    pub start: usize,
    pub len: usize,
    pub style: Style,
}

#[derive(Clone, Copy)]
pub enum ParagraphKind {
    Heading,
    Indented,
    Quote,
}

pub struct Paragraph {
    pub start: usize,
    pub len: usize,
    pub kind: ParagraphKind,
}

pub struct Illustration {
    pub start: usize,
    pub len: usize,
    pub label: String,
    pub bytes: Vec<u8>,
}

pub struct Footnote {
    pub start: usize,
    pub len: usize,
    pub leading_break: bool,
    pub text: String,
}

struct ImageSource {
    start: usize,
    len: usize,
    label: String,
    href: String,
}

#[derive(Default)]
pub struct Chapter {
    pub text: String,
    pub runs: Vec<Run>,
    pub paragraphs: Vec<Paragraph>,
    pub fragments: HashMap<String, usize>,
    pub illustrations: Vec<Illustration>,
    pub footnotes: Vec<Footnote>,
    pub link_notes: Vec<Footnote>,
    references: Vec<(usize, usize, String, bool)>,
    pub page_breaks: Vec<(String, usize)>,
    image_sources: Vec<ImageSource>,
    offset: usize,
    pending_space: bool,
    trailing_newlines: usize,
}

#[derive(Debug)]
pub(crate) struct EmptySection;

impl std::fmt::Display for EmptySection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("这章没有可显示的内容。")
    }
}

impl std::error::Error for EmptySection {}

pub struct Publication {
    archive: ZipArchive<File>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub chapters: Vec<ChapterInfo>,
    pub toc: Vec<TocEntry>,
    pub page_links: Vec<PageLink>,
    spine_sections: Vec<Option<usize>>,
}

struct Resource {
    path: String,
    kind: String,
    nav: bool,
}

impl Publication {
    pub fn open(file: &Path) -> Result<Self> {
        let reader = File::open(file)?;
        if reader.metadata()?.len() > 700 * 1024 * 1024 {
            return Err("这本 EPUB 超过当前版本的书籍大小上限。".into());
        }
        let mut archive = ZipArchive::new(reader).map_err(|_| "无法读取 EPUB 文件容器。")?;
        if archive.len() > 50_000 {
            return Err("这本 EPUB 包含过多文件。".into());
        }
        let marker = read_entry(&mut archive, "mimetype", 128)?;
        if marker.trim() != "application/epub+zip" {
            return Err("这个 ZIP 不是有效的 EPUB。".into());
        }
        let container = read_entry(&mut archive, "META-INF/container.xml", META_LIMIT)?;
        let container = Document::parse(&container)?;
        let root = container
            .descendants()
            .find(|node| {
                node.has_tag_name("rootfile")
                    && node.attribute("media-type") == Some("application/oebps-package+xml")
            })
            .and_then(|node| node.attribute("full-path"))
            .ok_or("EPUB 缺少书籍清单。")?;
        let (root, _) = resolve("", root).ok_or("EPUB 书籍清单路径无效。")?;
        let package_xml = read_entry(&mut archive, &root, META_LIMIT)?;
        let package = Document::parse(&package_xml)?;
        let title = package
            .descendants()
            .find(|node| node.has_tag_name("title"))
            .and_then(|node| node.text())
            .map(clean_label)
            .filter(|value| !value.is_empty());
        let creators: Vec<_> = package
            .descendants()
            .find(|node| node.has_tag_name("metadata"))
            .into_iter()
            .flat_map(|node| node.children())
            .filter(|node| node.has_tag_name("creator"))
            .filter_map(|node| node.text())
            .map(clean_label)
            .filter(|value| !value.is_empty())
            .collect();
        let author = (!creators.is_empty()).then(|| creators.join("、"));
        let manifest = package
            .descendants()
            .find(|node| node.has_tag_name("manifest"))
            .ok_or("EPUB 缺少资源清单。")?;
        let items: HashMap<_, _> = manifest
            .children()
            .filter_map(|node| {
                if !node.has_tag_name("item") {
                    return None;
                }
                let id = node.attribute("id")?;
                let (path, _) = resolve(&root, node.attribute("href")?)?;
                let kind = node.attribute("media-type").unwrap_or_default().to_owned();
                let nav = node
                    .attribute("properties")
                    .unwrap_or_default()
                    .split_whitespace()
                    .any(|p| p == "nav");
                Some((id, Resource { path, kind, nav }))
            })
            .collect();
        let spine = package
            .descendants()
            .find(|node| node.has_tag_name("spine"))
            .ok_or("EPUB 缺少章节顺序。")?;
        let mut chapters = Vec::new();
        let mut spine_sections = Vec::new();
        for entry in spine.children().filter(|node| node.has_tag_name("itemref")) {
            if entry.attribute("linear") == Some("no") {
                spine_sections.push(None);
                continue;
            }
            if chapters.len() == MAX_CHAPTERS {
                return Err("这本 EPUB 包含过多章节。".into());
            }
            let item = entry
                .attribute("idref")
                .and_then(|id| items.get(id))
                .ok_or("EPUB 章节文件路径缺失。")?;
            if !matches!(item.kind.as_str(), "application/xhtml+xml" | "text/html") {
                spine_sections.push(None);
                continue;
            }
            spine_sections.push(Some(chapters.len()));
            chapters.push(ChapterInfo {
                path: item.path.clone(),
                title: format!("第 {} 节", chapters.len() + 1),
            });
        }
        if chapters.is_empty() {
            return Err("这本 EPUB 没有本版本可排版的正文。".into());
        }
        let paths: HashMap<_, _> = chapters
            .iter()
            .enumerate()
            .map(|(index, chapter)| (chapter.path.clone(), index))
            .collect();
        let (mut toc, mut page_links) = (Vec::new(), Vec::new());
        if let Some(nav) = items.values().find(|item| item.nav) {
            if let Ok(xml) = read_entry(&mut archive, &nav.path, META_LIMIT) {
                (toc, page_links) = read_nav(&xml, &nav.path, &paths);
            }
        }
        if (toc.is_empty() || page_links.is_empty())
            && let Some(ncx) = spine.attribute("toc").and_then(|id| items.get(id)).or_else(|| {
                // Some EPUB 2 publishers omit the spine toc attribute.
                let mut candidates = items.values().filter(|item| item.kind == "application/x-dtbncx+xml");
                let only = candidates.next()?;
                candidates.next().is_none().then_some(only)
            })
            && let Ok(xml) = read_entry(&mut archive, &ncx.path, META_LIMIT)
        {
            let (ncx_toc, ncx_pages) = read_ncx(&xml, &ncx.path, &paths);
            if toc.is_empty() {
                toc = ncx_toc;
            }
            if page_links.is_empty() {
                page_links = ncx_pages;
            }
        }
        let mut known = HashSet::new();
        for entry in &toc {
            if known.insert(entry.chapter) {
                chapters[entry.chapter].title = entry.title.clone();
            }
        }
        if toc.is_empty() {
            toc = chapters
                .iter()
                .enumerate()
                .map(|(chapter, info)| TocEntry {
                    title: info.title.clone(),
                    chapter,
                    fragment: None,
                    depth: 0,
                })
                .collect();
        }
        Ok(Self {
            archive,
            title,
            author,
            chapters,
            toc,
            page_links,
            spine_sections,
        })
    }

    pub(crate) fn section_from_cfi(&self, cfi: &str) -> Option<usize> {
        let path = cfi.strip_prefix("epubcfi(")?.split_once('!')?.0;
        let step = path
            .rsplit('/')
            .next()?
            .split('[')
            .next()?
            .parse::<usize>()
            .ok()?;
        let spine_index = step.checked_div(2)?.checked_sub(1)?;
        if step % 2 != 0 {
            return None;
        }
        self.spine_sections.get(spine_index).copied().flatten()
    }

    // Keep the spine intact: bookmarks, marks and printed page labels use
    // original chapter numbers. Only sequential navigation skips blank dividers.
    pub fn reading_chapter(&mut self, mut index: usize, direction: isize)
        -> Result<Option<(usize, Chapter)>>
    {
        for _ in 0..32 {
            if index >= self.chapters.len() {
                return if direction == 0 { Err("无法找到这一章节。".into()) } else { Ok(None) };
            }
            match self.chapter(index) {
                Ok(chapter) => return Ok(Some((index, chapter))),
                Err(error) if direction != 0 && error.is::<EmptySection>() => {
                    let Some(next) = index.checked_add_signed(direction.signum()) else {
                        return Ok(None);
                    };
                    index = next;
                }
                Err(error) => return Err(error),
            }
        }
        Err("连续空白章节过多，请从目录选择正文。".into())
    }

    pub fn opening_chapter(&mut self, index: usize) -> Result<(usize, Chapter)> {
        let index = index.min(self.chapters.len() - 1);
        if let Some(chapter) = self.reading_chapter(index, 1)? {
            return Ok(chapter);
        }
        if index > 0 && let Some(chapter) = self.reading_chapter(index - 1, -1)? {
            return Ok(chapter);
        }
        Err(EmptySection.into())
    }

    pub fn current_entry(&self, chapter: usize, fragments: &HashMap<String, usize>, at: usize)
        -> Option<usize>
    {
        self.toc.iter().enumerate()
            .filter(|(_, entry)| entry.chapter == chapter)
            .filter_map(|(i, entry)| {
                let position = match &entry.fragment {
                    Some(id) => *fragments.get(id)?,
                    None => 0,
                };
                (position <= at).then_some((position, i))
            })
            .max().map(|(_, i)| i)
    }

    pub fn current_title(&self, chapter: usize, fragments: &HashMap<String, usize>, at: usize) -> &str {
        self.current_entry(chapter, fragments, at)
            .map_or(self.chapters[chapter].title.as_str(), |i| self.toc[i].title.as_str())
    }

    pub fn chapter(&mut self, index: usize) -> Result<Chapter> {
        let mut output = self.chapter_text(index)?;
        let mut remaining = CHAPTER_IMAGES_LIMIT;
        let base = &self.chapters[index].path;
        // Resolve only visible chapters. Indexing/search never needs to inflate remote note files.
        let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
        for (start, len, href, explicit) in std::mem::take(&mut output.references) {
            if let Some((path, Some(id))) = resolve(base, &href) {
                groups
                    .entry(path)
                    .or_default()
                    .push((start, len, id, explicit));
            }
        }
        let mut budget = 6 * 1024 * 1024;
        for (path, refs) in groups.into_iter().take(12) {
            let Ok(input) = read_entry(&mut self.archive, &path, budget.min(CHAPTER_LIMIT)) else {
                continue;
            };
            budget = budget.saturating_sub(input.len() as u64);
            resolve_notes(&mut output, &Html::parse_document(&input), refs);
            if budget == 0 {
                break;
            }
        }
        for source in std::mem::take(&mut output.image_sources) {
            let Some((path, _)) = resolve(base, &source.href) else {
                continue;
            };
            if remaining == 0 {
                break;
            }
            let Ok(bytes) = read_bytes(&mut self.archive, &path, remaining.min(IMAGE_LIMIT)) else {
                continue;
            };
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && !bytes.starts_with(b"\xff\xd8\xff")
                && !bytes.starts_with(b"GIF87a")
                && !bytes.starts_with(b"GIF89a")
            {
                continue;
            }
            remaining -= bytes.len() as u64;
            output.illustrations.push(Illustration {
                start: source.start,
                len: source.len,
                label: source.label,
                bytes,
            });
        }
        Ok(output)
    }

    pub fn chapter_text(&mut self, index: usize) -> Result<Chapter> {
        let info = self.chapters.get(index).ok_or("无法找到这一章节。")?;
        let input = read_entry(&mut self.archive, &info.path, CHAPTER_LIMIT)?;
        let dom = Html::parse_document(&input);
        let selector = Selector::parse("body").expect("static body selector");
        let body = dom.select(&selector).next().ok_or("这章没有正文。")?;
        let mut output = Chapter::default();
        walk(body, Style::Text, &mut output, 0)?;
        if output.text.trim().is_empty() {
            // Some EPUB 2 covers wrap a JPEG in SVG. Use it only on otherwise
            // empty pages so existing text anchors keep their UTF-16 offsets.
            let images = Selector::parse("svg image").expect("static SVG image selector");
            for (href, label) in body
                .select(&images)
                .filter(|image| {
                    !std::iter::once(*image)
                        .chain(image.ancestors().filter_map(ElementRef::wrap))
                        .any(|ancestor| {
                            hidden(ancestor)
                                || matches!(
                                    ancestor.value().name(),
                                    "defs" | "symbol" | "mask" | "pattern"
                                )
                        })
                })
                .filter_map(|image| {
                    // The HTML parser stores xlink:href as a namespaced attribute.
                    let href = image.attr("href").or_else(|| {
                        image
                            .value()
                            .attrs()
                            .find_map(|(name, value)| (name == "href").then_some(value))
                    })?;
                    (href.len() <= 2048 && !href.is_empty() && resolve(&info.path, href).is_some())
                        .then_some((href, image.attr("aria-label")))
                })
                .take(MAX_IMAGES)
            {
                output.add_image(Some(href), label, None);
            }
        }
        if output.text.trim().is_empty() {
            if body.select(&Selector::parse("svg, object, iframe, video, audio, canvas").unwrap()).next().is_some() {
                return Err("本节包含暂不支持的嵌入内容，请从目录打开下一节。".into());
            }
            return Err(EmptySection.into());
        }
        Ok(output)
    }
}

fn read_bytes(archive: &mut ZipArchive<File>, name: &str, cap: u64) -> Result<Vec<u8>> {
    let entry = archive.by_name(name).map_err(|e| match e {
        zip::result::ZipError::UnsupportedArchive(_) => {
            "EPUB 可能受保护，或使用了当前不支持的压缩方式。"
        }
        _ => "EPUB 缺少所需的本地文件。",
    })?;
    if entry.size() > cap || !entry.is_file() {
        return Err("EPUB 文件项超过读取上限或格式无效。".into());
    }
    let mut data = Vec::new();
    entry.take(cap + 1).read_to_end(&mut data)?;
    if data.len() as u64 > cap {
        return Err("EPUB 文件项太大。".into());
    }
    Ok(data)
}

fn read_entry(archive: &mut ZipArchive<File>, name: &str, cap: u64) -> Result<String> {
    let data = read_bytes(archive, name, cap)?;
    if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
        let little = data[0] == 0xff;
        if data.len() % 2 != 0 {
            return Err("EPUB 文档的 UTF-16 编码不完整。".into());
        }
        let chars: Vec<_> = data[2..]
            .chunks_exact(2)
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        return Ok(String::from_utf16(&chars)?);
    }
    Ok(str::from_utf8(&data)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

fn resolve(base: &str, href: &str) -> Option<(String, Option<String>)> {
    let (path, fragment) = href
        .split_once('#')
        .map_or((href, None), |(path, frag)| (path, Some(frag)));
    let path = percent_decode_str(path).decode_utf8().ok()?;
    if path.starts_with('/') || path.contains([':', '\\', '?', '\0']) {
        return None;
    }
    let fragment = fragment
        .and_then(|value| percent_decode_str(value).decode_utf8().ok())
        .map(|value| value.into_owned())
        .filter(|value| !value.is_empty() && value.len() < 1024);
    if path.is_empty() {
        return (!base.is_empty()).then(|| (base.to_owned(), fragment));
    }
    let directory = base.rsplit_once('/').map_or("", |(top, _)| top);
    let mut parts = directory
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name if name.chars().any(char::is_control) => return None,
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| (parts.join("/"), fragment))
}

fn clean_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}

fn read_nav(
    input: &str,
    base: &str,
    paths: &HashMap<String, usize>,
) -> (Vec<TocEntry>, Vec<PageLink>) {
    let doc = Html::parse_document(input);
    let selector = Selector::parse("nav").expect("static nav selector");
    let navs: Vec<_> = doc.select(&selector).collect();
    let is_page_list = |nav: &ElementRef<'_>| {
        has_token(nav.attr("epub:type"), "page-list") || has_token(nav.attr("role"), "doc-pagelist")
    };
    let toc = navs
        .iter()
        .find(|nav| {
            has_token(nav.attr("epub:type"), "toc") || has_token(nav.attr("role"), "doc-toc")
        })
        .or_else(|| navs.iter().find(|nav| !is_page_list(nav)));
    let links = Selector::parse("a[href]").expect("static link selector");
    let toc = toc
        .into_iter()
        .flat_map(|toc| toc.select(&links))
        .take(MAX_CHAPTERS)
        .filter_map(|link| {
            let (path, fragment) = resolve(base, link.attr("href")?)?;
            let chapter = *paths.get(&path)?;
            let title = clean_label(&link.text().collect::<Vec<_>>().join(" "));
            if title.is_empty() {
                return None;
            }
            let depth = link
                .ancestors()
                .filter_map(ElementRef::wrap)
                .filter(|node| node.value().name() == "ol")
                .count()
                .saturating_sub(1)
                .min(5);
            Some(TocEntry {
                title,
                chapter,
                fragment,
                depth,
            })
        })
        .collect();
    let pages = navs
        .iter()
        .find(|nav| is_page_list(nav))
        .into_iter()
        .flat_map(|nav| nav.select(&links))
        .take(MAX_PAGE_MARKS)
        .filter_map(|link| {
            let label = clean_label(&link.text().collect::<Vec<_>>().join(" "));
            PageLink::resolve(base, link.attr("href")?, paths, label)
        })
        .collect();
    (toc, pages)
}

fn read_ncx(
    input: &str,
    base: &str,
    paths: &HashMap<String, usize>,
) -> (Vec<TocEntry>, Vec<PageLink>) {
    // NCX uses a historical public DOCTYPE. Never resolve external entities.
    let Ok(doc) = Document::parse_with_options(
        input,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    ) else {
        return (Vec::new(), Vec::new());
    };
    let toc = doc
        .descendants()
        .filter(|node| node.has_tag_name("navPoint"))
        .take(MAX_CHAPTERS)
        .filter_map(|node| {
            let href = node
                .children()
                .find(|child| child.has_tag_name("content"))?
                .attribute("src")?;
            let (path, fragment) = resolve(base, href)?;
            let chapter = *paths.get(&path)?;
            let text = node
                .children()
                .find(|child| child.has_tag_name("navLabel"))?
                .descendants()
                .find(|child| child.has_tag_name("text"))?
                .text()?;
            let title = clean_label(text);
            let depth = node
                .ancestors()
                .filter(|p| p.has_tag_name("navPoint"))
                .count()
                .saturating_sub(1)
                .min(5);
            Some(TocEntry {
                title,
                chapter,
                fragment,
                depth,
            })
        })
        .collect();
    let pages = doc
        .descendants()
        .filter(|node| {
            node.has_tag_name("pageTarget")
                && node
                    .parent()
                    .is_some_and(|parent| parent.has_tag_name("pageList"))
        })
        .take(MAX_PAGE_MARKS)
        .filter_map(|node| {
            let href = node
                .children()
                .find(|child| child.has_tag_name("content"))?
                .attribute("src")?;
            let label = clean_label(
                node.descendants()
                    .find(|child| child.has_tag_name("text"))
                    .and_then(|text| text.text())
                    .or_else(|| node.attribute("value"))?,
            );
            PageLink::resolve(base, href, paths, label)
        })
        .collect();
    (toc, pages)
}

fn has_token(value: Option<&str>, token: &str) -> bool {
    value.is_some_and(|value| value.split_ascii_whitespace().any(|part| part == token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epub2_page_targets_and_inline_epub3_pages() {
        let paths = HashMap::from([("Text/chapter.xhtml".to_owned(), 0)]);
        let (toc, pages) = read_ncx(
            r#"<ncx><pageList>
                <pageTarget value="2"><content src="chapter.xhtml#start"/></pageTarget>
                <pageTarget value="3"><content src="chapter.xhtml#%FF"/></pageTarget>
                <pageTarget value="4"><content src="https://example.invalid/chapter"/></pageTarget>
            </pageList></ncx>"#,
            "Text/book.ncx",
            &paths,
        );
        assert!(toc.is_empty());
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].label, "2");
        assert_eq!(pages[0].fragment.as_deref(), Some("start"));

        let document = Html::parse_document(
            r#"<body><p>开始🙂<span role="doc-pagebreak" aria-label="17"></span>原文</p></body>"#,
        );
        let body = document
            .select(&Selector::parse("body").unwrap())
            .next()
            .unwrap();
        let mut chapter = Chapter::default();
        walk(body, Style::Text, &mut chapter, 0).unwrap();
        assert_eq!(chapter.text.trim(), "开始🙂原文");
        assert_eq!(chapter.page_breaks, [("17".to_owned(), 4)]);
    }
}

fn hidden(element: ElementRef<'_>) -> bool {
    element.attr("hidden").is_some() || element.attr("aria-hidden") == Some("true")
}

fn walk(element: ElementRef<'_>, inherited: Style, out: &mut Chapter, depth: usize) -> Result<()> {
    if depth > 140 || out.text.len() > MAX_TEXT {
        return Err("这一章的正文结构过大，暂时无法排版。".into());
    }
    let tag = element.value().name();
    if matches!(
        tag,
        "script" | "style" | "head" | "template" | "iframe" | "svg" | "object" | "audio" | "video"
    ) || hidden(element)
    {
        return Ok(());
    }
    let style = match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Style::Heading,
        "b" | "strong" => {
            if inherited == Style::Heading {
                inherited
            } else {
                Style::Bold
            }
        }
        "em" | "i" => Style::Italic,
        "pre" | "code" => Style::Code,
        _ => inherited,
    };
    let block = matches!(
        tag,
        "p" | "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "li"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "figure"
            | "figcaption"
            | "blockquote"
            | "pre"
            | "tr"
            | "dt"
            | "dd"
    );
    if block {
        out.line_break(if matches!(tag, "li" | "tr") { 1 } else { 2 });
    }
    let start = out.offset;
    let start_byte = out.text.len();
    if let Some(id) = element
        .attr("id")
        .or_else(|| element.attr("name"))
        .filter(|id| id.len() < 1024)
    {
        out.fragments.entry(id.to_owned()).or_insert(out.offset);
    }
    if out.page_breaks.len() < MAX_PAGE_MARKS
        && (has_token(element.attr("epub:type"), "pagebreak")
            || has_token(element.attr("role"), "doc-pagebreak"))
    {
        let label = element
            .attr("aria-label")
            .or_else(|| element.attr("title"))
            .map(clean_label)
            .unwrap_or_else(|| clean_label(&element.text().take(24).collect::<Vec<_>>().join(" ")));
        if !label.is_empty() {
            out.page_breaks.push((label, out.offset));
        }
    }
    match tag {
        "br" | "hr" => out.line_break(1),
        "img" => out.add_image(
            element.attr("src"),
            element.attr("alt"),
            element
                .attr("zy-footnote")
                .or_else(|| has_token(element.attr("class"), "zhangyue-footnote").then_some("")),
        ),
        _ => {
            if tag == "li" {
                out.write("• ", style);
            }
            for child in element.children() {
                match child.value() {
                    Node::Text(text) => {
                        if tag == "pre" {
                            out.append(text, style);
                        } else {
                            out.write(text, style);
                        }
                    }
                    Node::Element(_) => {
                        if let Some(child) = ElementRef::wrap(child) {
                            walk(child, style, out, depth + 1)?;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if tag == "a"
        && out.offset > start
        && out.offset - start <= 64
        && out.references.len() < 512
        && let Some(href) = element
            .attr("href")
            .filter(|s| s.contains('#') && s.len() <= 2048)
    {
        let explicit = has_token(element.attr("epub:type"), "noteref")
            || has_token(element.attr("role"), "doc-noteref")
            || element.attr("class").is_some_and(|s| s.contains("noteref"));
        if explicit || out.offset - start <= 12 {
            out.references
                .push((start, out.offset - start, href.to_owned(), explicit));
        }
    }
    if block {
        let kind = match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(ParagraphKind::Heading),
            "blockquote" => Some(ParagraphKind::Quote),
            "p" if out.text[start_byte..]
                .chars()
                .take(32)
                .any(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')) =>
            {
                Some(ParagraphKind::Indented)
            }
            _ => None,
        };
        if let Some(kind) = kind
            && out.offset > start
        {
            out.paragraphs.push(Paragraph {
                start,
                len: out.offset - start,
                kind,
            });
        }
        out.line_break(if matches!(tag, "li" | "tr") { 1 } else { 2 });
    }
    if matches!(tag, "td" | "th") {
        out.pending_space = true;
    }
    Ok(())
}

impl Chapter {
    fn add_image(&mut self, href: Option<&str>, label: Option<&str>, footnote: Option<&str>) {
        let label = label.map(clean_label).filter(|label| !label.is_empty());
        let before = self.offset;
        self.line_break(1);
        let start = self.offset;
        let placeholder = label
            .as_ref()
            .map_or_else(|| "〔图片〕".into(), |label| format!("〔图片：{label}〕"));
        self.write(&placeholder, Style::Italic);
        let len = self.offset - start;
        if let Some(text) = footnote {
            if self.footnotes.len() < MAX_PAGE_MARKS {
                self.footnotes.push(Footnote {
                    start,
                    len,
                    leading_break: before != start,
                    text: text.chars().take(2400).collect(),
                });
            }
        } else if let Some(href) = href.filter(|href| !href.is_empty() && href.len() <= 2048)
            && self.image_sources.len() < MAX_IMAGES
        {
            self.image_sources.push(ImageSource {
                start,
                len,
                label: label.unwrap_or_else(|| "图片".into()),
                href: href.to_owned(),
            });
        }
        self.line_break(1);
    }

    fn append(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let len = text.encode_utf16().count();
        if let Some(last) = self
            .runs
            .last_mut()
            .filter(|run| run.style == style && run.start + run.len == self.offset)
        {
            last.len += len;
        } else {
            self.runs.push(Run {
                start: self.offset,
                len,
                style,
            });
        }
        self.offset += len;
        self.text.push_str(text);
        self.trailing_newlines = text.chars().rev().take_while(|c| *c == '\n').count();
    }

    fn line_break(&mut self, count: usize) {
        self.pending_space = false;
        if !self.text.is_empty() && self.trailing_newlines < count {
            let missing = count - self.trailing_newlines;
            let before = self.trailing_newlines;
            self.append(&"\n\n"[..missing], Style::Text);
            self.trailing_newlines += before;
        }
    }

    fn write(&mut self, text: &str, style: Style) {
        for piece in text.split_inclusive(|c: char| c.is_ascii_whitespace()) {
            let word = piece.trim_end_matches(|c: char| c.is_ascii_whitespace());
            if !word.is_empty() {
                if self.pending_space && self.trailing_newlines == 0 && !self.text.is_empty() {
                    self.append(" ", Style::Text);
                }
                self.pending_space = false;
                self.append(word, style);
            }
            if word.len() < piece.len() {
                self.pending_space = true;
            }
        }
    }
}

// Do not replace the anchor text or renumber the chapter. Stored locations are UTF-16 offsets.
fn resolve_notes(out: &mut Chapter, doc: &Html, refs: Vec<(usize, usize, String, bool)>) {
    let mut wanted = HashMap::<String, Vec<_>>::new();
    for (start, len, id, explicit) in refs {
        wanted.entry(id).or_default().push((start, len, explicit));
    }
    for element in doc.select(&Selector::parse("[id], a[name]").unwrap()) {
        let Some(id) = element.attr("id").or_else(|| element.attr("name")) else {
            continue;
        };
        let Some(links) = wanted.remove(id) else {
            continue;
        };
        let semantic = |e: ElementRef<'_>| {
            ["footnote", "endnote"]
                .iter()
                .any(|k| has_token(e.attr("epub:type"), k))
                || matches!(e.attr("role"), Some("doc-footnote" | "doc-endnote"))
                || e.attr("class").is_some_and(|s| {
                    s.split_whitespace()
                        .any(|w| matches!(w, "footnote" | "endnote"))
                })
        };
        let parent = element
            .ancestors()
            .filter_map(ElementRef::wrap)
            .take(3)
            .find(|p| matches!(p.value().name(), "p" | "li" | "aside") || semantic(*p));
        let note = if matches!(element.value().name(), "a" | "span" | "sup") {
            parent.unwrap_or(element)
        } else {
            element
        };
        let known = semantic(element) || semantic(note);
        if !known && !links.iter().any(|r| r.2) {
            continue;
        }
        let body = note
            .text()
            .flat_map(str::chars)
            .take(4096)
            .collect::<String>();
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        if body.is_empty() {
            continue;
        }
        for (start, len, explicit) in links {
            if known || explicit {
                out.link_notes.push(Footnote {
                    start,
                    len,
                    text: body.clone(),
                    leading_break: false,
                })
            }
        }
        if wanted.is_empty() {
            break;
        }
    }
}
#[test]
fn local_note_links_keep_utf16_offsets_and_ignore_other_links() {
    let doc = Html::parse_document(
        r##"<body><p>字🎵<a epub:type="noteref" href="#n">[1]</a><a href="#c">目录</a></p><aside id="n" role="doc-footnote">附注原话</aside><p id="c">下一节</p></body>"##,
    );
    let mut chapter = Chapter::default();
    walk(
        doc.select(&Selector::parse("body").unwrap())
            .next()
            .unwrap(),
        Style::Text,
        &mut chapter,
        0,
    )
    .unwrap();
    let before = chapter.text.clone();
    let refs = std::mem::take(&mut chapter.references)
        .into_iter()
        .map(|(s, l, h, e)| (s, l, resolve("a.xhtml", &h).unwrap().1.unwrap(), e))
        .collect();
    resolve_notes(&mut chapter, &doc, refs);
    assert_eq!(before, chapter.text);
    assert_eq!(chapter.link_notes.len(), 1);
    let n = &chapter.link_notes[0];
    assert_eq!(n.text, "附注原话");
    assert_eq!(
        String::from_utf16(&before.encode_utf16().collect::<Vec<_>>()[n.start..n.start + n.len])
            .unwrap(),
        "[1]"
    );
    assert!(resolve("a.xhtml", "https://example.org/#n").is_none());
}
