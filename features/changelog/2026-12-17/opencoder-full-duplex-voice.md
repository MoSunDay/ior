Commit: (working-tree, pre-initial-commit)

# Ctrl+K 语音全双工对话：流式 TTS 播报 + 三层回声消除/自回声守卫 + barge-in 说话即打断

## 背景
`Ctrl+K` 持续 OpenCoder 语音控制此前为「静默半双工」：助手回复只显示在面板上，
用户必须盯着屏幕读；若直接把回复朗读出来，扬声器声会被麦克风录回去，触发
ASR 自回喂形成「自己念、自己听、自己触发」的死循环，且用户无法在播报中途
插话。本次把该模式升级为真全双工：回复边生成边朗读、播报期间开口即降音并
打断、三层防线杜绝自触发。

## 变更
### 播报链路（`crates/voice`）
- **`tts_engine.rs`**：`resolve_tts_chain` 解析 `auto` 引擎链
  remote → custom → sherpa → piper → say → espeak（`fallback = false` 收敛为
  单引擎）；`synthesize_best_with_cancel` 逐级降级并支持 30 ms 粒度取消。
- **`tts_remote.rs`**：OpenAI 兼容 `/v1/audio/speech`，`build_speech_json`
  限速 50..200、`parse_wav_to_mono_s16le` 处理流式占位 size 与立体声缩混。
- **`tts_local.rs` / `tts_local_proc.rs`**：sherpa/piper/espeak-ng/say/自定义
  命令本地后端；子进程独立进程组、25 ms 轮询取消、临时音频 0600 + Drop 清理。
- **`sentence_split.rs`**：Markdown/代码围栏/URL 清洗 + 增量软/硬分句
  （`SOFT_SPLIT_CHARS=32`、`HARD_SPLIT_CHARS=120`），首句提前吐出。
- **`playback.rs`**：20 ms 分帧实时播放、人声 40 ms 软降音至 0.22、
  一帧内打断、远端参考 PCM 回灌 `EchoRefBuffer`；`echo_ref.rs` 提供线程安全
  远端环形缓冲与重采样/增益工具。
- **`crates/net/src/http_raw.rs`**：二进制安全、可取消的
  `post_raw_until`（64 KiB 头 / 32 MiB 体上限、chunked 解码、200 ms 取消轮询）。

### 三层回声消除防线
- **`pipewire_aec.rs`**：托管 PipeWire WebRTC `module-echo-cancel` 会话，
  `AecAudioSession` Drop 自动 `pactl unload-module`；探针失败无损降级
  `software-nlms`。`capture.rs` 新增 `resolve_capture_command_with_target`
  绑定 AEC 虚拟源。
- **`aec.rs`**：纯 Rust 零依赖 NLMS 自适应滤波 + 双讲检测（DTD，仅单讲提交
  权重），`FILTER_TAPS=48` / `MAX_DELAY_MS=160`。
- **`echo_guard.rs`**：文本层自回声语义守卫，16 句已播报环、bigram 包含度
  ≥ 0.72 判自回声，保护短语（如打断指令）永不过滤。

### barge-in 与运行时编排（`crates/ior-ffi/src/opencoder`）
- **`capture_loop.rs`**：20 ms 分帧 `DuplexGate`——近端人声 40 ms 软降音、
  `barge_in_ms`（默认 160）确认真打断并零丢失 pre-roll 缓冲续录；
  `signals::request_barge_in` 提升 `tts_epoch` 丢弃在途 TTS 任务。
- **`asr_stage.rs`**：转写命中自回声直接丢弃；运行中插话转 `steer` 强制转向。
- **`tts_stage.rs`**：`ior-oc-tts` 线程 合成→记录已播→`TtsSpeaking` 事件→
  分帧播放；`turn_gen` + `tts_epoch` 双代际校验防串音。
- **`exec_loop.rs`**：流式输出经 `push_cumulative` 边生成边入队，完成后
  `flush` 收尾再发 `TurnDone`；所有错误/steer/取消分支均 bump `tts_epoch`。

### 配置（`crates/ior-config`）
- 新增顶层 **`[tts]`**：`enabled=true`、`engine=auto`、`fallback=true`、
  `endpoint=""`（空 = 跳过远端）、`model="tts-1"`、`voice="zh"`、
  `api_key`（Debug 脱敏 `<set>`/`<unset>`）/`api_key_env=IOR_TTS_API_KEY`、
  `response_format=wav|pcm`、`speed_percent` 50..=200、`sample_rate`
  8000..=48000、`timeout_ms` 1000..=120000、`playback_command`/`local_command`
  /`sherpa_model_dir`/`piper_model` 默认 `"auto"`。
- `[opencoder]` 新增：`duplex=true`、`aec_mode=auto|pipewire|software|off`、
  `barge_in=true`、`barge_in_ms` 60..=1000（160）、`barge_in_threshold_boost`
  100..=400（180）、`echo_tail_ms` 0..=1500（250）、`speak_progress=false`。
  全部带范围校验与未知键告警。

### 宿主面
- **C ABI v3 纯增补 5 符号**：`ior_engine_opencoder_duplex_enabled` /
  `_tts_playing` / `_barge_in_count` / `_tts_text` / `_aec_mode`，以及
  `IOR_OPENCODER_STATE_SPEAKING = 5`（`ior_engine.h`、`ffi_opencoder.rs`）。
- **面板 1:1 对齐**：fcitx5 `voice_panel.{h,cpp}` 与 macOS
  `VoicePanelBuilder.swift` 渲染「全双工监听 / 播报中(全双工) / 打断听写中 /
  执行/播报中…」与 `播报：` 行；`host_panel.rs` 主行优先级 live > tts > out > cmd。
- **`scripts/voice-doctor.sh`**：新增 5b 全双工自检层（PipeWire AEC 插件、
  播放 CLI、本地 TTS 后端、cdylib 5 符号 `nm` 校验）。
- **`README.md`**：新增 V1.9 里程碑行与「全双工语音配置」样例。

## 测试覆盖
| 功能 | 测试名 | 文件 |
|------|--------|------|
| NLMS 回声消除与双讲检测（ERLE ≥ 12 dB） | `passthrough_when_far_end_is_silent` / `cancels_delayed_multi_tap_speaker_echo_and_detects_double_talk` | `crates/voice/src/aec_tests.rs` |
| PipeWire AEC 会话与降级 | `formats_load_module_args_and_handles_software_and_off_modes` / `mock_runner_builds_pipewire_session_and_falls_back_on_error` | `crates/voice/src/pipewire_aec.rs` |
| 播放重采样/降音/快速打断 | `resamples_and_ducks_and_interrupts_playback_fast` | `crates/voice/src/playback.rs` |
| 增量分句与 Markdown 清洗 | `incremental_cumulative_emits_first_sentence_early_without_duplication` 等 3 项 | `crates/voice/src/sentence_split.rs` |
| 引擎降级链与取消 | `cascades_from_failing_remote_to_custom_local_pcm_backend` / `local_cancel_kills_slow_custom_backend_promptly` / `real_espeak_ng_synthesizes_non_empty_chinese_pcm_when_installed` | `crates/voice/src/tts_engine.rs` |
| 远端 TTS WAV 解析与鉴权 | `parses_standard_and_stereo_and_streaming_placeholder_wav` / `remote_tts_posts_json_with_auth_and_decodes_wav` | `crates/voice/src/tts_remote.rs` |
| 二进制 HTTP 与取消 | `preserves_non_utf8_binary_wav_and_content_type` / `decodes_chunked_binary_and_honors_cancel` | `crates/net/src/http_raw.rs` |
| 自回声守卫 | `filters_exact_and_partial_self_echo_while_passing_real_commands` / `protected_barge_in_phrases_never_blocked_even_if_present_in_tts` | `crates/ior-ffi/src/opencoder/echo_guard.rs` |
| 全双工端到端（流式首句/Esc 静音/纯回声不触发/双讲打断/回声守卫+steer） | `streaming_first_sentence_tts_starts_mid_run_and_esc_mutes_keeping_session` / `pure_speaker_echo_never_triggers_and_double_talk_barges_in_on_same_session` / `echo_guard_blocks_leaked_self_echo_and_real_barge_in_steers_running_turn` | `crates/ior-ffi/src/opencoder/duplex_tests.rs` |
| `[tts]` 配置往返/拒错/脱敏 | `tts_defaults_and_full_patch_roundtrip` / `tts_rejects_bad_values_and_warns_unknown` | `crates/ior-config/src/schema/tts.rs` |
| `[opencoder]` 新键范围校验 | `defaults_and_valid_opencoder_patch_roundtrip` / `opencoder_rejects_bad_ranges_and_warns_unknown` | `crates/ior-config/src/schema/opencoder.rs` |
| C ABI 空指针安全（含新增 5 符号） | `null_engine_is_safe_for_every_opencoder_symbol` | `crates/ior-ffi/src/ffi_opencoder.rs` |
| fcitx5 面板双工布局 | `testOpencoderPanelLayouts` | `crates/fcitx5-addon/cpp/voice_panel_test.cpp` |

- **本次为免测提交（用户明确要求跳过 gate）**：
  - `cargo test --workspace` → **未运行**
  - `cargo clippy --workspace --all-targets -- -D warnings` → **未运行**
  - `cargo build --workspace` → **未运行**
  - 上表测试为本批次新增/扩展，**均未在本提交内执行**；建议后续补跑全量 gate。
- 行数：新增文件最大 `http_raw.rs` 395 ≤ 400；迭代文件最大 `ioraddon.cpp` 757 ≤ 800。

## Impact Surface
- **用户可感知**：`Ctrl+K` 会话中助手回复自动朗读；播报中开口 40 ms 内降音、
  达 `barge_in_ms` 即打断，可无缝续问或对运行中任务 `steer`；Linux fcitx5 与
  macOS 面板新增全双工/播报/打断状态与 `播报：` 行。
- **默认开启**：`[tts] enabled=true` + `engine=auto` + `[opencoder] duplex=true`
  → 未配置远端时若装有 `espeak-ng` 即可直接朗读；`duplex=false` 退回原半双工。
- **不影响**：ASR/LLM 润色链路、输入法常规上屏、非 `Ctrl+K` 路径；C ABI 仅
  纯增补（v3，39 → 44 符号），旧宿主二进制兼容。
- **已知待办**：`model/tts.rs:112` 注释写 macOS 探测 `afplay`，实现为仅探测
  `sox`（`playback.rs:117-142`），文档待后续修正。

## Related Docs
- [README 全双工语音配置](../../../README.md)
- [voice 交互 E2E 基线](../../../docs/VOICE-E2E-V3.md)
- [既有语音 changelog](../2026-12-08/node04-asr-watchdog.md)
