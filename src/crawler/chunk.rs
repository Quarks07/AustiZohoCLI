//! Heading-aware document chunking with deterministic, stable chunk IDs.

use std::collections::HashMap;

use crate::crawler::extract::{Block, render_table, render_table_row};
use crate::hashing::sha256_hex;

/// Maximum length in Unicode scalar values (`chars()`) for `Chunk::section_path`.
pub const SECTION_PATH_MAX_CHARS: usize = 300;

/// Tunable bounds for heading-aware chunk packing and splitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkingConfig {
    pub target_chars: usize,
    pub max_chars: usize,
    pub min_chars: usize,
    pub overlap_chars: usize,
    pub respect_headings: bool,
}

impl Default for ChunkingConfig {
    fn default() -> Self {
        Self {
            target_chars: 1500,
            max_chars: 2000,
            min_chars: 250,
            overlap_chars: 200,
            respect_headings: true,
        }
    }
}

/// Errors returned by [`ChunkingConfig::validate`] and [`chunk_document`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChunkError {
    #[error("invalid chunking configuration: {0}")]
    InvalidConfig(String),
}

impl ChunkingConfig {
    /// Validates `1 <= min_chars <= target_chars <= max_chars` and `overlap_chars < min_chars`.
    pub fn validate(&self) -> Result<(), ChunkError> {
        if self.min_chars < 1
            || self.min_chars > self.target_chars
            || self.target_chars > self.max_chars
            || self.overlap_chars >= self.min_chars
        {
            return Err(ChunkError::InvalidConfig(format!(
                "require 1 <= min_chars ({}) <= target_chars ({}) <= max_chars ({}) and overlap_chars ({}) < min_chars",
                self.min_chars, self.target_chars, self.max_chars, self.overlap_chars
            )));
        }
        Ok(())
    }
}

/// One packed chunk ready for persistence and embedding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub index: u32,
    pub heading: Option<String>,
    pub section_path: String,
    pub content: String,
    pub char_count: u32,
    pub token_estimate: u32,
    pub chunk_hash: String,
    pub stable_chunk_id: String,
}

/// Returns the exact text hashed by `chunk_hash` and sent for embedding.
pub fn embedding_input(section_path: &str, content: &str) -> String {
    format!("{section_path}\n\n{content}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Text,
    Code,
    Table,
}

#[derive(Debug, Clone)]
struct Piece {
    kind: PieceKind,
    text: String,
}

struct Section {
    heading: Option<String>,
    section_path: String,
    pieces: Vec<Piece>,
}

struct DraftChunk {
    heading: Option<String>,
    section_path: String,
    content: String,
    raw_content: String,
    ends_with_code_or_table: bool,
    has_overlap: bool,
}

struct ActiveChunk {
    heading: Option<String>,
    section_path: String,
    content: String,
    content_chars: usize,
    raw_content: String,
    ends_with_code_or_table: bool,
    has_overlap: bool,
}

impl ActiveChunk {
    fn into_draft(self) -> DraftChunk {
        DraftChunk {
            heading: self.heading,
            section_path: self.section_path,
            content: self.content,
            raw_content: self.raw_content,
            ends_with_code_or_table: self.ends_with_code_or_table,
            has_overlap: self.has_overlap,
        }
    }
}

/// Splits `blocks` into heading-aware chunks with deterministic `chunk_hash` and `stable_chunk_id`.
pub fn chunk_document(
    canonical_url: &str,
    title: &str,
    blocks: &[Block],
    config: &ChunkingConfig,
) -> Result<Vec<Chunk>, ChunkError> {
    config.validate()?;
    if blocks.is_empty() {
        return Ok(Vec::new());
    }

    let sections = build_sections(title, blocks, config);
    if sections.is_empty() {
        return Ok(Vec::new());
    }

    let mut drafts = pack_sections(&sections, config);
    merge_trailing_short_chunk(&mut drafts, config);

    let mut seen_counts: HashMap<(String, String), usize> = HashMap::new();
    let mut chunks = Vec::with_capacity(drafts.len());

    for (idx, draft) in drafts.into_iter().enumerate() {
        let char_count_usize = draft.content.chars().count();
        let char_count = u32::try_from(char_count_usize)
            .map_err(|_| ChunkError::InvalidConfig("chunk char_count overflows u32".to_string()))?;
        let token_estimate = u32::try_from(char_count_usize.div_ceil(4).max(1)).map_err(|_| {
            ChunkError::InvalidConfig("chunk token_estimate overflows u32".to_string())
        })?;
        let index = u32::try_from(idx)
            .map_err(|_| ChunkError::InvalidConfig("chunk index overflows u32".to_string()))?;

        let embed_text = embedding_input(&draft.section_path, &draft.content);
        let chunk_hash = sha256_hex(embed_text.as_bytes());

        let key = (draft.section_path.clone(), chunk_hash.clone());
        let occurrence = *seen_counts.get(&key).unwrap_or(&0);
        seen_counts.insert(key, occurrence + 1);

        let id_payload = format!(
            "{canonical_url}\u{1f}{}\u{1f}{chunk_hash}\u{1f}{occurrence}",
            draft.section_path
        );
        let stable_chunk_id = sha256_hex(id_payload.as_bytes())[..32].to_string();

        chunks.push(Chunk {
            index,
            heading: draft.heading,
            section_path: draft.section_path,
            content: draft.content,
            char_count,
            token_estimate,
            chunk_hash,
            stable_chunk_id,
        });
    }

    Ok(chunks)
}

fn build_sections(title: &str, blocks: &[Block], config: &ChunkingConfig) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut heading_stack: Vec<(u8, String)> = Vec::new();
    let mut current = Section {
        heading: None,
        section_path: truncate_section_path(title),
        pieces: Vec::new(),
    };

    for block in blocks {
        if config.respect_headings
            && let Block::Heading { level, text, .. } = block
            && *level >= 2
        {
            if !current.pieces.is_empty() {
                sections.push(current);
            }

            while heading_stack.last().is_some_and(|(lvl, _)| *lvl >= *level) {
                heading_stack.pop();
            }
            heading_stack.push((*level, text.clone()));

            let mut path_parts = Vec::with_capacity(1 + heading_stack.len());
            if !title.is_empty() {
                path_parts.push(title);
            }
            for (_, heading_text) in &heading_stack {
                path_parts.push(heading_text.as_str());
            }
            let raw_path = path_parts.join(" > ");

            let heading_line = format!("{} {text}", "#".repeat(usize::from(*level)));
            let mut pieces = Vec::new();
            push_text_pieces(&heading_line, config, &mut pieces);

            current = Section {
                heading: Some(text.clone()),
                section_path: truncate_section_path(&raw_path),
                pieces,
            };
            continue;
        }

        block_to_pieces(block, config, &mut current.pieces);
    }

    if !current.pieces.is_empty() {
        sections.push(current);
    }

    sections
}

fn truncate_section_path(path: &str) -> String {
    if path.chars().count() <= SECTION_PATH_MAX_CHARS {
        return path.to_string();
    }
    let end = byte_index_of_char(path, SECTION_PATH_MAX_CHARS - 1);
    format!("{}…", &path[..end])
}

fn block_to_pieces(block: &Block, config: &ChunkingConfig, out: &mut Vec<Piece>) {
    match block {
        Block::Heading { level, text, .. } => {
            let rendered = format!("{} {text}", "#".repeat(usize::from(*level)));
            push_text_pieces(&rendered, config, out);
        }
        Block::Paragraph(text) | Block::List(text) => {
            push_text_pieces(text, config, out);
        }
        Block::Note(text) => {
            let rendered = format!("Note: {text}");
            push_text_pieces(&rendered, config, out);
        }
        Block::Code { lang, text } => {
            push_code_pieces(lang.as_deref(), text, config.max_chars, out);
        }
        Block::Table { header, rows } => {
            push_table_pieces(header, rows, config, out);
        }
    }
}

fn push_text_pieces(text: &str, config: &ChunkingConfig, out: &mut Vec<Piece>) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }

    let mut remaining = trimmed;
    while remaining.chars().count() > config.max_chars {
        let (left, right) = split_text_once(remaining, config.target_chars);
        let left_trimmed = left.trim();
        if !left_trimmed.is_empty() {
            out.push(Piece {
                kind: PieceKind::Text,
                text: left_trimmed.to_string(),
            });
        }
        remaining = right.trim();
        if remaining.is_empty() {
            return;
        }
    }

    if !remaining.is_empty() {
        out.push(Piece {
            kind: PieceKind::Text,
            text: remaining.to_string(),
        });
    }
}

fn split_text_once(text: &str, target_chars: usize) -> (&str, &str) {
    let limit = byte_index_of_char(text, target_chars);
    let prefix = &text[..limit];

    if let Some(split_pos) = find_last_sentence_or_newline(prefix) {
        let left = text[..split_pos].trim_end();
        let right = text[split_pos..].trim_start();
        if !left.is_empty() {
            return (left, right);
        }
    }

    if let Some(ws_pos) = prefix.rfind(char::is_whitespace) {
        let left = text[..ws_pos].trim_end();
        let right = text[ws_pos..].trim_start();
        if !left.is_empty() {
            return (left, right);
        }
    }

    (&text[..limit], &text[limit..])
}

fn find_last_sentence_or_newline(prefix: &str) -> Option<usize> {
    let mut best: Option<usize> = None;

    for marker in [". ", "? ", "! "] {
        if let Some(pos) = prefix.rfind(marker) {
            let candidate = pos + 1;
            best = Some(best.map_or(candidate, |prev| prev.max(candidate)));
        }
    }

    if let Some(nl_pos) = prefix.rfind('\n') {
        let candidate = nl_pos;
        best = Some(best.map_or(candidate, |prev| prev.max(candidate)));
    }

    best
}

fn push_code_pieces(lang: Option<&str>, text: &str, max_chars: usize, out: &mut Vec<Piece>) {
    let open_fence = match lang {
        Some(l) if !l.is_empty() => format!("```{l}\n"),
        _ => "```\n".to_string(),
    };
    let close_fence = "\n```";
    let mut overhead = open_fence.chars().count() + close_fence.chars().count();

    let effective_open = if overhead >= max_chars {
        overhead = "```\n".chars().count() + close_fence.chars().count();
        "```\n".to_string()
    } else {
        open_fence
    };

    let full = format!("{effective_open}{text}{close_fence}");
    if full.chars().count() <= max_chars {
        out.push(Piece {
            kind: PieceKind::Code,
            text: full,
        });
        return;
    }

    let line_budget = max_chars.saturating_sub(overhead).max(1);
    let mut split_lines: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if line.chars().count() <= line_budget {
            split_lines.push(line);
        } else {
            let mut rem = line;
            while rem.chars().count() > line_budget {
                let cut = byte_index_of_char(rem, line_budget);
                split_lines.push(&rem[..cut]);
                rem = &rem[cut..];
            }
            if !rem.is_empty() {
                split_lines.push(rem);
            }
        }
    }

    let mut buf = String::new();
    let mut buf_chars = 0usize;
    let mut has_lines = false;

    for line in split_lines {
        let line_chars = line.chars().count();
        if !has_lines {
            buf.push_str(line);
            buf_chars = line_chars;
            has_lines = true;
        } else if buf_chars + 1 + line_chars <= line_budget {
            buf.push('\n');
            buf.push_str(line);
            buf_chars += 1 + line_chars;
        } else {
            out.push(Piece {
                kind: PieceKind::Code,
                text: format!("{effective_open}{buf}{close_fence}"),
            });
            buf.clear();
            buf.push_str(line);
            buf_chars = line_chars;
        }
    }

    if has_lines {
        out.push(Piece {
            kind: PieceKind::Code,
            text: format!("{effective_open}{buf}{close_fence}"),
        });
    }
}

fn push_table_pieces(
    header: &[String],
    rows: &[Vec<String>],
    config: &ChunkingConfig,
    out: &mut Vec<Piece>,
) {
    let Some(full_rendered) = render_table(header, rows) else {
        return;
    };
    if full_rendered.chars().count() <= config.max_chars {
        out.push(Piece {
            kind: PieceKind::Table,
            text: full_rendered,
        });
        return;
    }

    let (eff_header, eff_rows): (&[String], &[Vec<String>]) = if header.is_empty() {
        let Some((first, rest)) = rows.split_first() else {
            return;
        };
        (first.as_slice(), rest)
    } else {
        (header, rows)
    };

    let cols = eff_header
        .len()
        .max(eff_rows.iter().map(Vec::len).max().unwrap_or(0));
    if cols == 0 {
        return;
    }

    let header_line = render_table_row(eff_header, cols);
    let sep_line = format!("| {} |", vec!["---"; cols].join(" | "));
    let header_prefix = format!("{header_line}\n{sep_line}");
    let header_prefix_chars = header_prefix.chars().count();

    if header_prefix_chars >= config.max_chars {
        push_text_pieces(&full_rendered, config, out);
        return;
    }

    let mut current_rows: Vec<String> = Vec::new();
    let mut current_chars = header_prefix_chars;

    for row in eff_rows {
        let row_str = render_table_row(row, cols);
        let row_chars = row_str.chars().count();

        if header_prefix_chars + 1 + row_chars > config.max_chars {
            if !current_rows.is_empty() {
                out.push(Piece {
                    kind: PieceKind::Table,
                    text: format!("{header_prefix}\n{}", current_rows.join("\n")),
                });
                current_rows.clear();
                current_chars = header_prefix_chars;
            }
            push_text_pieces(&row_str, config, out);
            continue;
        }

        if current_chars + 1 + row_chars <= config.max_chars {
            current_rows.push(row_str);
            current_chars += 1 + row_chars;
        } else {
            out.push(Piece {
                kind: PieceKind::Table,
                text: format!("{header_prefix}\n{}", current_rows.join("\n")),
            });
            current_chars = header_prefix_chars + 1 + row_chars;
            current_rows.clear();
            current_rows.push(row_str);
        }
    }

    if !current_rows.is_empty() {
        out.push(Piece {
            kind: PieceKind::Table,
            text: format!("{header_prefix}\n{}", current_rows.join("\n")),
        });
    }
}

fn pack_sections(sections: &[Section], config: &ChunkingConfig) -> Vec<DraftChunk> {
    let mut chunks: Vec<DraftChunk> = Vec::new();
    let mut current: Option<ActiveChunk> = None;

    for (sec_idx, section) in sections.iter().enumerate() {
        let mut allow_overlap_from_last = false;

        if sec_idx > 0
            && let Some(cur) = &current
            && cur.content_chars >= config.min_chars
        {
            if let Some(flushed) = current.take() {
                chunks.push(flushed.into_draft());
            }
            allow_overlap_from_last = false;
        }

        for piece in &section.pieces {
            let piece_chars = piece.text.chars().count();
            let is_code_or_table = matches!(piece.kind, PieceKind::Code | PieceKind::Table);

            match current.take() {
                Some(mut cur) => {
                    let combined_chars = cur.content_chars + 2 + piece_chars;
                    if combined_chars <= config.target_chars
                        || (cur.content_chars < config.min_chars
                            && combined_chars <= config.max_chars)
                    {
                        cur.content.push_str("\n\n");
                        cur.content.push_str(&piece.text);
                        cur.content_chars = combined_chars;
                        cur.raw_content.push_str("\n\n");
                        cur.raw_content.push_str(&piece.text);
                        cur.ends_with_code_or_table = is_code_or_table;
                        current = Some(cur);
                    } else {
                        chunks.push(cur.into_draft());
                        allow_overlap_from_last = true;
                        current = Some(start_new_chunk(
                            section,
                            piece,
                            piece_chars,
                            is_code_or_table,
                            chunks.last(),
                            allow_overlap_from_last,
                            config,
                        ));
                    }
                }
                None => {
                    current = Some(start_new_chunk(
                        section,
                        piece,
                        piece_chars,
                        is_code_or_table,
                        chunks.last(),
                        allow_overlap_from_last,
                        config,
                    ));
                }
            }
        }
    }

    if let Some(cur) = current {
        chunks.push(cur.into_draft());
    }

    chunks
}

fn start_new_chunk(
    section: &Section,
    piece: &Piece,
    piece_chars: usize,
    is_code_or_table: bool,
    prev_chunk: Option<&DraftChunk>,
    allow_overlap: bool,
    config: &ChunkingConfig,
) -> ActiveChunk {
    let overlap = if allow_overlap {
        prev_chunk.and_then(|prev| compute_overlap(prev, piece_chars, config))
    } else {
        None
    };

    let (content, content_chars, has_overlap) = match overlap {
        Some(ov) => {
            let ov_chars = ov.chars().count();
            (
                format!("{ov}\n\n{}", piece.text),
                ov_chars + 2 + piece_chars,
                true,
            )
        }
        None => (piece.text.clone(), piece_chars, false),
    };

    ActiveChunk {
        heading: section.heading.clone(),
        section_path: section.section_path.clone(),
        content,
        content_chars,
        raw_content: piece.text.clone(),
        ends_with_code_or_table: is_code_or_table,
        has_overlap,
    }
}

fn compute_overlap(
    prev: &DraftChunk,
    next_piece_chars: usize,
    config: &ChunkingConfig,
) -> Option<String> {
    if config.overlap_chars == 0 || prev.ends_with_code_or_table {
        return None;
    }

    let total_chars = prev.content.chars().count();
    let skip_chars = total_chars.saturating_sub(config.overlap_chars);
    let mut start_byte = byte_index_of_char(&prev.content, skip_chars);

    if start_byte > 0 {
        let cut_mid_word = !prev.content[..start_byte].ends_with(char::is_whitespace)
            && !prev.content[start_byte..].starts_with(char::is_whitespace);
        if cut_mid_word {
            let ws_rel = prev.content[start_byte..].find(char::is_whitespace)?;
            start_byte += ws_rel;
        }
    }

    let mut overlap = prev.content[start_byte..].trim();
    if overlap.is_empty() {
        return None;
    }

    if !count_fence_lines(overlap).is_multiple_of(2) {
        overlap = trim_after_first_fence_line(overlap)?.trim();
        if overlap.is_empty() || !count_fence_lines(overlap).is_multiple_of(2) {
            return None;
        }
    }

    if overlap.chars().count() + 2 + next_piece_chars > config.max_chars {
        return None;
    }

    Some(overlap.to_string())
}

fn count_fence_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
}

fn trim_after_first_fence_line(text: &str) -> Option<&str> {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        offset += line.len();
        if line.trim_start().starts_with("```") {
            return Some(&text[offset..]);
        }
    }
    None
}

fn merge_trailing_short_chunk(chunks: &mut Vec<DraftChunk>, config: &ChunkingConfig) {
    if chunks.len() < 2 {
        return;
    }

    let last_idx = chunks.len() - 1;
    if chunks[last_idx].content.chars().count() >= config.min_chars {
        return;
    }

    let tail_str = if chunks[last_idx].has_overlap {
        chunks[last_idx].raw_content.clone()
    } else {
        chunks[last_idx].content.clone()
    };

    let prev_chars = chunks[last_idx - 1].content.chars().count();
    let tail_chars = tail_str.chars().count();
    if prev_chars + 2 + tail_chars <= config.max_chars {
        chunks.pop();
        if let Some(prev) = chunks.last_mut() {
            prev.content.push_str("\n\n");
            prev.content.push_str(&tail_str);
        }
    }
}

fn byte_index_of_char(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(byte_idx, _)| byte_idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawler::extract::render_blocks;
    use proptest::prelude::*;

    fn small_config() -> ChunkingConfig {
        ChunkingConfig {
            target_chars: 120,
            max_chars: 160,
            min_chars: 30,
            overlap_chars: 20,
            respect_headings: true,
        }
    }

    #[test]
    fn config_validation_and_empty_blocks() {
        assert!(ChunkingConfig::default().validate().is_ok());

        for bad in [
            ChunkingConfig {
                min_chars: 0,
                ..ChunkingConfig::default()
            },
            ChunkingConfig {
                min_chars: 300,
                target_chars: 200,
                ..ChunkingConfig::default()
            },
            ChunkingConfig {
                target_chars: 2500,
                max_chars: 2000,
                ..ChunkingConfig::default()
            },
            ChunkingConfig {
                min_chars: 250,
                overlap_chars: 250,
                ..ChunkingConfig::default()
            },
        ] {
            assert!(matches!(
                chunk_document("https://www.site24x7.com/help/a.html", "Title", &[], &bad),
                Err(ChunkError::InvalidConfig(_))
            ));
        }

        let empty = chunk_document(
            "https://www.site24x7.com/help/a.html",
            "Title",
            &[],
            &ChunkingConfig::default(),
        )
        .expect("empty blocks");
        assert!(empty.is_empty());
    }

    #[test]
    fn section_path_stack_truncation_and_embedding_input_budget() {
        let long_h2 = "A".repeat(180);
        let long_h3 = "B".repeat(180);
        let blocks = vec![
            Block::Heading {
                level: 1,
                text: "Root".to_string(),
                id: None,
            },
            Block::Paragraph("Intro paragraph with enough text to pass minimum.".to_string()),
            Block::Heading {
                level: 2,
                text: long_h2.clone(),
                id: None,
            },
            Block::Heading {
                level: 3,
                text: long_h3.clone(),
                id: None,
            },
            Block::Paragraph("Body content inside deep nested headings.".to_string()),
            Block::Heading {
                level: 2,
                text: "Sibling".to_string(),
                id: None,
            },
            Block::Paragraph("Sibling paragraph.".to_string()),
        ];

        let cfg = ChunkingConfig {
            target_chars: 120,
            max_chars: 160,
            min_chars: 30,
            overlap_chars: 20,
            respect_headings: true,
        };
        let chunks = chunk_document(
            "https://www.site24x7.com/help/a.html",
            "Root",
            &blocks,
            &cfg,
        )
        .expect("chunk");

        assert_eq!(chunks[0].heading, None);
        assert_eq!(chunks[0].section_path, "Root");

        for c in &chunks {
            let path_len = c.section_path.chars().count();
            assert!(path_len <= SECTION_PATH_MAX_CHARS);
            if path_len == SECTION_PATH_MAX_CHARS {
                assert!(c.section_path.ends_with('…'));
            }
            let embed = embedding_input(&c.section_path, &c.content);
            assert_eq!(c.chunk_hash, sha256_hex(embed.as_bytes()));
            assert!(embed.chars().count() <= cfg.max_chars + SECTION_PATH_MAX_CHARS + 2);
        }

        let last = chunks.last().expect("last chunk");
        assert_eq!(last.section_path, "Root > Sibling");
    }

    #[test]
    fn stable_chunk_ids_change_only_for_modified_section() {
        let base_blocks = vec![
            Block::Heading {
                level: 2,
                text: "Alpha".to_string(),
                id: None,
            },
            Block::Paragraph(
                "Alpha section content is comfortably longer than thirty characters for splitting."
                    .to_string(),
            ),
            Block::Heading {
                level: 2,
                text: "Beta".to_string(),
                id: None,
            },
            Block::Paragraph(
                "Beta section content is also longer than thirty characters so it stands alone."
                    .to_string(),
            ),
        ];

        let mut modified_blocks = base_blocks.clone();
        modified_blocks[3] = Block::Paragraph(
            "Beta section was updated with completely different instructions for testing."
                .to_string(),
        );

        let cfg = small_config();
        let url = "https://www.site24x7.com/help/x.html";
        let first = chunk_document(url, "Doc", &base_blocks, &cfg).expect("first");
        let second = chunk_document(url, "Doc", &base_blocks, &cfg).expect("second");
        assert_eq!(first, second);

        let updated = chunk_document(url, "Doc", &modified_blocks, &cfg).expect("updated");
        assert_eq!(first[0].stable_chunk_id, updated[0].stable_chunk_id);
        assert_ne!(first[1].stable_chunk_id, updated[1].stable_chunk_id);
    }

    #[test]
    fn code_and_table_splits_preserve_fences_headers_and_skip_overlap() {
        let cfg = small_config();
        let code_lines: String = (0..12)
            .map(|i| format!("    let item_{i} = \"value_{i}\";"))
            .collect::<Vec<_>>()
            .join("\n");

        let rows: Vec<Vec<String>> = (0..10)
            .map(|i| vec![format!("metric_{i}"), format!("threshold_{i}")])
            .collect();

        let blocks = vec![
            Block::Heading {
                level: 2,
                text: "Code".to_string(),
                id: None,
            },
            Block::Code {
                lang: Some("rust".to_string()),
                text: code_lines,
            },
            Block::Heading {
                level: 2,
                text: "Table".to_string(),
                id: None,
            },
            Block::Table {
                header: vec!["Metric".to_string(), "Value".to_string()],
                rows,
            },
        ];

        let chunks = chunk_document(
            "https://www.site24x7.com/help/c.html",
            "CodeDoc",
            &blocks,
            &cfg,
        )
        .expect("chunks");

        assert!(chunks.len() >= 4);
        for chunk in &chunks {
            assert!(chunk.content.chars().count() <= cfg.max_chars);
            assert_eq!(count_fence_lines(&chunk.content) % 2, 0);
        }
        assert!(chunks.iter().any(|c| c.content.starts_with("```rust\n")));
        assert!(
            chunks
                .iter()
                .filter(|c| c.content.contains("| Metric | Value |"))
                .count()
                >= 2
        );
    }

    #[test]
    fn without_respect_headings_all_chunks_use_title_path() {
        let mut cfg = small_config();
        cfg.respect_headings = false;
        let blocks = vec![
            Block::Heading {
                level: 2,
                text: "One".to_string(),
                id: None,
            },
            Block::Paragraph("First section paragraph.".to_string()),
            Block::Heading {
                level: 2,
                text: "Two".to_string(),
                id: None,
            },
            Block::Paragraph("Second section paragraph.".to_string()),
        ];

        let chunks = chunk_document(
            "https://www.site24x7.com/help/f.html",
            "Title",
            &blocks,
            &cfg,
        )
        .expect("chunks");
        for c in &chunks {
            assert_eq!(c.heading, None);
            assert_eq!(c.section_path, "Title");
        }
    }

    fn arb_word() -> impl Strategy<Value = String> {
        "[a-zA-Z0-9_-]{1,12}"
    }

    fn arb_paragraph() -> impl Strategy<Value = Block> {
        prop::collection::vec(arb_word(), 0..250).prop_map(|words| {
            let mut text = words.join(" ");
            if text.len() > 5000 {
                let cut = text.floor_char_boundary(5000);
                text.truncate(cut);
            }
            Block::Paragraph(text)
        })
    }

    fn arb_code() -> impl Strategy<Value = Block> {
        (
            prop_oneof![
                Just(None),
                Just(Some("rust".to_string())),
                Just(Some("json".to_string()))
            ],
            prop::collection::vec(
                (0usize..=4, prop::collection::vec(arb_word(), 1..6)).prop_map(
                    |(indent, words)| format!("{}{}", "  ".repeat(indent), words.join(" ")),
                ),
                1..=200,
            ),
        )
            .prop_map(|(lang, lines)| Block::Code {
                lang,
                text: lines.join("\n"),
            })
    }

    fn arb_table() -> impl Strategy<Value = Block> {
        (1usize..=4, 1usize..=100).prop_flat_map(|(cols, row_count)| {
            let header = prop::collection::vec(arb_word(), cols..=cols);
            let rows = prop::collection::vec(
                prop::collection::vec(arb_word(), cols..=cols),
                row_count..=row_count,
            );
            (header, rows).prop_map(|(header, rows)| Block::Table { header, rows })
        })
    }

    fn arb_block() -> impl Strategy<Value = Block> {
        prop_oneof![
            (2u8..=4, prop::collection::vec(arb_word(), 1..6)).prop_map(|(level, words)| {
                Block::Heading {
                    level,
                    text: words.join(" "),
                    id: None,
                }
            }),
            arb_paragraph(),
            arb_code(),
            arb_table(),
        ]
    }

    proptest! {
        // Inputs are large (up to 40 blocks of 5000 chars), so 64 cases keep `cargo test` fast.
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn chunking_invariants_hold_under_small_and_default_configs(
            blocks in prop::collection::vec(arb_block(), 1..=40),
            use_small in any::<bool>(),
        ) {
            let cfg = if use_small {
                small_config()
            } else {
                ChunkingConfig::default()
            };
            let url = "https://www.site24x7.com/help/prop.html";
            let title = "Property Doc";

            let first = chunk_document(url, title, &blocks, &cfg).expect("chunk first");
            let second = chunk_document(url, title, &blocks, &cfg).expect("chunk second");
            prop_assert_eq!(&first, &second);

            let mut seen_ids = std::collections::HashSet::new();
            let mut combined_chunks = String::new();
            for chunk in &first {
                let chars = chunk.content.chars().count();
                prop_assert!(!chunk.content.is_empty());
                prop_assert!(chars <= cfg.max_chars, "chunk too long: {chars} > {}", cfg.max_chars);
                prop_assert_eq!(count_fence_lines(&chunk.content) % 2, 0);
                prop_assert!(seen_ids.insert(chunk.stable_chunk_id.clone()));

                let embed = embedding_input(&chunk.section_path, &chunk.content);
                prop_assert!(embed.chars().count() <= cfg.max_chars + 302);
                prop_assert_eq!(&chunk.chunk_hash, &sha256_hex(embed.as_bytes()));

                combined_chunks.push('\n');
                combined_chunks.push_str(&chunk.content);
            }

            let rendered_input = render_blocks(&blocks);
            for token in rendered_input.split_whitespace() {
                if token.chars().count() <= cfg.target_chars.min(cfg.max_chars.saturating_sub(12)) {
                    prop_assert!(
                        combined_chunks.contains(token),
                        "token `{token}` missing from chunk outputs"
                    );
                }
            }
        }
    }
}
