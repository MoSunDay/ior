# 2026-12-07 · 语音热键改开关式 + ctrl+1 润色开关；ASR 升顶层 [asr]、api_key 直写鉴权

- **一句话**：语音输入的触发方式从「按住说话」改为**开关式**——第一次按
  `` ctrl+` `` 开始录音，再按一次结束并上屏；LLM 润色不再随每次松开自动跑，
  而是录音中用 `ctrl+1`（`voice.polish_hotkey`）开关的**持续模式**，不开就
  绝不调用 LLM。配置侧 ASR 从 `[llm.asr]` 升为顶层 `[asr]`，`[asr]` /
  `[llm]` 新增 `protocol` 与 `api_key`（优先于 `api_key_env`）。C ABI 仍为
  v3，纯追加 5 个润色符号（34 → 39）。
- **根因**：
  - 按住说话 = 每次松开都跑最终 ASR + LLM 轮，live 轮也在每个 interval 调
    LLM：每句话都付一次 LLM 的成本与延迟，哪怕用户只想要原文。
  - 光标上下文（`llm.surrounding_chars`）把光标周围文本送进 prompt——
    周围文本可能是不想发给模型的内容，且纯润色并不需要它。
  - `[llm]` 与 ASR 设置纠缠在同一节（`[llm.asr]` 嵌套在润色配置下）：旧表
    写坏会连坐整节 `[llm]`，语义也不对——转写服务不是 LLM 的子项。
  - 密钥只能来自环境变量：桌面会话往往拿不到 shell 里 export 的变量，
    用户被迫改桌面会话配置才能鉴权。
- **决策**：
  - 交互：状态机不变（0 idle / 1 recording / 2 finalizing / 3 error），只改
    触发方式。`` ctrl+` `` 在 0/3 态按下开始录音（3 态顺带清错）；1 态再按
    一次结束并跑最终轮（停采集 → **全量**音频最终 ASR → 已开启润色则
    **一次**润色 → 上屏；live 只转写尾部 30 s，最终轮重转写完整音频，
    长录音不丢开头）；2 态按下取消。松开不再结束录音：50 ms release 宽限
    只为吞 X11 自动重复的 release+press 对（按键各一个时间戳窗口，到期静默）。
  - 润色：`ctrl+1`（默认 `voice.polish_hotkey = "ctrl+1"`，`"none"` 关闭；与 `voice.hotkey`
    同键视为 `"none"` 并 journal 提示）
    仅在 1 态消费，开关润色；开启后每个 live 轮在实时转写之外额外发**一次**
    润色请求（一条 system prompt + 当前 ASR 文本，无历史、无上下文）；再按
    一次关闭并清润色预览；1 态之外原样透传给应用，绝不抢应用快捷键。
    `llm.enabled = false` 时 ctrl+1 无效、面板无润色提示。润色是持续模式
    （直到再按一次或会话结束），不是一次性。
  - 取消与安全阀：Esc / 失焦取消、不上屏；`max_duration_ms` 到点仍自动
    结束并提交。`voice.live = false`（批量模式）无预览，ctrl+1 只为最终轮
    预置润色。未按 ctrl+1 时 LLM 绝不被调用，原文直接上屏。
  - journal 锚点（stderr，前缀 `ior: voice: `）：`hotkey press (state 0 -> 1)`、
    `hotkey press (state 1 -> 2)`、`hotkey press (state 2 -> 0)`、
    `hotkey press (state 3 -> 1)`、`polish (state 1 -> armed=1)`、
    `polish (state 1 -> armed=0)`、`poll (state 2 -> 0)`、
    `poll (state 1 -> 0)`；旧锚点 `hotkey release (state 1 -> 2)` 删除。
  - 面板：录音态 preedit = 润色结果（已开启且有）否则原文转写；aux =
    「再按 `` ctrl+` `` 上屏 · ctrl+1 润色 · Esc 取消」（润色可用时）/
    「再按 `` ctrl+` `` 上屏 · ctrl+1 取消润色 · Esc 取消」（已开启）/
    「再按 `` ctrl+` `` 上屏 · Esc 取消」（无润色热键）。整理态 preedit /
    aux「整理中…」，流式润色到达后替换 preedit。
  - 配置（`config.toml`）：
    - `[voice]` 新增 `polish_hotkey`（默认 `"ctrl+1"`，`"none"` 关闭，与
      `hotkey` 同键按 `"none"` 处理）；
      `context_chars` 只作 ASR decoder prompt，不再给 LLM；`live` = 实时
      预览转写（润色开启时含润色结果）。
    - 顶层 `[asr]`（`protocol` / `endpoint` / `model` / `api_key` /
      `api_key_env` / `language` / `timeout_ms`）取代 `[llm.asr]`：旧表仍
      解析并合并进 `[asr]`，告警 `llm.asr is deprecated; use [asr]
      (top-level [asr] wins)`，顶层键优先；旧表值非法丢弃整个 `[llm]`
      （按节恢复以首段路径为键），顶层 `[asr]` 坏了只丢 `[asr]`。
    - `llm.live` / `llm.surrounding_chars` 移除，残留只告警；光标上下文
      完全不进 prompt（`voice_start` ABI 仍收 surrounding/cursor 但忽略，
      C++ 壳传 nullptr/0）。
    - `[asr]` / `[llm]` 新增 `protocol`（仅 `openai`，非法值报
      `expected one of "openai"`）与 `api_key`；鉴权优先级 `api_key`
      （trim 后非空）> `api_key_env` > 无 Authorization 头。`api_key` 只
      存在用户本地 `$XDG_CONFIG_HOME/fcitx5/ior/config.toml`，不入库、
      不回显（Debug 输出脱敏，`voice-doctor.sh` 只报已设/未设），建议
      `chmod 600` 并优先用环境变量。端点仅 `http://`（无 TLS，`net`
      零依赖），直连 `https://api.openai.com` 本批不支持。配置在引擎创建
      时冻结，改完重启 fcitx5。
    - `[llm]` 默认值不变（`timeout_ms` 15000、`max_tokens` 1024）；
      `system_prompt` 留空用内置润色提示词（去口语词/重复、理顺标点、
      不作答、不臆造、只输出文本）。
  - ABI（仍 v3，纯追加）：`ior_engine_voice_polish_hotkey_keysym` /
    `_mods` / `_name`（`const IorEngineC*`；润色不可用时 keysym/mods 返回
    0：llm 关、voice 关或 `polish_hotkey = "none"`）、
    `ior_engine_voice_polish(IorEngineC*)`（切换，返回新 armed 0/1；1 态
    之外空操作、返回当前值）、`ior_engine_voice_polish_armed
    (const IorEngineC*)`。语音族 12 → 17，总数 34 → 39；
    `ior_engine_voice_start(engine, surrounding, cursor)` 签名不变但忽略
    后两个参数。
  - C++ 布局：新源文件 `crates/fcitx5-addon/cpp/voice_keys.cpp` 承载语音
    按键处理（`handleVoiceHotkey`、`handleVoicePolishKey`、release 后的
    自动重复窗口）；`ioraddon.cpp` 保留 poll / UI / 定时器；`CMakeLists.txt` 列入
    新文件。`voiceHotkeyDown_` 跨 `reset()` 保留（吞掉被中止按住的重复）；
    `voicePolishKeyDown_` + release 后 50 ms 窗口吞掉 ctrl+1 自动重复，
    按住不会切两次；两个处理器开头放行 sym=0（NoSymbol）事件——0 也是
    禁用时引擎报告的 keysym。
- **不变量影响**：破坏性配置迁移（见上）；ABI 仍 v3、纯追加，壳与引擎经
  CMake 静态链接同批构建。`llm.enabled = false` 时上屏原文且无润色提示；
  上屏仍绕过拼音会话（ASR/LLM 文本是最终文本，不学习）；零持久化。
- **测试覆盖**：
  - `ior-config`：`ApiProtocol` 往返、`api_key` 为空 / 优先级、`protocol`
    非法值报错、顶层 `[asr]`、`[llm.asr]` 弃用告警与合并、移除键
    （`llm.live` / `llm.surrounding_chars`）告警、`to_table` 键数
    （voice 10 / asr 7 / llm 10）、known-sections 字符串。
  - `net`：`bearer_headers_for` 优先级（api_key > api_key_env > 无）。
  - `llm`：prompt 测试（单 system + 当前转写、无历史、无上下文）。
  - addon：`settings` / `session` / `worker` / `live` / `ffi_voice_polish`。
  - addon cmake 构建（含 `voice_keys.cpp`）。
- **验证记录**（2026-12-07）：
  - [x] `cargo fmt --all -- --check`
  - [x] `cargo clippy --workspace --all-targets -- -D warnings`
  - [x] `cargo test --workspace`（501 项通过；`live_tests.rs` 拆出
        `live_session_tests.rs`，`llm/client.rs` 拆出 `client_tests.rs`
        以满足新增文件 ≤400 行；`scripts/voice_gui_checks.py` 467 行同样
        拆出 `voice_gui_checks_llm.py`——`check_line_limits.sh` 不扫
        `.py`，靠人工预检发现）
  - [x] `./scripts/check_line_limits.sh`
  - [x] `cmake -S crates/fcitx5-addon/cpp -B build -G Ninja && cmake --build build`
        （`libior.so` 含 39 个 `ior_engine_*`，voice 17 个；`voice_keys.cpp`
        `-Wall -Wextra` 无新告警）
  - [x] `scripts/voice_cabi_driver.py --endpoint http://node02:8000/...`：全过，
        含真机 LLM 轮（node04 llama.cpp Qwen3.8-27B，问句只整理不作答）；
        桩 `start_llm_stub` 改为按请求的 `"stream": true` 回 SSE（最终轮是
        流式请求，旧桩只回 JSON 导致「no content」回落原文）。
  - [ ] `scripts/voice-doctor.sh --full`：exit 2——层 1–3、6 全过，层 4/5
        两条 FAIL 仅因 `/usr/lib/.../fcitx5/libior.so` 仍是旧构建（12 个
        voice 符号、无 polish 符号）；`sudo cmake --install build` + 重启
        fcitx5 后复跑，预期 0 FAIL。
  - [ ] 真机 GUI E2E（现网 node02 ASR + node04 llama.cpp，`docs/VOICE-E2E-V3.md`
        「改为点按开关后的回归」表）待安装新 `libior.so` 后跑：开关式开始 /
        结束上屏、松开不结束录音、ctrl+1 开关润色、未开启不调 LLM、
        Esc / 失焦取消、自动重复、长录音最终轮全量重转写、旧配置
        （`[llm.asr]` / `llm.live`）告警。

## Related Docs

- [语音按住 = 一个 LLM 会话（2026-12-06，交互已被本批次取代）](../2026-12-06/voice-llm-session-refactor.md)
- [node04 部署](../../../docs/NODE04-DEPLOY.md)
- [语音 E2E 回归（C ABI v3）](../../../docs/VOICE-E2E-V3.md)
