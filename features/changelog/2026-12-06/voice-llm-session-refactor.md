# 2026-12-06 · 语音按住 = 一个 LLM 会话（C ABI v2→v3）

- **一句话**：语音输入从 toggle/hold 双模式重构为**按住热键 = 一个 LLM
  会话**：按下开始采集并实时预览转写与回答，松开跑最终 ASR + LLM 轮并
  上屏最佳文本；Esc / 失焦取消；全程零持久化。C ABI 升到 **v3**（语音族
  破坏性变更），新增零依赖 `net` crate，`llm` 重写为 chat-completions 客户端。
- **变更点**：
  - C ABI v3：新增 `ior_engine_voice_start(engine, surrounding, cursor)`、
    `ior_engine_voice_finish`、`ior_engine_voice_transcript_text`；删除
    `voice_toggle` / `voice_stop` / `voice_hotkey_mode`；
    `ior_engine_abi_version()` → 3；符号总数仍 34（语音族 12 个）。
    `partial_text` 语义改为「当前最佳回答」（面板 preedit），
    `transcript_text` 为原始转写（面板 aux）。
  - 配置：`[voice]` 删除 `hotkey_mode` / `release_action`（残留只告警），
    `context_chars` 默认 200（会话内累计转写尾部作 ASR prompt，跨会话
    历史删除）；`[llm]` 默认开启并新增 `timeout_ms/max_tokens/live/
    surrounding_chars/system_prompt/disable_thinking`（思考模型：请求体加
    `chat_template_kwargs.enable_thinking=false`；解析只取 `message.content`），
    密钥只经 `api_key_env` 指向的环境变量。
  - 运行时（addon `src/voice/`）：`VoiceRuntime` 状态机 idle→recording→
    finalizing（→error），worker 线程跑 live 轮（trailing 30s 远端重转写 →
    累计转写 → 一轮 chat；busy 门最多 1 个在途；超时
    `min(timeout_ms, max(live_interval_ms*3, 2000))`，失败保留上一条回答），
    松开后最终 ASR + LLM（LLM 失败上屏原文转写）。
  - C++ 薄壳：按下（精确修饰位）→ `voice_start`（带 `surroundingText()`）；
    热键键物理按下期间的所有 press 在修饰位匹配**之前**吞掉（X11 自动重复
    只送 press；Ctrl 先松开后重复会变成裸 "`"）；松开经 50ms 宽限 →
    `voice_finish`；finalizing 期间再按或 Esc → `voice_cancel`；`reset()`
    一律取消（不转写）但保留「热键仍按着」标志，否则新焦点窗口里的自动
    重复会开新会话误上屏（E2E 实测）。面板：
    recording 时 preedit=回答（无则转写）、aux=转写+「松开上屏 · Esc 取消」，
    finalizing 显示「生成回答中…」，error 显示原因（8s 自消）。
  - 新增 `net` crate（http/multipart/json 从 voice 迁出 + bearer 认证）；
    `llm` 拆为 message/session/prompt/request/client，prompt 内置光标上下文
    窗口（`split_surrounding`）。
  - 工具与文档：`voice_cabi_driver.py` 改驱 v3（start/finish/poll/
    take_text/transcript，`--wav` 目录 = 语料模式 + `.keywords` 命中率）+
    `voice_cabi_stubs.py`（线程 HTTP 桩：ASR 延迟 / LLM 状态码）+
    `voice_cabi_media.py`（夹具 / 重采样 / 直连 ASR）；新增真机
    按键 E2E `voice_gui_driver.py` / `voice_gui_checks.py` / `voice_gui_client.py`
    （xdotool + zenity + journal 锚点，C01–C18 + D01/D02；`--with-terminator`
    经 `voice_gui_term.py` 起私有 terminator-rust 实例走 XIM 验 T0–T2）与
    `docs/VOICE-E2E-V3.md`；`voice-doctor.sh` 校验 ABI v3 符号、`[llm]`
    端点与密钥环境变量、旧键残留告警；README / cpp README /
    NODE04-DEPLOY / repo-memory 同步。
- **不变量影响**：破坏性变更——旧壳（v2）与 v3 引擎不兼容，需同批升级；
  `voice.live = false` 退化为纯录音 + 最终轮；`llm.enabled = false` 时
  上屏原文转写。上屏仍绕过拼音会话（ASR/LLM 文本是最终文本，不学习）。
- **测试覆盖**：
  - `voice::` 会话级：start/finish/cancel 状态行走、`take_text` 一次性、
    禁用运行时拒绝启动、空录音报错不幻影上屏。
  - `voice::live`：live 轮回答先于最终转写到达、busy 门最多一个在途、
    trailing 窗口边界、live 超时预算。
  - `voice::worker`：批量链路、最终 LLM 失败回退原文、取消跳过上传。
  - `ffi_voice`：null 安全（12 符号）、热键元数据、finish 状态迁移。
  - `ior-config`：新键范围校验、旧键改为 unknown-key 告警。
  - `voice::settings`（`settings_tests.rs`）：配置→设置快照映射、LLM 禁用即无
    client、端点/模型/密钥/超时/max_tokens 冻结进 client、`model = auto`
    探测与回退、热键 `none`/不可解析即关闭。
- **验证**：`cargo fmt --all --check`、`cargo clippy --workspace
  --all-targets -- -D warnings`、`cargo build --workspace`、
  `cargo test --workspace`、`./scripts/check_line_limits.sh`、addon
  `cmake --build crates/fcitx5-addon/cpp/build` 通过。
- **E2E（2026-12-06，node04 ASR + node02 Ollama 真机）**：宿主直驱
  `voice_cabi_driver.py` 30 项通过、语料 4 句转写逐字正确（关键词 6/6）；
  桌面 `voice_gui_driver.py` 20 项通过（真实按键/面板/上屏/Esc/失焦/自动重复/
  桩超时/死端口/空录音/spawn 失败/重启生效）；node04 `ior-asr-ctl stop/start`
  实测错误态不上屏、恢复后正常；`voice-doctor.sh --full` 0 failing。E2E
  暴露并修复上述两条热键 bug（裸 "`" 泄漏、失焦后重复开新会话）。

## Related Docs

- [语音按住说话 + 上下文 prompt（2026-11-19，已被本批次取代）](../2026-11-19/voice-hold-context-node04.md)
- [node04 部署](../../../docs/NODE04-DEPLOY.md)
- [语音 E2E 回归（C ABI v3）](../../../docs/VOICE-E2E-V3.md)
