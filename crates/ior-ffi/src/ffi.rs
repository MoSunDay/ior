//! Core C ABI v3 bridge (19 core symbols; see `include/ior_engine.h`).
//!
//! Raw-pointer handling is confined to `as_ref`/`as_mut` (null-checked
//! borrows), `ior_engine_free` (`Box::from_raw`), and `c_path` (`CStr::from_ptr`).

use std::ffi::{c_char, CStr};
use std::path::PathBuf;

use crate::engine_state::{self, IorEngine};
use crate::keysym::{
    XK_BACKSPACE, XK_ESCAPE, XK_KP_0, XK_KP_1, XK_KP_9, XK_KP_ENTER, XK_PAGE_DOWN, XK_PAGE_UP,
    XK_RETURN, XK_SHIFT_L, XK_SHIFT_R,
};

static EMPTY_NUL: &[u8] = b"\0";

/// Translates a canonical keysym to the character engine-core understands.
pub fn keysym_to_char(keysym: u32) -> Option<char> {
    match keysym {
        XK_BACKSPACE => Some('\u{8}'),
        XK_ESCAPE => Some('\u{1b}'),
        XK_RETURN | XK_KP_ENTER => Some('\n'),
        0x20 => Some(' '),
        0x21..=0x7E => Some((keysym as u8) as char),
        XK_KP_1..=XK_KP_9 => Some((keysym - XK_KP_1 + u32::from(b'1')) as u8 as char),
        XK_KP_0 => Some('0'),
        _ => None,
    }
}

pub(crate) fn as_ref<'a>(ptr: *const IorEngine) -> Option<&'a IorEngine> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: callers pass null or a live pointer from ior_engine_new*.
        Some(unsafe { &*ptr })
    }
}

pub(crate) fn as_mut<'a>(ptr: *mut IorEngine) -> Option<&'a mut IorEngine> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: callers pass null or a live pointer from ior_engine_new*,
        // used exclusively on the host's main loop thread.
        Some(unsafe { &mut *ptr })
    }
}

pub(crate) fn empty_ptr() -> *const c_char {
    EMPTY_NUL.as_ptr().cast()
}

pub(crate) fn c_path(ptr: *const c_char) -> Option<PathBuf> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller passes a live NUL-terminated C string.
    let bytes = unsafe { CStr::from_ptr(ptr) }.to_bytes();
    if bytes.is_empty() {
        return None;
    }
    Some(bytes_to_path(bytes))
}

fn bytes_to_path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    fn inner(bytes: &[u8]) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    fn inner(bytes: &[u8]) -> PathBuf {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
    inner(bytes)
}

#[no_mangle]
pub extern "C" fn ior_engine_abi_version() -> u32 {
    3
}

#[no_mangle]
pub extern "C" fn ior_engine_new() -> *mut IorEngine {
    Box::into_raw(Box::new(engine_state::new_engine()))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*` freed once.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_free(engine: *mut IorEngine) {
    if !engine.is_null() {
        // SAFETY: produced by Box::into_raw in ior_engine_new*.
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_reset(engine: *mut IorEngine) {
    if let Some(engine) = as_mut(engine) {
        engine_state::reset(engine);
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_process_key(engine: *mut IorEngine, keysym: u32) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    match keysym {
        XK_SHIFT_L | XK_SHIFT_R => return engine_state::process_shift(engine),
        XK_PAGE_UP => {
            engine_state::page_prev(engine);
            return 1;
        }
        XK_PAGE_DOWN => {
            engine_state::page_next(engine);
            return 1;
        }
        _ => {}
    }
    match keysym_to_char(keysym) {
        Some(ch) => engine_state::process_key(engine, ch),
        None => 0,
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_preedit(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => engine.preedit_buf.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_candidate_count(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |engine| engine.candidates_buf.len() as u32)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_candidate(
    engine: *const IorEngine,
    index: u32,
) -> *const c_char {
    as_ref(engine)
        .and_then(|engine| engine.candidates_buf.get(index as usize))
        .map_or_else(std::ptr::null, |text| text.as_ptr())
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_take_commit(engine: *mut IorEngine) -> *const c_char {
    let engine = match as_mut(engine) {
        Some(engine) => engine,
        None => return empty_ptr(),
    };
    if engine_state::take_commit(engine) {
        engine.commit_buf.as_ptr()
    } else {
        empty_ptr()
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_page_next(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(0, |engine| engine_state::page_next(engine) as i32)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_page_prev(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(0, |engine| engine_state::page_prev(engine) as i32)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_page_info(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, engine_state::page_info)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_page_key_direction(
    engine: *const IorEngine,
    keysym: u32,
) -> i32 {
    as_ref(engine).map_or(0, |engine| engine_state::page_key_direction(engine, keysym))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_select(
    engine: *mut IorEngine,
    page_local_index: u32,
) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    if engine_state::select_page_local(engine, page_local_index) {
        engine_state::take_commit(engine);
        engine.commit_buf.as_ptr()
    } else {
        empty_ptr()
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_ascii_mode(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |engine| engine_state::ascii_mode(engine) as u32)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_set_ascii_mode(engine: *mut IorEngine, enable: u32) -> u32 {
    as_mut(engine).map_or(0, |engine| {
        engine_state::set_ascii_mode(engine, enable != 0) as u32
    })
}

/// # Safety
///
/// `engine` and `path` must be null or valid live pointers.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_userdb_save(
    engine: *mut IorEngine,
    path: *const c_char,
) -> i32 {
    let (Some(engine), Some(path)) = (as_ref(engine), c_path(path)) else {
        return -1;
    };
    engine_state::save_userdb(engine, &path)
}

/// # Safety
///
/// `engine` and `path` must be null or valid live pointers.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_userdb_load(
    engine: *mut IorEngine,
    path: *const c_char,
) -> i32 {
    let (Some(engine), Some(path)) = (as_mut(engine), c_path(path)) else {
        return -1;
    };
    engine_state::load_userdb(engine, &path)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_userdb_decay(
    engine: *mut IorEngine,
    elapsed_secs: u32,
    half_life_secs: u32,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    engine_state::decay_userdb(engine, elapsed_secs, half_life_secs)
}

#[cfg(test)]
#[path = "ffi_tests.rs"]
mod tests;
