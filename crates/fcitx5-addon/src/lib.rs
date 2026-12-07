//! # fcitx5-ior
//!
//! fcitx5 host layer of `ior`: a C ABI bridge ([`ffi`]) from the Rust engine
//! (engine-core) to the fcitx5 C++ shell, plus the C++ shell sources and
//! build files under `cpp/` (see `cpp/README.md`; the shell targets fcitx5
//! 5.1.x and contains no engine logic).
//!
//! # FFI boundary contract
//!
//! - All exported symbols are prefixed `ior_` and form the stable surface
//!   consumed by the C++ shell; see [`ffi`] for the full contract.
//! - Engine state is opaque (`IorEngineC` in C). Obtain it from
//!   `ior_engine_new` and release it with `ior_engine_free`; never free
//!   anything else, in particular never free returned `const char*` values.
//! - Returned string pointers are only valid until the next `ior_*` call on
//!   the same engine. Copy the bytes (e.g. into `std::string`) if they must
//!   survive longer.
//! - Engined are **not** thread-safe: fcitx5 runs its input pipeline on one
//!   thread, and the bridge does no locking. Concurrent calls on one engine
//!   are undefined behavior.
//! - Every entry point tolerates a null engine (process_key returns -1,
//!   preedit/take_commit/select return "", candidate_count/page_info/
//!   ascii_mode return 0, page_next/page_prev/page_key_direction return
//!   0, candidate returns null, userdb_save/load/decay and
//!   candidate_delete return -1).
//! - Candidate symbols expose the **current page** only; paging is cyclic
//!   (`page_next`/`page_prev`, snapshot via `page_info`), clicks commit via
//!   `select(page_local_index)`, and the Chinese/English mode pair is
//!   `ascii_mode`/`set_ascii_mode` (ABI v2).
//! - The userdb pair `userdb_save`/`userdb_load` (plus `userdb_decay`)
//!   persists the learned dictionary: saving writes a compacted snapshot,
//!   loading sniffs snapshot-vs-log format and only merges into the user
//!   dictionary (preedit/commit/mode untouched; a missing file is status 1,
//!   not an error). File I/O lives in [`engine_state`] only — engine-core
//!   just produces and consumes bytes.
//!
//! - The deletion symbol `candidate_delete` (see [`ffi_userdict`],
//!   additive ABI v2) is the delete-on-click counterpart of `select`:
//!   it removes the learned entry behind a page-local candidate (the
//!   composition survives) and reports deleted / not-a-learned-word /
//!   out-of-range; the host persists via `userdb_save` right after.
//!
//! - The `voice_*` family (see [`ffi_voice`], ABI v3) implements
//!   toggle voice input: the first press of the hotkey (`ctrl+\`` by
//!   default, from `[voice]` in the user config) starts a recording,
//!   the next press finishes it. [`voice::start`] begins capture and
//!   live transcription on a worker thread ([`voice::worker`]), the
//!   shell previews the growing transcript through
//!   `poll`/`partial_text`/`transcript_text`, and [`voice::finish`]
//!   runs the final ASR round whose text is committed via `take_text`.
//!   LLM polish is opt-in per recording through `voice.polish_hotkey`
//!   ([`ffi_voice_polish`], default `ctrl+1`): while armed, every live
//!   round and the final round run one stateless polish request; unarmed
//!   the model is never called. Escape, focus loss or a press while
//!   finalizing cancel the session ([`voice::cancel`]) without
//!   committing anything. Nothing is persisted.
//!
//! Stability rules: the `ior_*` C ABI is versioned with the addon version;
//! additive changes only. Anything not `#[no_mangle] extern "C"` here is
//! internal and may change between releases.

pub mod engine_state;
pub mod ffi;
pub mod ffi_userdict;
pub mod ffi_voice;
pub mod ffi_voice_polish;
pub mod ffi_width;
mod keysym;
pub mod startup;
pub mod voice;
