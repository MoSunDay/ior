//! Deterministic 2-way & 3-way semantic merge for cross-device personal lexicon
//! synchronization (`06-3`).
//!
//! Designed so Linux & macOS devices syncing `lexicon.tsv` via Git, Syncthing,
//! or iCloud can merge concurrent edits cleanly without losing aliases, tags,
//! or intentional deletions. Pure functions, zero external dependencies.

use std::collections::{BTreeMap, BTreeSet};

use super::{normalize_entry, query, Lexicon, LexiconEntry, LexiconScope};

/// Conflict-resolution preference when both devices modified the same scalar field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergePolicy {
    /// Merge set fields (`pinyins`, `aliases`, `tags`) as unions, keep higher
    /// priority and logical OR of `pinned`/`always_llm`/scopes, keep edited side
    /// on edit-vs-delete conflicts, and prefer local on diverging descriptions.
    #[default]
    Union,
    /// Prefer local value on scalar divergence or edit-vs-delete conflicts while
    /// still uniting non-conflicting set additions.
    PreferLocal,
    /// Prefer remote value on scalar divergence or edit-vs-delete conflicts while
    /// still uniting non-conflicting set additions.
    PreferRemote,
}

impl MergePolicy {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "union" => Ok(Self::Union),
            "local" | "prefer-local" | "ours" => Ok(Self::PreferLocal),
            "remote" | "prefer-remote" | "theirs" => Ok(Self::PreferRemote),
            other => Err(format!(
                "unknown merge policy `{other}` (expected union, local, or remote)"
            )),
        }
    }
}

/// Kind of semantic conflict observed during a 2-way or 3-way merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    /// Both sides modified the same scalar field to different values.
    ScalarDiverged,
    /// One side deleted a base entry while the other side edited it.
    EditVsDelete,
}

/// Diagnostic item describing how one conflict on `term` was resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    pub term: String,
    pub kind: ConflictKind,
    pub detail: String,
}

/// Output of [`merge_three_way`] / [`merge_two_way`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeResult {
    pub merged: Lexicon,
    pub added_from_remote: Vec<String>,
    pub updated: Vec<String>,
    pub deleted_propagated: Vec<String>,
    pub conflicts: Vec<MergeConflict>,
}

/// Performs a deterministic 2-way semantic merge (`base = None`).
pub fn merge_two_way(local: &Lexicon, remote: &Lexicon, policy: MergePolicy) -> MergeResult {
    merge_three_way(None, local, remote, policy)
}

/// Performs a deterministic 3-way (or 2-way when `base` is `None`) semantic
/// merge between `local` and `remote`.
pub fn merge_three_way(
    base: Option<&Lexicon>,
    local: &Lexicon,
    remote: &Lexicon,
    policy: MergePolicy,
) -> MergeResult {
    let mut terms: BTreeSet<&str> = BTreeSet::new();
    if let Some(b) = base {
        terms.extend(b.entries.keys().map(String::as_str));
    }
    terms.extend(local.entries.keys().map(String::as_str));
    terms.extend(remote.entries.keys().map(String::as_str));

    let mut merged_map: BTreeMap<String, LexiconEntry> = BTreeMap::new();
    let mut added_from_remote = Vec::new();
    let mut updated = Vec::new();
    let mut deleted_propagated = Vec::new();
    let mut conflicts = Vec::new();

    for term in terms {
        let b = base.and_then(|lex| lex.entries.get(term));
        let l = local.entries.get(term);
        let r = remote.entries.get(term);

        match (b, l, r) {
            // Only present on local (new or unchanged vs missing remote).
            (None, Some(le), None) => {
                merged_map.insert(le.term.clone(), le.clone());
            }
            // Only present on remote (added remotely).
            (None, None, Some(re)) => {
                merged_map.insert(re.term.clone(), re.clone());
                added_from_remote.push(re.term.clone());
            }
            // Deleted on remote; check if local edited it since base.
            (Some(be), Some(le), None) => {
                if le == be {
                    deleted_propagated.push(be.term.clone());
                } else {
                    match policy {
                        MergePolicy::PreferRemote => {
                            deleted_propagated.push(be.term.clone());
                            conflicts.push(MergeConflict {
                                term: be.term.clone(),
                                kind: ConflictKind::EditVsDelete,
                                detail: "edited locally, deleted remotely -> deleted (remote)"
                                    .into(),
                            });
                        }
                        MergePolicy::Union | MergePolicy::PreferLocal => {
                            merged_map.insert(le.term.clone(), le.clone());
                            conflicts.push(MergeConflict {
                                term: be.term.clone(),
                                kind: ConflictKind::EditVsDelete,
                                detail: "edited locally, deleted remotely -> kept local edit"
                                    .into(),
                            });
                        }
                    }
                }
            }
            // Deleted on local; check if remote edited it since base.
            (Some(be), None, Some(re)) => {
                if re == be {
                    deleted_propagated.push(be.term.clone());
                } else {
                    match policy {
                        MergePolicy::PreferLocal => {
                            deleted_propagated.push(be.term.clone());
                            conflicts.push(MergeConflict {
                                term: be.term.clone(),
                                kind: ConflictKind::EditVsDelete,
                                detail: "deleted locally, edited remotely -> deleted (local)"
                                    .into(),
                            });
                        }
                        MergePolicy::Union | MergePolicy::PreferRemote => {
                            merged_map.insert(re.term.clone(), re.clone());
                            added_from_remote.push(re.term.clone());
                            conflicts.push(MergeConflict {
                                term: be.term.clone(),
                                kind: ConflictKind::EditVsDelete,
                                detail: "deleted locally, edited remotely -> kept remote edit"
                                    .into(),
                            });
                        }
                    }
                }
            }
            // Deleted on both sides.
            (Some(be), None, None) => {
                deleted_propagated.push(be.term.clone());
            }
            // Present on both local and remote.
            (base_opt, Some(le), Some(re)) => {
                if le == re {
                    merged_map.insert(le.term.clone(), le.clone());
                    continue;
                }
                if base_opt.is_some_and(|be| le == be) {
                    merged_map.insert(re.term.clone(), re.clone());
                    updated.push(re.term.clone());
                    continue;
                }
                if base_opt.is_some_and(|be| re == be) {
                    merged_map.insert(le.term.clone(), le.clone());
                    continue;
                }
                let merged_entry = merge_entry(base_opt, le, re, policy, &mut conflicts);
                if merged_entry != *le {
                    updated.push(merged_entry.term.clone());
                }
                merged_map.insert(merged_entry.term.clone(), merged_entry);
            }
            (None, None, None) => {}
        }
    }

    let mut merged = Lexicon {
        entries: merged_map,
        ..Lexicon::default()
    };
    query::rebuild_indexes(&mut merged);

    MergeResult {
        merged,
        added_from_remote,
        updated,
        deleted_propagated,
        conflicts,
    }
}

fn merge_entry(
    base: Option<&LexiconEntry>,
    local: &LexiconEntry,
    remote: &LexiconEntry,
    policy: MergePolicy,
    conflicts: &mut Vec<MergeConflict>,
) -> LexiconEntry {
    let pinyins = merge_set(
        base.map(|b| &b.pinyins[..]),
        &local.pinyins,
        &remote.pinyins,
    );
    let aliases = merge_set(
        base.map(|b| &b.aliases[..]),
        &local.aliases,
        &remote.aliases,
    );
    let tags = merge_set(base.map(|b| &b.tags[..]), &local.tags, &remote.tags);
    let term = &local.term;
    let description = merge_description(
        base.map(|b| b.description.as_str()),
        &local.description,
        &remote.description,
        policy,
        term,
        conflicts,
    );
    let mut ctx = ScalarCtx {
        term,
        policy,
        conflicts,
    };
    let priority = pick_scalar(
        &mut ctx,
        "priority",
        base.map(|b| b.priority),
        local.priority,
        remote.priority,
        local.priority.max(remote.priority),
    );
    let pinned = pick_bool(
        &mut ctx,
        "pinned",
        base.map(|b| b.pinned),
        local.pinned,
        remote.pinned,
    );
    let always_llm = pick_bool(
        &mut ctx,
        "always_llm",
        base.map(|b| b.always_llm),
        local.always_llm,
        remote.always_llm,
    );
    let enabled = pick_bool(
        &mut ctx,
        "enabled",
        base.map(|b| b.enabled),
        local.enabled,
        remote.enabled,
    );
    let scope = LexiconScope {
        pinyin: pick_bool(
            &mut ctx,
            "scope.pinyin",
            base.map(|b| b.scope.pinyin),
            local.scope.pinyin,
            remote.scope.pinyin,
        ),
        voice_asr: pick_bool(
            &mut ctx,
            "scope.voice_asr",
            base.map(|b| b.scope.voice_asr),
            local.scope.voice_asr,
            remote.scope.voice_asr,
        ),
        voice_llm: pick_bool(
            &mut ctx,
            "scope.voice_llm",
            base.map(|b| b.scope.voice_llm),
            local.scope.voice_llm,
            remote.scope.voice_llm,
        ),
    };

    let raw = LexiconEntry {
        term: local.term.clone(),
        pinyins,
        aliases,
        tags,
        description,
        priority,
        pinned,
        always_llm,
        scope,
        enabled,
    };
    normalize_entry(raw).unwrap_or_else(|_| local.clone())
}

struct ScalarCtx<'a> {
    term: &'a str,
    policy: MergePolicy,
    conflicts: &'a mut Vec<MergeConflict>,
}

fn pick_bool(
    ctx: &mut ScalarCtx<'_>,
    field: &str,
    base: Option<bool>,
    local: bool,
    remote: bool,
) -> bool {
    pick_scalar(ctx, field, base, local, remote, local || remote)
}

fn pick_scalar<T: Copy + PartialEq + std::fmt::Debug>(
    ctx: &mut ScalarCtx<'_>,
    field: &str,
    base: Option<T>,
    local: T,
    remote: T,
    union_val: T,
) -> T {
    if local == remote || base.is_some_and(|b| remote == b) {
        return local;
    }
    if base.is_some_and(|b| local == b) {
        return remote;
    }
    let chosen = match ctx.policy {
        MergePolicy::Union => union_val,
        MergePolicy::PreferLocal => local,
        MergePolicy::PreferRemote => remote,
    };
    ctx.conflicts.push(MergeConflict {
        term: ctx.term.to_string(),
        kind: ConflictKind::ScalarDiverged,
        detail: format!("{field} diverged ({local:?} vs {remote:?}) -> {chosen:?}"),
    });
    chosen
}

/// 3-way set merge: keeps items in both, adds newly added items from either
/// side, and honors deletions of base items when the other side didn't re-add.
fn merge_set(base: Option<&[String]>, local: &[String], remote: &[String]) -> Vec<String> {
    let l_set: BTreeSet<&str> = local.iter().map(String::as_str).collect();
    let r_set: BTreeSet<&str> = remote.iter().map(String::as_str).collect();
    let Some(b_slice) = base else {
        return l_set.union(&r_set).map(|s| (*s).to_string()).collect();
    };
    let b_set: BTreeSet<&str> = b_slice.iter().map(String::as_str).collect();
    let mut out: BTreeSet<&str> = BTreeSet::new();
    for item in l_set.union(&r_set) {
        if !b_set.contains(item) || (l_set.contains(item) && r_set.contains(item)) {
            out.insert(item);
        }
    }
    out.into_iter().map(str::to_string).collect()
}

fn merge_description(
    base: Option<&str>,
    local: &str,
    remote: &str,
    policy: MergePolicy,
    term: &str,
    conflicts: &mut Vec<MergeConflict>,
) -> String {
    if local == remote || base.is_some_and(|b| remote == b) {
        return local.to_string();
    }
    if base.is_some_and(|b| local == b) {
        return remote.to_string();
    }
    if local.is_empty() {
        return remote.to_string();
    }
    if remote.is_empty() {
        return local.to_string();
    }
    let chosen = match policy {
        MergePolicy::PreferRemote => remote,
        MergePolicy::Union | MergePolicy::PreferLocal => local,
    };
    conflicts.push(MergeConflict {
        term: term.to_string(),
        kind: ConflictKind::ScalarDiverged,
        detail: format!("description diverged -> kept `{chosen}`"),
    });
    chosen.to_string()
}
