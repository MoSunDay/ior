# 2026-11-07 · 语音输入「不可用且无提示」三根因修复（错误可见化 / 模型 auto 对齐 / 配置按节恢复）

- **一句话**：ctrl+grave 语音输入长期不可用且完全无提示，根因是
  （1）失败静默——worker 错误不上面板、不进 FFI，C++ 壳无从渲染；
  （2）配置一节损坏即整文件回退默认，默认 model 与 node02 实际服务的
  `openai-mirror/whisper-small` 不一致，请求打到不存在的模型；
  （3）live 预览对着故障端点反复整段重试，无降级。本批次打通
  「错误状态 3 + last_error C ABI（第 12 个 voice 符号）+ 面板渲染与
  8s 自消 + 按键解除」，`model = "auto"` 启动探测 `/v1/models` 自动对齐，
  配置解析按顶层节丢弃损坏段，live 连续失败 2 次降级纯录音并只提示一次。
- **变更点**：
  - 错误通道：`voice_state` 新增 `STATE_ERROR=3`、`last_error_buf`、
    `note_error`/`last_error`；`poll` 对 `Final(Err≠"cancelled")` 进
    error，toggle 在 error 态解除错误并重新开始录音（disabled 态记录
    原因但不改相位；spawn 失败/空引擎链均入错误通道）。
    `ffi_voice::ior_engine_voice_last_error`（借用串，下次 `ior_*` 前有效）。
    C++ 壳：状态 3 渲染 `[voice] <error>`、一次性 8s 自消定时器
    `armVoiceErrorClear`、任意状态变化重绘（`pollVoice` 泛化）、
    hold 模式 error 态按下同样解除重启。
  - 模型 auto：`voice::http` 新增 `get()`（与 `post()` 共享 `exchange()`）；
    `voice::json::extract_string_fields`（文档序、含嵌套 permission id）；
    `voice::asr::{MODEL_AUTO, MODEL_FALLBACK, MODEL_PROBE_TIMEOUT_MS=1500,
    models_url, resolve_auto_model, pick_audio_model}`——按
    whisper/asr/sensevoice/paraformer 关键词挑音频模型，超时/非 200/无匹配
    回退 `Qwen/Qwen3-ASR-4B` 并 journal。`ior-config` 默认
    `llm.asr.model = "auto"`。addon `settings_from_config_with`（探针可注入，
    `cfg!(test)` 下跳过网络），journal 行显示真实探测 URL。
  - 配置按节恢复：新模块 `fcitx5-addon/src/startup.rs`（恰 400 行）承接
    配置/词库/LM 启动；`read_user_config` 对点路径错误只丢弃具名顶层节
    并逐条 journal（`a_broken_section_only_resets_that_section`、
    `two_broken_sections_both_drop_independently`），语法错误才整文件回退。
    `engine_state` 瘦身至 ~578 行。
  - live 降级：`voice_live` 连续失败计数（`PARTIAL_FAIL_LIMIT=2`）→
    一次性 journal + 一次 Partial 通知（"[voice] live preview offline -
    plain recording mode"），此后跳过 partial 请求，录音主流程不受影响。
  - 热键跳数锚点：C++ `handleVoiceHotkey` 每个被接受的 press/release 打
    `ior: voice: hotkey press|release (state X -> Y)`（X11→fcitx5→addon
    一跳可证；`voiceHotkeyDown_` 防自动重复键）。
  - 工具：`scripts/voice_cabi_driver.py`（ctypes 直驱 12 符号：null 安全、
    热键元数据、auto journal、0→1→2→0 生命周期 + 真实转写、错误态 3 +
    last_error + 解除重启；espeak 自造 16k 桩 wav）与
    `scripts/voice-doctor.sh`（6 层体检：config/capture/asr-net/install/
    runtime/journal 锚点，`--full` 附宿主直驱，0 修改只读）。
  - 用户配置 `~/.config/fcitx5/ior/config.toml` 重写为 `model = "auto"`、
    `timeout_ms = 15000`、`live = true`（原文件备份 .bak-voicefix-20261107）。
- **不变量影响**：voice crate 仍零第三方依赖（get/extract 均自研）；
  C ABI 仅新增第 12 个 voice 符号（`abi_version` 仍 2，纯加法）；健康路径
  语义不变——poll 仍返回 has_text 事件标志（状态查 `voice_state()`，勿混用）；
  配置合法时行为与逐键解析完全一致，仅损坏节从「整文件默认」收窄为
  「该节默认」；live 降级不改变 stop 后的最终转写路径。
- **验证**：`cargo fmt/clippy --workspace -D warnings`、
  `cargo test --workspace`（28 套全绿）、`./scripts/check_line_limits.sh`、
  addon `cmake --build build`（12 voice 符号）通过；宿主直驱 11/11 PASS
  （含真实 node02 转写「今天天气很好,我们一起去…」、坏端点 state 3 +
    last_error + 解除重启）；真机（systemd `fcitx5.service` 重启后）
  journal 证 `asr model auto -> openai-mirror/whisper-small (from
  http://node02:8000/v1/models)` 与 `hotkey press (state 0 -> 1)/(1 -> 2)/
  (2 -> 0)`，live 开启无错误刷屏；`scripts/voice-doctor.sh --full` 0 FAIL。

---

**2026-11-18 更正**：文中 `Qwen/Qwen3-ASR-4B` 型号不存在，Qwen3-ASR 实际只有
0.6B / 1.7B；代码默认 fallback 已改为 `Qwen/Qwen3-ASR-1.7B`。历史原文保留，
仅作标注。
