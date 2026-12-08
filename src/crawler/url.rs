//! URL normalization and crawl-scope enforcement.

use url::Url;

const STATIC_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "webp", "ico", "bmp", "css", "js", "mjs", "json", "xml",
    "pdf", "zip", "gz", "tgz", "tar", "rar", "7z", "mp4", "webm", "mov", "mp3", "wav", "woff",
    "woff2", "ttf", "eot", "otf", "csv", "txt",
];

const AUTH_SEGMENTS: &[&str] = &[
    "login", "signin", "sign-in", "signup", "sign-up", "logout", "signout", "register", "sso",
    "oauth", "auth",
];

/// Errors constructing a [`ScopePolicy`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("scope host must not be empty")]
    EmptyHost,
    #[error("invalid scope host `{0}`")]
    InvalidHost(String),
    #[error("scope path_prefix `{0}` must start with `/`")]
    InvalidPathPrefix(String),
}

/// Reasons a candidate URL is rejected during normalization or scope checking.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlRejection {
    #[error("URL is empty")]
    Empty,
    #[error("URL could not be parsed")]
    Unparseable,
    #[error("unsupported URL scheme")]
    UnsupportedScheme,
    #[error("URL must not contain embedded credentials")]
    Credentials,
    #[error("URL host is outside scope")]
    HostNotAllowed,
    #[error("URL must not specify a non-default port")]
    PortNotAllowed,
    #[error("URL path is outside scope prefix")]
    OutOfScopePath,
    #[error("URL contains disallowed path traversal")]
    PathTraversal,
    #[error("URL points to a static asset")]
    StaticAsset,
    #[error("URL points to an auth page")]
    AuthPage,
}

/// Exact host and segment-boundary path prefix allowed for crawling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopePolicy {
    host: String,
    path_prefix: String,
}

impl ScopePolicy {
    /// Creates a policy with a lowercased `host` and a `/`-prefixed, `/`-terminated `path_prefix`.
    pub fn new(host: &str, path_prefix: &str) -> Result<Self, UrlError> {
        let host = host.trim().to_ascii_lowercase();
        if host.is_empty() {
            return Err(UrlError::EmptyHost);
        }
        if host.contains(['/', ':', '?', '#']) || host.chars().any(char::is_whitespace) {
            return Err(UrlError::InvalidHost(host));
        }

        if !path_prefix.starts_with('/') {
            return Err(UrlError::InvalidPathPrefix(path_prefix.to_string()));
        }
        let mut normalized_prefix = path_prefix.to_string();
        if !normalized_prefix.ends_with('/') {
            normalized_prefix.push('/');
        }

        Ok(Self {
            host,
            path_prefix: normalized_prefix,
        })
    }

    /// Returns the lowercased allowed host.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Returns the normalized path prefix (guaranteed to start and end with `/`).
    pub fn path_prefix(&self) -> &str {
        &self.path_prefix
    }

    /// Normalizes `raw` (optionally resolved against `base`) and validates it against this scope.
    pub fn normalize(&self, base: Option<&Url>, raw: &str) -> Result<Url, UrlRejection> {
        let url = normalize(base, raw)?;
        self.in_scope(&url)?;
        Ok(url)
    }

    /// Checks whether an already-normalized `url` is inside this scope policy.
    pub fn in_scope(&self, url: &Url) -> Result<(), UrlRejection> {
        if url.scheme() != "https" {
            return Err(UrlRejection::UnsupportedScheme);
        }
        if url.host_str() != Some(self.host.as_str()) {
            return Err(UrlRejection::HostNotAllowed);
        }
        if url.port().is_some() {
            return Err(UrlRejection::PortNotAllowed);
        }

        let path = url.path();
        let prefix_no_slash = self
            .path_prefix
            .strip_suffix('/')
            .unwrap_or(&self.path_prefix);
        if path != self.path_prefix
            && path != prefix_no_slash
            && !path.starts_with(&self.path_prefix)
        {
            return Err(UrlRejection::OutOfScopePath);
        }

        if let Some(last_segment) = url.path_segments().and_then(|mut segs| segs.next_back())
            && let Some((_, ext)) = last_segment.rsplit_once('.')
        {
            let ext_lower = ext.to_ascii_lowercase();
            if STATIC_EXTENSIONS.contains(&ext_lower.as_str()) {
                return Err(UrlRejection::StaticAsset);
            }
        }

        if let Some(segments) = url.path_segments() {
            for segment in segments {
                let stem = segment
                    .rsplit_once('.')
                    .map_or(segment, |(prefix, _)| prefix);
                let stem_lower = stem.to_ascii_lowercase();
                if AUTH_SEGMENTS.contains(&stem_lower.as_str()) {
                    return Err(UrlRejection::AuthPage);
                }
            }
        }

        Ok(())
    }
}

/// Normalizes `raw` (resolving against `base` if provided) without applying a scope policy.
pub fn normalize(base: Option<&Url>, raw: &str) -> Result<Url, UrlRejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UrlRejection::Empty);
    }

    if has_traversal(trimmed) {
        return Err(UrlRejection::PathTraversal);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("data:")
        || lower.starts_with("ftp:")
    {
        return Err(UrlRejection::UnsupportedScheme);
    }

    let mut url = match base {
        Some(base_url) => base_url.join(trimmed),
        None => Url::parse(trimmed),
    }
    .map_err(|_| UrlRejection::Unparseable)?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(UrlRejection::UnsupportedScheme);
    }

    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlRejection::Credentials);
    }

    url.set_fragment(None);

    if url.query().is_some() {
        let mut kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| !is_tracking_param(k))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        kept.sort();
        if kept.is_empty() {
            url.set_query(None);
        } else {
            let encoded: String = kept
                .into_iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        encode_query_component(&k),
                        encode_query_component(&v)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            url.set_query(Some(&encoded));
        }
    }

    Ok(url)
}

fn has_traversal(raw: &str) -> bool {
    if raw.contains('\\') {
        return true;
    }

    let lower = raw.to_ascii_lowercase();
    if lower.contains("%2e%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return true;
    }

    let before_query_or_frag = raw.split(['?', '#']).next().unwrap_or(raw);
    let path_part = extract_raw_path(before_query_or_frag);
    path_part.split('/').any(|seg| seg == "..")
}

fn extract_raw_path(before_query_or_frag: &str) -> &str {
    if let Some((scheme, rest)) = before_query_or_frag.split_once("://")
        && !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return match rest.find('/') {
            Some(idx) => &rest[idx..],
            None => "",
        };
    }

    if let Some(rest) = before_query_or_frag.strip_prefix("//") {
        return match rest.find('/') {
            Some(idx) => &rest[idx..],
            None => "",
        };
    }

    before_query_or_frag
}

fn encode_query_component(component: &str) -> String {
    let mut out = String::with_capacity(component.len());
    for (idx, part) in component.split('/').enumerate() {
        if idx > 0 {
            out.push('/');
        }
        for chunk in url::form_urlencoded::byte_serialize(part.as_bytes()) {
            out.push_str(chunk);
        }
    }
    out
}

fn is_tracking_param(key: &str) -> bool {
    matches!(key, "src" | "gclid" | "fbclid" | "mc_cid" | "mc_eid") || key.starts_with("utm_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn site24x7_policy() -> ScopePolicy {
        ScopePolicy::new("www.site24x7.com", "/help/").expect("valid policy")
    }

    fn site24x7_base() -> Url {
        Url::parse("https://www.site24x7.com/help/admin/index.html").expect("valid base")
    }

    #[test]
    fn scope_policy_normalizes_host_and_prefix() {
        let p = ScopePolicy::new("WWW.Site24x7.COM", "/help").expect("policy");
        assert_eq!(p.host(), "www.site24x7.com");
        assert_eq!(p.path_prefix(), "/help/");

        assert!(ScopePolicy::new("", "/help/").is_err());
        assert!(ScopePolicy::new("www.site24x7.com:443", "/help/").is_err());
        assert!(ScopePolicy::new("www.site24x7.com", "help/").is_err());
    }

    #[test]
    fn required_url_table_tests() {
        let policy = site24x7_policy();
        let base = site24x7_base();

        let accepted_cases = [
            (
                "https://www.site24x7.com/help/admin.html?src=hlp-lft-nav#x",
                "https://www.site24x7.com/help/admin.html",
            ),
            (
                "adding-a-monitor.html?src=related-articles&utm_medium=help",
                "https://www.site24x7.com/help/admin/adding-a-monitor.html",
            ),
            (
                "/help/a.html?b=2&a=1",
                "https://www.site24x7.com/help/a.html?a=1&b=2",
            ),
            (
                "HTTPS://WWW.SITE24X7.COM:443/help/",
                "https://www.site24x7.com/help/",
            ),
            (
                "https://www.site24x7.com/help",
                "https://www.site24x7.com/help",
            ),
        ];

        for (input, expected) in accepted_cases {
            let normalized = policy
                .normalize(Some(&base), input)
                .unwrap_or_else(|e| panic!("expected `{input}` to be accepted, got {e:?}"));
            assert_eq!(normalized.as_str(), expected, "input={input}");
        }

        let rejected_cases = [
            (
                "https://www.site24x7.com/helpdesk/x.html",
                UrlRejection::OutOfScopePath,
            ),
            (
                "https://www.site24x7.com/pricing.html",
                UrlRejection::OutOfScopePath,
            ),
            (
                "https://www.site24x7.eu/help/a.html",
                UrlRejection::HostNotAllowed,
            ),
            (
                "https://site24x7.com/help/a.html",
                UrlRejection::HostNotAllowed,
            ),
            (
                "http://www.site24x7.com/help/a.html",
                UrlRejection::UnsupportedScheme,
            ),
            (
                "https://www.site24x7.com:8443/help/",
                UrlRejection::PortNotAllowed,
            ),
            (
                "https://user:pw@www.site24x7.com/help/",
                UrlRejection::Credentials,
            ),
            ("/help/%2e%2e/admin", UrlRejection::PathTraversal),
            ("/help/../app/", UrlRejection::PathTraversal),
            ("/help/images/x.PNG", UrlRejection::StaticAsset),
            ("/help/pdf/guide.pdf", UrlRejection::StaticAsset),
            ("/help/login.html", UrlRejection::AuthPage),
            ("mailto:a@b.c", UrlRejection::UnsupportedScheme),
            ("", UrlRejection::Empty),
        ];

        for (input, expected) in rejected_cases {
            let actual = policy.normalize(Some(&base), input).expect_err(input);
            assert_eq!(actual, expected, "input={input}");
        }
    }

    #[test]
    fn standalone_normalize_allows_http_and_strips_all_tracking_keys() {
        let url = normalize(
            None,
            "http://example.com/docs?z=1&src=nav&utm_source=x&gclid=1&fbclid=2&mc_cid=3&mc_eid=4&a=2&a=1#frag",
        )
        .expect("normalized");
        assert_eq!(url.as_str(), "http://example.com/docs?a=1&a=2&z=1");

        assert_eq!(
            normalize(None, "javascript:alert(1)"),
            Err(UrlRejection::UnsupportedScheme)
        );
        assert_eq!(
            normalize(None, "ftp://example.com/file"),
            Err(UrlRejection::UnsupportedScheme)
        );
        assert_eq!(
            normalize(None, r"https://www.site24x7.com/help\x"),
            Err(UrlRejection::PathTraversal)
        );
        assert_eq!(
            normalize(None, "https://www.site24x7.com/help/%5cadmin"),
            Err(UrlRejection::PathTraversal)
        );
        assert_eq!(
            normalize(None, "https://www.site24x7.com/help/%2Fadmin"),
            Err(UrlRejection::PathTraversal)
        );

        let slash_query = normalize(Some(&site24x7_base()), "?/").expect("slash query");
        assert_eq!(
            normalize(Some(&site24x7_base()), slash_query.as_str()),
            Ok(slash_query)
        );
    }

    proptest! {
        #[test]
        fn normalization_is_idempotent_for_arbitrary_and_structured_inputs(
            raw in prop_oneof![
                "https?://[a-z0-9.-]{1,20}(:[0-9]{2,5})?(/[a-zA-Z0-9._%-]{0,15}){0,4}(\\?[a-z0-9_=&%.-]{0,40})?(#[a-z0-9_-]{0,15})?",
                "(/[a-zA-Z0-9._%-]{0,12}){1,4}(\\?[a-z0-9_=&%.-]{0,30})?",
                any::<String>(),
            ]
        ) {
            let base = site24x7_base();
            if let Ok(first) = normalize(Some(&base), &raw) {
                let second = normalize(Some(&base), first.as_str());
                prop_assert_eq!(second, Ok(first.clone()));
                let third = normalize(None, first.as_str());
                prop_assert_eq!(third, Ok(first));
            }
        }

        #[test]
        fn non_allowed_host_is_never_accepted(
            host in "[a-z0-9.-]{1,30}",
            path in "(/[a-z0-9._-]{0,12}){0,4}",
            query in "(\\?[a-z0-9_=&-]{0,20})?",
        ) {
            prop_assume!(host != "www.site24x7.com");
            let policy = site24x7_policy();
            let candidate = format!("https://{host}{path}{query}");
            prop_assert!(policy.normalize(None, &candidate).is_err());
        }
    }
}
