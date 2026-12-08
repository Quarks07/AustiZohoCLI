use std::collections::BTreeMap;

/// Captured snapshot of `S247_*` environment variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSnapshot {
    vars: BTreeMap<String, String>,
}

impl EnvSnapshot {
    /// Captures all UTF-8 `S247_*` variables from the process environment.
    pub fn capture() -> Self {
        let mut vars = BTreeMap::new();
        for (key, value) in std::env::vars_os() {
            let Some(key_str) = key.to_str() else {
                continue;
            };
            if !key_str.starts_with("S247_") {
                continue;
            }
            if let Ok(val_str) = value.into_string() {
                vars.insert(key_str.to_owned(), val_str);
            }
        }
        Self { vars }
    }

    /// Builds a snapshot from explicit key/value pairs (useful for deterministic tests).
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let vars = pairs
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        Self { vars }
    }

    /// Returns the value of `key` if set and non-empty. Empty variables count as unset.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars
            .get(key)
            .map(String::as_str)
            .filter(|val| !val.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::EnvSnapshot;

    #[test]
    fn empty_env_var_counts_as_unset() {
        let env = EnvSnapshot::from_pairs([
            ("S247_CHAT_MODEL", ""),
            ("S247_EMBEDDING_MODEL", "nomic-embed-text"),
        ]);
        assert_eq!(env.get("S247_CHAT_MODEL"), None);
        assert_eq!(env.get("S247_EMBEDDING_MODEL"), Some("nomic-embed-text"));
        assert_eq!(env.get("S247_OLLAMA_URL"), None);
    }

    #[test]
    fn whitespace_only_env_var_is_preserved_for_validation() {
        let env = EnvSnapshot::from_pairs([("S247_CHAT_MODEL", "   ")]);
        assert_eq!(env.get("S247_CHAT_MODEL"), Some("   "));
    }
}
