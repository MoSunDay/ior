use super::*;

#[test]
fn parses_basic_entries() {
    let d = Dictionary::from_tsv("ni\t你\t9\nni\t尼\t1\n").unwrap();
    let vals = d.lookup("ni").unwrap();
    assert_eq!(&vals[0], &("你".to_string(), 9));
    assert_eq!(&vals[1], &("尼".to_string(), 1));
    assert_eq!(d.len(), 1);
    assert!(!d.is_empty());
}

#[test]
fn missing_tab_is_an_error_with_line_number() {
    let err = Dictionary::from_tsv("niyou\n").unwrap_err();
    assert!(err.contains("line 1"), "unexpected error: {err}");
    let err = Dictionary::from_tsv("ni\t你\nbroken line here\n").unwrap_err();
    assert!(err.contains("line 2"), "unexpected error: {err}");
}

#[test]
fn invalid_freq_is_an_error() {
    let err = Dictionary::from_tsv("ni\t你\tx\n").unwrap_err();
    assert!(err.contains("line 1"), "unexpected error: {err}");
}

#[test]
fn comments_and_blanks_skipped_freq_defaults_to_one() {
    let text = "# comment\n\n   \nni\t你\n";
    let d = Dictionary::from_tsv(text).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(&d.lookup("ni").unwrap()[0], &("你".to_string(), 1));
}

#[test]
fn space_separator_accepted_and_duplicates_summed() {
    let text = "ni hao\t你好\t5\nni hao\t你好\t3\nNI HAO\t你好\t2\n";
    let d = Dictionary::from_tsv(text).unwrap();
    assert_eq!(&d.lookup("ni'hao").unwrap()[0], &("你好".to_string(), 10));
}

#[test]
fn values_sorted_freq_desc_then_hanzi_asc() {
    let text = "a\t甲\t5\na\t乙\t9\na\t丙\t9\n";
    let d = Dictionary::from_tsv(text).unwrap();
    let vals = d.lookup("a").unwrap();
    assert_eq!(vals[0].0, "丙");
    assert_eq!(vals[1].0, "乙");
    assert_eq!(vals[2].0, "甲");
    assert_eq!(vals[2].1, 5);
}

#[test]
fn lookup_miss_returns_none() {
    let d = Dictionary::from_tsv("ni\t你\n").unwrap();
    assert!(d.lookup("xyz").is_none());
    assert!(d.lookup("").is_none());
    assert!(d.lookup("ni'hao").is_none());
}

#[test]
fn keys_stay_canonical_fuzzy_is_query_side() {
    let d = Dictionary::from_tsv("li\t里\t5\nni\t你\t9\n").unwrap();
    assert_eq!(d.len(), 2, "li and ni must stay distinct keys");
    assert_eq!(d.lookup("li").unwrap(), [("里".to_string(), 5)]);
    assert_eq!(d.lookup("ni").unwrap(), [("你".to_string(), 9)]);
}

#[test]
fn initials_index_groups_canonical_keys() {
    let d = Dictionary::from_tsv("ni'hao\t你好\t5\nxi'an\t西安\t4\njin'tian\t今天\t3\n").unwrap();
    assert_eq!(d.lookup_initials("nh", 10), vec!["ni'hao"]);
    assert_eq!(d.lookup_initials("xa", 10), vec!["xi'an"]);
    assert_eq!(d.lookup_initials("jt", 10), vec!["jin'tian"]);
}

#[test]
fn lookup_initials_prefix_range_and_limit() {
    let text = "ni'hao\t你好\t5\nni'men\t你们\t4\njin'tian\t今天\t3\n";
    let d = Dictionary::from_tsv(text).unwrap();
    assert_eq!(d.lookup_initials("n", 10), vec!["ni'hao", "ni'men"]);
    assert_eq!(d.lookup_initials("n", 1), vec!["ni'hao"]);
    assert!(d.lookup_initials("n", 0).is_empty());
    assert!(d.lookup_initials("z", 10).is_empty());
    assert!(d.lookup_initials("", 10).is_empty());
}

#[test]
fn merge_rebuilds_the_initials_index() {
    let mut a = Dictionary::from_tsv("ni'hao\t你好\t5\n").unwrap();
    assert!(a.lookup_initials("nm", 10).is_empty());
    let b = Dictionary::from_tsv("ni'men\t你们\t4\n").unwrap();
    a.merge(&b);
    assert_eq!(a.lookup_initials("nm", 10), vec!["ni'men"]);
    assert_eq!(a.lookup_initials("nh", 10), vec!["ni'hao"]);
}

#[test]
fn merge_sums_and_preserves_missing() {
    let mut a = Dictionary::from_tsv("ni\t你\t5\nshi\t是\t7\n").unwrap();
    let b = Dictionary::from_tsv("ni\t你\t3\nni\t尼\t1\nhao\t好\t2\n").unwrap();
    a.merge(&b);
    let ni = a.lookup("ni").unwrap();
    assert_eq!(&ni[0], &("你".to_string(), 8));
    assert_eq!(&ni[1], &("尼".to_string(), 1));
    assert_eq!(a.lookup("shi").unwrap()[0].1, 7);
    assert_eq!(a.lookup("hao").unwrap()[0].1, 2);
    assert_eq!(a.len(), 3);
}

#[test]
fn merge_rebuilds_prefix_index() {
    let mut d = Dictionary::from_tsv("shi\t是\t5\n").unwrap();
    let extra = Dictionary::from_tsv("ni'hao\t你好\t7\n").unwrap();
    d.merge(&extra);
    assert_eq!(d.lookup_prefix("nih", 10)[0].1, "你好");
}

#[test]
fn builtin_loads_and_answers_core_queries() {
    let d = Dictionary::builtin();
    assert!(d.len() >= 60);
    assert_eq!(d.lookup("ni'hao").unwrap()[0].0, "你好");
    assert!(d.lookup("xian").unwrap().iter().any(|(h, _)| h == "先"));
    assert!(d.lookup("xi'an").unwrap()[0].0 == "西安");
    let iterated = d.iter().count();
    assert_eq!(iterated, d.len());
}

fn v2_bytes(groups: &[(&str, &[(&str, u32)])]) -> Vec<u8> {
    fn varint(out: &mut Vec<u8>, mut value: u32) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                return;
            }
        }
    }
    let total: usize = groups.iter().map(|(_, vals)| vals.len()).sum();
    let mut out = Vec::new();
    out.extend_from_slice(b"IORD");
    out.push(2);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(groups.len() as u32).to_le_bytes());
    for &(key, vals) in groups {
        varint(&mut out, key.len() as u32);
        out.extend_from_slice(key.as_bytes());
        varint(&mut out, vals.len() as u32);
    }
    for &(_, vals) in groups {
        for &(hanzi, freq) in vals {
            varint(&mut out, hanzi.len() as u32);
            out.extend_from_slice(hanzi.as_bytes());
            varint(&mut out, freq);
        }
    }
    out
}

fn v1_bytes(entries: &[(&str, &str, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"IORD");
    out.push(1);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (pinyin, hanzi, freq) in entries {
        for field in [pinyin, hanzi] {
            out.extend_from_slice(&(field.len() as u32).to_le_bytes());
            out.extend_from_slice(field.as_bytes());
        }
        out.extend_from_slice(&freq.to_le_bytes());
    }
    out
}

#[test]
fn from_ior_bytes_v2_groups_values_and_sorts() {
    let bytes = v2_bytes(&[("ni", &[("你", 9u32), ("尼", 1)]), ("hao", &[("好", 4)])]);
    let d = Dictionary::from_ior_bytes(&bytes).unwrap();
    assert_eq!(d.len(), 2);
    let ni = d.lookup("ni").unwrap();
    assert_eq!(&ni[0], &("你".to_string(), 9));
    assert_eq!(&ni[1], &("尼".to_string(), 1));
    assert_eq!(&d.lookup("hao").unwrap()[0], &("好".to_string(), 4));
}

#[test]
fn from_ior_bytes_reads_legacy_v1() {
    let bytes = v1_bytes(&[("ni", "你", 9), ("ni", "尼", 1), ("hao", "好", 4)]);
    let d = Dictionary::from_ior_bytes(&bytes).unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(d.lookup("ni").unwrap().len(), 2);
    assert_eq!(&d.lookup("ni").unwrap()[0], &("你".to_string(), 9));
}

#[test]
fn from_ior_bytes_sums_duplicate_pairs_inside_a_key() {
    let bytes = v2_bytes(&[("ni", &[("你", 5), ("你", 3)])]);
    let d = Dictionary::from_ior_bytes(&bytes).unwrap();
    assert_eq!(d.lookup("ni").unwrap(), &[("你".to_string(), 8)]);
}

#[test]
fn from_ior_bytes_rejects_corrupt_input() {
    let good = v2_bytes(&[("ni", &[("你", 9)])]);
    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    assert!(Dictionary::from_ior_bytes(&bad_magic)
        .unwrap_err()
        .contains("magic"));
    let mut bad_version = good.clone();
    bad_version[4] = 7;
    assert!(Dictionary::from_ior_bytes(&bad_version)
        .unwrap_err()
        .contains("unsupported version"));
    let mut count_mismatch = good;
    count_mismatch[5..9].copy_from_slice(&9u32.to_le_bytes());
    assert!(Dictionary::from_ior_bytes(&count_mismatch)
        .unwrap_err()
        .contains("mismatch"));
    let mut truncated = v2_bytes(&[("ni", &[("你", 9)]), ("hao", &[("好", 4)])]);
    truncated.truncate(truncated.len() - 3);
    assert!(Dictionary::from_ior_bytes(&truncated).is_err());
    let mut trailing = v2_bytes(&[("ni", &[("你", 9)])]);
    trailing.push(0);
    assert!(Dictionary::from_ior_bytes(&trailing)
        .unwrap_err()
        .contains("trailing"));
}

#[test]
fn from_ior_bytes_keeps_canonical_keys_like_from_tsv() {
    let bytes = v2_bytes(&[("li", &[("里", 5)]), ("ni", &[("你", 9)])]);
    let d = Dictionary::from_ior_bytes(&bytes).unwrap();
    let tsv = Dictionary::from_tsv("li\t里\t5\nni\t你\t9\n").unwrap();
    assert_eq!(d.len(), tsv.len());
    assert_eq!(d.lookup("li").unwrap(), tsv.lookup("li").unwrap());
    assert_eq!(d.lookup("ni").unwrap(), tsv.lookup("ni").unwrap());
    assert_eq!(d.lookup("ni").unwrap().len(), 1);
}

#[test]
fn from_ior_layers_overlays_in_order_and_sums() {
    let base = v2_bytes(&[("ni", &[("你", 5)]), ("shi", &[("是", 7)])]);
    let domain = v2_bytes(&[("ni", &[("你", 3), ("尼", 1)])]);
    let user = v2_bytes(&[("hao", &[("好", 2)])]);
    let d = Dictionary::from_ior_layers(&[&base, &domain, &user]).unwrap();
    let ni = d.lookup("ni").unwrap();
    assert_eq!(&ni[0], &("你".to_string(), 8));
    assert_eq!(&ni[1], &("尼".to_string(), 1));
    assert_eq!(&d.lookup("shi").unwrap()[0], &("是".to_string(), 7));
    assert_eq!(&d.lookup("hao").unwrap()[0], &("好".to_string(), 2));
    assert_eq!(d.len(), 3);
}

#[test]
fn from_ior_layers_accepts_empty_and_propagates_errors() {
    let empty = Dictionary::from_ior_layers(&[]).unwrap();
    assert!(empty.is_empty());
    let bad = vec![b"IORX".as_slice()];
    assert!(Dictionary::from_ior_layers(&bad).is_err());
}

#[test]
fn iorc_image_roundtrip_o1_clone_and_corrupt_header_rejection() {
    let base = v2_bytes(&[("ni", &[("你", 5)]), ("shi", &[("是", 7)])]);
    let extra = v2_bytes(&[("ni", &[("你", 3), ("尼", 1)]), ("hao", &[("好", 2)])]);
    let img = Dictionary::compile_ior_layers_image(&[&base, &extra], 0xdead_beef).unwrap();
    let d1 = Dictionary::from_image_store(crate::byte_store::ByteStore::from_vec(img.clone()))
        .expect("valid IORC v1 image");
    let d2 = d1.clone();
    // O(1) Arc clone shares exact same underlying byte slice pointer.
    assert_eq!(d1.image_bytes().as_ptr(), d2.image_bytes().as_ptr());
    assert_eq!(d1.lookup_top("ni"), Some(("你", 8)));
    assert_eq!(d1.entry_freq("ni", "尼"), Some(1));
    assert!(d1.contains_entry("hao", "好"));
    assert!(!d1.contains_entry("hao", "坏"));
    assert_eq!(d1.total_freq(), 18);

    // Corrupted checksum/magic/version must fail cleanly at load time.
    let mut bad_hash = img.clone();
    bad_hash[112] ^= 0xff;
    assert!(
        Dictionary::from_image_store(crate::byte_store::ByteStore::from_vec(bad_hash)).is_err()
    );
    let mut bad_magic = img;
    bad_magic[0] = b'X';
    assert!(
        Dictionary::from_image_store(crate::byte_store::ByteStore::from_vec(bad_magic)).is_err()
    );
}

#[test]
fn embedded_indexes_match_lazy_fallback_for_initials_and_prefix() {
    let base = v2_bytes(&[
        ("jin'tian", &[("今天", 4500)]),
        ("na", &[("那", 90)]),
        ("ni", &[("你", 100)]),
        ("ni'hai", &[("你害", 80)]),
        ("ni'hao", &[("你好", 200)]),
        ("ni'men", &[("你们", 900)]),
        ("xi'an", &[("西安", 60)]),
        ("xian", &[("先", 70)]),
        ("zhong'guo", &[("中国", 5000)]),
        ("zhong'hua", &[("中华", 3000)]),
    ]);
    let lazy = Dictionary::from_ior_bytes(&base).unwrap();
    assert!(!lazy.has_embedded_indexes());
    let indexed_bytes = Dictionary::compile_ior_layers_image(&[&base], 77).unwrap();
    let indexed =
        Dictionary::from_image_store(crate::byte_store::ByteStore::from_vec(indexed_bytes))
            .unwrap();
    assert!(indexed.has_embedded_indexes());

    for (q, lim) in [
        ("n", 10),
        ("nh", 32),
        ("nh", 1),
        ("nm", 10),
        ("zh", 32),
        ("jt", 32),
        ("xa", 32),
        ("zz", 10),
        ("", 10),
    ] {
        assert_eq!(
            indexed.lookup_initials(q, lim),
            lazy.lookup_initials(q, lim),
            "initials mismatch for ({q:?}, {lim})"
        );
    }
    for (q, lim) in [
        ("n", 2),
        ("n", 64),
        ("ni", 10),
        ("nih", 10),
        ("ni'h", 10),
        ("x", 10),
        ("xi", 10),
        ("xian", 10),
        ("z", 10),
        ("zh", 10),
        ("NI", 10),
        ("", 10),
    ] {
        assert_eq!(
            indexed.lookup_prefix(q, lim),
            lazy.lookup_prefix(q, lim),
            "prefix mismatch for ({q:?}, {lim})"
        );
    }

    // Multi-block (> 32 rows) embedded vs lazy parity including duplicate initials & 3+ char prefixes.
    let mut big_groups: Vec<(String, Vec<(String, u32)>)> = Vec::new();
    for i in 0..45u32 {
        big_groups.push((
            format!("ni'h{:02}", i),
            vec![(format!("你好{i}"), 1000 - i)],
        ));
        big_groups.push((
            format!("zhong'guo'c{:02}", i),
            vec![(format!("中国{i}"), 2000 - i)],
        ));
    }
    big_groups.sort_by(|a, b| a.0.cmp(&b.0));
    let refs: Vec<(&str, Vec<(&str, u32)>)> = big_groups
        .iter()
        .map(|(k, vs)| {
            (
                k.as_str(),
                vs.iter().map(|(h, f)| (h.as_str(), *f)).collect(),
            )
        })
        .collect();
    let slice_refs: Vec<(&str, &[(&str, u32)])> =
        refs.iter().map(|(k, vs)| (*k, vs.as_slice())).collect();
    let big_ior = v2_bytes(&slice_refs);
    let big_lazy = Dictionary::from_ior_bytes(&big_ior).unwrap();
    let big_idx = Dictionary::from_image_store(crate::byte_store::ByteStore::from_vec(
        Dictionary::compile_ior_layers_image(&[&big_ior], 88).unwrap(),
    ))
    .unwrap();
    for (q, lim) in [("n", 10), ("nh", 40), ("zgc", 40), ("zg", 5), ("z", 100)] {
        assert_eq!(
            big_idx.lookup_initials(q, lim),
            big_lazy.lookup_initials(q, lim),
            "multi-block initials mismatch for ({q:?}, {lim})"
        );
    }
    for (q, lim) in [
        ("n", 20),
        ("ni", 20),
        ("nih", 20),
        ("zhong", 20),
        ("zhongguoc", 20),
        ("zhongguoc3", 20),
    ] {
        assert_eq!(
            big_idx.lookup_prefix(q, lim),
            big_lazy.lookup_prefix(q, lim),
            "multi-block prefix mismatch for ({q:?}, {lim})"
        );
    }
}

#[test]
fn iorc_v2_multi_block_front_coding_prefix_buckets_and_long_keys() {
    // Construct > 100 sorted keys spanning multiple 32-key restart blocks,
    // single-value & multi-value groups, short/long keys (> 256 bytes), and edge bytes.
    let mut tsv = String::new();
    let long_key = (0..60).map(|_| "zhong").collect::<Vec<_>>().join("'");
    assert!(long_key.len() > 256);
    tsv.push_str(&format!("{long_key}\t超长词条测试\t42\n"));
    let prefixes = ["a", "ai", "an", "b", "ba", "ni", "niao", "z", "zh", "zhong"];
    for (p_idx, p) in prefixes.iter().enumerate() {
        for i in 0..12 {
            let key = format!("{p}'c{i:02}");
            let h1 = format!("词{p_idx}_{i}");
            tsv.push_str(&format!("{key}\t{h1}\t{}\n", 1000 - i));
            if i % 4 == 0 {
                let h2 = format!("备{p_idx}_{i}");
                tsv.push_str(&format!("{key}\t{h2}\t{}\n", 500 - i));
            }
        }
    }
    let dict = Dictionary::from_tsv(&tsv).expect("build v2 dict");
    assert_eq!(dict.len(), 1 + prefixes.len() * 12);
    assert_eq!(dict.lookup_top(&long_key), Some(("超长词条测试", 42)));

    // Verify exact roundtrip for every key via lookup_top, lookup_iter, and iter_entries.
    let all: Vec<(String, Vec<(String, u32)>)> = dict.iter().collect();
    assert_eq!(all.len(), dict.len());
    for (k, expected) in &all {
        assert_eq!(
            dict.lookup_top(k),
            Some((expected[0].0.as_str(), expected[0].1))
        );
        let got: Vec<(String, u32)> = dict
            .lookup_iter(k)
            .expect("key must hit")
            .map(|(h, f)| (h.to_string(), f))
            .collect();
        assert_eq!(&got, expected);
    }
    assert!(dict.lookup_top("absent'key").is_none());
    assert!(dict.lookup_top("zzzz'zzzz").is_none());

    // Monotonicity check on 2-byte prefix bucket helper across sorted edge inputs.
    let edge_keys: &[&[u8]] = &[
        b"", b"'", b"0a", b"9z", b"a", b"a'", b"aa", b"az", b"a~", b"b", b"ni'hao", b"z", b"zz",
        b"~",
    ];
    for w in edge_keys.windows(2) {
        assert!(w[0] < w[1]);
        assert!(
            crate::dict_v2::prefix_bucket(w[0]) <= crate::dict_v2::prefix_bucket(w[1]),
            "bucket monotonicity violated between {:?} and {:?}",
            w[0],
            w[1]
        );
    }
}
