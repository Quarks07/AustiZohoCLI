use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Standard abstention reply used when documentation excerpts are insufficient.
pub const ABSTAIN_SENTENCE: &str =
    "I could not find this in the Site24x7 documentation available to me.";

/// Returns true when the trimmed response starts with [`ABSTAIN_SENTENCE`] (case-insensitive).
pub fn is_abstention(text: &str) -> bool {
    let trimmed = text.trim();
    let prefix_len = ABSTAIN_SENTENCE.len();
    trimmed
        .get(..prefix_len)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ABSTAIN_SENTENCE))
}

/// Final result produced by [`AnswerSanitizer::finish`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedAnswer {
    /// Any remaining trailing text flushed after the final newline.
    pub text: String,
    /// Valid citation IDs referenced anywhere in the answer.
    pub cited_ids: BTreeSet<u32>,
    /// Number of invalid/unknown citation IDs removed.
    pub removed_citations: u32,
    /// Number of unapproved URLs replaced with `(link removed)`.
    pub removed_urls: u32,
}

/// Line-buffered streaming sanitizer that strips unapproved citations and URLs.
pub struct AnswerSanitizer {
    allowed_ids: BTreeSet<u32>,
    allowed_urls: BTreeSet<String>,
    pending: String,
    cited_ids: BTreeSet<u32>,
    removed_citations: u32,
    removed_urls: u32,
}

impl AnswerSanitizer {
    /// Creates a sanitizer allowing only `allowed_ids` and exact matches in `allowed_urls`.
    pub fn new(allowed_ids: &BTreeSet<u32>, allowed_urls: &BTreeSet<String>) -> Self {
        Self {
            allowed_ids: allowed_ids.clone(),
            allowed_urls: allowed_urls.clone(),
            pending: String::new(),
            cited_ids: BTreeSet::new(),
            removed_citations: 0,
            removed_urls: 0,
        }
    }

    /// Buffers `delta` and returns sanitized whole lines ready for immediate display.
    pub fn push(&mut self, delta: &str) -> String {
        self.pending.push_str(delta);

        let Some(last_nl) = self.pending.rfind('\n') else {
            return String::new();
        };

        let ready_end = last_nl + 1;
        let ready: String = self.pending.drain(..ready_end).collect();
        let mut out = String::with_capacity(ready.len());

        for line in ready.split_inclusive('\n') {
            self.sanitize_segment(line, &mut out);
        }

        out
    }

    /// Flushes any remaining buffered partial line and returns cumulative citation/URL stats.
    pub fn finish(mut self) -> SanitizedAnswer {
        let mut text = String::new();
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            self.sanitize_segment(&tail, &mut text);
        }

        SanitizedAnswer {
            text,
            cited_ids: self.cited_ids,
            removed_citations: self.removed_citations,
            removed_urls: self.removed_urls,
        }
    }

    fn sanitize_segment(&mut self, segment: &str, out: &mut String) {
        let bytes = segment.as_bytes();
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'['
                && let Some((consumed, parsed_ids)) = parse_citation_bracket(&segment[i..])
            {
                let mut kept = Vec::new();
                for id_opt in parsed_ids {
                    match id_opt {
                        Some(id) if self.allowed_ids.contains(&id) => {
                            self.cited_ids.insert(id);
                            kept.push(id);
                        }
                        _ => {
                            self.removed_citations += 1;
                        }
                    }
                }
                if !kept.is_empty() {
                    out.push('[');
                    for (idx, id) in kept.iter().enumerate() {
                        if idx > 0 {
                            out.push_str(", ");
                        }
                        let _ = write!(out, "{id}");
                    }
                    out.push(']');
                }
                i += consumed;
                continue;
            }

            if let Some(scheme_len) = match_http_scheme(&segment[i..])
                && let Some((consumed, raw_url)) = scan_url(&segment[i..], scheme_len)
            {
                let core_url = raw_url.trim_end_matches(['.', ',', ';', ':', ')']);
                if core_url.len() > scheme_len {
                    let trailing = &raw_url[core_url.len()..];
                    if self.allowed_urls.contains(core_url) {
                        out.push_str(raw_url);
                    } else {
                        out.push_str("(link removed)");
                        out.push_str(trailing);
                        self.removed_urls += 1;
                    }
                    i += consumed;
                    continue;
                }
            }

            if let Some(ch) = segment[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
    }
}

fn parse_citation_bracket(s: &str) -> Option<(usize, Vec<Option<u32>>)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(b'[') {
        return None;
    }

    let mut close_idx = None;
    for (idx, &b) in bytes.iter().enumerate().skip(1) {
        match b {
            b']' => {
                close_idx = Some(idx);
                break;
            }
            b'[' | b'\n' | b'\r' => return None,
            _ => {}
        }
    }

    let close = close_idx?;
    let inner = &s[1..close];
    let mut ids = Vec::new();

    for part in inner.split(',') {
        let token = part.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        ids.push(token.parse::<u32>().ok());
    }

    if ids.is_empty() {
        return None;
    }

    Some((close + 1, ids))
}

fn match_http_scheme(s: &str) -> Option<usize> {
    if s.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        Some(8)
    } else if s
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
    {
        Some(7)
    } else {
        None
    }
}

fn scan_url(s: &str, scheme_len: usize) -> Option<(usize, &str)> {
    let mut end = scheme_len;
    for (offset, ch) in s[scheme_len..].char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '[' | ']' | '`') {
            break;
        }
        end = scheme_len + offset + ch.len_utf8();
    }
    if end <= scheme_len {
        return None;
    }
    Some((end, &s[..end]))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;

    use super::{ABSTAIN_SENTENCE, AnswerSanitizer, is_abstention};

    fn run_deltas(
        allowed_ids: &BTreeSet<u32>,
        allowed_urls: &BTreeSet<String>,
        deltas: &[&str],
    ) -> (String, super::SanitizedAnswer) {
        let mut sanitizer = AnswerSanitizer::new(allowed_ids, allowed_urls);
        let mut full = String::new();
        for delta in deltas {
            full.push_str(&sanitizer.push(delta));
        }
        let finished = sanitizer.finish();
        full.push_str(&finished.text);
        (full, finished)
    }

    #[test]
    fn filters_citations_and_preserves_non_citation_brackets() {
        let ids: BTreeSet<u32> = [1, 3].into_iter().collect();
        let urls = BTreeSet::new();
        let input = "Use [1] and [1, 2, 3] and [2,4] and [2] plus [see guide] and [1.2].";

        let (out, stats) = run_deltas(&ids, &urls, &[input]);
        assert_eq!(
            out,
            "Use [1] and [1, 3] and  and  plus [see guide] and [1.2]."
        );
        assert_eq!(stats.cited_ids, [1, 3].into_iter().collect());
        assert_eq!(stats.removed_citations, 4);
        assert_eq!(stats.removed_urls, 0);
    }

    #[test]
    fn handles_compact_citations_and_overflow_ids() {
        let ids: BTreeSet<u32> = [1, 2].into_iter().collect();
        let urls = BTreeSet::new();
        let input = "Items [1,2] and [99,1] and [99999999999999999999] end";

        let (out, stats) = run_deltas(&ids, &urls, &[input]);
        assert_eq!(out, "Items [1, 2] and [1] and  end");
        assert_eq!(stats.cited_ids, [1, 2].into_iter().collect());
        assert_eq!(stats.removed_citations, 2);
    }

    #[test]
    fn filters_unapproved_urls_and_keeps_trailing_punctuation() {
        let ids: BTreeSet<u32> = [1].into_iter().collect();
        let allowed = "https://www.site24x7.com/help/admin/alert-settings.html";
        let urls: BTreeSet<String> = [allowed.to_owned()].into_iter().collect();

        let input = format!(
            "Allowed: {allowed}.\nBad: https://evil.example/path?a=1; another (http://bad.local/x): and [doc](https://other.invalid/p)."
        );
        let (out, stats) = run_deltas(&ids, &urls, &[&input]);
        assert_eq!(
            out,
            format!(
                "Allowed: {allowed}.\nBad: (link removed); another ((link removed)): and [doc]((link removed))."
            )
        );
        assert_eq!(stats.removed_urls, 3);
    }

    #[test]
    fn push_emits_whole_lines_only_and_finish_flushes_rest() {
        let ids: BTreeSet<u32> = [1].into_iter().collect();
        let urls = BTreeSet::new();
        let mut sanitizer = AnswerSanitizer::new(&ids, &urls);

        assert_eq!(sanitizer.push("Line one [1"), "");
        assert_eq!(sanitizer.push("]\nLine two [9"), "Line one [1]\n");
        assert_eq!(sanitizer.push("9]"), "");

        let done = sanitizer.finish();
        assert_eq!(done.text, "Line two ");
        assert_eq!(done.cited_ids, [1].into_iter().collect());
        assert_eq!(done.removed_citations, 1);
    }

    #[test]
    fn abstention_detection_is_trimmed_and_case_insensitive() {
        assert!(is_abstention(ABSTAIN_SENTENCE));
        assert!(is_abstention(
            "  i could not find this in the site24x7 documentation available to me.\n"
        ));
        assert!(is_abstention(&format!("{ABSTAIN_SENTENCE} Extra text.")));
        assert!(!is_abstention("Here is how to configure alerts [1]."));
        assert!(!is_abstention("I could not find this."));
    }

    proptest! {
        #[test]
        fn arbitrary_delta_splits_produce_identical_sanitized_output(
            split_points in prop::collection::vec(0usize..=220, 0..32)
        ) {
            let answer = concat!(
                "Step 1: Open Alert Settings [1, 99].\n",
                "Step 2: See https://www.site24x7.com/help/admin/alert-settings.html, ",
                "not https://evil.example/phish.exe).\n",
                "Step 3: Save [2,3] and verify [9]."
            );
            let ids: BTreeSet<u32> = [1, 2, 3].into_iter().collect();
            let urls: BTreeSet<String> = [
                "https://www.site24x7.com/help/admin/alert-settings.html".to_owned(),
            ]
            .into_iter()
            .collect();

            let (expected, expected_stats) = run_deltas(&ids, &urls, &[answer]);

            let mut boundaries: Vec<usize> = split_points
                .into_iter()
                .map(|p| p.min(answer.len()))
                .filter(|&p| answer.is_char_boundary(p))
                .collect();
            boundaries.push(0);
            boundaries.push(answer.len());
            boundaries.sort_unstable();
            boundaries.dedup();

            let mut deltas = Vec::new();
            for win in boundaries.windows(2) {
                deltas.push(&answer[win[0]..win[1]]);
            }

            let (actual, actual_stats) = run_deltas(&ids, &urls, &deltas);
            prop_assert_eq!(actual, expected);
            prop_assert_eq!(actual_stats.cited_ids, expected_stats.cited_ids);
            prop_assert_eq!(actual_stats.removed_citations, expected_stats.removed_citations);
            prop_assert_eq!(actual_stats.removed_urls, expected_stats.removed_urls);
        }
    }
}
