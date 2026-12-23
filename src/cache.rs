use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CacheInsertOutcome<K> {
    Inserted { evicted: Vec<K> },
    RejectedOversize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CacheStats {
    pub(crate) used_bytes: usize,
    pub(crate) max_bytes: usize,
    pub(crate) entries: usize,
    pub(crate) hits: u64,
    pub(crate) misses: u64,
    pub(crate) evictions: u64,
}

struct LruNode<K, V> {
    key: K,
    value: V,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Safe, zero-dependency, byte-budgeted O(1) LRU cache backed by an index-based doubly linked list.
pub(crate) struct ByteLruCache<K, V> {
    map: HashMap<K, usize>,
    nodes: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    used_bytes: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<K: Eq + Hash + Clone, V> ByteLruCache<K, V> {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            map: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            used_bytes: 0,
            max_bytes,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[allow(dead_code)]
    pub(crate) fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    #[allow(dead_code)]
    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            used_bytes: self.used_bytes,
            max_bytes: self.max_bytes,
            entries: self.map.len(),
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    /// Looks up a key without updating LRU recency or hit/miss counters.
    pub(crate) fn peek(&self, key: &K) -> Option<&V> {
        let &idx = self.map.get(key)?;
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    /// Looks up a key and promotes it to the most-recently-used position.
    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        let Some(&idx) = self.map.get(key) else {
            self.misses = self.misses.saturating_add(1);
            return None;
        };
        self.hits = self.hits.saturating_add(1);
        self.move_to_front(idx);
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    /// Inserts an entry accounting for `bytes`. Evicts least-recently-used entries until
    /// `used_bytes + bytes <= max_bytes`. Returns `false` if the single entry exceeds `max_bytes`
    /// and therefore was not stored.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) -> bool {
        matches!(
            self.insert_tracked(key, value, bytes),
            CacheInsertOutcome::Inserted { .. }
        )
    }

    /// Inserts an entry accounting for `bytes` and returns either all evicted keys or
    /// `CacheInsertOutcome::RejectedOversize` if the single entry exceeds `max_bytes`.
    pub(crate) fn insert_tracked(
        &mut self,
        key: K,
        value: V,
        bytes: usize,
    ) -> CacheInsertOutcome<K> {
        if let Some(existing_idx) = self.map.remove(&key) {
            self.remove_node(existing_idx);
        }
        if self.max_bytes == 0 || bytes > self.max_bytes {
            return CacheInsertOutcome::RejectedOversize;
        }

        let mut evicted = Vec::new();
        while self.used_bytes.saturating_add(bytes) > self.max_bytes {
            if let Some(ev_key) = self.evict_lru_key() {
                evicted.push(ev_key);
            } else {
                break;
            }
        }

        let idx = if let Some(slot) = self.free.pop() {
            self.nodes[slot] = Some(LruNode {
                key: key.clone(),
                value,
                bytes,
                prev: None,
                next: self.head,
            });
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(Some(LruNode {
                key: key.clone(),
                value,
                bytes,
                prev: None,
                next: self.head,
            }));
            slot
        };

        if let Some(old_head) = self.head {
            if let Some(node) = self.nodes[old_head].as_mut() {
                node.prev = Some(idx);
            }
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
        self.map.insert(key, idx);
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        CacheInsertOutcome::Inserted { evicted }
    }

    #[allow(dead_code)]
    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let idx = self.map.remove(key)?;
        self.remove_node(idx).map(|n| n.value)
    }

    #[allow(dead_code)]
    pub(crate) fn retain_where(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let mut to_remove = Vec::new();
        for (k, &idx) in &self.map {
            if let Some(node) = self.nodes[idx].as_ref()
                && !keep(k, &node.value)
            {
                to_remove.push(k.clone());
            }
        }
        for k in to_remove {
            let _ = self.remove(&k);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.used_bytes = 0;
    }

    fn evict_lru_key(&mut self) -> Option<K> {
        let tail_idx = self.tail?;
        let key = self.nodes[tail_idx].as_ref()?.key.clone();
        self.map.remove(&key);
        let _ = self.remove_node(tail_idx);
        self.evictions = self.evictions.saturating_add(1);
        Some(key)
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        let (prev, next) = match self.nodes[idx].as_ref() {
            Some(n) => (n.prev, n.next),
            None => return,
        };
        if let Some(p) = prev
            && let Some(pn) = self.nodes[p].as_mut()
        {
            pn.next = next;
        }
        if let Some(n) = next
            && let Some(nn) = self.nodes[n].as_mut()
        {
            nn.prev = prev;
        }
        if self.tail == Some(idx) {
            self.tail = prev;
        }
        if let Some(old_head) = self.head
            && let Some(hn) = self.nodes[old_head].as_mut()
        {
            hn.prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        if let Some(node) = self.nodes[idx].as_mut() {
            node.prev = None;
            node.next = self.head;
        }
        self.head = Some(idx);
    }

    fn remove_node(&mut self, idx: usize) -> Option<LruNode<K, V>> {
        let node = self.nodes[idx].take()?;
        self.used_bytes = self.used_bytes.saturating_sub(node.bytes);
        if let Some(p) = node.prev
            && let Some(pn) = self.nodes[p].as_mut()
        {
            pn.next = node.next;
        } else {
            self.head = node.next;
        }
        if let Some(n) = node.next
            && let Some(nn) = self.nodes[n].as_mut()
        {
            nn.prev = node.prev;
        } else {
            self.tail = node.prev;
        }
        self.free.push(idx);
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_byte_budget_and_lru_order() {
        let mut cache = ByteLruCache::new(100);
        assert!(cache.insert("a", 1, 40));
        assert!(cache.insert("b", 2, 40));
        assert_eq!(cache.used_bytes(), 80);

        // Promote "a" so "b" becomes LRU
        assert_eq!(cache.get(&"a"), Some(&1));
        assert!(cache.insert("c", 3, 40));

        assert_eq!(cache.len(), 2);
        assert_eq!(cache.used_bytes(), 80);
        assert!(cache.peek(&"b").is_none());
        assert_eq!(cache.peek(&"a"), Some(&1));
        assert_eq!(cache.peek(&"c"), Some(&3));
        assert_eq!(cache.stats().evictions, 1);
        assert_eq!(cache.stats().hits, 1);
    }

    #[test]
    fn rejects_oversize_entry_and_tracks_misses() {
        let mut cache = ByteLruCache::new(50);
        assert!(cache.insert("small", "ok", 20));
        assert!(!cache.insert("huge", "nope", 51));
        assert_eq!(cache.used_bytes(), 20);
        assert_eq!(cache.peek(&"small"), Some(&"ok"));
        assert_eq!(cache.get(&"missing"), None);
        assert_eq!(cache.stats().misses, 1);
    }

    #[test]
    fn retain_and_overwrite_keep_accounting_accurate() {
        let mut cache = ByteLruCache::new(100);
        assert!(cache.insert("k1", 10, 30));
        assert!(cache.insert("k2", 20, 30));
        assert!(cache.insert("k1", 11, 50));
        assert_eq!(cache.used_bytes(), 80);
        assert_eq!(cache.peek(&"k1"), Some(&11));

        cache.retain_where(|k, _| *k == "k1");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used_bytes(), 50);

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.used_bytes(), 0);
    }
}
