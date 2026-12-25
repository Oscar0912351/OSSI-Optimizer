use std::collections::{HashMap, VecDeque};

const CACHE_LIMIT: usize = 256;

#[derive(Default)]
pub(crate) struct IconCache {
    entries: HashMap<String, Option<String>>,
    order: VecDeque<String>,
}

impl IconCache {
    pub(crate) fn get(&self, key: &str) -> Option<Option<String>> {
        self.entries.get(key).cloned()
    }

    pub(crate) fn insert(&mut self, key: String, icon: Option<String>) {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = icon;
            return;
        }
        if self.entries.len() == CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, icon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_entries_and_eviction_reloads_oldest() {
        let mut cache = IconCache::default();
        for index in 0..(CACHE_LIMIT * 4) {
            cache.insert(index.to_string(), Some(format!("icon-{index}")));
        }
        assert_eq!(cache.entries.len(), CACHE_LIMIT);
        assert_eq!(cache.get("0"), None);
        assert_eq!(
            cache.get(&(CACHE_LIMIT * 3).to_string()),
            Some(Some(format!("icon-{}", CACHE_LIMIT * 3)))
        );
        assert_eq!(
            cache.get(&(CACHE_LIMIT * 4 - 1).to_string()),
            Some(Some(format!("icon-{}", CACHE_LIMIT * 4 - 1)))
        );
    }

    #[test]
    fn caches_missing_icons_and_replaces_existing_entries() {
        let mut cache = IconCache::default();
        cache.insert("missing".into(), None);
        assert_eq!(cache.get("missing"), Some(None));
        cache.insert("missing".into(), Some("now-present".into()));
        assert_eq!(cache.get("missing"), Some(Some("now-present".into())));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.order.len(), 1);
    }
}
