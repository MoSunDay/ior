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
- **评审修正（2026-12-08，22:27 评审单 9 项）**：
  - worker 与壳脱节：壳持 `JoinHandle` 却从不 join，旧 worker 的句柄在重启
    时被丢弃 → `zombies` 列表收留旧句柄、引擎 Drop 时全部 join；worker 以
    `Disconnected` 退出（事件接收端已关）→ journal + 错误态
    「voice worker exited unexpectedly」，不再静默留在整理态。
  - live 轮线程无 join：新 `LiveThreads` 登记每个 live 轮句柄，`run` 在最终
    转写后 join 全部（`Drop` 兜底）；`spawn_live_round` 改收 `LiveRounds`
    捆绑（clippy `too_many_arguments`）。
  - 流截断当作完整：`net::http::post_stream_until` 用 `BodyDecoder` 的
    complete/malformed 状态判定结束——chunked 缺终止块、Content-Length 短、
    坏 chunk 长度都报错（`asr recv: closed mid-chunked-body` 等）；EOF 定界
    体仍按完整处理。`llm::client::complete_stream` 要求见到
    `data: [DONE]`，否则报 `llm stream ended before [DONE]`（调用方主动
    stop 除外）。
  - 请求无整体 deadline：此前只有 per-read 超时，服务端慢慢滴数据可无限
    拖；现在连接 + 头 + 体共享一个绝对 `Instant` 预算（`timeout_ms`），
    读等待 ≤200 ms 并在间隙轮询 `should_stop`。`exchange()` 同样受限。
  - 润色旧转写：live 轮 ASR 失败时仍把上一轮 transcript 发给 LLM；现在
    `asr_ok` 门控，失败轮不润色。
  - polish / take_text 契约：`ior_engine_voice_polish` 在 1 态之外返回当前
    armed 值（此前返回 0，壳据此误判）；live `Answer` 只在录音态采纳
    （整理态的迟到 live 增量不再覆盖最终轮），最终轮改发新变体
    `VoiceEvent::FinalAnswer`——复评发现单一 `Answer` 门控会把最终轮的
    流式润色一并丢弃（2 态永远「整理中…」，与文档/壳约定不符）；
    `reap_finished` 顺带释放已退出的 zombie 句柄；`connect_timeout`
    改用剩余预算（DNS 仍是预算外唯一一步）；`take_text` 严格一次性——
    未就绪时同样返回引擎持有的空 `CString` 缓冲（指针生命周期与真实结果
    一致；壳与 ctypes 驱动都是拷贝后使用，原「修 SIGSEGV」说法系复评
    纠正）；`finish` 清 `answer_buf`。
  - Debug 泄漏密钥：`ior-config` 的 `Asr`/`Llm` 派生 Debug 会打印 `api_key`
    → 手写实现只打印 `<set>`/`<unset>`。
  - `full_width` 往返：`Config::to_table` 漏写 `engine.full_width`（托盘切换
    后写盘丢键）→ 补上，键数断言 engine 10。
  - `language = "auto"`：vLLM 对非 ISO 值回 400 → 空或 `auto`（不分大小写）
    不带 `language` 字段；`{` 开头但无 `text` 字段的响应当纯文本。
  - HTTP 200 错误信封（复评一般项 1）：网关 / vLLM 可能以 200 返回
    `{"error": "…"}` / `{"error": {"message": "…"}}` / `{"object": "error",
    "message": "…"}`；此前会被当成纯文本转写，在链式回退里以「首个非空」
    胜出并上屏 → `asr::error_envelope` 识别后报
    `asr http 200 error envelope: {detail}`（`net::json::has_key` 判断键
    是否存在、不限值类型）；`{代码}开始` 这类以 `{` 开头的转写仍是纯文本。
  - 行数门禁：`net/src/http.rs` 测试拆到 `net/src/http_tests.rs`（984 → 616）。
  - 文档/脚本：README、`docs/NODE04-DEPLOY.md`、`docs/VOICE-E2E-V3.md`、
    `voice_cabi_driver.py`、`voice-doctor.sh` 的默认端点改为现网（ASR
    node02:8000、LLM node04 llama.cpp:8081），`deploy-asr-node02.sh` 不再
    指向已删的 NODE02-DEPLOY.md；`ffi.rs`/`voice/src/lib.rs`/`message.rs`/
    `ffi_voice*.rs` 的「按住」措辞改为开关。
- **复评修正（2026-12-08，第二轮评审：可上线，3 一般 + 8 建议，0 阻断）**：
  - 一般 1：HTTP 200 错误信封（见上条）。
  - 一般 2：`take_text` 注释 / 文档的「修 SIGSEGV」说法不准确——壳
    （`ioraddon.cpp` poll 后立即拷成 `std::string`）与 ctypes 驱动都是
    拷贝后使用，不存在 `drop(CString)` 崩溃路径 → 改为「未就绪也返回
    引擎持有的空缓冲，指针生命周期与真实结果一致」。
  - 一般 3：`ffi.rs` 模块注释的符号清单有误（「12 个 voice 符号」）→
    17 个 voice 符号（12 在 `ffi_voice`，5 在 `ffi_voice_polish`）。
  - 顺手对齐文档：`Post.timeout_ms` 注释改为整体预算（连接 + 头 + 体，
    读等待 ≤200 ms）；README / CHANGELOG 补「润色失败则清空预览、上屏
    原文」；`docs/VOICE-E2E-V3.md` 标注 node02 Ollama 备选端点不可达。
  - 评审后补充（复评新建议，均 ≤10 行）：`net::http::Post` 手写 Debug 只
    打印头名与 body 长度（`Authorization` 值不进输出，附单元测试）；
    `asr::error_envelope` 注释写明「口述内容本身是错误对象会被判为信封」
    的取舍（`net::http` 暂未暴露 `Content-Type`）；README /
    `docs/NODE04-DEPLOY.md` / `docs/VOICE-E2E-V3.md` 删去无仓内依据的
    「llama-server 忽略模型 id」。
  - 建议项未改，留待下一批（评审共 8 条，记下有检索价值的 5 条）：
    1. `max_duration_ms` 自动停止路径不置 `stop`（`capture.rs`），迟到的
       live `Answer` 仍可能覆盖最终预览；整理态关闭润色仍会提交已润色文本
       （`live.rs` / `worker.rs`）。
    2. finish / cancel 时在途 live 轮仍会白发一次 LLM 请求并记
       `voice llm failed (llm response had no content)` 噪声。
    3. `llm::client::complete_stream` 收到 `[DONE]` 后仍读到流末。
    4. `net::http` 错误文案对 LLM 请求也叫 `asr …`（E2E 锚点
       `docs/VOICE-E2E-V3.md` 超时项依赖现文案，改名需同步）。
    5. `voice_cabi_driver.py` 未断言整理态流式预览（「整理中…」被替换）。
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
  - 评审修正新增：`net` 截断 / deadline / `should_stop` 5 项；`llm` 缺
    `[DONE]`；`voice` `language=auto` 省略 + `{` 非 JSON 文本；addon
    `take_text_is_one_shot` / `polish_reports_the_armed_value_while_finalizing`
    / `poll_ignores_live_answers_while_finalizing` /
    `failed_live_asr_round_never_calls_the_model`；`ior-config` Debug 脱敏、
    `to_table` 含 `full_width`。
  - 收尾新增（addon `session_tests`）：`poll_streams_the_final_polish_answer_while_finalizing`
    （2 态采纳 `FinalAnswer` 增量）、`poll_ignores_the_final_polish_answer_once_disarmed`、
    `a_disconnected_worker_enters_the_error_state`、`reap_finished_releases_exited_zombies`。
  - 复评新增：`net::json::has_key_sees_entries_of_any_value_type`；
    `voice::asr` `an_error_envelope_under_200_is_a_failure`（OpenAI 嵌套 +
    vLLM `object:error` 两种形状）。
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
  - [x] `scripts/voice-doctor.sh --full`：首轮 exit 2——层 1–3、6 全过，层 4/5
        两条 FAIL 仅因 `/usr/lib/.../fcitx5/libior.so` 仍是旧构建（12 个
        voice 符号、无 polish 符号）；2026-12-08 安装新构建 + 重启 fcitx5
        后复跑 → 0 FAIL（见下方「上线」）。
  - [x] 真机 GUI E2E（现网 node02 ASR + node04 llama.cpp，`docs/VOICE-E2E-V3.md`
        「改为点按开关后的回归」表；2026-12-09 深度审查修复后全量通过）：
        **27/27 PASS（0 failed）**，覆盖 C01–C20、D01/D02、T0–T2（terminator-rust XIM），
        配置已自动恢复。
- **复验（2026-12-08，评审修正后）**：
  - [x] `cargo fmt --all -- --check`
  - [x] `cargo clippy --workspace --all-targets -- -D warnings`（修 2 处：
        `llm.rs` 测试 `field_reassign_with_default`、`live.rs`
        `too_many_arguments` → `LiveRounds`）
  - [x] `cargo test --workspace`（net 25 / llm 28 / voice 53 / ior-config 57 /
        addon 89 / engine 120，0 failed）
  - [x] `./scripts/check_line_limits.sh`（`http.rs` 984 → 616 + `http_tests.rs`
        372）
  - [x] `cmake -S crates/fcitx5-addon/cpp -B build -G Ninja && cmake --build build`
        → `build/libior.so` 39 个 `ior_engine_*`（= 头文件声明数，voice 17），
        新错误文案均在 .so 内
  - [x] 现网探测：`node02:8000/v1/models` → `Qwen/Qwen3-ASR-1.7B`（200）；
        `node04:8081/v1/models` → Qwen3.8-27B IQ4_XS gguf（200）；旧
        `node04:18000` / `node02:8081` 不可达
  - [x] `scripts/voice-doctor.sh --full`：2026-12-08 安装 + 重启 fcitx5 后
        复跑 → 0 failed（见下方「上线」）
- **复验（2026-12-08，收尾修正后：`FinalAnswer` / zombie 释放 / 连接预算 /
  E2E 超时锚点）**：
  - [x] `cargo fmt --all -- --check`
  - [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 告警）
  - [x] `cargo test --workspace`（net 25 / llm 28 / voice 53 / ior-config 57 /
        addon **93**（+4）/ engine 120，0 failed）
  - [x] `./scripts/check_line_limits.sh`（line limits OK）
  - [x] `cmake -S crates/fcitx5-addon/cpp -B build -G Ninja && cmake --build build`
        → `build/libior.so` 39 个 `ior_engine_*`（= `ioraddon.h` 声明数，
        voice 17）
  - [x] `scripts/voice-doctor.sh --full`：2026-12-08 安装 + 重启 fcitx5 后
        复跑 → 0 failed（见下方「上线」）
- **复验（2026-12-08，复评修正后：HTTP 200 错误信封 / `take_text` 措辞 /
  `ffi.rs` 符号清单 / 文档对齐）**：
  - [x] `cargo fmt --all -- --check`
  - [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 告警）
  - [x] `cargo test --workspace`（net **27**（+2）/ llm 28 / voice **54**
        （+1）/ ior-config 57 / addon 93 / engine 120，0 failed）
  - [x] `./scripts/check_line_limits.sh`（line limits OK；`ffi.rs` 恰 800 行，
        符号清单改写须保持 4 行，多一行即超限）
  - [x] `cmake -S crates/fcitx5-addon/cpp -B build -G Ninja && cmake --build build`
        → `build/libior.so` 39 个 `ior_engine_*`（= `ioraddon.h` 声明数，
        voice 17），8 条错误文案（含新增 `asr http 200 error envelope`）
        均在 .so 内
  - [x] `scripts/voice-doctor.sh --full`：2026-12-08 安装 + 重启 fcitx5 后
        复跑 → 0 failed（见下方「上线」）
- **上线（2026-12-08）**：评审修正批次提交为 `123757b` → `sudo cmake --install
  build`（`libior.so` 2026-12-08 22:44 构建，39 个 `ior_engine_*`）→
  `systemctl --user restart fcitx5`（`Loaded addon ior`；`asr model auto ->
  Qwen/Qwen3-ASR-1.7B (from http://node02:8000/v1/models)`）→
  `scripts/voice-doctor.sh --full`：**0 failed**（层 1–6 全过；真转写 18 字、
  `llm_real_round` 经 node04:8081、`live_final_full_audio` / `live_no_degrade`、
  `take_text_is_one_shot`、`polish_inert_llm_disabled`、`no_polish_no_llm_call`）。
  真机 GUI E2E（`docs/VOICE-E2E-V3.md`）仍待跑。

- **深度审查修正与全量真机验证（2026-12-09）**：
  - **关键实测问题修复——Qwen3-ASR 自回喂 `prompt` 导致 2×–3× 重复幻觉**：实测现网
    `node02`（vLLM 0.31 + `Qwen/Qwen3-ASR-1.7B`）长句 live 预览时，只要某个 2 s
    切片切在词中（14 s 处产出「请帮我把晚餐设。」），下一轮把自身部分转写回喂为
    `prompt` 会触发 Qwen3-ASR 回声循环（18 s 54→82 字、22 s 68→143 字、26 s 80→137 字），
    且 ≤30 s 最终轮复用该 live `transcript` 会把重复垃圾直接上屏。现 `live.rs`
    的 live 轮与最终全量轮**一律不再把会话内重叠的部分转写回喂为 `prompt`**；
    `voice.context_chars` schema 保留兼容（`0..=2000`），默认改为 `0`。
  - **5 条上一轮评审遗留项全部收口**：
    1. `max_duration_ms` 自动停录 / 录音器 EOF：worker 退出采集后立即置
       `signals.stop_recording()` 并发新事件 `VoiceEvent::Finalizing` → `poll()`
       把 `STATE_RECORDING` 迁到 `STATE_FINALIZING`、清实时答案并切「整理中…」；
       `final_answer_stream` 同时监听 `!signals.polish()`，若竞态解除润色则立即中止流并回退原文。
    2. finish / cancel / 解除润色时中断在途请求：`net::http` 新增 `post_until`（≤200 ms 轮询取消），
       `voice::asr::transcribe_with_prompt_and_cancel` 接入 live ASR 与最终 ASR；
       live 轮在 `signals.stopped()` 后直接退出、不再白发 LLM 请求或打 `voice live llm failed`
       噪声日志；live LLM 流同时监听 `!signals.polish()`，解除即停；`LiveThreads::push`
       顺手回收已退出句柄。
    3. `llm::client::complete_stream` 收到 `data: [DONE]` 后立即停止读流（不空等连接关闭或超时）。
    4. `net::http` 传输层错误前缀从 `asr ...` 统一改为 `http ...`（`http dns/connect/socket/send/recv`），
       不再在 LLM 失败日志里误报 `asr connect`。
    5. `voice_cabi_driver.py` 新增 `final_polish_streaming_preview`（`voice_cabi_stubs.py` 支持
       `chunk_delay` 分块流式 SSE），实证 `STATE_FINALIZING` 期间 `partial_text` 实时刷新；
       `llm_real_round` 额外断言不作答（不含「北京」）。
  - **C++ 薄壳交互与面板修复**（`ioraddon.cpp` / `voice_keys.cpp`）：
    - `pollVoice()` 改为先调 `ior_engine_voice_poll` 再读 `partial_text`/`transcript_text`，
      消除每个实时/流式增量晚一拍（50 ms）的渲染延迟，并在 `polled == 1` 时立刻清空缓存；
    - `updateUI()` 在 `voiceState != 0` 时始终清空 `candidateList` 与空 `auxUp`（防止拼音候选窗残留在语音面板下、或「整理中…」残留在错误行上方）；
    - `showHint()` 的 1 s 定时器到期时若处于语音态不再擦除语音 `auxUp` 提示；
    - `keyEvent()` 在语音热键提前返回前先记录 `shiftUsed_ = true`，防止含 Shift 的热键松开后误切中英；
    - `handleVoiceHotkey()` 先写 `hotkey press` 锚点再调 `pollVoice()`，保证瞬时错误日志顺序因果一致。
  - **配置默认对齐现网 node02 ASR + node04 2080 Ti Qwen3.8-27B IQ4_XS**：
    - `ior-config`：`Asr::default().timeout_ms` `5000 → 15000`；`Llm::default()` 改为
      `http://node04:8081/v1/chat/completions` / `Qwen3.8-27B` / `timeout_ms = 30000` /
      `disable_thinking = true`（实测 node04 关思考 0.36–1.11 s，开思考 5.86 s / 171 思考 token）；
      `schema/llm.rs` 允许 `asr.language = ""`（与 README「留空或 auto」一致）。
    - 诊断/测试脚本：`voice-doctor.sh` 与 `voice_cabi_media.py` 直连内网绕过环境代理；
      `voice_gui_checks_llm.py` 修 `C20`（zenity `--text` 为标签，输入框初值为 `""`）与
      `C03` 睡眠时长（`3.1 s` 避开 `3.0 s` 整数快照边界）；`voice_gui_term.py` 为私有
      terminator-rust 实例加 `TERMINATOR_PRESENT_MODE=Immediate` 避免 Vulkan Fifo 卡帧。
  - **验证（2026-12-09）**：
    - [x] `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`./scripts/check_line_limits.sh`
    - [x] `cargo test --workspace`（**525** passed / 0 failed）
    - [x] `cmake -S crates/fcitx5-addon/cpp -B build -G Ninja -DCMAKE_INSTALL_PREFIX=/usr && cmake --build build` + `sudo cmake --install build` + 重启 `fcitx5`
    - [x] `scripts/voice-doctor.sh --full`（**0 failing check(s)**）
    - [x] `voice_cabi_driver.py --wav /tmp/ior-e2e-r2`（**39 PASS / 0 failed**，关键词 6/6）+ 43 s `/tmp/ior-corpus-60s.wav`（**34 PASS / 0 failed**）
    - [x] 真机 GUI E2E（`voice_gui_driver.py --wav /tmp/ior-e2e-r2/say1.wav --with-terminator`）：**27 PASS / 0 failed**（C01–C20 + D01/D02 + T0–T2），配置已恢复。

## Related Docs

- [语音按住 = 一个 LLM 会话（2026-12-06，交互已被本批次取代）](../2026-12-06/voice-llm-session-refactor.md)
- [node04 部署](../../../docs/NODE04-DEPLOY.md)
- [语音 E2E 回归（C ABI v3）](../../../docs/VOICE-E2E-V3.md)
