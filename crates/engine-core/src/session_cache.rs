//! Stale-proof per-session candidate cache (zero-allocation hits) and
//! bounded cross-keystroke `SlotCache` persistence for incremental beam typing.

use std::collections::HashMap;

use crate::beam_search::SlotCache;
use crate::config::{DoublePinyin, FuzzyConfig};
use crate::decoder::Candidate;

/// Maximum cached `(pinyin_key -> WordCand list)` entries retained within one
/// composition before clearing to keep memory strictly bounded.
pub(crate) const MAX_SLOT_CACHE_KEYS: usize = 512;

/// Copyable metadata fingerprint for zero-allocation [`CandidateCache`] hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CandidateCacheMeta {
    pub(crate) limit: usize,
    pub(crate) fuzzy: FuzzyConfig,
    pub(crate) double_pinyin: DoublePinyin,
    pub(crate) dp_ptr: usize,
    pub(crate) user_learning: bool,
    pub(crate) user_rev: u64,
    pub(crate) user_len: usize,
    pub(crate) lex_rev: u64,
    pub(crate) lex_len: usize,
    pub(crate) dict_ptr: usize,
    pub(crate) lm_ptr: usize,
}

/// Per-keystroke flat candidate list cache eliminating redundant re-decoding
/// across `current_page` / `page_count` / `select_flat` with zero `String`
/// allocations on cache hits.
#[derive(Debug, Default)]
pub(crate) struct CandidateCache {
    raw: String,
    meta: Option<CandidateCacheMeta>,
    items: Vec<Candidate>,
}

impl CandidateCache {
    #[inline]
    pub(crate) fn get(&self, raw: &str, meta: CandidateCacheMeta) -> Option<&[Candidate]> {
        if self.meta == Some(meta) && self.raw == raw {
            Some(&self.items)
        } else {
            None
        }
    }

    pub(crate) fn store(&mut self, raw: &str, meta: CandidateCacheMeta, items: Vec<Candidate>) {
        self.raw.clear();
        self.raw.push_str(raw);
        self.meta = Some(meta);
        self.items = items;
    }
}

/// Fingerprint governing validity of [`PersistentSlotCache`] entries (which
/// include dictionary, user-dict, lexicon, fuzzy, and LM-precomputed scores).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SlotCacheFingerprint {
    pub(crate) fuzzy: FuzzyConfig,
    pub(crate) user_learning: bool,
    pub(crate) user_rev: u64,
    pub(crate) user_len: usize,
    pub(crate) lex_rev: u64,
    pub(crate) lex_len: usize,
    pub(crate) dict_ptr: usize,
    pub(crate) lm_ptr: usize,
}

/// Cross-keystroke lattice word-slot cache owned by [`crate::session::Session`].
#[derive(Default)]
pub(crate) struct PersistentSlotCache {
    fp: Option<SlotCacheFingerprint>,
    slots: SlotCache,
}

impl std::fmt::Debug for PersistentSlotCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistentSlotCache")
            .field("fp", &self.fp)
            .field("len", &self.slots.len())
            .finish()
    }
}

impl PersistentSlotCache {
    /// Returns a valid mutable [`SlotCache`] for `fp`, clearing automatically
    /// whenever the fingerprint changed or the entry bound was reached.
    pub(crate) fn prepare(&mut self, fp: SlotCacheFingerprint) -> &mut SlotCache {
        if self.fp != Some(fp) || self.slots.len() >= MAX_SLOT_CACHE_KEYS {
            self.slots.clear();
            self.fp = Some(fp);
        }
        if self.slots.capacity() == 0 {
            self.slots = HashMap::with_capacity(64);
        }
        &mut self.slots
    }

    /// Drops all cached word slots (invoked on composition reset/commit).
    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.fp = None;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
}

#[cfg(test)]
mod tests {
    use crate::beam_search::tests::{fixture_dict, fixture_gram};
    use crate::config::{EngineConfig, FuzzyConfig};
    use crate::lexicon;
    use crate::session;
    use crate::user_dict;

    #[test]
    fn incremental_slot_cache_reuses_across_keys_and_invalidates_on_mutations() {
        let mut s = session::new_session_with(EngineConfig::default(), fixture_dict());
        session::set_lm(&mut s, Some(fixture_gram()));

        for ch in "jintiantianqibucuo".chars() {
            let _ = session::process_key(&mut s, ch);
            let _ = session::current_page(&s);
        }
        assert!(
            session::slot_cache_len(&s) > 0,
            "multi-syllable beam typing must populate persistent SlotCache"
        );
        let top_before = session::candidates(&s, 5)[0].text.clone();
        assert_eq!(top_before, "今天天气不错");

        // Fresh uncached session must produce identical candidates.
        let mut fresh = session::new_session_with(EngineConfig::default(), fixture_dict());
        session::set_lm(&mut fresh, Some(fixture_gram()));
        fresh.raw = s.raw.clone();
        assert_eq!(session::candidates(&s, 5), session::candidates(&fresh, 5));

        // 1) user_dict mutation invalidates SlotCache immediately.
        for _ in 0..8 {
            user_dict::learn(&mut s.user_dict, "jin'tian", "金田");
        }
        let after_user = session::candidates(&s, 5);
        assert!(
            after_user.iter().any(|c| c.text.starts_with("金田")),
            "user_dict learn must invalidate cached slots: {after_user:?}"
        );

        // 2) lexicon mutation invalidates SlotCache immediately.
        let mut lex = lexicon::new();
        let mut entry = lexicon::new_entry("今甜", vec!["jin'tian".to_string()]);
        entry.pinned = true;
        lexicon::upsert(&mut lex, entry).expect("upsert lexicon");
        session::set_lexicon(&mut s, lex);
        let after_lex = session::candidates(&s, 5);
        assert!(
            after_lex.iter().any(|c| c.text.contains("今甜")),
            "lexicon update must invalidate cached slots: {after_lex:?}"
        );

        // 3) fuzzy config change invalidates SlotCache cleanly.
        s.config.fuzzy = FuzzyConfig {
            in_ing: true,
            ..FuzzyConfig::default()
        };
        let _ = session::candidates(&s, 5);

        // 4) reset clears cached slots.
        session::reset(&mut s);
        assert_eq!(session::slot_cache_len(&s), 0);
    }
}
