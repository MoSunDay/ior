//! Low-level OS adapter for POSIX read-only `mmap` (`MAP_SHARED`), Linux
//! `MADV_NOHUGEPAGE` + `MADV_RANDOM`, safe idle `MADV_DONTNEED`, and glibc
//! `malloc_trim(0)`.

use std::io;
use std::path::Path;

use engine_core::byte_store::ByteStore;

#[cfg(unix)]
mod unix {
    use std::ffi::{c_int, c_void};
    use std::fs::File;
    use std::io;
    use std::os::unix::io::AsRawFd;
    use std::path::Path;
    use std::ptr;

    use engine_core::byte_store::ByteStore;

    const PROT_READ: c_int = 1;
    const MAP_SHARED: c_int = 1;
    const MADV_RANDOM: c_int = 1;
    const MADV_DONTNEED: c_int = 4;
    #[cfg(target_os = "linux")]
    const MADV_NOHUGEPAGE: c_int = 15;

    extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            off: i64,
        ) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
        fn madvise(addr: *mut c_void, len: usize, advice: c_int) -> c_int;
    }

    struct MmapLease {
        ptr: *mut c_void,
        len: usize,
    }

    fn release_mmap(token: usize) {
        if token == 0 {
            return;
        }
        let lease = unsafe { Box::from_raw(token as *mut MmapLease) };
        if !lease.ptr.is_null() && lease.len > 0 {
            unsafe { munmap(lease.ptr, lease.len) };
        }
    }

    /// Safe on read-only `MAP_SHARED` file mappings: drops clean resident
    /// pages from process RSS while future reads transparently re-fault from
    /// the kernel page cache / backing file.
    fn advise_dontneed_mmap(token: usize) {
        if token == 0 {
            return;
        }
        let lease = unsafe { &*(token as *const MmapLease) };
        if !lease.ptr.is_null() && lease.len > 0 {
            unsafe {
                let _ = madvise(lease.ptr, lease.len, MADV_DONTNEED);
            }
        }
    }

    pub fn mmap_file_readonly(path: &Path) -> io::Result<ByteStore> {
        let file = File::open(path)?;
        let len = usize::try_from(file.metadata()?.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "file exceeds usize"))?;
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty file"));
        }
        let map_failed = !0usize as *mut c_void;
        let ptr = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                PROT_READ,
                MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr.is_null() || ptr == map_failed {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            let _ = madvise(ptr, len, MADV_RANDOM);
            #[cfg(target_os = "linux")]
            {
                let _ = madvise(ptr, len, MADV_NOHUGEPAGE);
            }
        }
        drop(file);
        let token = Box::into_raw(Box::new(MmapLease { ptr, len })) as usize;
        let slice: &'static [u8] = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
        Ok(ByteStore::from_external_with_advise(
            slice,
            token,
            release_mmap,
            Some(advise_dontneed_mmap),
        ))
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    pub fn trim_allocator() {
        extern "C" {
            fn malloc_trim(pad: usize) -> c_int;
        }
        unsafe {
            let _ = malloc_trim(0);
        }
    }

    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    pub fn trim_allocator() {}
}

/// Maps `path` read-only into a [`ByteStore`] via POSIX `mmap` on Unix (with
/// `MADV_RANDOM`, Linux `MADV_NOHUGEPAGE`, and idle `MADV_DONTNEED` support),
/// or reads into an owned buffer on non-Unix targets.
pub fn mmap_file_readonly(path: &Path) -> io::Result<ByteStore> {
    #[cfg(unix)]
    {
        unix::mmap_file_readonly(path)
    }
    #[cfg(not(unix))]
    {
        Ok(ByteStore::from_vec(std::fs::read(path)?))
    }
}

/// Returns freed heap arenas back to the OS on glibc Linux (no-op elsewhere).
pub fn trim_allocator() {
    #[cfg(unix)]
    unix::trim_allocator();
}
