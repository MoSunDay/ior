//! Immutable, cheaply cloneable (`O(1)` `Arc`) byte backing store for
//! zero-copy compiled dictionary and language-model images.
//!
//! Strictly safe Rust (100% safe code, zero `dyn`):
//! - In-crate builders construct owned buffers via [`ByteStore::from_vec`].
//! - OS adapter crates (such as `ior-ffi` using POSIX `mmap`) can supply a
//!   read-only slice plus an opaque token and plain function-pointer releaser
//!   via [`ByteStore::from_external`]. The returned slice borrow from
//!   [`ByteStore::as_slice`] is tied to `&self`, so callers cannot retain
//!   references after the last `ByteStore` clone drops and triggers `release`.

use std::sync::Arc;

#[derive(Debug)]
struct ExternalLease {
    bytes: &'static [u8],
    token: usize,
    release: fn(usize),
    advise_cold: Option<fn(usize)>,
}

impl Drop for ExternalLease {
    fn drop(&mut self) {
        (self.release)(self.token);
    }
}

#[derive(Debug)]
enum ByteBacking {
    Owned(Vec<u8>),
    External(ExternalLease),
}

/// Shared immutable byte buffer (`O(1)` clone via `Arc`, 100% safe Rust).
#[derive(Debug, Clone)]
pub struct ByteStore {
    inner: Arc<ByteBacking>,
}

impl ByteStore {
    /// Wraps an owned `Vec<u8>` into a shared immutable [`ByteStore`].
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self {
            inner: Arc::new(ByteBacking::Owned(bytes)),
        }
    }

    /// Wraps an externally owned read-only byte slice (for example an `mmap`
    /// mapping created by `ior-ffi`) together with a releaser callback invoked
    /// once when the last clone of this [`ByteStore`] is dropped.
    pub fn from_external(bytes: &'static [u8], token: usize, release: fn(usize)) -> Self {
        Self::from_external_with_advise(bytes, token, release, None)
    }

    /// Same as [`ByteStore::from_external`], plus an optional read-only cold
    /// hint callback invoked by [`ByteStore::advise_cold`] (for example POSIX
    /// `madvise(MADV_DONTNEED)` on read-only `MAP_SHARED` file mappings).
    pub fn from_external_with_advise(
        bytes: &'static [u8],
        token: usize,
        release: fn(usize),
        advise_cold: Option<fn(usize)>,
    ) -> Self {
        Self {
            inner: Arc::new(ByteBacking::External(ExternalLease {
                bytes,
                token,
                release,
                advise_cold,
            })),
        }
    }

    /// Hints to the backing store that its read-only pages are currently cold
    /// and may be dropped from resident memory until accessed again.
    #[inline]
    pub fn advise_cold(&self) {
        if let ByteBacking::External(ext) = self.inner.as_ref() {
            if let Some(f) = ext.advise_cold {
                f(ext.token);
            }
        }
    }

    /// Borrows the underlying immutable bytes tied to `&self`.
    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        match self.inner.as_ref() {
            ByteBacking::Owned(v) => v.as_slice(),
            ByteBacking::External(ext) => ext.bytes,
        }
    }

    /// Length of the backing byte buffer in bytes.
    #[inline]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    /// True when the backing buffer is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    /// True when this store is backed by an external mapping (such as `mmap`).
    #[inline]
    pub fn is_external(&self) -> bool {
        matches!(self.inner.as_ref(), ByteBacking::External(_))
    }
}

/// Safe little-endian `u16` read at byte offset `off`.
#[inline]
#[allow(dead_code)]
pub(crate) fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let raw = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([raw[0], raw[1]]))
}

/// Safe little-endian `u32` read at byte offset `off`.
#[inline]
pub(crate) fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let raw = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// Safe little-endian `u64` read at byte offset `off`.
#[inline]
pub(crate) fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let raw = bytes.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ]))
}

/// Deterministic 64-bit FNV-1a checksum used for O(1) image header integrity.
pub(crate) fn fnv1a_64(bytes: &[u8], extra_u64: u64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for b in extra_u64.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Appends zero padding bytes until `out.len()` is a multiple of 8.
pub(crate) fn pad_to_8(out: &mut Vec<u8>) {
    let rem = out.len() & 7;
    if rem != 0 {
        out.resize(out.len() + (8 - rem), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static RELEASED_TOKEN: AtomicUsize = AtomicUsize::new(0);
    static ADVISED_TOKEN: AtomicUsize = AtomicUsize::new(0);

    fn record_release(token: usize) {
        RELEASED_TOKEN.store(token, Ordering::SeqCst);
    }

    fn record_advise(token: usize) {
        ADVISED_TOKEN.store(token, Ordering::SeqCst);
    }

    #[test]
    fn owned_store_clones_in_constant_time_and_reads_le_integers() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&0x1234u16.to_le_bytes());
        buf.extend_from_slice(&0x5678_9abcu32.to_le_bytes());
        buf.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        let store = ByteStore::from_vec(buf);
        let cloned = store.clone();
        assert_eq!(store.as_slice().as_ptr(), cloned.as_slice().as_ptr());
        assert!(!store.is_external());
        assert_eq!(read_u16_le(store.as_slice(), 0), Some(0x1234));
        assert_eq!(read_u32_le(store.as_slice(), 2), Some(0x5678_9abc));
        assert_eq!(
            read_u64_le(store.as_slice(), 6),
            Some(0x0102_0304_0506_0708)
        );
        assert_eq!(read_u32_le(store.as_slice(), 12), None);
    }

    #[test]
    fn external_store_invokes_release_once_on_last_drop() {
        static DATA: [u8; 4] = *b"IORC";
        RELEASED_TOKEN.store(0, Ordering::SeqCst);
        {
            let a = ByteStore::from_external(&DATA, 4242, record_release);
            assert!(a.is_external());
            let b = a.clone();
            assert_eq!(b.as_slice(), b"IORC");
            drop(a);
            assert_eq!(RELEASED_TOKEN.load(Ordering::SeqCst), 0);
        }
        assert_eq!(RELEASED_TOKEN.load(Ordering::SeqCst), 4242);
    }

    #[test]
    fn external_store_advise_cold_invokes_callback_and_owned_is_noop() {
        static DATA: [u8; 4] = *b"IOGC";
        ADVISED_TOKEN.store(0, Ordering::SeqCst);
        let owned = ByteStore::from_vec(vec![1, 2, 3]);
        owned.advise_cold();
        assert_eq!(ADVISED_TOKEN.load(Ordering::SeqCst), 0);

        let ext = ByteStore::from_external_with_advise(&DATA, 7777, |_| {}, Some(record_advise));
        ext.advise_cold();
        assert_eq!(ADVISED_TOKEN.load(Ordering::SeqCst), 7777);
    }
}
