//! RFC-9309-inspired robots.txt parser, rule matcher, and fail-closed fetch policy.

use std::time::Duration;

const MAX_ROBOTS_BYTES: usize = 512 * 1024;
const MAX_CRAWL_DELAY_SECS: f64 = 60.0;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    user_agents: Vec<String>,
    rules: Vec<Rule>,
    crawl_delay: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    allow: bool,
    pattern: String,
}

/// Parsed representation of a `robots.txt` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RobotsTxt {
    groups: Vec<Group>,
    sitemaps: Vec<String>,
}

/// Resolved ruleset for a specific user-agent token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RobotsRules {
    rules: Vec<Rule>,
    crawl_delay: Option<Duration>,
}

/// Outcome of attempting to fetch `/robots.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RobotsFetchOutcome {
    Fetched { body: String },
    NotFound,
    OtherClientError(u16),
    ServerError(u16),
    Network,
    Timeout,
    CrossOriginRedirect,
}

/// Effective crawl permission policy derived from a fetch outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RobotsPolicy {
    AllowAll,
    DenyAll,
    Rules(RobotsRules),
}

/// Parses up to the first 512 KiB of `text` as a `robots.txt` file.
pub fn parse(text: &str) -> RobotsTxt {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let limit = text.floor_char_boundary(MAX_ROBOTS_BYTES);
    let bounded = &text[..limit];

    let mut groups: Vec<Group> = Vec::new();
    let mut sitemaps: Vec<String> = Vec::new();
    let mut current_group: Option<usize> = None;
    let mut seen_rule_in_group = false;

    for raw_line in bounded.lines() {
        let without_comment = match raw_line.split_once('#') {
            Some((before, _)) => before,
            None => raw_line,
        };
        let line = without_comment.trim();
        if line.is_empty() {
            continue;
        }

        let Some((raw_key, raw_value)) = line.split_once(':') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let value = raw_value.trim();

        match key.as_str() {
            "user-agent" => {
                if value.is_empty() {
                    continue;
                }
                let ua = value.to_ascii_lowercase();
                if current_group.is_none() || seen_rule_in_group {
                    groups.push(Group {
                        user_agents: vec![ua],
                        rules: Vec::new(),
                        crawl_delay: None,
                    });
                    current_group = Some(groups.len() - 1);
                    seen_rule_in_group = false;
                } else if let Some(idx) = current_group {
                    groups[idx].user_agents.push(ua);
                }
            }
            "allow" => {
                if let Some(idx) = current_group {
                    seen_rule_in_group = true;
                    if !value.is_empty() {
                        groups[idx].rules.push(Rule {
                            allow: true,
                            pattern: value.to_string(),
                        });
                    }
                }
            }
            "disallow" => {
                if let Some(idx) = current_group {
                    seen_rule_in_group = true;
                    if !value.is_empty() {
                        groups[idx].rules.push(Rule {
                            allow: false,
                            pattern: value.to_string(),
                        });
                    }
                }
            }
            "crawl-delay" => {
                if let Some(idx) = current_group {
                    seen_rule_in_group = true;
                    if let Ok(secs) = value.parse::<f64>()
                        && secs.is_finite()
                        && secs > 0.0
                    {
                        let capped = secs.min(MAX_CRAWL_DELAY_SECS);
                        groups[idx].crawl_delay = Some(Duration::from_secs_f64(capped));
                    }
                }
            }
            "sitemap" if !value.is_empty() => {
                sitemaps.push(value.to_string());
            }
            _ => {}
        }
    }

    RobotsTxt { groups, sitemaps }
}

impl RobotsTxt {
    /// Returns the merged rules matching `user_agent_token` (or `*` fallback, or empty allow-all).
    pub fn rules_for(&self, user_agent_token: &str) -> RobotsRules {
        let token = user_agent_token.to_ascii_lowercase();
        let exact: Vec<&Group> = self
            .groups
            .iter()
            .filter(|g| g.user_agents.iter().any(|ua| ua == &token))
            .collect();

        let selected: Vec<&Group> = if !exact.is_empty() {
            exact
        } else {
            self.groups
                .iter()
                .filter(|g| g.user_agents.iter().any(|ua| ua == "*"))
                .collect()
        };

        let mut rules = Vec::new();
        let mut crawl_delay: Option<Duration> = None;

        for group in selected {
            rules.extend(group.rules.iter().cloned());
            if let Some(delay) = group.crawl_delay {
                crawl_delay = Some(crawl_delay.map_or(delay, |prev| prev.max(delay)));
            }
        }

        RobotsRules { rules, crawl_delay }
    }

    /// Returns all `Sitemap:` entries found in the file in document order.
    pub fn sitemaps(&self) -> &[String] {
        &self.sitemaps
    }
}

impl RobotsRules {
    /// Returns whether `path_and_query` is allowed. `/robots.txt` is always allowed.
    pub fn is_allowed(&self, path_and_query: &str) -> bool {
        if path_and_query == "/robots.txt" {
            return true;
        }

        let mut best_len: Option<usize> = None;
        let mut best_allow = true;

        for rule in &self.rules {
            if pattern_matches(&rule.pattern, path_and_query) {
                let len = rule.pattern.chars().count();
                if best_len.is_none_or(|best| len > best || (len == best && rule.allow)) {
                    best_len = Some(len);
                    best_allow = rule.allow;
                }
            }
        }

        if best_len.is_some() { best_allow } else { true }
    }

    /// Returns the effective `Crawl-delay`, if specified.
    pub fn crawl_delay(&self) -> Option<Duration> {
        self.crawl_delay
    }
}

/// Converts a `/robots.txt` fetch outcome into a fail-closed [`RobotsPolicy`].
pub fn policy_from_outcome(outcome: RobotsFetchOutcome, user_agent_token: &str) -> RobotsPolicy {
    match outcome {
        RobotsFetchOutcome::Fetched { body } => {
            RobotsPolicy::Rules(parse(&body).rules_for(user_agent_token))
        }
        RobotsFetchOutcome::NotFound => RobotsPolicy::AllowAll,
        RobotsFetchOutcome::OtherClientError(_)
        | RobotsFetchOutcome::ServerError(_)
        | RobotsFetchOutcome::Network
        | RobotsFetchOutcome::Timeout
        | RobotsFetchOutcome::CrossOriginRedirect => RobotsPolicy::DenyAll,
    }
}

impl RobotsPolicy {
    /// Returns whether `path_and_query` is allowed under this policy.
    pub fn is_allowed(&self, path_and_query: &str) -> bool {
        match self {
            Self::AllowAll => true,
            Self::DenyAll => false,
            Self::Rules(rules) => rules.is_allowed(path_and_query),
        }
    }

    /// Returns the effective `Crawl-delay` if the policy carries parsed rules with one.
    pub fn crawl_delay(&self) -> Option<Duration> {
        match self {
            Self::AllowAll | Self::DenyAll => None,
            Self::Rules(rules) => rules.crawl_delay(),
        }
    }
}

fn pattern_matches(pattern: &str, path_and_query: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(stripped) => (stripped, true),
        None => (pattern, false),
    };

    let mut parts = pat.split('*');
    let Some(first) = parts.next() else {
        return true;
    };

    let Some(mut rest) = path_and_query.strip_prefix(first) else {
        return false;
    };

    let Some(mut pending) = parts.next() else {
        return if anchored { rest.is_empty() } else { true };
    };

    for next_part in parts {
        if !pending.is_empty() {
            let Some(pos) = rest.find(pending) else {
                return false;
            };
            rest = &rest[pos + pending.len()..];
        }
        pending = next_part;
    }

    if anchored {
        rest.ends_with(pending)
    } else if pending.is_empty() {
        true
    } else {
        rest.contains(pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn site24x7_style_robots_file() {
        let text = "\
User-agent: * # global rules\r
Disallow: /app/\r
Disallow: /help/pdf/test.html\r
Sitemap: https://www.site24x7.com/sitemap-index.xml\r
";
        let parsed = parse(text);
        let rules = parsed.rules_for("s247");
        assert!(rules.is_allowed("/help/admin.html"));
        assert!(!rules.is_allowed("/help/pdf/test.html"));
        assert!(!rules.is_allowed("/app/x"));
        assert_eq!(
            parsed.sitemaps(),
            &["https://www.site24x7.com/sitemap-index.xml"]
        );
    }

    #[test]
    fn longest_match_and_tie_break_allow_wins() {
        let parsed = parse(
            "\
User-agent: *
Disallow: /help/
Allow: /help/public/
Disallow: /a
Allow: /a
",
        );
        let rules = parsed.rules_for("s247");
        assert!(rules.is_allowed("/help/public/a"));
        assert!(!rules.is_allowed("/help/x"));
        assert!(rules.is_allowed("/a"));
        assert!(rules.is_allowed("/robots.txt"));
    }

    #[test]
    fn wildcard_and_end_anchor_matching() {
        let parsed = parse(
            "\
User-agent: *
Disallow: /*.pdf$
",
        );
        let rules = parsed.rules_for("s247");
        assert!(!rules.is_allowed("/x/y.pdf"));
        assert!(rules.is_allowed("/x/y.pdf?z"));
    }

    #[test]
    fn specific_group_overrides_wildcard_and_merges_multiple_groups() {
        let parsed = parse(
            "\
User-agent: *
Disallow: /help/

User-agent: S247
Disallow: /private/

User-agent: other
User-agent: s247
Allow: /private/ok
",
        );
        let rules = parsed.rules_for("s247");
        assert!(rules.is_allowed("/help/guide"));
        assert!(!rules.is_allowed("/private/secret"));
        assert!(rules.is_allowed("/private/ok"));
    }

    #[test]
    fn crawl_delay_parsing_and_clamping() {
        for (raw, expected) in [
            ("2", Some(Duration::from_secs(2))),
            ("0.5", Some(Duration::from_millis(500))),
            ("-1", None),
            ("abc", None),
            ("1000", Some(Duration::from_secs(60))),
        ] {
            let text = format!("User-agent: *\nCrawl-delay: {raw}\n");
            let rules = parse(&text).rules_for("s247");
            assert_eq!(rules.crawl_delay(), expected, "raw={raw}");
        }
    }

    #[test]
    fn empty_disallow_and_pre_group_rules_ignored_and_512kib_limit() {
        let pre_rule = "\
Disallow: /ignored-before-ua/
User-agent: *
Disallow:
";
        let rules = parse(pre_rule).rules_for("s247");
        assert!(rules.is_allowed("/ignored-before-ua/x"));
        assert!(rules.is_allowed("/anything"));

        let mut big = String::from("User-agent: *\nAllow: /ok\n");
        big.push_str(&"# comment padding\n".repeat(32 * 1024));
        assert!(big.len() > MAX_ROBOTS_BYTES);
        big.push_str("\nDisallow: /after-limit/\n");
        let big_rules = parse(&big).rules_for("s247");
        assert!(big_rules.is_allowed("/after-limit/x"));
    }

    #[test]
    fn policy_from_outcome_variants() {
        let fetched = policy_from_outcome(
            RobotsFetchOutcome::Fetched {
                body: "User-agent: *\nDisallow: /no/\nCrawl-delay: 3\n".to_string(),
            },
            "s247",
        );
        assert!(!fetched.is_allowed("/no/x"));
        assert!(fetched.is_allowed("/yes/x"));
        assert_eq!(fetched.crawl_delay(), Some(Duration::from_secs(3)));

        let not_found = policy_from_outcome(RobotsFetchOutcome::NotFound, "s247");
        assert!(not_found.is_allowed("/anything"));
        assert_eq!(not_found.crawl_delay(), None);

        for denied in [
            RobotsFetchOutcome::OtherClientError(403),
            RobotsFetchOutcome::ServerError(500),
            RobotsFetchOutcome::Network,
            RobotsFetchOutcome::Timeout,
            RobotsFetchOutcome::CrossOriginRedirect,
        ] {
            let policy = policy_from_outcome(denied, "s247");
            assert!(!policy.is_allowed("/help/x"));
            assert_eq!(policy.crawl_delay(), None);
        }
    }

    proptest! {
        #[test]
        fn arbitrary_robots_never_panics_and_allows_robots_txt(
            robots_text in any::<String>(),
            ua in any::<String>(),
            path in any::<String>(),
        ) {
            let parsed = parse(&robots_text);
            let rules = parsed.rules_for(&ua);
            let _ = rules.is_allowed(&path);
            let _ = rules.crawl_delay();
            prop_assert!(rules.is_allowed("/robots.txt"));
        }
    }
}
