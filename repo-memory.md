最后验证：2026-12-08 ·（评审修正批次 `123757b` 上线：cargo test --workspace 521 项全绿、fmt/clippy/行数门禁 OK、cmake 壳构建通过；`sudo cmake --install build` + 重启 fcitx5 后 `voice-doctor.sh --full` 0 failed——node02 真 ASR 转写 + node04 llama.cpp 真 LLM 轮 + live 全量/不退化；真机 GUI E2E 待按 docs/VOICE-E2E-V3.md 跑）

# ior 仓库记忆

## 定位 / 边界
- Rust 拼音输入法：引擎纯 Rust、fcitx5 薄 C++ 壳（README.md 首段架构图）。
- 一期：词库、整句解码、自学习、双拼、模糊音；二期 V1 远端先行（node02 Qwen3-ASR），V1.5 本地可选（SenseVoice-Small 经 shell out `sherpa-onnx-offline`，auto 本地优先/远端兜底），V1.7 语音 = LLM chat 会话（零持久化），V1.8 起热键为**点按开关**（按一次开始、再按结束上屏）且润色由 `ctrl+1` 按次武装（不按则 LLM 永不调用）。
- 非目标（当前）：进程内 onnx/GGUF 推理（本地模型一律 shell out 外部 CLI；常驻 GPU 引擎留 V2+）；搜狗 `.scel`/`.ssf` 词库分发（版权禁用，data/README.md）。

## 组件地图（crates/，9 个 workspace 成员，见 Cargo.toml）
| crate | 职责 | 关键源 |
|-------|------|--------|
| engine-core | 纯 Rust 引擎：拼音切分 / 词库 / 词级+整句 beam 解码 / 用户自学习 | src/{segmenter,decoder,beam_search,session,user_dict,punct,width}.rs |
| dict-tools | 词库工具链 CLI：TSV / rime dict.yaml ↔ `.ior` v2；build/inspect/export/merge/compile/validate/train | src/{cli,format,gram,simplify,preset}.rs |
| ior-config | 零依赖 TOML 子集解析 + schema/default/patch | src/{parser,schema,model,patch}.rs |
| fcitx5-addon | C ABI 桥 v3（staticlib+cdylib）+ C++ 薄壳接入 fcitx5；`src/voice/` 为语音会话运行时（state/worker/live/settings，点按开关） | src/ffi*.rs（5 个）、src/engine_state.rs、src/voice/{mod,worker,live,settings}.rs、cpp/{ioraddon,voice_keys}.cpp |
| voice | 语音：热键 / pw-record 采集 / WAV / 本地 SenseVoice（shell-out）/ 多引擎降级链 / 远端 OpenAI 兼容 ASR / `context::tail_chars` | src/{asr,capture,engine,sensevoice,temp_wav,hotkey,context}.rs |
| net | 零依赖网络底座：http 客户端、multipart、极简 JSON 抽取、bearer 认证（`auth::Secret` 不打印密钥；`bearer_headers_for`：api_key 优先于 api_key_env） | src/{http,json,auth}.rs |
| t2s | 繁→简汉字转换（vendored OpenCC 表，dict-tools 与 fcitx5-addon 语音路径共享） | src/lib.rs |
| llm | chat 会话/消息模型 + 纯润色 system prompt（无光标上下文）+ OpenAI 兼容 chat-completions 客户端（流式最终轮、超时/max_tokens/live 预算） | src/{message,session,prompt,request,client,client_tests}.rs |
| bench | 自研计时基准：编译/加载/查询/整句解码 | src/main.rs |

- 数据：`data/dicts/`（预编译 `core.ior`+`core.gram` 已入库直接加载；`sample-extra.tsv` 冒烟用）、`data/double-pinyin/*.tsv`、`data/opencc/`（vendored t2s，Apache-2.0）。
- 文档：`docs/NODE04-DEPLOY.md`（node04 部署 + 客户端配置）、`docs/ASR-MODEL-EVAL.md`（远端 ASR 选型：AISHELL-200 上 Qwen3-ASR-1.7B 保留为主、Fun-ASR-Nano 备选（只认 `hotwords`、Turing 需 fp32）、GLM-ASR-Nano 不推荐；基准脚本 `scripts/asr_cer_bench.py`；样本 / 结果 / 探针脚本及其语料与脚本副本备份在 node04 `/home/vllm/eval/asr-2026-12-06/`）、`docs/VOICE-E2E-V3.md`（语音 E2E 计划/清单/锚点/执行记录；`--with-terminator` 用私有 terminator-rust 实例验 XIM 链。注意：重启 fcitx5 会让已开着的 egui-winit 客户端的 XIM IC 永久失联，跑回归要先于 terminator-rust 迁移）；历史 M0/M1/M2/VOICE-VERIFY/NODE02/SENSEVOICE 验证文档已删除（相关约束沉淀在 README 与 cpp/README）。

## 架构与关键不变量（含证据）
- **FFI ABI**：`ior_engine_abi_version()` 版本门禁；共 39 个 `ior_` extern "C" 符号（ffi.rs / ffi_userdict.rs / ffi_voice.rs / ffi_voice_polish.rs / ffi_width.rs；voice 17 个），改动须 Rust 与 `cpp/ioraddon.h` + `cpp/voice_keys.cpp` 双端同步；惯例为**纯增补**（不删不改签名）。`ior_engine_select` 语义：选中 span 候选时返回**空串**且状态 Editing（组句暂存，commit 推迟到整段组合上屏）——C++ 端须守卫空串勿清 preedit。
- **依赖纪律**：除 fcitx5-addon 与 bench 外全部零第三方依赖（各 Cargo.toml `[dependencies]` 为空，已逐个核对）；fcitx5-addon 的 5 个 path 依赖为 engine-core、ior-config、llm、voice、t2s（均 path 依赖）。
- **`unsafe` 边界**：只允许在 fcitx5-addon FFI 层；engine-core / dict-tools / ior-config / voice 源码无 unsafe（grep 已核）。
- **纯函数式**：无 class / trait 对象 / 继承（README「仓库规范」）；状态经参数与返回值传递。
- **行数门禁**：`scripts/check_line_limits.sh`——迭代文件 ≤800 行、新增文件 ≤400 行；CI（.github/workflows/ci.yml）强制 fmt + clippy `-D warnings` + test + 行数。C++ 侧上限已逼近过：语音按键处理已拆到 `cpp/voice_keys.cpp`（`ioraddon.cpp` 659 行），`ffi.rs` 800 行满（新符号放 `ffi_voice_polish.rs`），新增功能优先放 Rust 侧。
- **用户词典**：`$XDG_DATA_HOME/fcitx5/ior/userdb.tsv`，append-log+快照、30 天半衰；`session::delete_flat` 删除键与 `commit_candidate` 学习键严格镜像（crates/engine-core/src/session.rs、user_dict.rs）。
- **语音 ASR 引擎链**：`[voice.asr]`（engine/fallback/command/model_dir/threads/timeout）在 addon 启动时经 `voice::engine::resolve_chain` 冻结为 `Vec<EngineConfig>`；`auto` 探测到本地模型+二进制才把 SenseVoice 放链首，否则仅 remote（现有用户零变化）。`transcribe_best` 失败逐级降级并写 journal；远端 ASR 设置在顶层 `[asr]`（7 键）；`[llm.asr]` 是废弃别名：patch 时按 schema 已知键折叠进 `[asr]`、顶层优先，且在 `llm.asr` 路径下先校验（出错只丢 `[llm]`，不碰 `[asr]`）。本地模型目录按 `$IOR_MODELS_DIR`（若设）→ `$XDG_DATA_HOME/ior/models/sensevoice-small/` → `$HOME/.local/share/...` 探测（需 `model.int8.onnx`+`tokens.txt`），下载 `scripts/download_models.sh --sensevoice`。**交互（2026-12-07 起，点按开关，C ABI v3 纯增补）**：热键（默认 `ctrl+grave`）按一次 = 开始（`voice_start`，surrounding/cursor 参数保留但忽略，prompt 无光标上下文），再按一次 = 结束（`voice_finish` → `STATE_FINALIZING=2`：全量音频最终 ASR → 已武装则**一次**润色 → `poll()` 返回 1 一次、`take_text` 上屏；最终 LLM 失败则上屏原文）；finalizing 期间再按 / Esc / 失焦 / reset = 取消。**release 永不结束录音**。录音中 `ctrl+1`（`voice.polish_hotkey`，`"none"` 关闭；`llm.enabled=false` 时键位 (0,0)/名字空）= `voice_polish` 开关本轮润色：武装后每个 live 轮和最终轮各发一次**无状态**润色请求（system prompt + 当前转写，无历史），解除即清掉已显示的回答；不按则 LLM 永不调用；每次录音从解除开始。live 轮（trailing 30s 远端重转写 → 累计转写，busy 门最多 1 个在途）刷新面板：preedit=回答（武装且有回答）否则转写，aux=「再按 ctrl+` 上屏 · ctrl+1 润色/取消润色 · Esc 取消」；2 态显示「整理中…」。journal 锚点（C++ 壳打印）：`hotkey press (state 0 -> 1)` / `(1 -> 2)` / `(2 -> 0)`，Rust 打印 `polish (state 1 -> armed=1|0)`；不再有 `hotkey release` 锚点。C++ 按键不变量（`cpp/voice_keys.cpp`，E2E 实测）：热键键物理按下期间的所有 press 在修饰位匹配之前吞掉（X11 自动重复只送 press，Ctrl 先松开后重复变成裸 "`"）；release 只记 50ms 同键自动重复窗口（时间戳，无定时器），窗口内 press 不触发状态迁移；`reset()` 取消会话但保留「热键仍按着」标志（否则新焦点窗口里的自动重复会开新会话误上屏），清润色键标志与窗口。`[llm] disable_thinking`（默认 false）给思考模型（node02 Ollama Qwen3-8B）加 `chat_template_kwargs.enable_thinking=false`，解析只取 `message.content`。零持久化：无历史、不学习、不写文件。旧的 toggle/stop/hotkey_mode/release_action 语义已删除（配置里残留只告警）。取消在采集后、每个引擎前后与最终 LLM 前检查：已开始的子进程/HTTP 请求仍会跑完。零字节录音器（音频服务卡死/设备被占）由 `capture::start_guarded` 的 kill 看门狗兜底：到 `max_duration_ms`+5s 或收到 stop/cancel 即杀子进程以 EOF 解除阻塞的 `read`；C++ `pollVoice` 在折回 idle 或空转写时必须重绘面板，否则 `[voice] ...` 状态行滞留。失败可见——worker 错误进 `STATE_ERROR=3`（`voice_state()` 查相位，`poll()` 仍只返回 has_text 事件标志，勿混用），`ior_engine_voice_last_error` 供 C++ 渲染 `[voice] <error>`（8s 自消，再按热键解除并重录）；`[asr] model = "auto"` 启动探测 `/v1/models` 按 whisper/asr/sensevoice/paraformer 关键词选音频模型，失败回退 Qwen3-ASR-1.7B 并 journal；`voice.context_chars`（默认 200）把**会话内**累计转写尾部作为 live/最终 ASR 的 `prompt`（跨会话历史已删除；**已修（2026-12-07）**：Qwen3-ASR 把 `prompt` 当「已解码文本」——录音 >30 s 时最终 prompt 只是尾部 30 s 假设，最终转写会丢句/重复/复制 live 错字，prompt 里多出的文本会被原样输出；`live.rs` 的 `final_prompt` 现在在录音超过 live 窗口（`MAX_PARTIAL_MS`）时最终请求不带 prompt（≤30 s 不变），回归见 `live_tests.rs`；证据见 docs/ASR-MODEL-EVAL.md）；live LLM 超时 = `min(timeout_ms, max(live_interval_ms*3, 2000))`，失败只记 journal 保留上一条回答；live ASR 连续失败 2 次降级纯录音、仅提示一次。每个 HTTP 请求有整体 deadline（连接+头+体一起计 `timeout_ms`，读等待 ≤200 ms 以便取消）；响应体截断（chunked / Content-Length 不完整）或 LLM 流缺 `[DONE]` 一律报错回落，绝不上屏半截；live 轮 ASR 失败不触发润色；`[asr] language` 留空或 `auto` = 请求不带该字段（vLLM 对 `auto` 回 400）。用户配置解析由 `src/startup.rs` 承接，损坏只丢弃具名顶层节（语法错误才整文件回退）。体检：`scripts/voice-doctor.sh [--full]`（6 层只读诊断 + ctypes 直驱 `voice_cabi_driver.py`，校验 ABI v3 符号）。回归：`voice_cabi_driver.py --wav <dir>`（语料 + `.keywords` 命中率，桩在 `voice_cabi_stubs.py`，夹具/重采样/直连 ASR 在 `voice_cabi_media.py`）；真机按键 `voice_gui_driver.py`（xdotool + zenity + journal 锚点，C01–C18 + D01/D02，改 live 配置并重启 fcitx5、结束恢复；须用 `systemd-run --user` 跑在 agent 进程树之外，否则被清理且不恢复配置）。
- **数据版权**：CC-CEDICT 需 CC-BY-SA 4.0 署名；`*.onnx`/`*.gguf` 不入库（.gitignore、data/README.md）。

## 构建与测试
- `cargo build --workspace` / `cargo test --workspace`（与 CI 同款；提交前另跑 fmt/clippy/行数脚本）。
- 基准：`cargo run -p ior-bench --release`（参考性不阻断；P0 基线：10 万词编译 <1s、查询 <10µs）。
- 词库：`cargo run -p dict-tools -- <cmd>`；退出码 0 成功/1 用法/2 IO/3 格式；全量安装 `scripts/install-core-dict.sh`（纯安装入库的预编译 core.ior/core.gram，不再现场编译）。
- addon 真机：`crates/fcitx5-addon/cpp` 下 `cmake -S . -B build -G Ninja && cmake --build build`（CMake 自动驱动 `cargo build -p fcitx5-ior`）；切换需 profile 组内含 ior（README「fcitx5 addon 构建说明」）。
- 语音部署（2026-12-08 现网对调；旧布局「ASR node04:18000 / LLM node02 Ollama:8081」已退役、两端口均已不可达）：ASR = node02 `http://node02:8000/v1/audio/transcriptions`（`scripts/deploy-asr-node02.sh` → 系统 `ior-asr.service`，vLLM + Qwen3-ASR-1.7B，`model = "auto"`、`language = "zh"`、`timeout_ms = 15000`）；LLM = node04 llama.cpp `http://node04:8081/v1/chat/completions`（`llama-server.service`，Qwen3.8-27B IQ4_XS，模型 id 仅作标识）。`scripts/deploy-asr-node04.sh`（node04 无 systemd：venv + start-stop-daemon，vLLM 0.24，ASR 18000，`ior-asr-ctl start|stop|restart|status|logs|ensure` + cron 看门狗 `/etc/cron.d/ior-asr-watchdog`（stop 置维护标记、300 s 退避、`MIN_FREE_MIB` 显存门；`--ctl-only` 只更新不重启；桩测试 `scripts/tests/deploy_asr_node04_test.sh`；2026-12-08 看门狗已就绪但 node04 未部署——现网 node04 跑 llama-server 占卡），docs/NODE04-DEPLOY.md；`GPU_UTIL=0.5` + `ASR_ARGS='--max-model-len 8192'`）仍在仓库，是备选部署；原 NODE02-DEPLOY 文档已删，配置直接看 README `[asr]`。本地模型 `scripts/download_models.sh --sensevoice`（sherpa-onnx-offline 需另装；配置键见 README `[voice.asr]`，原 SENSEVOICE-LOCAL 文档已删）。

## 记忆索引
- `features/`：暂无按特性拆分的常驻记忆（变更记录在 features/changelog/ 足够）。
- `features/changelog/YYYY-MM-DD/<topic>.md`：提交批次记录（删词+预编译词库、组句暂存、语音 t2s、本地 SenseVoice 多引擎等）。
- `agents/`：未创建（暂无按域拆分需求）。
- 历史事实首要来源是项目自身 `CHANGELOG.md`（Keep a Changelog，条目极详尽；已发布版本归档在 `docs/changelog/<version>.md`，根文件顶部有指针）——查历史先读它，再决定是否值得落记忆。
