// ior shared C ABI v3 header — single source of truth consumed by BOTH:
//   - Linux fcitx5 C++ thin shell (crates/fcitx5-addon/cpp)
//   - macOS InputMethodKit Swift thin shell (crates/macos-imk)
//
// Contract:
//  - Opaque handle `IorEngineC*` from `ior_engine_new` or
//    `ior_engine_new_with_dirs`; release once with `ior_engine_free`.
//  - Returned `const char*` values are UTF-8, NUL-terminated, never NULL
//    (except `ior_engine_candidate` when out of range), and valid only
//    until the next `ior_*` call on the same engine. Copy before calling
//    another function; never free them.
//  - Every entry point tolerates a NULL engine pointer cleanly.
//  - The engine is driven on the host's main loop thread (only
//    `ior_host_voice_push_pcm` / `ior_host_voice_host_capture_eof` are
//    internally mutex-synchronized).
#ifndef IOR_ENGINE_H_
#define IOR_ENGINE_H_

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct IorEngineC IorEngineC;

// Voice state codes of `ior_engine_voice_state`.
#define IOR_VOICE_STATE_IDLE 0u
#define IOR_VOICE_STATE_RECORDING 1u
#define IOR_VOICE_STATE_FINALIZING 2u
#define IOR_VOICE_STATE_ERROR 3u

// OpenCoder continuous voice-control state codes (`ior_engine_opencoder_state`).
#define IOR_OPENCODER_STATE_IDLE 0u
#define IOR_OPENCODER_STATE_LISTENING 1u
#define IOR_OPENCODER_STATE_TRANSCRIBING 2u
#define IOR_OPENCODER_STATE_RUNNING 3u
#define IOR_OPENCODER_STATE_ERROR 4u
#define IOR_OPENCODER_STATE_SPEAKING 5u

// Voice dock modes returned by `ior_cui_voice_dock_mode`.
#define IOR_VOICE_DOCK_CARET 0u
#define IOR_VOICE_DOCK_BOTTOM_CENTER 1u

// Canonical modifier bitmask shared by Linux fcitx5 and macOS KeyTranslator.
#define IOR_MOD_SHIFT 0x0001u
#define IOR_MOD_CTRL  0x0004u
#define IOR_MOD_ALT   0x0008u
#define IOR_MOD_SUPER 0x0040u

// Action bitmask returned by `ior_host_*` functions.
#define IOR_HOST_ACT_CONSUMED       0x0001u
#define IOR_HOST_ACT_FILTER_ONLY    0x0002u
#define IOR_HOST_ACT_COMMIT         0x0004u
#define IOR_HOST_ACT_UPDATE_UI      0x0008u
#define IOR_HOST_ACT_SAVE_USERDB    0x0010u
#define IOR_HOST_ACT_HINT_TIMER     0x0020u
#define IOR_HOST_ACT_ERROR_TIMER    0x0040u
#define IOR_HOST_ACT_CAPTURE_START  0x0080u
#define IOR_HOST_ACT_CAPTURE_STOP   0x0100u
#define IOR_HOST_ACT_WIDTH_CHANGED  0x0200u
#define IOR_HOST_ACT_DELETE_CHANGED 0x0400u
#define IOR_HOST_ACT_QUICK_ADD      0x0800u
#define IOR_HOST_ACT_PIN_CHANGED    0x1000u

// ---------------------------------------------------------------------------
// Core engine ABI v3 (39 symbols, backwards compatible)
// ---------------------------------------------------------------------------
uint32_t ior_engine_abi_version(void);
IorEngineC* ior_engine_new(void);
void ior_engine_free(IorEngineC* engine);
void ior_engine_reset(IorEngineC* engine);
int32_t ior_engine_process_key(IorEngineC* engine, uint32_t keysym);
const char* ior_engine_preedit(const IorEngineC* engine);
uint32_t ior_engine_candidate_count(const IorEngineC* engine);
const char* ior_engine_candidate(const IorEngineC* engine, uint32_t index);
const char* ior_engine_take_commit(IorEngineC* engine);
int32_t ior_engine_page_next(IorEngineC* engine);
int32_t ior_engine_page_prev(IorEngineC* engine);
uint32_t ior_engine_page_info(const IorEngineC* engine);
int32_t ior_engine_page_key_direction(const IorEngineC* engine, uint32_t keysym);
const char* ior_engine_select(IorEngineC* engine, uint32_t page_local_index);
int32_t ior_engine_candidate_delete(IorEngineC* engine, uint32_t page_local_index);
uint32_t ior_engine_ascii_mode(const IorEngineC* engine);
uint32_t ior_engine_set_ascii_mode(IorEngineC* engine, uint32_t enable);
uint32_t ior_engine_full_width(const IorEngineC* engine);
uint32_t ior_engine_set_full_width(IorEngineC* engine, uint32_t enable);
int32_t ior_engine_userdb_save(IorEngineC* engine, const char* path);
int32_t ior_engine_userdb_load(IorEngineC* engine, const char* path);
int32_t ior_engine_userdb_decay(IorEngineC* engine, uint32_t elapsed_secs,
                                uint32_t half_life_secs);

// Voice session symbols (ABI v3)
uint32_t ior_engine_voice_hotkey_keysym(const IorEngineC* engine);
uint32_t ior_engine_voice_hotkey_mods(const IorEngineC* engine);
const char* ior_engine_voice_hotkey_name(const IorEngineC* engine);
uint32_t ior_engine_voice_state(const IorEngineC* engine);
uint32_t ior_engine_voice_start(IorEngineC* engine, const char* surrounding,
                                uint32_t cursor);
uint32_t ior_engine_voice_finish(IorEngineC* engine);
uint32_t ior_engine_voice_cancel(IorEngineC* engine);
uint32_t ior_engine_voice_poll(IorEngineC* engine);
const char* ior_engine_voice_partial_text(const IorEngineC* engine);
const char* ior_engine_voice_transcript_text(const IorEngineC* engine);
const char* ior_engine_voice_take_text(IorEngineC* engine);
const char* ior_engine_voice_last_error(const IorEngineC* engine);
const char* ior_engine_voice_last_committed(const IorEngineC* engine);
void ior_engine_voice_clear_last_committed(IorEngineC* engine);

// Voice polish hotkey symbols (ABI v3, additive)
uint32_t ior_engine_voice_polish_hotkey_keysym(const IorEngineC* engine);
uint32_t ior_engine_voice_polish_hotkey_mods(const IorEngineC* engine);
const char* ior_engine_voice_polish_hotkey_name(const IorEngineC* engine);
uint32_t ior_engine_voice_polish(IorEngineC* engine);
uint32_t ior_engine_voice_polish_armed(const IorEngineC* engine);

// OpenCoder CLI continuous voice-control symbols (ABI v3, additive)
uint32_t ior_engine_opencoder_hotkey_keysym(const IorEngineC* engine);
uint32_t ior_engine_opencoder_hotkey_mods(const IorEngineC* engine);
const char* ior_engine_opencoder_hotkey_name(const IorEngineC* engine);
uint32_t ior_engine_opencoder_state(const IorEngineC* engine);
uint32_t ior_engine_opencoder_session_open(const IorEngineC* engine);
uint32_t ior_engine_opencoder_speaking(const IorEngineC* engine);
uint32_t ior_engine_opencoder_duplex_enabled(const IorEngineC* engine);
uint32_t ior_engine_opencoder_tts_playing(const IorEngineC* engine);
uint32_t ior_engine_opencoder_turn_count(const IorEngineC* engine);
uint32_t ior_engine_opencoder_queued_count(const IorEngineC* engine);
uint32_t ior_engine_opencoder_barge_in_count(const IorEngineC* engine);
const char* ior_engine_opencoder_session_id(const IorEngineC* engine);
const char* ior_engine_opencoder_live_transcript(const IorEngineC* engine);
const char* ior_engine_opencoder_command_text(const IorEngineC* engine);
const char* ior_engine_opencoder_output_text(const IorEngineC* engine);
const char* ior_engine_opencoder_tts_text(const IorEngineC* engine);
const char* ior_engine_opencoder_aec_mode(const IorEngineC* engine);
const char* ior_engine_opencoder_last_error(const IorEngineC* engine);
uint32_t ior_engine_opencoder_start(IorEngineC* engine);
uint32_t ior_engine_opencoder_stop(IorEngineC* engine);
uint32_t ior_engine_opencoder_cancel_turn(IorEngineC* engine);
uint32_t ior_engine_opencoder_flush_utterance(IorEngineC* engine);
uint32_t ior_engine_opencoder_poll(IorEngineC* engine);

// Model & polish-prompt configuration UI + hot reload (ABI v3, additive)
const char* ior_engine_config_default_llm_system_prompt(void);
const char* ior_engine_config_asr_endpoint(const IorEngineC* engine);
const char* ior_engine_config_asr_model(const IorEngineC* engine);
const char* ior_engine_config_asr_api_key(const IorEngineC* engine);
const char* ior_engine_config_llm_endpoint(const IorEngineC* engine);
const char* ior_engine_config_llm_model(const IorEngineC* engine);
const char* ior_engine_config_llm_api_key(const IorEngineC* engine);
const char* ior_engine_config_llm_system_prompt(const IorEngineC* engine);
int32_t ior_engine_set_model_config(IorEngineC* engine,
                                    const char* asr_endpoint,
                                    const char* asr_model,
                                    const char* asr_api_key,
                                    const char* llm_endpoint,
                                    const char* llm_model,
                                    const char* llm_api_key,
                                    const char* llm_system_prompt);
int32_t ior_engine_reload_config(IorEngineC* engine);
const char* ior_engine_config_dict_layers(const IorEngineC* engine);
int32_t ior_engine_set_dict_layers(IorEngineC* engine, const char* layers_pipe);
const char* ior_engine_available_dict_packs(IorEngineC* engine);

// Standalone lightweight configuration store (ABI v3, additive): reads and
// persists config.toml without loading dictionaries or probing ASR endpoints.
typedef struct IorConfigStoreC IorConfigStoreC;
IorConfigStoreC* ior_config_store_open(const char* config_dir);
void ior_config_store_free(IorConfigStoreC* store);
int32_t ior_config_store_reload(IorConfigStoreC* store);
const char* ior_config_store_path(const IorConfigStoreC* store);
const char* ior_config_store_last_error(const IorConfigStoreC* store);
const char* ior_config_store_asr_endpoint(const IorConfigStoreC* store);
const char* ior_config_store_asr_model(const IorConfigStoreC* store);
const char* ior_config_store_asr_api_key(const IorConfigStoreC* store);
const char* ior_config_store_llm_endpoint(const IorConfigStoreC* store);
const char* ior_config_store_llm_model(const IorConfigStoreC* store);
const char* ior_config_store_llm_api_key(const IorConfigStoreC* store);
const char* ior_config_store_llm_system_prompt(const IorConfigStoreC* store);
int32_t ior_config_store_save_model(IorConfigStoreC* store,
                                    const char* asr_endpoint,
                                    const char* asr_model,
                                    const char* asr_api_key,
                                    const char* llm_endpoint,
                                    const char* llm_model,
                                    const char* llm_api_key,
                                    const char* llm_system_prompt);
const char* ior_config_store_dict_layers(const IorConfigStoreC* store);
int32_t ior_config_store_save_dict_layers(IorConfigStoreC* store,
                                          const char* layers_pipe);
const char* ior_config_store_available_dict_packs(IorConfigStoreC* store,
                                                  const char* data_dir);

// ---------------------------------------------------------------------------
// Unified cross-platform host controller & native capture (ABI v3, additive)
// ---------------------------------------------------------------------------
IorEngineC* ior_engine_new_with_dirs(const char* config_dir,
                                     const char* data_dir,
                                     const char* bundle_data_dir);
int32_t ior_host_load_default_userdb(IorEngineC* engine);
int32_t ior_host_save_default_userdb(const IorEngineC* engine);

uint32_t ior_host_key_event(IorEngineC* engine, uint32_t keysym, uint32_t mods,
                            uint32_t is_release, uint32_t is_repeat);
uint32_t ior_host_select_candidate(IorEngineC* engine, uint32_t page_local_index);
uint32_t ior_host_toggle_full_width(IorEngineC* engine);
uint32_t ior_host_toggle_delete_mode(IorEngineC* engine);
uint32_t ior_host_toggle_pin_mode(IorEngineC* engine);
uint32_t ior_host_pin_candidate(IorEngineC* engine, uint32_t page_local_index);
uint32_t ior_host_reset(IorEngineC* engine);
uint32_t ior_host_poll_voice(IorEngineC* engine);
uint32_t ior_host_clear_hint(IorEngineC* engine);
uint32_t ior_host_dismiss_voice_error(IorEngineC* engine);

const char* ior_host_take_commit(IorEngineC* engine);
const char* ior_host_panel_preedit(const IorEngineC* engine);
const char* ior_host_panel_aux(const IorEngineC* engine);
uint32_t ior_host_panel_visible(const IorEngineC* engine);
uint32_t ior_host_panel_candidates_visible(const IorEngineC* engine);
uint32_t ior_host_hint_duration_ms(const IorEngineC* engine);
uint32_t ior_host_delete_mode(const IorEngineC* engine);
uint32_t ior_host_pin_mode(const IorEngineC* engine);

void ior_host_voice_set_host_capture(IorEngineC* engine, uint32_t enable);
uint32_t ior_host_voice_uses_host_capture(const IorEngineC* engine);
uint32_t ior_host_voice_push_pcm(const IorEngineC* engine, const uint8_t* data,
                                 size_t len);
void ior_host_voice_host_capture_eof(const IorEngineC* engine,
                                     const char* error_utf8);
uint32_t ior_host_voice_sample_rate(const IorEngineC* engine);

// ---------------------------------------------------------------------------
// Personal lexicon store & live hot-reload (ABI v3, additive)
// ---------------------------------------------------------------------------
typedef struct IorLexiconStoreC IorLexiconStoreC;
IorLexiconStoreC* ior_lexicon_store_open(const char* data_dir,
                                         const char* bundle_data_dir);
void ior_lexicon_store_free(IorLexiconStoreC* store);
int32_t ior_lexicon_store_reload(IorLexiconStoreC* store);
const char* ior_lexicon_store_path(const IorLexiconStoreC* store);
const char* ior_lexicon_store_last_error(const IorLexiconStoreC* store);
uint32_t ior_lexicon_store_count(const IorLexiconStoreC* store);
const char* ior_lexicon_store_list_tsv(IorLexiconStoreC* store,
                                       const char* query, const char* tag);
const char* ior_lexicon_store_tags(IorLexiconStoreC* store);
const char* ior_lexicon_store_stats(IorLexiconStoreC* store);
const char* ior_lexicon_store_annotate(IorLexiconStoreC* store,
                                       const char* term);
int32_t ior_lexicon_store_upsert(IorLexiconStoreC* store, const char* term,
                                 const char* pinyins_pipe,
                                 const char* aliases_pipe,
                                 const char* tags_pipe,
                                 const char* description, uint32_t priority,
                                 const char* flags_csv);
int32_t ior_lexicon_store_update(IorLexiconStoreC* store, const char* old_term,
                                 const char* new_term,
                                 const char* pinyins_pipe,
                                 const char* aliases_pipe,
                                 const char* tags_pipe,
                                 const char* description, uint32_t priority,
                                 const char* flags_csv);
int32_t ior_lexicon_store_remove(IorLexiconStoreC* store, const char* term);
int32_t ior_lexicon_store_set_enabled(IorLexiconStoreC* store, const char* term,
                                      uint32_t enabled);
int32_t ior_lexicon_store_add_alias(IorLexiconStoreC* store, const char* term,
                                    const char* alias);
int32_t ior_lexicon_store_register_misheard(IorLexiconStoreC* store,
                                            const char* term,
                                            const char* misheard,
                                            const char* description);
const char* ior_lexicon_store_import_text(IorLexiconStoreC* store,
                                          const char* raw_text,
                                          const char* strategy,
                                          const char* default_tag,
                                          uint32_t default_priority,
                                          uint32_t dry_run);
const char* ior_lexicon_store_recommendations(IorLexiconStoreC* store,
                                              uint32_t min_freq);

int32_t ior_engine_reload_lexicon(IorEngineC* engine);
int32_t ior_engine_sync_lexicon(IorEngineC* engine);
const char* ior_engine_lexicon_path(const IorEngineC* engine);
const char* ior_engine_lexicon_last_error(const IorEngineC* engine);
uint32_t ior_engine_lexicon_count(const IorEngineC* engine);
const char* ior_engine_lexicon_list_tsv(IorEngineC* engine, const char* query,
                                        const char* tag);
const char* ior_engine_lexicon_tags(IorEngineC* engine);
const char* ior_engine_lexicon_stats(IorEngineC* engine);
const char* ior_engine_lexicon_annotate(IorEngineC* engine, const char* term);
int32_t ior_engine_lexicon_upsert(IorEngineC* engine, const char* term,
                                  const char* pinyins_pipe,
                                  const char* aliases_pipe,
                                  const char* tags_pipe,
                                  const char* description, uint32_t priority,
                                  const char* flags_csv);
int32_t ior_engine_lexicon_update(IorEngineC* engine, const char* old_term,
                                  const char* new_term,
                                  const char* pinyins_pipe,
                                  const char* aliases_pipe,
                                  const char* tags_pipe,
                                  const char* description, uint32_t priority,
                                  const char* flags_csv);
int32_t ior_engine_lexicon_remove(IorEngineC* engine, const char* term);
int32_t ior_engine_lexicon_set_enabled(IorEngineC* engine, const char* term,
                                       uint32_t enabled);
const char* ior_engine_lexicon_recommendations(IorEngineC* engine,
                                               uint32_t min_freq);
int32_t ior_engine_lexicon_register_misheard(IorEngineC* engine,
                                             const char* term,
                                             const char* misheard,
                                             const char* description);
const char* ior_engine_lexicon_import_text(IorEngineC* engine,
                                           const char* raw_text,
                                           const char* strategy,
                                           const char* default_tag,
                                           uint32_t default_priority,
                                           uint32_t dry_run);

// ---------------------------------------------------------------------------
// Cross-platform self-drawn CUI renderer & audio telemetry (ABI v3, additive)
// ---------------------------------------------------------------------------
uint32_t ior_cui_is_enabled(const IorEngineC* engine);
uint32_t ior_cui_needs_animation(const IorEngineC* engine);
uint32_t ior_cui_animation_fps(const IorEngineC* engine);
uint32_t ior_cui_voice_dock_mode(const IorEngineC* engine);
uint32_t ior_cui_is_voice_mode(const IorEngineC* engine);
float ior_cui_shadow_pad_x(void);
float ior_cui_shadow_pad_top(void);
float ior_cui_shadow_pad_bottom(void);
float ior_cui_user_scale(const IorEngineC* engine);
uint64_t ior_engine_audio_level_packed(const IorEngineC* engine);
const uint8_t* ior_cui_render(IorEngineC* engine, double scale_factor,
                              uint32_t system_dark, uint64_t now_ms,
                              uint32_t* out_w_px, uint32_t* out_h_px,
                              uint32_t* out_logical_w,
                              uint32_t* out_logical_h);
const uint8_t* ior_cui_render_exact(IorEngineC* engine, double pixel_scale,
                                    uint32_t system_dark, uint64_t now_ms,
                                    uint32_t* out_w_px, uint32_t* out_h_px,
                                    uint32_t* out_logical_w,
                                    uint32_t* out_logical_h);
void ior_cui_hide(IorEngineC* engine);
uint32_t ior_cui_pointer_move(IorEngineC* engine, float logical_x,
                              float logical_y);
uint32_t ior_cui_pointer_leave(IorEngineC* engine);
uint32_t ior_cui_pointer_click(IorEngineC* engine, float logical_x,
                               float logical_y);

#ifdef __cplusplus
} // extern "C"
#endif

#endif // IOR_ENGINE_H_
