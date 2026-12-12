use super::*;

fn sample_entry(term: &str, pinyin: &str) -> LexiconEntry {
    new_entry(term, vec![pinyin.to_string()])
}

#[test]
fn upsert_inspect_and_edit_including_rename() {
    let mut lex = new();
    assert!(is_empty(&lex));

    let mut e = sample_entry("仙盟问道", "xian meng wen dao");
    e.aliases = vec!["先蒙问道".into(), "仙盟问道".into(), "  先盟问道 ".into()];
    e.tags = vec!["项目".into(), "游戏".into(), "项目".into()];
    e.description = "全 Rust 帮战\n回合制仙侠 MMO".into();
    e.priority = 200;
    e.pinned = true;
    assert!(upsert(&mut lex, e).unwrap());
    assert_eq!(len(&lex), 1);

    let got = get(&lex, "仙盟问道").unwrap();
    assert_eq!(got.pinyins, vec!["xian'meng'wen'dao"]);
    assert_eq!(got.aliases, vec!["先盟问道", "先蒙问道"]);
    assert_eq!(got.tags, vec!["游戏", "项目"]);
    assert_eq!(got.description, "全 Rust 帮战 回合制仙侠 MMO");

    let mut updated = got.clone();
    updated.priority = 300;
    assert!(!upsert(&mut lex, updated).unwrap());
    assert_eq!(get(&lex, "仙盟问道").unwrap().priority, 300);

    let mut renamed = get(&lex, "仙盟问道").unwrap().clone();
    renamed.term = "仙盟问道OL".into();
    renamed.pinyins = vec!["xian'meng'wen'dao".into(), "xmwd".into()];
    update_entry(&mut lex, "仙盟问道", renamed).unwrap();
    assert!(get(&lex, "仙盟问道").is_none());
    assert!(get(&lex, "仙盟问道OL").is_some());
    assert_eq!(
        lookup_pinyin(&lex, "xian'meng'wen'dao"),
        vec![("仙盟问道OL".to_string(), 300, true)]
    );
}

#[test]
fn update_entry_rejects_missing_source_and_duplicate_target() {
    let mut lex = new();
    upsert(&mut lex, sample_entry("词甲", "ci'jia")).unwrap();
    upsert(&mut lex, sample_entry("词乙", "ci'yi")).unwrap();

    let missing = update_entry(&mut lex, "不存在", sample_entry("词丙", "ci'bing"));
    assert!(missing.unwrap_err().contains("does not exist"));

    let collide = update_entry(&mut lex, "词甲", sample_entry("词乙", "ci'yi"));
    assert!(collide.unwrap_err().contains("already exists"));
}

#[test]
fn enable_toggle_priority_and_alias_edits_update_runtime_indexes() {
    let mut lex = new();
    let mut a = sample_entry("Opencoder", "opencoder");
    a.pinyins.push("ou'peng'kou'de".into());
    a.priority = 100;
    upsert(&mut lex, a).unwrap();

    let mut b = sample_entry("OpenCoderPro", "opencoder");
    b.priority = 50;
    b.pinned = true;
    upsert(&mut lex, b).unwrap();

    let hits = lookup_pinyin(&lex, "opencoder");
    assert_eq!(hits[0], ("OpenCoderPro".to_string(), 50, true));
    assert_eq!(hits[1], ("Opencoder".to_string(), 100, false));

    assert!(set_enabled(&mut lex, "OpenCoderPro", false));
    assert_eq!(
        lookup_pinyin(&lex, "opencoder"),
        vec![("Opencoder".to_string(), 100, false)]
    );
    assert!(get(&lex, "OpenCoderPro").is_some());

    assert!(set_priority(&mut lex, "Opencoder", 500, true));
    assert_eq!(
        lookup_pinyin(&lex, "opencoder"),
        vec![("Opencoder".to_string(), 500, true)]
    );
    assert!(add_alias(&mut lex, "Opencoder", "欧鹏扣德").unwrap());
    assert!(!add_alias(&mut lex, "Opencoder", "欧鹏扣德").unwrap());
    assert_eq!(get(&lex, "Opencoder").unwrap().aliases, vec!["欧鹏扣德"]);
    assert!(remove_alias(&mut lex, "Opencoder", "欧鹏扣德"));
    assert!(get(&lex, "Opencoder").unwrap().aliases.is_empty());

    assert!(remove(&mut lex, "Opencoder"));
    assert!(lookup_pinyin(&lex, "opencoder").is_empty());
}

#[test]
fn search_tags_stats_and_diff_expose_supplemented_words() {
    let mut before = new();
    let mut e1 = sample_entry("Qwen3-ASR", "qwen3");
    e1.aliases = vec!["千问语音".into()];
    e1.tags = vec!["AI".into(), "语音".into()];
    e1.description = "远端语音识别模型".into();
    e1.always_llm = true;
    upsert(&mut before, e1).unwrap();

    let mut e2 = sample_entry("旧词", "jiu'ci");
    e2.scope.voice_asr = false;
    upsert(&mut before, e2).unwrap();

    let mut after = before.clone();
    remove(&mut after, "旧词");
    let mut e1_mod = get(&after, "Qwen3-ASR").unwrap().clone();
    e1_mod.priority = 999;
    upsert(&mut after, e1_mod).unwrap();
    let mut e3 = sample_entry("仙盟问道", "xian'meng'wen'dao");
    e3.tags = vec!["游戏".into()];
    e3.pinned = true;
    upsert(&mut after, e3).unwrap();

    assert_eq!(list_tags(&after), vec!["AI", "游戏", "语音"]);
    assert_eq!(filter_by_tag(&after, "ai").len(), 1);
    assert_eq!(search(&after, "千问").len(), 1);
    assert_eq!(search(&after, "xianmeng").len(), 1);
    assert_eq!(search(&after, "识别模型").len(), 1);
    assert_eq!(search(&after, "").len(), 2);

    let st = stats(&after);
    assert_eq!(
        st,
        LexiconStats {
            total: 2,
            enabled: 2,
            pinyin_active: 2,
            voice_asr_active: 2,
            voice_llm_active: 2,
            pinned: 1,
        }
    );

    let d = diff(&before, &after);
    assert_eq!(d.added, vec!["仙盟问道"]);
    assert_eq!(d.updated, vec!["Qwen3-ASR"]);
    assert_eq!(d.removed, vec!["旧词"]);
}

#[test]
fn initials_prefix_and_voice_channel_queries_respect_scope() {
    let mut lex = new();
    let mut a = sample_entry("仙盟问道", "xian'meng'wen'dao");
    a.priority = 200;
    upsert(&mut lex, a).unwrap();

    let mut b = sample_entry("仅语音词", "jin'yu'yin");
    b.scope = LexiconScope {
        pinyin: false,
        voice_asr: true,
        voice_llm: true,
    };
    b.always_llm = true;
    upsert(&mut lex, b).unwrap();

    assert_eq!(lookup_initials(&lex, "xm", 10), vec!["xian'meng'wen'dao"]);
    assert!(lookup_initials(&lex, "jy", 10).is_empty());
    assert_eq!(lookup_prefix(&lex, "xianm", 10)[0].1, "仙盟问道");
    assert!(lookup_prefix(&lex, "jinyu", 10).is_empty());

    let asr = voice_asr_entries(&lex);
    assert_eq!(asr.len(), 2);
    assert_eq!(asr[0].term, "仙盟问道");

    let llm = voice_llm_entries(&lex);
    assert_eq!(llm.len(), 2);
    assert_eq!(llm[0].term, "仅语音词");
}

#[test]
fn merge_and_validation_rules() {
    let mut base = new();
    upsert(&mut base, sample_entry("甲", "jia")).unwrap();
    let mut incoming = new();
    let mut mod_a = sample_entry("甲", "jia");
    mod_a.priority = 777;
    upsert(&mut incoming, mod_a).unwrap();
    upsert(&mut incoming, sample_entry("乙", "yi")).unwrap();

    merge(&mut base, &incoming, false);
    assert_eq!(get(&base, "甲").unwrap().priority, DEFAULT_PRIORITY);
    assert!(get(&base, "乙").is_some());

    merge(&mut base, &incoming, true);
    assert_eq!(get(&base, "甲").unwrap().priority, 777);

    assert!(normalize_entry(sample_entry("   ", "a")).is_err());
    assert!(normalize_entry(sample_entry("bad\tterm", "a")).is_err());
    assert!(normalize_pinyin_key("bad!key").is_err());
}

#[test]
fn register_misheard_creates_updates_and_is_idempotent() {
    let mut lex = new();

    let out = register_misheard(
        &mut lex,
        "Opencoder",
        "欧鹏扣德",
        vec!["opencoder".into()],
        "多节点 AI Agent 编排控制台",
        &["AI".into()],
    )
    .unwrap();
    assert_eq!(out, MisheardOutcome::CreatedEntry);
    let e = get(&lex, "Opencoder").unwrap();
    assert_eq!(e.aliases, vec!["欧鹏扣德"]);
    assert_eq!(e.description, "多节点 AI Agent 编排控制台");
    assert_eq!(e.tags, vec!["AI"]);
    assert!(e.enabled && e.scope.voice_asr && e.scope.voice_llm);

    // Identical registration is idempotent and preserves existing description.
    let same = register_misheard(&mut lex, "Opencoder", "欧鹏扣德", vec![], "", &[]).unwrap();
    assert_eq!(same, MisheardOutcome::Unchanged);
    assert_eq!(
        get(&lex, "Opencoder").unwrap().description,
        "多节点 AI Agent 编排控制台"
    );

    // Re-enables disabled voice scopes and appends a second misheard alias.
    set_enabled(&mut lex, "Opencoder", false);
    let upd = register_misheard(
        &mut lex,
        "Opencoder",
        "欧朋扣得",
        vec![],
        "",
        &["语音".into()],
    )
    .unwrap();
    assert_eq!(upd, MisheardOutcome::UpdatedEntry);
    let e = get(&lex, "Opencoder").unwrap();
    assert!(e.enabled && e.scope.voice_asr && e.scope.voice_llm);
    assert_eq!(e.aliases, vec!["欧朋扣得", "欧鹏扣德"]);
    assert_eq!(e.tags, vec!["AI", "语音"]);

    // Rejects empty or self-referential mappings.
    assert!(register_misheard(&mut lex, "", "错词", vec![], "", &[]).is_err());
    assert!(register_misheard(&mut lex, "Opencoder", "   ", vec![], "", &[]).is_err());
    assert!(register_misheard(&mut lex, "Opencoder", "Opencoder", vec![], "", &[]).is_err());
}
