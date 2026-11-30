use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::Path;
use std::sync::LazyLock;

use base64::{engine::general_purpose::STANDARD, Engine};
use encoding_rs::{GB18030, UTF_16BE, UTF_16LE, UTF_8};
use regex::Regex;
use roxmltree::{Document, Node as XmlNode};
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

const MIB: usize = 1024 * 1024;
const MAX_TXT: usize = 48 * MIB;
const MAX_ARCHIVE_ENTRIES: usize = 20_000;
const MAX_CHAPTERS: usize = 6_000;
const MAX_DOCUMENT: usize = 6 * MIB;
const MAX_BOOK_MARKUP: usize = 64 * MIB;
const MAX_IMAGE: usize = 5 * MIB;
const MAX_COVER: usize = 640 * 1024;
const MAX_BOOK_IMAGES: usize = 24 * MIB;
const MAX_CHAPTER_BLOCKS: usize = 450;
const MAX_CHAPTER_TEXT: usize = 512 * 1024;
const MAX_TEXT_BLOCK: usize = 16 * 1024;

static TXT_CHAPTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^(?:
            第\s*[0-9０-９零〇○一二三四五六七八九十百千万两壹贰叁肆伍陆柒捌玖拾佰仟萬兩]+\s*[章节節卷回部篇集话話幕]\s*.*
            |(?:序章|序言|楔子|引子|引言|前言|简介|簡介|后记|後記|尾声|尾聲|终章|終章|番外)(?:$|[\s：:、．.·－—–-].*)
            |(?:序|跋)$
            |(?:chapter|part|book)\s+(?:[0-9]+|[ivxlcdm]+)\b.*
        )$",
    )
    .expect("TXT chapter expression is valid")
});

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterContent {
    pub title: String,
    pub blocks: Vec<ReaderBlock>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ReaderBlock {
    Paragraph {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        html: Option<String>,
    },
    Heading {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        html: Option<String>,
        level: u8,
    },
    Quote {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        html: Option<String>,
    },
    Image {
        src: String,
        alt: String,
    },
}

impl ReaderBlock {
    fn text_bytes(&self) -> usize {
        match self {
            Self::Paragraph { text, .. }
            | Self::Heading { text, .. }
            | Self::Quote { text, .. } => text.len(),
            Self::Image { .. } => 0,
        }
    }
}

#[derive(Debug)]
pub struct ParsedBook {
    pub title: String,
    pub author: String,
    pub chapters: Vec<ChapterContent>,
    pub cover_data_url: Option<String>,
}

pub fn parse_book(path: &Path, format: &str) -> Result<ParsedBook, String> {
    let filename = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("未命名书籍");
    match format {
        "txt" => {
            let size = fs::metadata(path)
                .map_err(|err| format!("无法读取 TXT 文件：{err}"))?
                .len();
            if size > MAX_TXT as u64 {
                return Err("TXT 文件超过 48 MiB 的导入上限。".into());
            }
            let input = fs::read(path).map_err(|err| format!("无法读取 TXT 文件：{err}"))?;
            parse_txt(&input, filename)
        }
        "epub" => {
            let file = File::open(path).map_err(|err| format!("无法读取 EPUB 文件：{err}"))?;
            parse_epub(file, filename)
        }
        _ => Err("此阅读器支持 TXT 和 EPUB 文件。".into()),
    }
}

fn decode_text(bytes: &[u8], legacy_chinese: bool) -> Result<String, String> {
    let encoding = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => Some((UTF_8, rest)),
        [0xff, 0xfe, rest @ ..] => Some((UTF_16LE, rest)),
        [0xfe, 0xff, rest @ ..] => Some((UTF_16BE, rest)),
        _ => None,
    };
    let decoded = match encoding {
        Some((encoding, bytes)) => encoding
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(|text| text.into_owned()),
        None => std::str::from_utf8(bytes)
            .ok()
            .map(str::to_owned)
            .or_else(|| {
                legacy_chinese.then_some(())?;
                GB18030
                    .decode_without_bom_handling_and_without_replacement(bytes)
                    .map(|text| text.into_owned())
            }),
    };
    let decoded = decoded.ok_or("无法识别文件编码。请尝试保存为 UTF‑8 后重新导入。")?;
    if decoded
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n' | '\x0c'))
    {
        return Err("文件包含无法显示的控制字符。请检查原文件。".into());
    }
    Ok(decoded)
}

fn normalize_title(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(180)
        .collect()
}

struct ChapterBuffer {
    base_title: String,
    blocks: Vec<ReaderBlock>,
    text_bytes: usize,
    part: usize,
    sections: Vec<ChapterContent>,
}

impl ChapterBuffer {
    fn new(title: String) -> Self {
        Self {
            base_title: title,
            blocks: Vec::new(),
            text_bytes: 0,
            part: 1,
            sections: Vec::new(),
        }
    }

    fn push(&mut self, block: ReaderBlock) {
        let size = block.text_bytes();
        if !self.blocks.is_empty()
            && (self.blocks.len() >= MAX_CHAPTER_BLOCKS
                || self.text_bytes + size > MAX_CHAPTER_TEXT)
        {
            self.flush();
        }
        self.blocks.push(block);
        self.text_bytes += size;
    }

    fn switch_title(&mut self, title: String) {
        self.flush();
        self.base_title = title;
        self.part = 1;
    }

    fn flush(&mut self) {
        if self.blocks.is_empty() {
            return;
        }
        let title = if self.part == 1 {
            self.base_title.clone()
        } else {
            format!("{}（续 {}）", self.base_title, self.part)
        };
        self.sections.push(ChapterContent {
            title,
            blocks: std::mem::take(&mut self.blocks),
        });
        self.text_bytes = 0;
        self.part += 1;
    }

    fn finish(mut self) -> Vec<ChapterContent> {
        self.flush();
        self.sections
    }
}

fn text_parts(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut end = text.len().min(MAX_TEXT_BLOCK);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let (part, rest) = text.split_at(end);
        text = rest;
        Some(part)
    })
}

fn parse_txt(input: &[u8], filename: &str) -> Result<ParsedBook, String> {
    let text = decode_text(input, true)?;
    let mut contents = ChapterBuffer::new("正文".into());
    let mut pending_title: Option<String> = None;
    for line in text.split(['\r', '\n']) {
        if contents.sections.len() >= MAX_CHAPTERS {
            return Err("TXT 章节数量超过导入上限。".into());
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() < 420 && line.chars().count() <= 110 && TXT_CHAPTER.is_match(line) {
            if let Some(previous) = pending_title.replace(normalize_title(line)) {
                contents.switch_title(previous.clone());
                contents.push(ReaderBlock::Heading {
                    text: previous,
                    html: None,
                    level: 2,
                });
            }
            continue;
        }
        if let Some(title) = pending_title.take() {
            contents.switch_title(title);
        }
        for part in text_parts(line) {
            contents.push(ReaderBlock::Paragraph {
                text: part.to_owned(),
                html: None,
            });
        }
    }
    if let Some(title) = pending_title.take() {
        contents.switch_title(title.clone());
        contents.push(ReaderBlock::Heading {
            text: title,
            html: None,
            level: 2,
        });
    }
    let chapters = contents.finish();
    if chapters.len() > MAX_CHAPTERS {
        return Err("TXT 章节数量超过导入上限。".into());
    }
    if chapters.is_empty() {
        return Err("TXT 文件中没有可阅读的正文。".into());
    }
    Ok(ParsedBook {
        title: filename.to_owned(),
        author: String::new(),
        chapters,
        cover_data_url: None,
    })
}

struct ManifestItem {
    path: String,
    media_type: String,
    properties: String,
}

struct BookPackage {
    title: String,
    author: String,
    spine: Vec<String>,
    nav: Option<String>,
    ncx: Option<String>,
    cover: Option<String>,
}

fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let file = zip
        .by_name(name)
        .map_err(|_| format!("EPUB 缺少资源 {name}。"))?;
    if file.is_dir() || file.size() > limit as u64 {
        return Err(format!("EPUB 资源大小超过上限或不是文件：{name}"));
    }
    let mut bytes = Vec::with_capacity(file.size() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("无法读取 EPUB 资源 {name}：{err}"))?;
    if bytes.len() > limit {
        return Err(format!("EPUB 资源大小超过上限：{name}"));
    }
    Ok(bytes)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut pos = 0;
    while pos < bytes.len() {
        if bytes[pos] == b'%' && pos + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[pos + 1] as char).to_digit(16),
                (bytes[pos + 2] as char).to_digit(16),
            ) {
                decoded.push((high * 16 + low) as u8);
                pos += 3;
                continue;
            }
        }
        decoded.push(bytes[pos]);
        pos += 1;
    }
    String::from_utf8(decoded).ok()
}

fn resolve_href(base: &str, href: &str) -> Option<(String, String)> {
    let (target, fragment) = href.trim().split_once('#').unwrap_or((href.trim(), ""));
    let target = percent_decode(target.split('?').next().unwrap_or_default())?;
    let fragment = percent_decode(fragment)?;
    if target.is_empty() {
        return (!base.is_empty()).then(|| (base.into(), fragment));
    }
    if target.starts_with("//")
        || target.contains('\\')
        || target.chars().any(char::is_control)
        || target.split('/').next()?.contains(':')
    {
        return None;
    }
    let base_folder = if target.starts_with('/') {
        ""
    } else {
        base.rsplit_once('/')
            .map(|(folder, _)| folder)
            .unwrap_or("")
    };
    let mut components = Vec::new();
    for part in base_folder.split('/').chain(target.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            value => components.push(value),
        }
    }
    (!components.is_empty()).then(|| (components.join("/"), fragment))
}

fn xml_named(node: XmlNode<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn xml_content(node: XmlNode<'_, '_>) -> String {
    normalize_title(
        &node
            .descendants()
            .filter(|node| node.is_text())
            .filter_map(|node| node.text())
            .collect::<String>(),
    )
}

fn check_for_drm<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<(), String> {
    let encrypted = |name: &str| name.eq_ignore_ascii_case("META-INF/encryption.xml");
    if zip
        .file_names()
        .any(|name| name.eq_ignore_ascii_case("META-INF/license.lcpl"))
    {
        return Err("此 EPUB 使用 DRM 保护，无法导入。".into());
    }
    let encryption = zip
        .file_names()
        .find(|name| encrypted(name))
        .map(str::to_owned);
    let Some(encryption) = encryption else {
        return Ok(());
    };
    let bytes = read_entry(zip, &encryption, MAX_DOCUMENT)?;
    let text = decode_text(&bytes, false)?;
    let xml = Document::parse(&text).map_err(|_| "EPUB 的加密信息已损坏。")?;
    let has_protected_content = xml
        .descendants()
        .filter(|node| xml_named(*node, "EncryptedData"))
        .any(|entry| {
            !entry
                .children()
                .find(|node| xml_named(*node, "EncryptionMethod"))
                .and_then(|method| method.attribute("Algorithm"))
                .is_some_and(|kind| {
                    matches!(
                        kind,
                        "http://www.idpf.org/2008/embedding" | "http://ns.adobe.com/pdf/enc#RC"
                    )
                })
        });
    if has_protected_content {
        return Err("此 EPUB 使用 DRM 保护，无法导入。".into());
    }
    Ok(())
}

fn read_package<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<BookPackage, String> {
    let bytes = read_entry(zip, "META-INF/container.xml", MAX_DOCUMENT)?;
    let container = decode_text(&bytes, false)?;
    let container = Document::parse(&container).map_err(|_| "EPUB 的容器索引已损坏。")?;
    let root_file = container
        .descendants()
        .find(|node| {
            xml_named(*node, "rootfile")
                && node.attribute("media-type") == Some("application/oebps-package+xml")
        })
        .or_else(|| {
            container
                .descendants()
                .find(|node| xml_named(*node, "rootfile"))
        })
        .and_then(|node| node.attribute("full-path"))
        .and_then(|path| resolve_href("", path).map(|(path, _)| path))
        .ok_or("EPUB 中找不到书籍索引。")?;
    let bytes = read_entry(zip, &root_file, MAX_DOCUMENT)?;
    let package = decode_text(&bytes, false)?;
    let package = Document::parse(&package).map_err(|_| "EPUB 的书籍索引已损坏。")?;
    let root = package.root_element();
    let metadata = root.children().find(|node| xml_named(*node, "metadata"));
    let title = metadata
        .and_then(|metadata| metadata.children().find(|node| xml_named(*node, "title")))
        .map(xml_content)
        .unwrap_or_default();
    let author = metadata
        .map(|metadata| {
            metadata
                .children()
                .filter(|node| xml_named(*node, "creator"))
                .map(xml_content)
                .filter(|value| !value.is_empty())
                .take(6)
                .collect::<Vec<_>>()
                .join("、")
        })
        .unwrap_or_default();
    let legacy_cover = metadata.and_then(|metadata| {
        metadata
            .children()
            .find(|node| xml_named(*node, "meta") && node.attribute("name") == Some("cover"))
            .and_then(|node| node.attribute("content"))
    });
    let manifest = root
        .children()
        .find(|node| xml_named(*node, "manifest"))
        .ok_or("EPUB 缺少书籍资源列表。")?;
    let items: HashMap<_, _> = manifest
        .children()
        .filter(|node| xml_named(*node, "item"))
        .filter_map(|node| {
            let (path, _) = resolve_href(&root_file, node.attribute("href")?)?;
            Some((
                node.attribute("id")?,
                ManifestItem {
                    path,
                    media_type: node.attribute("media-type").unwrap_or_default().into(),
                    properties: node.attribute("properties").unwrap_or_default().into(),
                },
            ))
        })
        .collect();
    let spine = root
        .children()
        .find(|node| xml_named(*node, "spine"))
        .ok_or("EPUB 缺少阅读顺序。")?;
    let nav = items
        .values()
        .find(|item| {
            item.properties
                .split_whitespace()
                .any(|property| property == "nav")
        })
        .map(|item| item.path.clone());
    let ncx = spine
        .attribute("toc")
        .and_then(|id| items.get(id))
        .or_else(|| {
            items
                .values()
                .find(|item| item.media_type == "application/x-dtbncx+xml")
        })
        .map(|item| item.path.clone());
    let cover = items
        .values()
        .find(|item| {
            item.properties
                .split_whitespace()
                .any(|property| property == "cover-image")
        })
        .or_else(|| legacy_cover.and_then(|id| items.get(id)))
        .or_else(|| {
            items.values().find(|item| {
                item.media_type.starts_with("image/")
                    && item
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .starts_with("cover")
            })
        })
        .map(|item| item.path.clone())
        .or_else(|| {
            root.children()
                .find(|node| xml_named(*node, "guide"))?
                .children()
                .find(|node| {
                    xml_named(*node, "reference") && node.attribute("type") == Some("cover")
                })
                .and_then(|node| node.attribute("href"))
                .and_then(|href| resolve_href(&root_file, href).map(|(path, _)| path))
        });
    let mut seen = HashSet::new();
    let spine: Vec<_> = spine
        .children()
        .filter(|node| xml_named(*node, "itemref"))
        .filter_map(|node| {
            let item = items.get(node.attribute("idref")?)?;
            (matches!(
                item.media_type.as_str(),
                "application/xhtml+xml" | "text/html" | "text/xml"
            ) && seen.insert(item.path.clone()))
            .then(|| item.path.clone())
        })
        .collect();
    if spine.is_empty() {
        return Err("EPUB 没有受支持的正文页面。".into());
    }
    if spine.len() > MAX_CHAPTERS {
        return Err("EPUB 章节数量超过导入上限。".into());
    }
    Ok(BookPackage {
        title,
        author,
        spine,
        nav,
        ncx,
        cover,
    })
}

struct Navigation {
    titles: HashMap<String, String>,
    anchors: HashMap<String, HashMap<String, String>>,
}

impl Navigation {
    fn new() -> Self {
        Self {
            titles: HashMap::new(),
            anchors: HashMap::new(),
        }
    }

    fn add(&mut self, document: &str, href: &str, label: String) {
        if label.is_empty() {
            return;
        }
        if let Some((path, fragment)) = resolve_href(document, href) {
            self.titles
                .entry(path.clone())
                .or_insert_with(|| label.clone());
            if !fragment.is_empty() {
                self.anchors
                    .entry(path)
                    .or_default()
                    .entry(fragment)
                    .or_insert(label);
            }
        }
    }
}

fn read_navigation<R: Read + Seek>(zip: &mut ZipArchive<R>, package: &BookPackage) -> Navigation {
    let mut navigation = Navigation::new();
    if let Some(ref path) = package.nav {
        if let Ok(markup) =
            read_entry(zip, path, MAX_DOCUMENT).and_then(|bytes| decode_text(&bytes, false))
        {
            let dom = Html::parse_document(&markup);
            let navigation_element = Selector::parse("nav").unwrap();
            let links = Selector::parse("a[href]").unwrap();
            let mut candidates = dom.select(&navigation_element);
            let toc = candidates
                .find(|element| {
                    element
                        .attr("epub:type")
                        .or_else(|| element.attr("type"))
                        .or_else(|| element.attr("role"))
                        .is_some_and(|role| {
                            role.split_whitespace()
                                .any(|role| matches!(role, "toc" | "doc-toc"))
                        })
                })
                .or_else(|| dom.select(&navigation_element).next());
            if let Some(toc) = toc {
                for link in toc.select(&links) {
                    if let Some(href) = link.attr("href") {
                        navigation.add(
                            path,
                            href,
                            normalize_title(&link.text().collect::<String>()),
                        );
                    }
                }
            }
        }
    }
    if let Some(ref path) = package.ncx {
        if let Ok(markup) =
            read_entry(zip, path, MAX_DOCUMENT).and_then(|bytes| decode_text(&bytes, false))
        {
            let options = roxmltree::ParsingOptions {
                allow_dtd: true,
                nodes_limit: 100_000,
                ..Default::default()
            };
            if let Ok(dom) = Document::parse_with_options(&markup, options) {
                for point in dom
                    .descendants()
                    .filter(|node| xml_named(*node, "navPoint"))
                {
                    let label = point
                        .children()
                        .find(|node| xml_named(*node, "navLabel"))
                        .and_then(|node| node.children().find(|node| xml_named(*node, "text")))
                        .map(xml_content);
                    let source = point
                        .children()
                        .find(|node| xml_named(*node, "content"))
                        .and_then(|node| node.attribute("src"));
                    if let (Some(href), Some(label)) = (source, label) {
                        navigation.add(path, href, label);
                    }
                }
            }
        }
    }
    navigation
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    let dimensions = |width: u32, height: u32| {
        width != 0 && height != 0 && u64::from(width) * u64::from(height) <= 24_000_000
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
        let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
        return dimensions(width, height).then_some("image/png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let width = u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?);
        let height = u16::from_le_bytes(bytes.get(8..10)?.try_into().ok()?);
        return dimensions(width.into(), height.into()).then_some("image/gif");
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let mut position = 2;
        while bytes.get(position) == Some(&0xff) {
            position += 1;
            while bytes.get(position) == Some(&0xff) {
                position += 1;
            }
            let marker = *bytes.get(position)?;
            position += 1;
            if matches!(marker, 0xd9 | 0xda) {
                break;
            }
            let length =
                u16::from_be_bytes(bytes.get(position..position + 2)?.try_into().ok()?) as usize;
            if length < 2 || position + length > bytes.len() {
                break;
            }
            if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
                && length >= 7
            {
                let height = u16::from_be_bytes(bytes[position + 3..position + 5].try_into().ok()?);
                let width = u16::from_be_bytes(bytes[position + 5..position + 7].try_into().ok()?);
                return dimensions(width.into(), height.into()).then_some("image/jpeg");
            }
            position += length;
        }
        return None;
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let (width, height) = match bytes.get(12..16)? {
            b"VP8X" => (
                1 + u32::from_le_bytes([*bytes.get(24)?, *bytes.get(25)?, *bytes.get(26)?, 0]),
                1 + u32::from_le_bytes([*bytes.get(27)?, *bytes.get(28)?, *bytes.get(29)?, 0]),
            ),
            b"VP8 " if bytes.get(23..26) == Some(b"\x9d\x01\x2a") => (
                u32::from(u16::from_le_bytes(bytes.get(26..28)?.try_into().ok()?) & 0x3fff),
                u32::from(u16::from_le_bytes(bytes.get(28..30)?.try_into().ok()?) & 0x3fff),
            ),
            b"VP8L" if bytes.get(20) == Some(&0x2f) => {
                let packed = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
                (1 + (packed & 0x3fff), 1 + ((packed >> 14) & 0x3fff))
            }
            _ => return None,
        };
        return dimensions(width, height).then_some("image/webp");
    }
    None
}

fn encode_image(bytes: &[u8]) -> Option<String> {
    let mime = image_type(bytes)?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

struct EpubImages<'a, R> {
    zip: &'a mut ZipArchive<R>,
    cache: HashMap<String, Option<(usize, String)>>,
    remaining: usize,
}

impl<R: Read + Seek> EpubImages<'_, R> {
    fn get(&mut self, base: &str, href: &str) -> Option<String> {
        if self.remaining == 0 {
            return None;
        }
        let (path, _) = resolve_href(base, href)?;
        let limit = self.remaining.min(MAX_IMAGE);
        let result = self.cache.entry(path.clone()).or_insert_with(|| {
            let bytes = read_entry(self.zip, &path, limit).ok()?;
            let length = bytes.len();
            Some((length, encode_image(&bytes)?))
        });
        let (length, encoded) = result.as_ref()?;
        self.remaining = self.remaining.checked_sub(*length)?;
        Some(encoded.clone())
    }
}

fn image_href(element: ElementRef<'_>) -> Option<&str> {
    element
        .attr("src")
        .or_else(|| element.attr("href"))
        .or_else(|| element.attr("xlink:href"))
        .or_else(|| {
            element
                .value()
                .attrs()
                .find(|(name, _)| *name == "href")
                .map(|(_, value)| value)
        })
}

fn read_cover<R: Read + Seek>(zip: &mut ZipArchive<R>, path: &str) -> Option<String> {
    if let Ok(bytes) = read_entry(zip, path, MAX_COVER) {
        if let Some(icon) = encode_image(&bytes) {
            return Some(icon);
        }
        if path
            .rsplit_once('.')
            .is_some_and(|(_, extension)| matches!(extension, "xhtml" | "html" | "htm"))
        {
            let html = decode_text(&bytes, false).ok()?;
            let dom = Html::parse_document(&html);
            let images = Selector::parse("img, image").unwrap();
            for element in dom.select(&images) {
                if let Some((image, _)) =
                    image_href(element).and_then(|href| resolve_href(path, href))
                {
                    if let Ok(bytes) = read_entry(zip, &image, MAX_COVER) {
                        if let Some(icon) = encode_image(&bytes) {
                            return Some(icon);
                        }
                    }
                }
            }
        }
    }
    None
}

#[derive(Clone, Copy)]
enum BlockType {
    Paragraph,
    Heading(u8),
    Quote,
}

struct InlineText {
    text: String,
    html: String,
    has_style: bool,
    pending_space: bool,
    open: Vec<&'static str>,
}

impl InlineText {
    fn new() -> Self {
        Self {
            text: String::new(),
            html: String::new(),
            has_style: false,
            pending_space: false,
            open: Vec::new(),
        }
    }

    fn write(&mut self, text: &str) {
        for ch in text.chars() {
            if matches!(ch, ' ' | '\r' | '\n' | '\t' | '\x0c') {
                self.pending_space = !self.text.is_empty() && !self.text.ends_with('\n');
                continue;
            }
            if std::mem::take(&mut self.pending_space) {
                self.text.push(' ');
                self.html.push(' ');
            }
            self.text.push(ch);
            match ch {
                '&' => self.html.push_str("&amp;"),
                '<' => self.html.push_str("&lt;"),
                '>' => self.html.push_str("&gt;"),
                _ => self.html.push(ch),
            }
        }
    }

    fn soft_break(&mut self) {
        if !self.text.is_empty() {
            self.text.push('\n');
            self.html.push_str("<br>");
            self.has_style = true;
            self.pending_space = false;
        }
    }

    fn open(&mut self, tag: &'static str) {
        self.open.push(tag);
        self.html.push('<');
        self.html.push_str(tag);
        self.html.push('>');
        self.has_style = true;
    }

    fn close(&mut self) {
        if let Some(tag) = self.open.pop() {
            self.html.push_str("</");
            self.html.push_str(tag);
            self.html.push('>');
        }
    }

    fn finish(&mut self, kind: BlockType) -> Option<ReaderBlock> {
        self.pending_space = false;
        let text = std::mem::take(&mut self.text);
        let mut html = std::mem::take(&mut self.html);
        let has_style = self.has_style;
        self.has_style = !self.open.is_empty();
        for tag in self.open.iter().rev() {
            html.push_str("</");
            html.push_str(tag);
            html.push('>');
        }
        for tag in &self.open {
            self.html.push('<');
            self.html.push_str(tag);
            self.html.push('>');
        }
        if text.trim().is_empty() {
            return None;
        }
        let html = has_style.then_some(html);
        Some(match kind {
            BlockType::Paragraph => ReaderBlock::Paragraph { text, html },
            BlockType::Heading(level) => ReaderBlock::Heading { text, html, level },
            BlockType::Quote => ReaderBlock::Quote { text, html },
        })
    }
}

struct ContentWalker<'a, 'zip, R> {
    current: ChapterBuffer,
    inline: InlineText,
    anchors: Option<&'a HashMap<String, String>>,
    handled_anchors: HashSet<String>,
    document: &'a str,
    images: &'a mut EpubImages<'zip, R>,
}

impl<R: Read + Seek> ContentWalker<'_, '_, R> {
    fn flush(&mut self, kind: BlockType) {
        if let Some(block) = self.inline.finish(kind) {
            self.current.push(block);
        }
    }

    fn walk(&mut self, element: ElementRef<'_>, kind: BlockType, depth: usize) {
        if depth >= 128 {
            return;
        }
        let name = element.value().name();
        if matches!(
            name,
            "script"
                | "style"
                | "noscript"
                | "template"
                | "iframe"
                | "object"
                | "embed"
                | "form"
                | "video"
                | "audio"
                | "nav"
                | "foreignObject"
        ) || element.attr("hidden").is_some()
        {
            return;
        }
        let anchor = element
            .value()
            .id()
            .or_else(|| (name == "a").then(|| element.attr("name")).flatten());
        if let Some(anchor) = anchor {
            if let Some(title) = self
                .anchors
                .and_then(|anchors| anchors.get(anchor))
                .cloned()
            {
                if self.handled_anchors.insert(anchor.to_owned()) {
                    self.flush(kind);
                    self.current.switch_title(title);
                }
            }
        }
        match name {
            "img" | "image" => {
                let alt = normalize_title(
                    element
                        .attr("alt")
                        .or_else(|| element.attr("aria-label"))
                        .unwrap_or_default(),
                );
                if let Some(src) =
                    image_href(element).and_then(|href| self.images.get(self.document, href))
                {
                    self.flush(kind);
                    self.current.push(ReaderBlock::Image { src, alt });
                } else if !alt.is_empty() {
                    self.inline.write(&alt);
                }
                return;
            }
            "br" => {
                self.inline.soft_break();
                return;
            }
            "hr" => {
                self.flush(kind);
                self.current.push(ReaderBlock::Paragraph {
                    text: "⁂".into(),
                    html: None,
                });
                return;
            }
            _ => {}
        }
        let block_kind = match name {
            "h1" => Some(BlockType::Heading(1)),
            "h2" => Some(BlockType::Heading(2)),
            "h3" => Some(BlockType::Heading(3)),
            "h4" | "h5" | "h6" => Some(BlockType::Heading(4)),
            "blockquote" => Some(BlockType::Quote),
            "address" | "article" | "aside" | "dd" | "div" | "dt" | "figcaption" | "figure"
            | "footer" | "header" | "li" | "main" | "ol" | "p" | "pre" | "section" | "table"
            | "tbody" | "td" | "th" | "tr" | "ul" => Some(kind),
            _ => None,
        };
        let inline_style = match name {
            "b" | "strong" => Some("strong"),
            "em" | "i" => Some("em"),
            "code" => Some("code"),
            "ruby" => Some("ruby"),
            "rp" => Some("rp"),
            "rt" => Some("rt"),
            "sub" => Some("sub"),
            "sup" => Some("sup"),
            "s" | "del" => Some("s"),
            "u" => Some("u"),
            _ => None,
        };
        if block_kind.is_some() {
            self.flush(kind);
        }
        if let Some(tag) = inline_style {
            self.inline.open(tag);
        }
        let inner_kind = block_kind.unwrap_or(kind);
        for child in element.children() {
            if let Some(text) = child.value().as_text() {
                for part in text_parts(text) {
                    if self.inline.text.len() >= MAX_TEXT_BLOCK {
                        self.flush(inner_kind);
                    }
                    self.inline.write(part);
                }
            } else if let Some(element) = ElementRef::wrap(child) {
                self.walk(element, inner_kind, depth + 1);
            }
        }
        if inline_style.is_some() {
            self.inline.close();
        }
        if block_kind.is_some() {
            self.flush(inner_kind);
        }
    }
}

fn render_chapter<R: Read + Seek>(
    markup: &str,
    path: &str,
    navigation: &Navigation,
    index: usize,
    images: &mut EpubImages<'_, R>,
) -> Vec<ChapterContent> {
    let dom = Html::parse_document(markup);
    let body_selector = Selector::parse("body").unwrap();
    let Some(body) = dom.select(&body_selector).next() else {
        return Vec::new();
    };
    let heading = Selector::parse("h1, h2, h3").unwrap();
    let title = navigation
        .titles
        .get(path)
        .cloned()
        .or_else(|| {
            body.select(&heading)
                .map(|element| normalize_title(&element.text().collect::<String>()))
                .find(|title| !title.is_empty())
        })
        .unwrap_or_else(|| format!("第 {} 节", index + 1));
    let mut walker = ContentWalker {
        current: ChapterBuffer::new(title),
        inline: InlineText::new(),
        anchors: navigation.anchors.get(path),
        handled_anchors: HashSet::new(),
        document: path,
        images,
    };
    walker.walk(body, BlockType::Paragraph, 0);
    walker.flush(BlockType::Paragraph);
    walker.current.finish()
}

fn parse_epub<R: Read + Seek>(file: R, filename: &str) -> Result<ParsedBook, String> {
    let mut zip = ZipArchive::new(file).map_err(|_| "无法打开 EPUB 压缩包，文件可能已损坏。")?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err("EPUB 资源数量超过导入上限。".into());
    }
    check_for_drm(&mut zip)?;
    let package = read_package(&mut zip)?;
    let navigation = read_navigation(&mut zip, &package);
    let cover_data_url = package
        .cover
        .as_ref()
        .and_then(|path| read_cover(&mut zip, path));
    let mut chapters = Vec::new();
    let mut markup_bytes = 0;
    let mut images = EpubImages {
        zip: &mut zip,
        cache: HashMap::new(),
        remaining: MAX_BOOK_IMAGES,
    };
    for (index, document) in package.spine.iter().enumerate() {
        let bytes = read_entry(images.zip, document, MAX_DOCUMENT)?;
        markup_bytes += bytes.len();
        if markup_bytes > MAX_BOOK_MARKUP {
            return Err("EPUB 正文超过 64 MiB 的导入上限。".into());
        }
        let html = decode_text(&bytes, false)?;
        chapters.extend(render_chapter(
            &html,
            document,
            &navigation,
            index,
            &mut images,
        ));
        if chapters.len() > MAX_CHAPTERS {
            return Err("EPUB 章节数量超过导入上限。".into());
        }
    }
    if chapters.is_empty() {
        return Err("EPUB 中没有可阅读的正文。".into());
    }
    Ok(ParsedBook {
        title: if package.title.is_empty() {
            filename.into()
        } else {
            package.title
        },
        author: package.author,
        chapters,
        cover_data_url,
    })
}
