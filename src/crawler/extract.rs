//! HTML content extraction, cleaning, metadata parsing, and markdown rendering.

use std::collections::HashSet;

use scraper::node::Node;
use scraper::{ElementRef, Html, Selector};

use crate::hashing::sha256_hex;

/// Configuration controlling main-content selection, pruning, and heading drops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractConfig {
    pub content_selectors: Vec<String>,
    pub breadcrumb_selector: String,
    pub remove_selectors: Vec<String>,
    pub drop_heading_ids: Vec<String>,
}

impl Default for ExtractConfig {
    fn default() -> Self {
        Self {
            content_selectors: vec![
                "section.article".to_string(),
                "main article".to_string(),
                "article".to_string(),
            ],
            breadcrumb_selector: "nav.breadcrumbs".to_string(),
            remove_selectors: vec![
                "script".to_string(),
                "style".to_string(),
                "noscript".to_string(),
                "iframe".to_string(),
                "svg".to_string(),
                "button".to_string(),
                "form".to_string(),
                "nav".to_string(),
                "section.toc".to_string(),
                "img".to_string(),
                "picture".to_string(),
                "video".to_string(),
                "audio".to_string(),
            ],
            drop_heading_ids: vec!["related-articles".to_string()],
        }
    }
}

/// A structural content block extracted from HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        text: String,
        id: Option<String>,
    },
    Paragraph(String),
    List(String),
    Table {
        header: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Note(String),
}

/// Robots directives parsed from `<meta name="robots">` or `X-Robots-Tag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RobotsMeta {
    pub noindex: bool,
    pub nofollow: bool,
}

/// Extracted document content, metadata, and discovered outgoing hrefs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPage {
    pub title: String,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub breadcrumbs: Option<String>,
    pub robots: RobotsMeta,
    pub blocks: Vec<Block>,
    pub clean_text: String,
    pub clean_sha256: String,
    pub links: Vec<String>,
}

/// Errors returned by [`extract`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExtractError {
    #[error("invalid CSS selector `{0}`")]
    InvalidSelector(String),
    #[error("no main content selector matched the HTML document")]
    NoMainContent,
    #[error("extracted page title or body content is empty")]
    EmptyContent,
}

/// Extracts structured blocks, cleaned markdown, and metadata from an HTML document.
pub fn extract(html: &str, config: &ExtractConfig) -> Result<ExtractedPage, ExtractError> {
    let content_selectors = parse_selectors(&config.content_selectors)?;
    let breadcrumb_selector = parse_selector(&config.breadcrumb_selector)?;
    let remove_selectors = parse_selectors(&config.remove_selectors)?;

    let a_sel = parse_selector("a")?;
    let a_href_sel = parse_selector("a[href]")?;
    let title_sel = parse_selector("title")?;
    let meta_sel = parse_selector("meta[name]")?;
    let link_rel_sel = parse_selector("link[rel]")?;
    let code_sel = parse_selector("code")?;

    let doc = Html::parse_document(html);

    let main_el = content_selectors
        .iter()
        .find_map(|sel| doc.select(sel).next())
        .ok_or(ExtractError::NoMainContent)?;

    let breadcrumbs = extract_breadcrumbs(main_el, &breadcrumb_selector, &a_sel);

    let skip = SkipSet {
        scope: main_el,
        selectors: &remove_selectors,
    };

    let mut raw_blocks = Vec::new();
    collect_blocks_in_container(main_el, &skip, &code_sel, &mut raw_blocks);

    let blocks = drop_excluded_headings(raw_blocks, &config.drop_heading_ids);

    let title = extract_title(&doc, &blocks, &title_sel).ok_or(ExtractError::EmptyContent)?;
    if blocks.is_empty() {
        return Err(ExtractError::EmptyContent);
    }

    let clean_text = render_blocks(&blocks);
    if clean_text.trim().is_empty() {
        return Err(ExtractError::EmptyContent);
    }
    let clean_sha256 = sha256_hex(clean_text.as_bytes());

    let description = extract_meta_content(&doc, &meta_sel, "description");
    let canonical = extract_canonical(&doc, &link_rel_sel);
    let robots = extract_robots_meta(&doc, &meta_sel);
    let links = extract_links(&doc, &a_href_sel);

    Ok(ExtractedPage {
        title,
        description,
        canonical,
        breadcrumbs,
        robots,
        blocks,
        clean_text,
        clean_sha256,
        links,
    })
}

/// Renders extracted `blocks` to cleaned markdown joined by `"\n\n"`.
pub fn render_blocks(blocks: &[Block]) -> String {
    let mut rendered = Vec::with_capacity(blocks.len());
    for block in blocks {
        match block {
            Block::Heading { level, text, .. } => {
                rendered.push(format!("{} {text}", "#".repeat(usize::from(*level))));
            }
            Block::Paragraph(text) | Block::List(text) => rendered.push(text.clone()),
            Block::Table { header, rows } => {
                if let Some(table) = render_table(header, rows) {
                    rendered.push(table);
                }
            }
            Block::Code { lang, text } => match lang {
                Some(l) if !l.is_empty() => rendered.push(format!("```{l}\n{text}\n```")),
                _ => rendered.push(format!("```\n{text}\n```")),
            },
            Block::Note(text) => rendered.push(format!("Note: {text}")),
        }
    }
    rendered.join("\n\n")
}

/// Parses comma- or whitespace-separated robots directives (`noindex`, `nofollow`, `none`).
pub fn parse_robots_directives(value: &str) -> RobotsMeta {
    let mut meta = RobotsMeta::default();
    for raw_token in value.split(|c: char| c == ',' || c.is_whitespace()) {
        let token = raw_token.trim().to_ascii_lowercase();
        match token.as_str() {
            "noindex" => meta.noindex = true,
            "nofollow" => meta.nofollow = true,
            "none" => {
                meta.noindex = true;
                meta.nofollow = true;
            }
            _ => {}
        }
    }
    meta
}

fn parse_selector(raw: &str) -> Result<Selector, ExtractError> {
    Selector::parse(raw).map_err(|_| ExtractError::InvalidSelector(raw.to_string()))
}

fn parse_selectors(raw_list: &[String]) -> Result<Vec<Selector>, ExtractError> {
    raw_list.iter().map(|s| parse_selector(s)).collect()
}

fn extract_breadcrumbs(
    main_el: ElementRef<'_>,
    breadcrumb_sel: &Selector,
    a_sel: &Selector,
) -> Option<String> {
    let nav = main_el.select(breadcrumb_sel).next()?;
    let mut parts = Vec::new();
    for link in nav.select(a_sel) {
        let text = collapse_inline_whitespace(&link.text().collect::<String>());
        if !text.is_empty() {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" > "))
    }
}

fn collapse_inline_whitespace(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn is_note_div(el: ElementRef<'_>) -> bool {
    el.value().name() == "div" && el.value().classes().any(|c| c == "note")
}

fn is_explicit_block(el: ElementRef<'_>) -> bool {
    let name = el.value().name();
    heading_level(name).is_some()
        || matches!(
            name,
            "p" | "ul" | "ol" | "table" | "pre" | "blockquote" | "div" | "section"
        )
}

struct SkipSet<'a> {
    scope: ElementRef<'a>,
    selectors: &'a [Selector],
}

impl SkipSet<'_> {
    fn contains(&self, el: ElementRef<'_>) -> bool {
        self.selectors
            .iter()
            .any(|sel| sel.matches_with_scope(&el, Some(self.scope)))
    }
}

fn has_block_descendant(el: ElementRef<'_>, skip: &SkipSet<'_>) -> bool {
    for child in el.children() {
        if let Some(child_el) = ElementRef::wrap(child) {
            if skip.contains(child_el) {
                continue;
            }
            if is_explicit_block(child_el) || has_block_descendant(child_el, skip) {
                return true;
            }
        }
    }
    false
}

fn flush_inline_buffer(inline_buf: &mut String, out: &mut Vec<Block>) {
    let text = finalize_inline_buffer(inline_buf);
    inline_buf.clear();
    if !text.is_empty() {
        out.push(Block::Paragraph(text));
    }
}

fn finalize_inline_buffer(raw: &str) -> String {
    raw.split('\n')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn collect_blocks_in_container(
    container: ElementRef<'_>,
    skip: &SkipSet<'_>,
    code_sel: &Selector,
    out: &mut Vec<Block>,
) {
    let mut inline_buf = String::new();
    let mut pending_space = false;

    for child in container.children() {
        match child.value() {
            Node::Text(text) => {
                append_inline_text(text, &mut inline_buf, &mut pending_space);
            }
            Node::Element(_) => {
                let Some(el) = ElementRef::wrap(child) else {
                    continue;
                };
                if skip.contains(el) {
                    continue;
                }

                let tag = el.value().name();
                if let Some(level) = heading_level(tag) {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    let text = extract_inline_element(el, skip);
                    if !text.is_empty() {
                        let id = el
                            .value()
                            .attr("id")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        out.push(Block::Heading { level, text, id });
                    }
                } else if tag == "p" {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    let text = extract_inline_element(el, skip);
                    if !text.is_empty() {
                        out.push(Block::Paragraph(text));
                    }
                } else if matches!(tag, "ul" | "ol") {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    if let Some(list) = extract_list(el, skip, 0) {
                        out.push(Block::List(list));
                    }
                } else if tag == "table" {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    if let Some(table) = extract_table(el, skip) {
                        out.push(table);
                    }
                } else if tag == "pre" {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    if let Some(code) = extract_pre(el, skip, code_sel) {
                        out.push(code);
                    }
                } else if tag == "blockquote" || is_note_div(el) {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    let text = extract_note_text(el, skip);
                    if !text.is_empty() {
                        out.push(Block::Note(text));
                    }
                } else if matches!(tag, "div" | "section") || has_block_descendant(el, skip) {
                    flush_inline_buffer(&mut inline_buf, out);
                    pending_space = false;
                    collect_blocks_in_container(el, skip, code_sel, out);
                } else {
                    append_inline_element(el, skip, &mut inline_buf, &mut pending_space);
                }
            }
            _ => {}
        }
    }

    flush_inline_buffer(&mut inline_buf, out);
}

fn append_inline_text(raw: &str, out: &mut String, pending_space: &mut bool) {
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with('\n') {
                *pending_space = true;
            }
        } else {
            if *pending_space {
                out.push(' ');
                *pending_space = false;
            }
            out.push(ch);
        }
    }
}

fn append_inline_element(
    el: ElementRef<'_>,
    skip: &SkipSet<'_>,
    out: &mut String,
    pending_space: &mut bool,
) {
    if skip.contains(el) {
        return;
    }

    let tag = el.value().name();
    if tag == "br" {
        *pending_space = false;
        out.push('\n');
        return;
    }

    if tag == "code" {
        let mut inner = String::new();
        let mut inner_pending = false;
        append_inline_children(el, skip, &mut inner, &mut inner_pending);
        let cleaned = finalize_inline_buffer(&inner);
        if !cleaned.is_empty() {
            if *pending_space {
                out.push(' ');
                *pending_space = false;
            }
            out.push('`');
            out.push_str(&cleaned);
            out.push('`');
        }
        return;
    }

    append_inline_children(el, skip, out, pending_space);
}

fn append_inline_children(
    el: ElementRef<'_>,
    skip: &SkipSet<'_>,
    out: &mut String,
    pending_space: &mut bool,
) {
    for child in el.children() {
        match child.value() {
            Node::Text(text) => append_inline_text(text, out, pending_space),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    append_inline_element(child_el, skip, out, pending_space);
                }
            }
            _ => {}
        }
    }
}

fn extract_inline_element(el: ElementRef<'_>, skip: &SkipSet<'_>) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    append_inline_children(el, skip, &mut out, &mut pending_space);
    finalize_inline_buffer(&out)
}

fn extract_note_text(el: ElementRef<'_>, skip: &SkipSet<'_>) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    append_note_children(el, skip, &mut out, &mut pending_space);
    finalize_inline_buffer(&out)
}

fn append_note_children(
    container: ElementRef<'_>,
    skip: &SkipSet<'_>,
    out: &mut String,
    pending_space: &mut bool,
) {
    for child in container.children() {
        match child.value() {
            Node::Text(text) => append_inline_text(text, out, pending_space),
            Node::Element(_) => {
                let Some(el) = ElementRef::wrap(child) else {
                    continue;
                };
                if skip.contains(el) {
                    continue;
                }
                let tag = el.value().name();
                if matches!(tag, "p" | "div" | "section" | "li") {
                    if !out.is_empty() && !out.ends_with('\n') {
                        *pending_space = true;
                    }
                    append_note_children(el, skip, out, pending_space);
                    if !out.is_empty() && !out.ends_with('\n') {
                        *pending_space = true;
                    }
                } else {
                    append_inline_element(el, skip, out, pending_space);
                }
            }
            _ => {}
        }
    }
}

fn extract_list(list_el: ElementRef<'_>, skip: &SkipSet<'_>, depth: usize) -> Option<String> {
    let mut lines = Vec::new();
    render_list_into(list_el, skip, depth, &mut lines);
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_list_into(
    list_el: ElementRef<'_>,
    skip: &SkipSet<'_>,
    depth: usize,
    lines: &mut Vec<String>,
) {
    let ordered = list_el.value().name() == "ol";
    let indent = "  ".repeat(depth);
    let mut ordinal = 1usize;

    for child in list_el.children() {
        let Some(li) = ElementRef::wrap(child) else {
            continue;
        };
        if skip.contains(li) {
            continue;
        }
        if li.value().name() == "li" {
            let item_text = extract_li_inline_text(li, skip);
            if !item_text.is_empty() {
                let marker = if ordered {
                    let m = format!("{ordinal}. ");
                    ordinal += 1;
                    m
                } else {
                    "- ".to_string()
                };
                lines.push(format!("{indent}{marker}{item_text}"));
            }
            collect_nested_lists(li, skip, depth + 1, lines);
        } else if matches!(li.value().name(), "ul" | "ol") {
            render_list_into(li, skip, depth + 1, lines);
        }
    }
}

fn extract_li_inline_text(li: ElementRef<'_>, skip: &SkipSet<'_>) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    append_li_inline_children(li, skip, &mut out, &mut pending_space);
    finalize_inline_buffer(&out)
}

fn append_li_inline_children(
    container: ElementRef<'_>,
    skip: &SkipSet<'_>,
    out: &mut String,
    pending_space: &mut bool,
) {
    for child in container.children() {
        match child.value() {
            Node::Text(text) => append_inline_text(text, out, pending_space),
            Node::Element(_) => {
                let Some(el) = ElementRef::wrap(child) else {
                    continue;
                };
                if skip.contains(el) {
                    continue;
                }
                let tag = el.value().name();
                if matches!(tag, "ul" | "ol") {
                    continue;
                }
                if matches!(tag, "p" | "div") {
                    if !out.is_empty() && !out.ends_with('\n') {
                        *pending_space = true;
                    }
                    append_li_inline_children(el, skip, out, pending_space);
                    if !out.is_empty() && !out.ends_with('\n') {
                        *pending_space = true;
                    }
                } else {
                    append_inline_element(el, skip, out, pending_space);
                }
            }
            _ => {}
        }
    }
}

fn collect_nested_lists(
    container: ElementRef<'_>,
    skip: &SkipSet<'_>,
    depth: usize,
    lines: &mut Vec<String>,
) {
    for child in container.children() {
        let Some(el) = ElementRef::wrap(child) else {
            continue;
        };
        if skip.contains(el) {
            continue;
        }
        let tag = el.value().name();
        if matches!(tag, "ul" | "ol") {
            render_list_into(el, skip, depth, lines);
        } else if !matches!(tag, "li" | "table" | "pre") {
            collect_nested_lists(el, skip, depth, lines);
        }
    }
}

struct ParsedTableRow {
    cells: Vec<(bool, String)>,
}

fn extract_table(table_el: ElementRef<'_>, skip: &SkipSet<'_>) -> Option<Block> {
    let mut thead_rows = Vec::new();
    let mut body_rows = Vec::new();

    for child in table_el.children() {
        let Some(el) = ElementRef::wrap(child) else {
            continue;
        };
        if skip.contains(el) {
            continue;
        }
        match el.value().name() {
            "thead" => collect_tr_rows(el, skip, &mut thead_rows),
            "tbody" | "tfoot" => collect_tr_rows(el, skip, &mut body_rows),
            "tr" => {
                if let Some(row) = parse_tr(el, skip) {
                    body_rows.push(row);
                }
            }
            _ => {}
        }
    }

    if let Some(first_thead) = thead_rows.first() {
        let th_cells: Vec<String> = first_thead
            .cells
            .iter()
            .filter(|(is_th, _)| *is_th)
            .map(|(_, text)| text.clone())
            .collect();
        if !th_cells.is_empty() {
            let mut rows: Vec<Vec<String>> = thead_rows
                .into_iter()
                .skip(1)
                .chain(body_rows)
                .map(|r| r.cells.into_iter().map(|(_, text)| text).collect())
                .collect();
            if rows.is_empty() && th_cells.iter().all(|c| c.is_empty()) {
                return None;
            }
            rows.retain(|r| !r.is_empty());
            return Some(Block::Table {
                header: th_cells,
                rows,
            });
        }
    }

    let mut all_rows: Vec<ParsedTableRow> = thead_rows.into_iter().chain(body_rows).collect();
    if all_rows.is_empty() {
        return None;
    }

    let first = all_rows.remove(0);
    let header: Vec<String> = first.cells.into_iter().map(|(_, text)| text).collect();
    let rows: Vec<Vec<String>> = all_rows
        .into_iter()
        .map(|r| r.cells.into_iter().map(|(_, text)| text).collect())
        .collect();

    Some(Block::Table { header, rows })
}

fn collect_tr_rows(section: ElementRef<'_>, skip: &SkipSet<'_>, out: &mut Vec<ParsedTableRow>) {
    for child in section.children() {
        let Some(el) = ElementRef::wrap(child) else {
            continue;
        };
        if skip.contains(el) {
            continue;
        }
        if el.value().name() == "tr"
            && let Some(row) = parse_tr(el, skip)
        {
            out.push(row);
        }
    }
}

fn parse_tr(tr: ElementRef<'_>, skip: &SkipSet<'_>) -> Option<ParsedTableRow> {
    let mut cells = Vec::new();
    for child in tr.children() {
        let Some(el) = ElementRef::wrap(child) else {
            continue;
        };
        if skip.contains(el) {
            continue;
        }
        let tag = el.value().name();
        if matches!(tag, "th" | "td") {
            let text = extract_inline_element(el, skip)
                .replace('\n', " ")
                .replace('|', "\\|");
            cells.push((tag == "th", text));
        }
    }
    if cells.is_empty() {
        None
    } else {
        Some(ParsedTableRow { cells })
    }
}

pub(crate) fn render_table(header: &[String], rows: &[Vec<String>]) -> Option<String> {
    let (effective_header, effective_rows): (&[String], &[Vec<String>]) = if header.is_empty() {
        let (first, rest) = rows.split_first()?;
        (first.as_slice(), rest)
    } else {
        (header, rows)
    };

    let cols = effective_header
        .len()
        .max(effective_rows.iter().map(Vec::len).max().unwrap_or(0));
    if cols == 0 {
        return None;
    }

    let mut lines = Vec::with_capacity(2 + effective_rows.len());
    lines.push(render_table_row(effective_header, cols));
    let sep_cells = vec!["---"; cols];
    lines.push(format!("| {} |", sep_cells.join(" | ")));
    for row in effective_rows {
        lines.push(render_table_row(row, cols));
    }
    Some(lines.join("\n"))
}

pub(crate) fn render_table_row(cells: &[String], cols: usize) -> String {
    let mut padded = Vec::with_capacity(cols);
    for idx in 0..cols {
        let cell = cells.get(idx).map_or("", String::as_str);
        padded.push(cell);
    }
    format!("| {} |", padded.join(" | "))
}

fn extract_pre(pre_el: ElementRef<'_>, skip: &SkipSet<'_>, code_sel: &Selector) -> Option<Block> {
    let lang = find_language_class(pre_el).or_else(|| {
        pre_el
            .select(code_sel)
            .filter(|el| !skip.contains(*el))
            .find_map(find_language_class)
    });

    let mut raw = String::new();
    append_pre_children(pre_el, skip, &mut raw);

    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let start = lines.iter().position(|line| !line.trim().is_empty())?;
    let end = lines.iter().rposition(|line| !line.trim().is_empty())?;
    let trimmed = lines[start..=end].join("\n");

    Some(Block::Code {
        lang,
        text: trimmed,
    })
}

fn find_language_class(el: ElementRef<'_>) -> Option<String> {
    el.value()
        .classes()
        .find_map(|c| c.strip_prefix("language-"))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
}

fn append_pre_children(container: ElementRef<'_>, skip: &SkipSet<'_>, out: &mut String) {
    for child in container.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(_) => {
                let Some(el) = ElementRef::wrap(child) else {
                    continue;
                };
                if skip.contains(el) {
                    continue;
                }
                if el.value().name() == "br" {
                    out.push('\n');
                } else {
                    append_pre_children(el, skip, out);
                }
            }
            _ => {}
        }
    }
}

fn drop_excluded_headings(blocks: Vec<Block>, drop_heading_ids: &[String]) -> Vec<Block> {
    let mut drop_until_level: Option<u8> = None;
    let mut kept = Vec::with_capacity(blocks.len());

    for block in blocks {
        if let Block::Heading { level, id, .. } = &block {
            if let Some(drop_level) = drop_until_level {
                if *level <= drop_level {
                    drop_until_level = None;
                } else {
                    continue;
                }
            }
            if id
                .as_deref()
                .is_some_and(|hid| drop_heading_ids.iter().any(|d| d == hid))
            {
                drop_until_level = Some(*level);
                continue;
            }
        } else if drop_until_level.is_some() {
            continue;
        }
        kept.push(block);
    }

    kept
}

fn extract_title(doc: &Html, blocks: &[Block], title_sel: &Selector) -> Option<String> {
    for block in blocks {
        if let Block::Heading { level: 1, text, .. } = block {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }

    let raw_title = doc.select(title_sel).next()?.text().collect::<String>();
    let collapsed = collapse_inline_whitespace(&raw_title);
    let stripped = collapsed
        .split_once(" | ")
        .map_or(collapsed.as_str(), |(prefix, _)| prefix)
        .trim();
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

fn extract_meta_content(doc: &Html, meta_sel: &Selector, name_target: &str) -> Option<String> {
    for el in doc.select(meta_sel) {
        if el
            .value()
            .attr("name")
            .is_some_and(|n| n.eq_ignore_ascii_case(name_target))
            && let Some(content) = el.value().attr("content")
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_canonical(doc: &Html, link_rel_sel: &Selector) -> Option<String> {
    for el in doc.select(link_rel_sel) {
        let is_canonical = el.value().attr("rel").is_some_and(|rel| {
            rel.split_whitespace()
                .any(|tok| tok.eq_ignore_ascii_case("canonical"))
        });
        if is_canonical && let Some(href) = el.value().attr("href") {
            let trimmed = href.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_robots_meta(doc: &Html, meta_sel: &Selector) -> RobotsMeta {
    let mut combined = RobotsMeta::default();
    for el in doc.select(meta_sel) {
        if el
            .value()
            .attr("name")
            .is_some_and(|n| n.eq_ignore_ascii_case("robots"))
            && let Some(content) = el.value().attr("content")
        {
            let parsed = parse_robots_directives(content);
            combined.noindex |= parsed.noindex;
            combined.nofollow |= parsed.nofollow;
        }
    }
    combined
}

fn extract_links(doc: &Html, a_href_sel: &Selector) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for el in doc.select(a_href_sel) {
        if let Some(href) = el.value().attr("href")
            && seen.insert(href)
        {
            links.push(href.to_string());
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP_ARTICLE_HTML: &str = include_str!("../../tests/fixtures/help_article.html");
    const NO_MAIN_CONTENT_HTML: &str = include_str!("../../tests/fixtures/no_main_content.html");

    #[test]
    fn extracts_help_article_fixture_cleanly() {
        let page = extract(HELP_ARTICLE_HTML, &ExtractConfig::default()).expect("extract fixture");

        assert_eq!(page.title, "Server Monitor Setup");
        assert_eq!(
            page.description.as_deref(),
            Some("Configure server monitoring thresholds and alerts in Site24x7.")
        );
        assert_eq!(
            page.canonical.as_deref(),
            Some("https://www.site24x7.com/help/admin/server-monitor-setup.html")
        );
        assert_eq!(
            page.breadcrumbs.as_deref(),
            Some("Home > Admin > Server Monitor Setup")
        );
        assert_eq!(page.robots, RobotsMeta::default());

        let expected_list = "\
- Agent options
  - Linux daemon
    - Systemd unit
  - Windows service
- Alert rules";
        assert!(
            page.clean_text.contains(expected_list),
            "clean_text missing nested list:\n{}",
            page.clean_text
        );

        let expected_ol = "\
1. Sign in to the console.
2. Open Server Monitor settings.
3. Save the threshold profile.";
        assert!(page.clean_text.contains(expected_ol));

        let expected_table = "\
| Metric | Default Threshold |
| --- | --- |
| CPU Usage | 85% \\| Warning |
| Memory Usage | 90% |";
        assert!(
            page.clean_text.contains(expected_table),
            "clean_text missing table:\n{}",
            page.clean_text
        );

        let expected_code = "\
```
{
  \"host\": \"app-01\",
    \"interval_sec\": 60
}
```";
        assert!(
            page.clean_text.contains(expected_code),
            "clean_text missing code block:\n{}",
            page.clean_text
        );

        assert!(
            page.clean_text
                .contains("Before installing the agent, verify your account uses `s247-agent` and check the system requirements.")
        );
        assert!(
            page.clean_text
                .contains("Note: Threshold changes apply at the next polling cycle.")
        );

        assert!(!page.clean_text.contains("Table of Contents"));
        assert!(!page.clean_text.contains("Help Home"));
        assert!(!page.clean_text.contains("Pricing"));
        assert!(!page.clean_text.contains("Related Articles"));
        assert!(!page.clean_text.contains("Alert Configuration"));

        assert!(page.links.contains(&"/pricing.html".to_string()));
        assert!(
            page.links
                .contains(&"/help/admin/requirements.html".to_string())
        );
        assert!(page.links.contains(&"/help/admin/alerts.html".to_string()));
    }

    #[test]
    fn no_main_content_never_falls_back_to_body() {
        let err = extract(NO_MAIN_CONTENT_HTML, &ExtractConfig::default()).expect_err("no main");
        assert_eq!(err, ExtractError::NoMainContent);
    }

    #[test]
    fn title_falls_back_to_head_title_with_suffix_stripped() {
        let html = r#"
        <html>
          <head><title>API Keys | Site24x7 Online Help</title></head>
          <body>
            <article>
              <p>Create an API key for automation.</p>
            </article>
          </body>
        </html>"#;
        let page = extract(html, &ExtractConfig::default()).expect("extract");
        assert_eq!(page.title, "API Keys");
    }

    #[test]
    fn dropped_heading_removes_nested_subheadings_until_same_or_higher_level() {
        let html = r#"
        <html>
          <body>
            <article>
              <h1>Guide</h1>
              <h3 id="related-articles">Related Articles</h3>
              <p>Skip this.</p>
              <h4>Nested under related</h4>
              <p>Skip nested too.</p>
              <h3 id="next">Next Section</h3>
              <p>Keep this.</p>
            </article>
          </body>
        </html>"#;
        let page = extract(html, &ExtractConfig::default()).expect("extract");
        assert!(!page.clean_text.contains("Skip this"));
        assert!(!page.clean_text.contains("Skip nested too"));
        assert!(page.clean_text.contains("### Next Section"));
        assert!(page.clean_text.contains("Keep this."));
    }

    #[test]
    fn table_without_thead_uses_th_row_or_promotes_first_row() {
        let html = r#"
        <html><body><article>
          <h1>Tables</h1>
          <table>
            <tr><td>Key</td><td>Val</td></tr>
            <tr><td>a</td><td>1</td></tr>
          </table>
        </article></body></html>"#;
        let page = extract(html, &ExtractConfig::default()).expect("extract");
        assert!(
            page.clean_text
                .contains("| Key | Val |\n| --- | --- |\n| a | 1 |")
        );
    }

    #[test]
    fn code_block_language_from_inner_code_and_robots_directives() {
        let html = r#"
        <html>
          <head><meta name="robots" content="NOINDEX, nofollow"></head>
          <body><article>
            <h1>Code</h1>
            <pre><code class="language-bash">echo "hi"</code></pre>
            <p>Line 1<br>Line 2</p>
          </article></body>
        </html>"#;
        let page = extract(html, &ExtractConfig::default()).expect("extract");
        assert!(page.robots.noindex);
        assert!(page.robots.nofollow);
        assert!(page.clean_text.contains("```bash\necho \"hi\"\n```"));
        assert!(page.clean_text.contains("Line 1\nLine 2"));

        assert_eq!(
            parse_robots_directives("none"),
            RobotsMeta {
                noindex: true,
                nofollow: true
            }
        );
        assert_eq!(
            parse_robots_directives("index, follow"),
            RobotsMeta {
                noindex: false,
                nofollow: false
            }
        );
    }

    #[test]
    fn invalid_selector_and_empty_content_return_errors() {
        let bad_cfg = ExtractConfig {
            content_selectors: vec![":::".to_string()],
            ..Default::default()
        };
        assert!(matches!(
            extract(
                "<html><body><article><p>x</p></article></body></html>",
                &bad_cfg
            ),
            Err(ExtractError::InvalidSelector(_))
        ));

        let empty_html = r#"<html><head><title> | Site24x7</title></head><body><article><p>   </p></article></body></html>"#;
        assert_eq!(
            extract(empty_html, &ExtractConfig::default()),
            Err(ExtractError::EmptyContent)
        );
    }
}
