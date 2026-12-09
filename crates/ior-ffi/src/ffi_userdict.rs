//! User-dictionary deletion C ABI (additive, ABI v3).

use crate::engine_state::{self, IorEngine};

/// Deletes the learned entry behind the candidate at `page_local_index`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_candidate_delete(
    engine: *mut IorEngine,
    page_local_index: u32,
) -> i32 {
    let Some(engine) = engine.as_mut() else {
        return -1;
    };
    engine_state::delete_page_local(engine, page_local_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_state;
    use engine_core::config::EngineConfig;
    use engine_core::dict::Dictionary;
    use std::os::raw::c_char;

    fn text(ptr: *const c_char) -> String {
        assert!(!ptr.is_null());
        unsafe { std::ffi::CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    fn new_raw() -> *mut IorEngine {
        let engine = engine_state::new_engine_with(EngineConfig::default(), Dictionary::builtin());
        Box::into_raw(Box::new(engine))
    }

    fn type_keys(engine: *mut IorEngine, keysyms: &[u32]) {
        for ks in keysyms {
            assert_eq!(
                unsafe { crate::ffi::ior_engine_process_key(engine, *ks) },
                1
            );
        }
    }

    #[test]
    fn delete_round_trip_and_status_codes() {
        let engine = new_raw();
        type_keys(engine, &[0x6E, 0x69]);
        let word = unsafe { crate::ffi::ior_engine_select(engine, 0) };
        assert_eq!(text(word), "你");
        assert_eq!(
            text(unsafe { crate::ffi::ior_engine_take_commit(engine) }),
            ""
        );

        type_keys(engine, &[0x6E, 0x69]);
        assert_eq!(
            text(unsafe { crate::ffi::ior_engine_candidate(engine, 0) }),
            "你"
        );
        assert_eq!(unsafe { ior_engine_candidate_delete(engine, 0) }, 0);
        assert_eq!(unsafe { ior_engine_candidate_delete(engine, 0) }, 1);
        assert_eq!(unsafe { ior_engine_candidate_delete(engine, 99) }, 2);
        let preedit = unsafe { crate::ffi::ior_engine_preedit(engine) as *const c_char };
        assert_eq!(text(preedit), "ni");
        unsafe { crate::ffi::ior_engine_free(engine) };
    }

    #[test]
    fn null_engine_is_safe() {
        assert_eq!(
            unsafe { ior_engine_candidate_delete(std::ptr::null_mut(), 0) },
            -1
        );
    }
}
