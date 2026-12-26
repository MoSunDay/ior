//! Explicit candidate reordering (`promote_flat` / `move_flat`) backed by
//! [`crate::user_dict`] frequencies so user-chosen rankings persist seamlessly
//! across sessions via `userdb.tsv`.

use crate::decoder::{user_lookup_variants, Candidate};
use crate::session::{
    self, decode_input, normalized_key, page_size, uncovered_remainder, Session,
    FLAT_CANDIDATE_LIMIT,
};
use crate::user_dict;

/// Outcome of an explicit candidate reorder operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReorderOutcome {
    /// Candidate moved to `new_flat_index`.
    Moved { text: String, new_flat_index: usize },
    /// Candidate is already in place or cannot cross span boundaries.
    Unchanged,
    /// `flat_index` addresses no candidate in the current list.
    OutOfRange,
}

/// Promotes the candidate at `flat_index` directly to rank #1 of its key group
/// (typically flat index 0) and updates `s.page` to follow it.
pub fn promote_flat(s: &mut Session, flat_index: usize) -> ReorderOutcome {
    let cands = session::candidates(s, FLAT_CANDIDATE_LIMIT);
    let Some(cand) = cands.get(flat_index) else {
        return ReorderOutcome::OutOfRange;
    };
    let Some(key) = candidate_key(s, cand) else {
        return ReorderOutcome::Unchanged;
    };
    let first_same = cands
        .iter()
        .position(|c| candidate_key(s, c).as_deref() == Some(key.as_str()))
        .unwrap_or(flat_index);
    if first_same == flat_index {
        return ReorderOutcome::Unchanged;
    }

    let max_freq = user_lookup_variants(&s.user_dict, &s.config.fuzzy, &key)
        .into_iter()
        .map(|(_, f)| f)
        .max()
        .unwrap_or(0);
    user_dict::set_freq(
        &mut s.user_dict,
        &key,
        &cand.text,
        max_freq.saturating_add(1),
    );

    finish_reorder(s, &cand.text, flat_index)
}

/// Moves the candidate at `flat_index` by one slot (`delta < 0`: earlier /
/// left, `delta > 0`: later / right) within its key group and updates `s.page`
/// so the moved candidate remains visible.
pub fn move_flat(s: &mut Session, flat_index: usize, delta: i32) -> ReorderOutcome {
    if delta == 0 {
        return ReorderOutcome::Unchanged;
    }
    let cands = session::candidates(s, FLAT_CANDIDATE_LIMIT);
    let Some(cand) = cands.get(flat_index) else {
        return ReorderOutcome::OutOfRange;
    };
    let target_index = if delta < 0 {
        match flat_index.checked_sub(1) {
            Some(i) => i,
            None => return ReorderOutcome::Unchanged,
        }
    } else if flat_index + 1 < cands.len() {
        flat_index + 1
    } else {
        return ReorderOutcome::Unchanged;
    };
    let neighbor = &cands[target_index];
    let Some(key) = candidate_key(s, cand) else {
        return ReorderOutcome::Unchanged;
    };
    if candidate_key(s, neighbor).as_deref() != Some(key.as_str()) {
        return ReorderOutcome::Unchanged;
    }

    let end = flat_index.max(target_index);
    let mut group: Vec<String> = cands[..=end]
        .iter()
        .filter(|c| candidate_key(s, c).as_deref() == Some(key.as_str()))
        .map(|c| c.text.clone())
        .collect();
    let Some(pos_a) = group.iter().position(|t| t == &cand.text) else {
        return ReorderOutcome::Unchanged;
    };
    let Some(pos_b) = group.iter().position(|t| t == &neighbor.text) else {
        return ReorderOutcome::Unchanged;
    };
    group.swap(pos_a, pos_b);

    let floor_freq = user_lookup_variants(&s.user_dict, &s.config.fuzzy, &key)
        .into_iter()
        .filter(|(h, _)| !group.iter().any(|g| g == h))
        .map(|(_, f)| f)
        .max()
        .unwrap_or(0);
    let len = group.len() as u32;
    for (rank, text) in group.iter().enumerate() {
        let freq = floor_freq.saturating_add(len - rank as u32);
        user_dict::set_freq(&mut s.user_dict, &key, text, freq);
    }

    finish_reorder(s, &cand.text, flat_index)
}

fn finish_reorder(s: &mut Session, moved_text: &str, old_index: usize) -> ReorderOutcome {
    let updated = session::candidates(s, FLAT_CANDIDATE_LIMIT);
    let new_index = updated
        .iter()
        .position(|c| c.text == moved_text)
        .unwrap_or(old_index);
    if new_index == old_index {
        return ReorderOutcome::Unchanged;
    }
    s.page = new_index / page_size(s);
    ReorderOutcome::Moved {
        text: moved_text.to_string(),
        new_flat_index: new_index,
    }
}

/// Resolves the canonical `user_dict` key for a displayed candidate, mirroring
/// `session::delete_flat` while also covering 简拼/prefix-fallback candidates.
fn candidate_key(s: &Session, cand: &Candidate) -> Option<String> {
    if uncovered_remainder(s, cand).is_some() {
        return (!cand.pinyin.is_empty()).then(|| cand.pinyin.clone());
    }
    normalized_key(&decode_input(s))
        .or_else(|| (!cand.pinyin.is_empty()).then(|| cand.pinyin.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;
    use crate::dict::Dictionary;
    use crate::session::{current_page, new_session_with, next_page, process_key, set_lm};

    fn xian_session() -> Session {
        let tsv = "xian\t现\t900\nxian\t先\t800\nxian\t显\t700\nxian\t线\t600\nxian\t限\t500\nxian\t县\t400\n";
        let dict = Dictionary::from_tsv(tsv).expect("valid tsv");
        let mut s = new_session_with(default_config(), dict);
        for ch in "xian".chars() {
            process_key(&mut s, ch);
        }
        s
    }

    fn texts(s: &Session) -> Vec<String> {
        session::candidates(s, 10)
            .into_iter()
            .map(|c| c.text)
            .collect()
    }

    #[test]
    fn promote_flat_moves_candidate_to_first_and_persists_in_userdb() {
        let mut s = xian_session();
        assert_eq!(texts(&s), vec!["现", "先", "显", "线", "限", "县"]);

        // Promote #3 ("显", flat index 2) directly to #1.
        let out = promote_flat(&mut s, 2);
        assert_eq!(
            out,
            ReorderOutcome::Moved {
                text: "显".into(),
                new_flat_index: 0,
            }
        );
        assert_eq!(texts(&s), vec!["显", "现", "先", "线", "限", "县"]);
        assert_eq!(s.page, 0);

        // Promoting #1 again is a clean no-op.
        assert_eq!(promote_flat(&mut s, 0), ReorderOutcome::Unchanged);

        // Promote from page 2 ("县", flat index 5) jumps page back to 0.
        assert!(next_page(&mut s));
        assert_eq!(s.page, 1);
        assert_eq!(current_page(&s)[0].text, "县");
        let out2 = promote_flat(&mut s, 5);
        assert_eq!(
            out2,
            ReorderOutcome::Moved {
                text: "县".into(),
                new_flat_index: 0,
            }
        );
        assert_eq!(s.page, 0);
        assert_eq!(texts(&s), vec!["县", "显", "现", "先", "线", "限"]);

        // Snapshot round-trip preserves exact promoted ordering.
        let snap = user_dict::to_snapshot(&s.user_dict);
        let reloaded = user_dict::from_snapshot(&snap).expect("snapshot");
        let mut s2 = xian_session();
        s2.user_dict = reloaded;
        assert_eq!(texts(&s2), vec!["县", "显", "现", "先", "线", "限"]);
    }

    #[test]
    fn move_flat_swaps_adjacent_candidates_up_and_down() {
        let mut s = xian_session();
        assert_eq!(texts(&s), vec!["现", "先", "显", "线", "限", "县"]);

        // Move "显" (index 2) up 1 slot -> swaps with "先".
        assert_eq!(
            move_flat(&mut s, 2, -1),
            ReorderOutcome::Moved {
                text: "显".into(),
                new_flat_index: 1,
            }
        );
        assert_eq!(texts(&s), vec!["现", "显", "先", "线", "限", "县"]);

        // Move "现" (index 0) down 1 slot -> swaps with "显".
        assert_eq!(
            move_flat(&mut s, 0, 1),
            ReorderOutcome::Moved {
                text: "现".into(),
                new_flat_index: 1,
            }
        );
        assert_eq!(texts(&s), vec!["显", "现", "先", "线", "限", "县"]);

        // Out-of-range index returns OutOfRange cleanly.
        assert_eq!(move_flat(&mut s, 99, -1), ReorderOutcome::OutOfRange);
    }

    #[test]
    fn promote_and_move_work_for_multi_syllable_lm_beam_sentences() {
        let dict = crate::beam_search::tests::fixture_dict();
        let gram = crate::beam_search::tests::fixture_gram();
        let mut s = new_session_with(default_config(), dict);
        set_lm(&mut s, Some(gram));
        for ch in "jintiantianqibucuo".chars() {
            process_key(&mut s, ch);
        }
        let before = texts(&s);
        assert!(
            before.len() >= 2,
            "expected >=2 beam candidates: {before:?}"
        );
        let second = before[1].clone();

        let out = promote_flat(&mut s, 1);
        assert_eq!(
            out,
            ReorderOutcome::Moved {
                text: second.clone(),
                new_flat_index: 0,
            }
        );
        let after = texts(&s);
        assert_eq!(after[0], second);
        assert_eq!(after[1], before[0]);
    }
}
