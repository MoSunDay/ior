//! Tests for sync-friendly byte determinism and 2-way / 3-way semantic merge (`06-3`).

use engine_core::lexicon::{
    self, merge_three_way, merge_two_way, new_entry, ConflictKind, Lexicon, MergePolicy,
};
use engine_core::lexicon_store;

fn entry(
    term: &str,
    py: &str,
    aliases: &[&str],
    tags: &[&str],
    desc: &str,
) -> lexicon::LexiconEntry {
    let mut e = new_entry(term, vec![py.to_string()]);
    e.aliases = aliases.iter().map(|s| (*s).to_string()).collect();
    e.tags = tags.iter().map(|s| (*s).to_string()).collect();
    e.description = desc.to_string();
    e
}

#[test]
fn equivalent_lexicons_serialize_byte_identically_regardless_of_order() {
    let mut a = lexicon::new();
    lexicon::upsert(
        &mut a,
        entry(
            "仙盟问道",
            "xian'meng'wen'dao",
            &["先蒙问道", "仙门问道"],
            &["游戏", "项目"],
            "MMO",
        ),
    )
    .unwrap();
    lexicon::upsert(
        &mut a,
        entry(
            "Opencoder",
            "opencoder",
            &["欧朋扣得", "欧鹏扣德"],
            &["工具", "AI"],
            "控制台",
        ),
    )
    .unwrap();

    let mut b = lexicon::new();
    lexicon::upsert(
        &mut b,
        entry(
            "Opencoder",
            "opencoder",
            &["欧鹏扣德", "欧朋扣得", "欧鹏扣德"],
            &["AI", "工具"],
            "控制台",
        ),
    )
    .unwrap();
    lexicon::upsert(
        &mut b,
        entry(
            "仙盟问道",
            "xian'meng'wen'dao",
            &["仙门问道", "先蒙问道"],
            &["项目", "游戏"],
            "MMO",
        ),
    )
    .unwrap();

    let bytes_a = lexicon_store::to_tsv(&a);
    let bytes_b = lexicon_store::to_tsv(&b);
    assert_eq!(bytes_a, bytes_b, "sync format must be byte-identical");

    // CRLF round-trip normalizes back to exact LF bytes.
    let crlf = String::from_utf8(bytes_a.clone())
        .unwrap()
        .replace('\n', "\r\n");
    let reparsed = lexicon_store::from_tsv(crlf.as_bytes()).unwrap();
    assert_eq!(lexicon_store::to_tsv(&reparsed), bytes_a);
}

#[test]
fn two_way_union_merges_disjoint_additions_and_combines_aliases_tags() {
    let mut linux = lexicon::new();
    lexicon::upsert(
        &mut linux,
        entry("Opencoder", "opencoder", &["欧鹏扣德"], &["AI"], ""),
    )
    .unwrap();
    lexicon::upsert(
        &mut linux,
        entry("fcitx5", "fcitx5", &[], &["Linux"], "输入法框架"),
    )
    .unwrap();

    let mut macos = lexicon::new();
    lexicon::upsert(
        &mut macos,
        entry(
            "Opencoder",
            "opencoder",
            &["欧朋扣得"],
            &["工作"],
            "编排控制台",
        ),
    )
    .unwrap();
    lexicon::upsert(
        &mut macos,
        entry("IMK", "imk", &[], &["macOS"], "InputMethodKit"),
    )
    .unwrap();

    let res = merge_two_way(&linux, &macos, MergePolicy::Union);
    assert!(res.conflicts.is_empty(), "{:?}", res.conflicts);
    assert_eq!(res.added_from_remote, vec!["IMK"]);
    assert_eq!(res.updated, vec!["Opencoder"]);
    assert_eq!(lexicon::len(&res.merged), 3);

    let op = lexicon::get(&res.merged, "Opencoder").unwrap();
    assert_eq!(op.aliases, vec!["欧朋扣得", "欧鹏扣德"]);
    assert_eq!(op.tags, vec!["AI", "工作"]);
    assert_eq!(op.description, "编排控制台");
}

#[test]
fn three_way_propagates_clean_deletes_and_handles_edit_vs_delete_safely() {
    let mut base = lexicon::new();
    lexicon::upsert(
        &mut base,
        entry("旧词A", "jiu'ci'a", &["甲"], &["旧"], "desc"),
    )
    .unwrap();
    lexicon::upsert(&mut base, entry("旧词B", "jiu'ci'b", &[], &[], "原始说明")).unwrap();
    lexicon::upsert(
        &mut base,
        entry(
            "共享词",
            "gong'xiang'ci",
            &["误听一", "误听二"],
            &["共有"],
            "",
        ),
    )
    .unwrap();

    let mut local: Lexicon = base.clone();
    // Local cleanly deletes 旧词A and drops 误听一 on 共享词.
    lexicon::remove(&mut local, "旧词A");
    lexicon::remove_alias(&mut local, "共享词", "误听一");
    // Local edits 旧词B's description.
    let mut b_edit = lexicon::get(&local, "旧词B").unwrap().clone();
    b_edit.description = "本地更新说明".into();
    lexicon::upsert(&mut local, b_edit).unwrap();

    let mut remote: Lexicon = base.clone();
    // Remote deletes 旧词B (conflicts with local edit) and adds 误听三 to 共享词.
    lexicon::remove(&mut remote, "旧词B");
    lexicon::add_alias(&mut remote, "共享词", "误听三").unwrap();

    // Union: propagates 旧词A delete, keeps locally edited 旧词B with conflict,
    // propagates 误听一 removal AND adds 误听三 on 共享词!
    let res = merge_three_way(Some(&base), &local, &remote, MergePolicy::Union);
    assert!(lexicon::get(&res.merged, "旧词A").is_none());
    assert!(res.deleted_propagated.contains(&"旧词A".to_string()));
    assert_eq!(
        lexicon::get(&res.merged, "旧词B").unwrap().description,
        "本地更新说明"
    );
    assert_eq!(res.conflicts.len(), 1);
    assert_eq!(res.conflicts[0].kind, ConflictKind::EditVsDelete);
    assert_eq!(
        lexicon::get(&res.merged, "共享词").unwrap().aliases,
        vec!["误听三", "误听二"]
    );

    // PreferRemote drops 旧词B on edit-vs-delete conflict.
    let rem = merge_three_way(Some(&base), &local, &remote, MergePolicy::PreferRemote);
    assert!(lexicon::get(&rem.merged, "旧词B").is_none());
}

#[test]
fn scalar_divergence_respects_policy_and_records_conflict() {
    let mut base = lexicon::new();
    lexicon::upsert(&mut base, entry("词", "ci", &[], &[], "初版")).unwrap();
    let mut local = base.clone();
    let mut l = lexicon::get(&local, "词").unwrap().clone();
    l.description = "本地版".into();
    l.priority = 120;
    lexicon::upsert(&mut local, l).unwrap();

    let mut remote = base.clone();
    let mut r = lexicon::get(&remote, "词").unwrap().clone();
    r.description = "远端版".into();
    r.priority = 240;
    lexicon::upsert(&mut remote, r).unwrap();

    let union = merge_three_way(Some(&base), &local, &remote, MergePolicy::Union);
    let e_u = lexicon::get(&union.merged, "词").unwrap();
    assert_eq!(e_u.description, "本地版");
    assert_eq!(e_u.priority, 240);
    assert_eq!(union.conflicts.len(), 2);

    let pref_r = merge_three_way(Some(&base), &local, &remote, MergePolicy::PreferRemote);
    let e_r = lexicon::get(&pref_r.merged, "词").unwrap();
    assert_eq!(e_r.description, "远端版");
    assert_eq!(e_r.priority, 240);
}
