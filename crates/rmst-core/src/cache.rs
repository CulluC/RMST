use std::collections::HashMap;

const MAX_CACHE_ENTRIES: usize = 500;

/// Bounded per-session translation cache preventing repeated network calls for recurring
/// subtitles, menus, or static comic panels.
#[derive(Debug, Default)]
pub struct TranslationCache {
    entries: HashMap<String, String>,
}

impl TranslationCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|s| s.as_str())
    }

    pub fn put(&mut self, key: String, value: String) {
        if self.entries.len() >= MAX_CACHE_ENTRIES && !self.entries.contains_key(&key) {
            // Simple wholesale eviction (same trade-off as OverTranslate's RealtimeTranslationCache).
            self.entries.clear();
        }
        self.entries.insert(key, value);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_retrieves_and_clears_entries() {
        let mut cache = TranslationCache::new();
        assert!(cache.get("ms|zh-Hans|Hello").is_none());
        cache.put("ms|zh-Hans|Hello".into(), "你好".into());
        assert_eq!(cache.get("ms|zh-Hans|Hello"), Some("你好"));
        cache.clear();
        assert!(cache.is_empty());
    }
}
