//! POSIX read-only `mmap` cache for compiled zero-copy dictionary (`IORC` v1)
//! and language-model (`IOGC` v1) images (`0600` atomic write, `MADV_RANDOM`,
//! stat-only fingerprinting, graceful owned-buffer fallback).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use engine_core::byte_store::ByteStore;
use engine_core::dict::Dictionary;
use engine_core::lm::{self, GramModel};

pub use crate::mmap_cache_os::{mmap_file_readonly, trim_allocator};

/// Cache schema tag for `IORC` v2 dictionary images (bump whenever `IORC`
/// layout changes so older cache files automatically regenerate).
pub const DICT_CACHE_SCHEMA: &[u8] = b"IORC-V2-BLK2";

/// Cache schema tag for `IOGC` language-model images.
pub const LM_CACHE_SCHEMA: &[u8] = b"IOGC-V1-CJK2";

const MAX_CACHED_IMAGES_PER_KIND: usize = 2;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Resolves the default per-user cache directory (`$IOR_CACHE_DIR` ->
/// `$XDG_CACHE_HOME/ior` -> `~/.cache/ior`, or `~/Library/Caches/ior` on macOS).
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = non_empty_env("IOR_CACHE_DIR") {
        return Some(dir);
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = non_empty_env("HOME") {
            return Some(home.join("Library").join("Caches").join("ior"));
        }
    }
    if let Some(xdg) = non_empty_env("XDG_CACHE_HOME") {
        return Some(xdg.join("ior"));
    }
    non_empty_env("HOME").map(|h| h.join(".cache").join("ior"))
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    let val = std::env::var_os(name)?;
    (!val.is_empty()).then(|| PathBuf::from(val))
}

/// Computes a deterministic 64-bit FNV-1a fingerprint from `schema` and each
/// source file's path, size, mtime, and Unix `(dev, ino)` metadata (stat-only,
/// never opens or reads file payloads).
pub fn fingerprint_files(schema: &[u8], paths: &[PathBuf]) -> io::Result<u64> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash_bytes(&mut hash, schema);
    hash_u64(&mut hash, paths.len() as u64);
    for path in paths {
        let meta = fs::metadata(path)?;
        hash_bytes(&mut hash, path.to_string_lossy().as_bytes());
        hash_u64(&mut hash, meta.len());
        if let Ok(mtime) = meta.modified() {
            if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
                hash_u64(&mut hash, dur.as_secs());
                hash_u64(&mut hash, u64::from(dur.subsec_nanos()));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            hash_u64(&mut hash, meta.dev());
            hash_u64(&mut hash, meta.ino());
        }
    }
    Ok(hash)
}

/// Loads a dictionary from an `mmap`-backed `IORC` cache hit when up to date,
/// or compiles `layer_paths` in a single pass, persists atomically (`0600`),
/// drops the temporary heap buffer, and maps the cached file.
pub fn load_or_build_dictionary(
    layer_paths: &[PathBuf],
    cache_dir: Option<&Path>,
) -> Result<Dictionary, String> {
    if layer_paths.is_empty() {
        return Err("no dictionary layer files found".to_string());
    }
    let fp = fingerprint_files(DICT_CACHE_SCHEMA, layer_paths).unwrap_or(0);
    let filename = format!("dict-v2-{fp:016x}.iorc");

    if fp != 0 {
        if let Some(dir) = cache_dir {
            let cache_path = dir.join(&filename);
            if let Some(dict) = try_mmap_dict(&cache_path, fp) {
                return Ok(dict);
            }
        }
    }

    let img_bytes = compile_dict_layers(layer_paths, fp)?;
    if fp != 0 {
        if let Some(dir) = cache_dir {
            if let Ok(cache_path) = write_atomic_0600(dir, &filename, &img_bytes) {
                prune_old_caches(dir, "dict-", ".iorc", &filename);
                drop(img_bytes);
                trim_allocator();
                if let Some(dict) = try_mmap_dict(&cache_path, fp) {
                    return Ok(dict);
                }
                return compile_dict_layers(layer_paths, fp)
                    .and_then(|b| Dictionary::from_image_store(ByteStore::from_vec(b)));
            }
        }
    }
    Dictionary::from_image_store(ByteStore::from_vec(img_bytes))
}

/// Loads a [`GramModel`] from an `mmap`-backed `IOGC` cache hit when up to
/// date, or compiles `gram_path`, persists atomically (`0600`), drops the
/// temporary heap buffer, and maps the cached file.
pub fn load_or_build_lm(gram_path: &Path, cache_dir: Option<&Path>) -> Result<GramModel, String> {
    let paths = [gram_path.to_path_buf()];
    let fp = fingerprint_files(LM_CACHE_SCHEMA, &paths).unwrap_or(0);
    let filename = format!("gram-v1-{fp:016x}.grmc");

    if fp != 0 {
        if let Some(dir) = cache_dir {
            let cache_path = dir.join(&filename);
            if let Some(model) = try_mmap_lm(&cache_path, fp) {
                return Ok(model);
            }
        }
    }

    let raw = fs::read(gram_path).map_err(|e| format!("{}: {e}", gram_path.display()))?;
    let img_bytes = lm::compile_gram_image(&raw, fp)?;
    drop(raw);

    if fp != 0 {
        if let Some(dir) = cache_dir {
            if let Ok(cache_path) = write_atomic_0600(dir, &filename, &img_bytes) {
                prune_old_caches(dir, "gram-", ".grmc", &filename);
                drop(img_bytes);
                trim_allocator();
                if let Some(model) = try_mmap_lm(&cache_path, fp) {
                    return Ok(model);
                }
                let raw2 =
                    fs::read(gram_path).map_err(|e| format!("{}: {e}", gram_path.display()))?;
                let bytes2 = lm::compile_gram_image(&raw2, fp)?;
                return lm::from_image_store(ByteStore::from_vec(bytes2));
            }
        }
    }
    lm::from_image_store(ByteStore::from_vec(img_bytes))
}

fn try_mmap_dict(path: &Path, expected_fp: u64) -> Option<Dictionary> {
    try_mmap_image(
        path,
        expected_fp,
        "dict",
        Dictionary::from_image_store,
        Dictionary::source_fingerprint,
    )
}

fn try_mmap_lm(path: &Path, expected_fp: u64) -> Option<GramModel> {
    try_mmap_image(
        path,
        expected_fp,
        "lm",
        lm::from_image_store,
        GramModel::source_fingerprint,
    )
}

fn try_mmap_image<T>(
    path: &Path,
    expected_fp: u64,
    label: &str,
    load: fn(ByteStore) -> Result<T, String>,
    fp_of: fn(&T) -> u64,
) -> Option<T> {
    let store = mmap_file_readonly(path).ok()?;
    match load(store) {
        Ok(item) if fp_of(&item) == expected_fp => Some(item),
        Ok(_) => {
            let _ = fs::remove_file(path);
            None
        }
        Err(err) => {
            eprintln!(
                "ior: corrupt {label} cache {} ({err}); rebuilding",
                path.display()
            );
            let _ = fs::remove_file(path);
            None
        }
    }
}

/// Reads each layer once and compiles in a single pass; only falls back to
/// per-layer filtering when at least one layer file is corrupt.
fn compile_dict_layers(layer_paths: &[PathBuf], fp: u64) -> Result<Vec<u8>, String> {
    let mut buffers: Vec<(PathBuf, Vec<u8>)> = Vec::with_capacity(layer_paths.len());
    for path in layer_paths {
        match fs::read(path) {
            Ok(bytes) => buffers.push((path.clone(), bytes)),
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    if buffers.is_empty() {
        return Err("no readable dictionary layer files".to_string());
    }
    let refs: Vec<&[u8]> = buffers.iter().map(|(_, b)| b.as_slice()).collect();
    if let Ok(img) = Dictionary::compile_ior_layers_image(&refs, fp) {
        return Ok(img);
    }
    // At least one layer failed: validate each individually and keep valid ones.
    let mut valid_refs: Vec<&[u8]> = Vec::with_capacity(buffers.len());
    for (path, bytes) in &buffers {
        match Dictionary::from_ior_bytes(bytes) {
            Ok(_) => valid_refs.push(bytes.as_slice()),
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    if valid_refs.is_empty() {
        return Err("all dictionary layers were corrupt".to_string());
    }
    Dictionary::compile_ior_layers_image(&valid_refs, fp)
}

fn write_atomic_0600(dir: &Path, filename: &str, data: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{filename}.tmp.{}.{seq}", std::process::id()));
    let dest = dir.join(filename);

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = opts.open(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.flush()
    });
    if let Err(err) = write_res.and_then(|()| fs::rename(&tmp, &dest)) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(dest)
}

fn prune_old_caches(dir: &Path, prefix: &str, suffix: &str, keep_name: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut others: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if s == keep_name || !s.starts_with(prefix) || !s.ends_with(suffix) {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        others.push((mtime, entry.path()));
    }
    if others.len() < MAX_CACHED_IMAGES_PER_KIND {
        return;
    }
    others.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, path) in others.into_iter().skip(MAX_CACHED_IMAGES_PER_KIND - 1) {
        let _ = fs::remove_file(path);
    }
}

#[inline]
fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

#[inline]
fn hash_u64(hash: &mut u64, value: u64) {
    hash_bytes(hash, &value.to_le_bytes());
}
