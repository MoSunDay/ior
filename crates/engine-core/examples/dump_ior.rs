use engine_core::dict::Dictionary;

fn main() {
    let path = std::env::args().nth(1).expect("usage: dump_ior <file.ior>");
    let bytes = std::fs::read(&path).expect("read .ior");
    let dict = Dictionary::from_ior_bytes(&bytes).expect("parse .ior");
    let mut rows: Vec<(String, String, u32)> = dict
        .iter_entries()
        .flat_map(|(key, vals)| vals.map(move |(h, f)| (key.clone(), h.to_string(), f)))
        .collect();
    rows.sort();
    for (key, hanzi, freq) in rows {
        println!("{key}\t{hanzi}\t{freq}");
    }
}
