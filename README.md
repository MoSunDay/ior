<img src="assets/ior.svg" width="72" align="right" alt="ior logo">

# ior

对标搜狗输入法本地能力的跨平台 Rust 输入法：**共享纯 Rust 核心 + Linux 独立纯 Rust 守护进程 (`ior-daemon`) / macOS InputMethodKit 双原生对称宿主**（彻底脱离 `fcitx5` / `ibus-daemon` 运行时依赖，同时保留 `fcitx5-addon` 作为历史回退）。
目标是 Linux 与 macOS 双端能力完全对齐：开箱即用的拼音输入（词库、整句、自学习、双拼/模糊音），
叠加本地/远端语音输入与可配 LLM 润色。

## 架构

```
Linux:  应用 (Wayland IM v1/v2 · Fcitx/IBus D-Bus Portal · XIM)
            ──► ior-daemon (crates/ior-linux-daemon，纯 Rust 零外部 crate，内置 Wayland/X11 CUI + SNI 托盘)
                                                     │  直接嵌入 Rust 模块（零 FFI 边界）
                                                     ▼
                                            ior-ffi / ior_engine (Rust lib + staticlib + cdylib)
                                            ├─ 共享宿主控制器 (Shift/语音热键/删词/面板/配置热重载/30天衰减)
                                            ├─ ior-cui      零依赖纯 Rust 液态玻璃与类 Siri 光球自绘引擎
                                            ├─ engine-core  纯函数引擎：切分 / 词库 / 解码 / 自学习
                                            ├─ voice        双模采集 (子进程 / 宿主原生 PCM) + 本地/远端 ASR
                                            ├─ llm          润色 (录音中 ctrl+1 开关，未开启不调用)
                                            └─ net          零依赖 http/https(curl)/multipart/json + bearer 认证
                                                     ▲  统一 C ABI v3 (crates/ior-ffi/include/ior_engine.h)
macOS:  应用 (Cocoa / 终端 / Electron) ──► IMK ──► Swift 薄壳 (crates/macos-imk: NSPanel + AVAudioEngine + 设置窗)
```

## crates 一览

| crate / 目录 | 职责 |
|--------------|------|
| `engine-core` | 纯 Rust 引擎：拼音切分、多层 `.ior` 词库、统一个人词库（`lexicon` / 自动注音 / 语义合并 / 语音确定性纠偏 `voice_correct` / `lexicon_rag`）、整句 beam 解码与自动造词 |
| `dict-tools` | 独立词库工具链：TSV / rime `dict.yaml` ↔ `.ior` v2；`build/inspect/export/merge/compile/validate/train/bundle/import` 及个人词库 CLI `lex`（含 `alias`/`recommend`/`merge`/`backup`/`restore`） |
| `ior-config` | 零依赖极简 TOML 子集 + 配置 schema/default/patch/校验（含 `[ui]`、`[tts]`、`[opencoder]`） |
| `ior-cui` | **零外部依赖纯 Rust CUI 自绘引擎**：SDF 抗锯齿液态玻璃卡片/双层阴影、类 Siri 多色流体光球与三层丝带声波、静态底图缓存、纯 Rust 命中测试及双端薄字体光栅化（Linux `dlopen` PangoCairo / macOS CoreText / 兜底字体） |
| `ior-ffi` (`ior_engine`) | **跨平台共享运行时 + 统一宿主控制器 + CUI 渲染桥接 + C ABI v3**（staticlib/cdylib + `include/ior_engine.h`），被 Linux 与 macOS 双端共同链接 |
| `ior-linux-daemon` (`ior-daemon`) | **Linux 独立纯 Rust 输入法守护进程**（推荐，零第三方 crate、零 `fcitx5`/`ibus-daemon` 依赖，与 `macos-imk` 架构对称）：直连 Wayland IM v1/v2、D-Bus Fcitx/IBus Portal、XIM、原生 Wayland SHM / X11 ARGB32 CUI、SNI 托盘与 `$XDG_RUNTIME_DIR/ior-daemon.sock` 控制 IPC |
| `fcitx5-ior` (`fcitx5-addon`) | 历史兼容 Linux fcitx5 薄 C++ 壳（`ioraddon.cpp` + 原生 Wayland/X11 自绘透明浮窗 `cui_*.cpp`，保留用于回退） |
| `crates/macos-imk` | macOS 原生 InputMethodKit Swift 薄壳（`ior.app`：`IMKInputController` + 裸透明 `NSPanel`/`CALayer` CUI 呈现 + `AVAudioEngine` + 原生设置窗） |
| `voice` | 语音输入：热键解析、双模采集（Linux `pw-record/parec/arecord`、macOS 原生 `pcm_stream` / `rec/ffmpeg`）、WAV 封装、本地 SenseVoice、远端 OpenAI 兼容 ASR、多引擎降级链 |
| `llm` | 润色：chat 消息模型（一条 system prompt + 当前转写，无历史、无光标上下文）、内置润色提示词、OpenAI 兼容 chat-completions 客户端（超时/max_tokens、api_key 鉴权）；失败降级为原文转写 |
| `net` | 零依赖网络底座：http 客户端（`https://` 经系统 `curl` 支持，密钥仅走 stdin 管道不进命令行）、multipart、极简 JSON 抽取、bearer 认证（`api_key` 优先于 `api_key_env`） |
| `bench` | 自研计时的性能与端到端互锁基准（编译/加载/查询/整句解码） |

## 快速开始

需要 Rust stable（无任何第三方依赖，零外部 crate）。

```sh
# 构建 / 测试整个工作区
cargo build --workspace
cargo test  --workspace

# 词库工具（示例）
cargo run -p dict-tools -- build  data/dicts/sample-extra.tsv /tmp/extra.ior
cargo run -p dict-tools -- inspect /tmp/extra.ior
cargo run -p dict-tools -- export /tmp/extra.ior /tmp/extra-back.tsv
cargo run -p dict-tools -- merge  /tmp/extra.ior /tmp/extra.ior -o /tmp/merged.ior
cargo run -p dict-tools -- --help

# 全量词库：安装入库的预编译 core.ior / core.gram 与领域词包（--user 装到用户目录）
scripts/install-core-dict.sh --with-domains --user

# 个人词库 CLI（可查看、可原地修改/改名、0600 原子落盘并实时热生效，拼音 + 语音共享）
scripts/ior-lex add 仙盟问道 --alias 先蒙问道 --desc "全 Rust 仙侠回合制 MMO" --pin
scripts/ior-lex alias Opencoder 欧鹏扣德 --desc "多节点 AI Agent 编排控制台"
scripts/ior-lex list
scripts/ior-lex edit Opencoder --desc "多节点编排控制台"
scripts/ior-lex recommend --promote       # 高频自学习词转正至拼音+语音个人词库
scripts/ior-lex merge remote.tsv --base base.tsv  # 跨设备三向安全合并
scripts/ior-lex backup ~/ior-backup.bundle --include-config  # 无凭证备份（自动剥离 API Key）

# 图形化管理页 / 快捷录词弹窗 / 语音误听快修 / 本地语料掘词
scripts/ior-settings --page lexicon
scripts/ior-settings --quick-add
scripts/ior-settings --fix-voice
scripts/ior-mine ~/notes --apply --interactive

# 本地 SenseVoice 模型（可选，V1.5；未装时 auto 仍走 node02 远端）
scripts/download_models.sh --sensevoice
# 查看其余 V2+ 模型清单（VAD/流式/批处理）
scripts/download_models.sh --list

# node02 语音服务一键部署（vLLM + Qwen3-ASR-1.7B，ASR 8000；现网 ASR 走这里）
scripts/deploy-asr-node02.sh m@node02
# node04（无 systemd、8000 被 docker 占用 → ASR 18000，见 docs/NODE04-DEPLOY.md）
scripts/deploy-asr-node04.sh root@node04
```

`dict-tools` 退出码：`0` 成功，`1` 用法错误，`2` IO 错误，`3` 格式错误。
词库与二进制格式说明见 `data/README.md`。

## Linux 独立守护进程（`ior-daemon`，推荐，零 fcitx5 / ibus 依赖）

- 仅需 Rust stable 与标准桌面运行时库（`libwayland-client`，其余 `libxkbcommon`/`libxcb`/`libdbus-1`/`libxcb-imdkit` 按需 `dlopen` 优雅降级），**零 `fcitx5` / `ibus-daemon` 依赖**，单文件 Release 产物约 3.8 MB。
- 一键构建、安装并从 `fcitx5.service` 平滑切换至 `systemd --user ior-daemon.service`（免 `sudo`，支持 `--xim-name=fcitx` 无需重登，随时支持 1 条命令无损回滚）：

  ```sh
  # 构建、安装并切换至独立 ior-daemon.service（同时自动运行 --doctor / --status 验活）
  scripts/switch-to-ior-daemon.sh

  # 日常诊断与热控（$XDG_RUNTIME_DIR/ior-daemon.sock，权限 0600）
  ~/.local/bin/ior-daemon --doctor   # 非侵入式全栈探测（Wayland/X11/D-Bus/XIM/冲突进程）
  ~/.local/bin/ior-daemon --status   # 运行时 JSON 状态
  ~/.local/bin/ior-daemon --reload   # 热重载 config.toml 与个人词库
  ~/.local/bin/ior-daemon --toggle   # 中/英输入状态切换

  # 一键无损回滚至旧 fcitx5.service
  scripts/switch-to-ior-daemon.sh --rollback
  ```

## fcitx5 addon 构建说明（历史兼容回退）

- 系统依赖（Ubuntu noble 实测）：`libfcitx5core-dev libfcitx5utils-dev
  libfcitx5config-dev cmake ninja-build pkg-config`。
- Rust 侧由 CMake 自动驱动（`cargo build --release -p ior-ffi`），产出
  `target/release/libior_engine.a`（staticlib，链入薄壳）与
  `libior_engine.so`（cdylib，供独立宿主复用）。
- 构建 + 系统安装（fcitx5 5.1.7 实测通过，详见
  `crates/fcitx5-addon/cpp/README.md`）：

  ```sh
  cd crates/fcitx5-addon/cpp
  cmake -S . -B build -G Ninja -DCMAKE_INSTALL_PREFIX=/usr
  cmake --build build
  sudo cmake --install build        # libior.so → /usr/lib/…/fcitx5, ior.conf → /usr/share/fcitx5/addon
  fcitx5 --replace &                # 或注销重登；然后 fcitx5-remote -s ior 切换
  ```

  注意：`fcitx5-remote -s ior` 只能切到**当前 profile 组内**的输入法——组内
  没有 ior 时该命令静默不生效。需在 `~/.config/fcitx5/profile` 的
  `[Groups/0/Items/*]` 段补一条 `Name=ior` 并重启 fcitx5（`fcitx5-remote -r`
  不重载 profile）；`fcitx5-remote -n` 报 `ior` 即切换成功。

## macOS InputMethodKit 构建说明

- 依赖：Xcode Command Line Tools（`xcode-select --install`）与 Rust stable（零第三方包）。
- 一键编译 `ior-ffi` + Swift 壳并安装到 `~/Library/Input Methods/ior.app`（自动内置 `core.ior` / `core.gram`，免 `sudo`，详见 `crates/macos-imk/README.md`）：

  ```sh
  crates/macos-imk/scripts/build-macos.sh --install
  # 或构建 Apple Silicon + Intel 通用二进制：
  crates/macos-imk/scripts/build-macos.sh --universal --install
  ```

## 配置

用户配置：Linux 默认 `${XDG_CONFIG_HOME:-~/.config}/fcitx5/ior/config.toml`
（若仅存在 `~/.config/ior/config.toml` 也会读写该文件），macOS 默认
`~/Library/Application Support/ior/config.toml`（并兼容 `~/.config/ior/config.toml`
与 `IOR_CONFIG_DIR` 覆盖）。文件缺失或非法时回退默认值（warning 输出到 stderr）。
语音识别与润色的模型配置（URL、模型名称、验证密钥，以及预填内置内容、可自由编辑
的润色提示词）也可直接在 **fcitx5 配置界面（`fcitx5-configtool` → 输入法 / 附加
组件 → ior → 配置）** 中修改，保存后同步持久化写入用户家目录下的 `config.toml`
（保留其余配置与注释，权限 `0600`）并**立即热生效**，无需重启 fcitx5；清空提示词
或重置可恢复内置提示词；手动编辑 `config.toml` 后也可用 `fcitx5-remote -r`（或
托盘「重新加载配置」）热重载。

```toml
[engine]
double_pinyin = "natural"  # off | natural | xiaohe | mspy | custom
page_size = 5
prev_page_keys = ["Page_Up", "minus"]    # 翻页键可配（rime 风格，仅候选窗激活时生效）
next_page_keys = ["Page_Down", "equal"]
max_candidates = 50
chinese_punct = false       # 中文标点映射（，。）；默认 false = 半角符号
full_width = false          # 全角（１２３ / ａｂｃ / 全角空格）；默认半角，托盘图标与候选窗右侧可即时切换
user_learning = true
enter_action = "raw"       # raw（回车上屏拼音原码）| candidate（同空格上屏首选）；Shift 中英切换走同一逻辑

# 只写想改的项，其余取默认（模糊音默认全关）
#
# Shift 中英切换前置要求：fcitx5 全局默认 [Hotkey/AltTriggerKeys] 0=Shift_L
# 会在引擎之前把 Shift 消费掉切走整个输入法（journal 实证引擎收不到
# Shift）。需在 ~/.config/fcitx5/config 中清空该段（删除 0=Shift_L 行），
# Shift 才归 ior 做中英切换；输入法间切换改用 Ctrl+Space 或托盘。
[engine.fuzzy]
z_zh = true
an_ang = true

# 语音输入（开关式）：第一次按 ctrl+` 开始录音，再按一次结束并上屏；录音中
# ctrl+1 开关 LLM 润色（未开启则全程不调用 LLM）；Esc / 失焦取消，不上屏、
# 不落盘。示例走现网 node02:vLLM Qwen3-ASR-1.7B + node04 llama.cpp 润色；装好本地 SenseVoice 后可用
# engine="auto" 本地优先
[dict]                    # 多层 .ior 词包叠加与个人词库开关
layers = ["core.ior", "domain-it-ai.ior", "domain-office.ior"]
extra_dirs = []
personal_lexicon = true   # 个人词库 lexicon.tsv（免衰减、可查看/修改、250ms 自动同步 + D-Bus 实时生效）
auto_learn_sentence = true
quick_add_hotkey = "ctrl+alt+w"   # 快捷录词热键（"none" 关闭）

[voice]
enabled = true            # false 时热键完全透传
hotkey = "ctrl+grave"     # 第一次按开始，第二次按结束并上屏；"none" 关闭热键
polish_hotkey = "ctrl+1"  # 录音中切换润色开关；"none" 关闭；与 hotkey 同键视为 "none"（非录音态原样透传给应用）
context_chars = 0         # 预留字段（默认 0；live/最终轮不回喂自身部分转写，避免 Qwen3-ASR 回声重复）
capture_command = "auto"  # auto 探测 pw-record → parec → arecord
sample_rate = 16000
max_duration_ms = 60000   # 单次上限，到点自动结束并进入最终轮
live = true               # 实时预览转写（润色开启时含润色结果），默认开
live_interval_ms = 2000   # live 预览节奏，500..=10000 ms
lexicon_correction = true # 开箱启用纯 Rust 拼音/模糊音/别名确定性纠偏（无 LLM 亦生效）

[voice.asr]               # 本地引擎链：auto = 本地 SenseVoice → 远端兜底
engine = "remote"         # auto | sensevoice | remote（remote 固定走远端，不试本地）
fallback = true           # 首选引擎失败后尝试下一个
sensevoice_command = "auto"        # auto 探测 sherpa-onnx-offline；也可写显式 argv
sensevoice_model_dir = "auto"      # auto 探测 $XDG_DATA_HOME/ior/models/sensevoice-small
sensevoice_threads = 2
timeout_ms = 20000

[asr]                     # 远端转写（OpenAI 兼容 /v1/audio/transcriptions；原 [llm.asr] 已弃用）
protocol = "openai"       # 目前仅支持 openai
endpoint = "http://node02:8000/v1/audio/transcriptions"  # 完整 URL，支持 http:// 和 https://；node04 部署则为 http://node04:18000/...
model = "auto"            # "auto" 启动时探测 /v1/models（现网 → Qwen/Qwen3-ASR-1.7B）；也可写具体 id（0.6B/1.7B，无 4B）
language = "zh"           # ISO 639-1 语言提示；留空或 "auto" = 请求不带 language 字段（vLLM 对 "auto" 返回 400）
timeout_ms = 15000        # 单次转写的整体预算（连接 + 响应体一起计），默认 15000；live 预览轮压到 ≤ max(3×live_interval_ms, 2000)
api_key = ""              # 可直接写密钥（空 = 不用）；非空时优先于 api_key_env，只放本地文件
api_key_env = "IOR_ASR_API_KEY"  # 密钥环境变量名；无鉴权内网则不设该变量
hotwords_mode = "auto"    # auto（Fun-ASR 发 hotwords，严禁向 Qwen3-ASR prompt 盲塞防回显）| hotwords | prompt | off
hotwords_max_count = 50   # 最多发送热词条数（0..=500）

[llm]                     # 润色（OpenAI 兼容 chat/completions），默认开；失败降级为原文转写
enabled = true            # false 时 ctrl+1 无效、面板无润色提示
protocol = "openai"       # 目前仅支持 openai
endpoint = "http://node04:8081/v1/chat/completions"   # node04 llama.cpp llama-server（OpenAI 兼容）
model = "Qwen3.8-27B"     # Ollama 须填 gguf 全路径 id
api_key = ""              # 可直接写密钥（空 = 不用）；非空时优先于 api_key_env，只放本地文件
api_key_env = "IOR_LLM_API_KEY"  # 无鉴权内网则不设该环境变量
timeout_ms = 30000        # 润色超时，100..=600000
max_tokens = 512          # 润色上限，16..=8192
disable_thinking = true   # 思考模型：加 chat_template_kwargs.enable_thinking=false
system_prompt = ""        # 留空用内置润色提示词（支持 {{LEXICON}} 占位符动态注入个人词库语境）
lexicon_max_entries = 24  # Lexicon-RAG 单次最多注入条数（0..=100）
lexicon_max_chars = 1200  # Lexicon-RAG 单次最多注入字符数（0..=8000）
```

本地模型是可选的：未安装时 `engine = "auto"` 仍只走远端，现有用户行为
不变。安装 `sherpa-onnx-offline`（版本钉死）与模型用
`scripts/download_models.sh --sensevoice`，配置键见上方 `[voice.asr]`。远端
部署与安全模型见 `docs/NODE04-DEPLOY.md`；鉴权见下文「鉴权与安全」；配置在
引擎创建时冻结，改动需重启 fcitx5。回归入口：
`scripts/voice-doctor.sh --full`（六层体检 + 宿主直驱 C ABI）与
`scripts/voice_gui_driver.py`（真机按键 E2E；`--with-terminator` 另起私有
terminator-rust 实例验 XIM 链），清单见 `docs/VOICE-E2E-V3.md`。远端 ASR 选型
评估（Qwen3-ASR-1.7B 对比 Fun-ASR-Nano / GLM-ASR-Nano：CER、延迟、显存、
`prompt` / `hotwords` 行为）见 `docs/ASR-MODEL-EVAL.md`，基准脚本
`scripts/asr_cer_bench.py`。

语音热键是开关式（toggle）：第一次按 `` ctrl+` `` 开始录音（错误态下同一键清错
并重新开始），录音期间 ior 每 `live_interval_ms` 用链上第一个远端引擎重转写
最近 30 s 音频做实时预览（客户端合成预览，非原生流式 ASR；同一时刻最多一个
live 请求）；若已用 `ctrl+1` 开启润色，每个 live 轮额外发**一次**
chat-completions（一条 system prompt + 当前转写，无历史、无光标上下文，失败只
记 journal、保留上一条润色），面板顶部行显示状态与热键提示（如「录音中 · 再按
`` ctrl+` `` 上屏 · ctrl+1 润色 · Esc 取消」），下方独立纵向区域按列宽折行实时
展示转写（润色开启后分块展示「润色：…」与「原文：…」）。再按一次
`` ctrl+` `` 结束录音：对**完整**录音重新转写（live 只看尾部 30 s，长录音不丢
开头）→（已开启润色则）一轮润色 → 上屏；润色失败则清空预览、上屏原文转写。
松开热键不再结束录音（50 ms 宽限只用来吞 X11 自动重复的 release+press 对）。
不按 `ctrl+1` 就全程不调用 LLM，原文直接上屏；润色是持续模式，开启后直到
再按一次或会话结束。Esc、失焦取消整个会话，不上屏；`max_duration_ms` 到点自动
结束并上屏（安全阀）。本地 SenseVoice 每次调用都要重载模型，不参与 live 轮；
`voice.live = false` 时无预览，`ctrl+1` 只为最终轮预置润色。任何路径都不落盘。

**鉴权与安全**：`[asr]` / `[llm]` 的鉴权优先级为 `api_key`（去空白后非空）
优先于 `api_key_env` 指向的环境变量，两者都没有则不带 `Authorization` 头。
`api_key` 只应写在用户本地的 `$XDG_CONFIG_HOME/fcitx5/ior/config.toml`
（建议 `chmod 600`，通过配置界面保存时自动设为 `0600`），绝不提交入库；运行时
Debug 输出与 `voice-doctor.sh` 只报已设/未设、从不回显。能用环境变量就优先用环境
变量。端点同时支持 `http://`（内网零依赖直连）与 `https://`（经系统 `curl` 走
系统 CA 校验，密钥仅通过 stdin `-K -` 传入、不出现在进程命令行参数中）。

`[switches]` / `[punct]` 已被解析保留，但尚未驱动会话（P4 收尾项）。

## 里程碑

| 阶段 | 内容 |
|------|------|
| **M0 ✅ 完成** | 骨架 + 薄壳 + 词级转换打通，GTK/Qt/XIM 三前端实测通过（2026-10-31） |
| **M1 ✅ 完成** | `.ior` v2 + engine-core 加载/多词典叠加；luna + essay preset 经 OpenCC t2s 后 427,661 简体词条 / 9.4 MB，真机验证通过 |
| **M2a ✅ 完成** | 查询侧模糊音/简拼 + 自然碼/小鶴/微軟三套内置双拼，`config.toml` 可选 |
| **M2b ✅ 完成** | `.gram` trigram + beam + 现代词库扩容（`core.ior` 608,480 keys / 689,480 词条 + `domain-it-ai.ior` / `domain-office.ior` + 重训 `core.gram` 6.43 MiB）；现代整句字准确率 98.0% |
| **M3 ✅ 完成** | 用户词典持久化（append-log+snapshot、30 天衰减）、候选窗 🗑 删词 + 📌 固定转正、整句自动造词过滤与高频未登录词推荐（`recommend_promotions`） |
| **M3.5 ✅ 完成** | `ior-config` 全节配置 + 多层 `[dict]` 热重载 + Linux GTK3 / macOS IMK 双端设置窗（模型配置 + 个人词库与词包，0600 原子保存即时热生效） |
| **个人词库与语音语义理解 ✅ 完成** | 统一个人词库 `lexicon.tsv`（可查看/原地修改含改名/双通道实时热生效）+ 离线自动注音 + `ior-lex` / 快捷键快录 / 离线语料掘词 `ior-mine` + 引擎感知 ASR 热词 + 纯 Rust 确定性同音/模糊音/别名纠偏（<1ms）+ LLM 润色 Lexicon-RAG（`node04` 实测专词召回 38/38 = 100%、负样本 0 幻觉、Δp95 +115.6 ms，见 `docs/LEXICON-RAG-EVAL.md`）+ 隐私优先纠错反哺 + 三向合并与无凭证备份恢复 |
| M4 🟡 部分 | 分页/标点/Shift 中英/FFI v2 ✅ 真机实测；以词定字/符号面板/per-IC/状态区/联想待做 |
| M4+/M5 | 编译期简体（OpenCC t2s）✅、评测体系（CI 门禁）✅；运行时简繁切换、反查与码表方案为 backlog |
| 二期 V1 ✅ 远端先行 | 按键说话→采集→远端 Qwen3-ASR 转写：voice crate、FFI 语音符号、C++ 热键/轮询/上屏；现网部署见 `docs/NODE04-DEPLOY.md` |
| 二期 V1.5 ✅ 本地可选 | SenseVoice-Small 经 shell out `sherpa-onnx-offline` 接入；`auto` 本地优先、远端兜底，模型可选用 `scripts/download_models.sh --sensevoice` 下载 |
| 二期 V1.6 ✅ 实时预览（默认开） | 录音期间用远端 trailing-window 重转写合成实时字幕（本地引擎不参与 partials，`voice.live = false` 关闭）；结束录音仍走全量引擎链并一次性上屏 |
| 二期 V1.7 ✅ 按住=LLM 会话（交互已被 V1.8 取代） | C ABI v2→v3：一次按住 = 一个 chat 会话（`voice_start`/`voice_finish`/`voice_transcript_text` 替换 toggle/stop/hotkey_mode）；live 转写+回答预览、松开最终 ASR+LLM 上屏、Esc/失焦取消、零持久化；新增 `net` crate，`llm` 重写为 chat 客户端；真机 E2E 20 项 + 宿主直驱 30 项通过（`docs/VOICE-E2E-V3.md`） |
| 二期 V1.8 ✅ toggle + ctrl+1 润色开关 + 顶层 `[asr]` | `` ctrl+` `` 第一次按开始、再按结束并上屏（松开不再结束录音，50 ms 宽限只吞自动重复）；录音中 `ctrl+1` 开关润色（`voice.polish_hotkey`，`none` 关闭；未开启不调用 LLM，光标上下文不再进 prompt）；最终轮全量重转写（不自回喂 live `prompt`，避开 Qwen3-ASR 重复环）；`[llm.asr]` → 顶层 `[asr]`（旧键弃用告警、顶层优先），`llm.live` / `llm.surrounding_chars` 移除；`[asr]` / `[llm]` 新增 `protocol` / `api_key`（优先于 `api_key_env`），默认端点对齐现网 node02 ASR + node04 Qwen3.8-27B；C ABI 仍 v3 纯追加 5 个润色符号（34 → 39）；单测 525 项、`voice-doctor.sh --full`、宿主直驱（39+34 项）与真机 GUI E2E（C01–C20 + D01/D02 + T0–T2 共 27 项）2026-12-09 全部通过（见 `docs/VOICE-E2E-V3.md` 与 `features/changelog/2026-12-07/voice-toggle-polish-openai-config.md`） |
| 二期 V1.9 ✅ `Ctrl+K` 语音全双工对话 | 持续 OpenCoder 语音控制升级为真全双工：流式 Markdown 清洗与增量分句 TTS 播报（首句边生成边朗读，支持远端 OpenAI `/v1/audio/speech` + 本地 `sherpa-onnx`/`piper`/`espeak-ng`/macOS `say`/自定义命令多引擎自动降级链）；Linux PipeWire WebRTC `module-echo-cancel` 托管会话 + 纯 Rust 零依赖自适应 NLMS 回声消除/双讲检测（DTD）+ 文本层自回声守卫三层防自触发；20 ms 分帧播放支持人声 40 ms 软降音（Ducking）与 `barge_in_ms` 毫秒级硬打断（零丢开句 pre-roll，无缝衔接新轮或 `steer` 强制转向）；新增顶层 `[tts]` 与 `[opencoder]` 全双工配置、C ABI v3 纯增补 5 符号与 `STATE_SPEAKING = 5`，Linux fcitx5 / macOS IMK 双端面板 100% 对齐 |
| 二期 V2~V4 | 语音：V2 本地 VAD+流式 ASR → V3 批量精解码 → V4 常驻 GPU 引擎槽位与模型管理 |

### 全双工语音配置（`[tts]` 与 `[opencoder]`）

```toml
[tts]
enabled = true
engine = "auto"               # auto | remote | sherpa | piper | espeak | say | custom
fallback = true               # 远端不可达/失败时自动降级本地可用引擎
endpoint = ""                 # 可选 OpenAI 兼容 /v1/audio/speech（如 http://node02:8880/v1/audio/speech）
model = "tts-1"
voice = "zh"
api_key_env = "IOR_TTS_API_KEY"
response_format = "wav"       # wav | pcm
speed_percent = 100           # 50..=200
playback_command = "auto"     # auto -> pw-play / paplay / aplay

[opencoder]
env = "ior-desktop-ui"                       # 场景专属 OpenCoder Env（隔离 config/CLI/skills，不影响全局与其他仓库）
env_provider = "node03-qwen4"                # Env 内注册的 provider 键名
env_base_url = "http://node03:9001/v1"       # Node03 ORLM Qwen4 OpenAI 兼容端点（留空则保留手工编辑的 Env config.json）
env_model = "Qwen4-35B-A3B-FP8"              # Node03 千问4 模型 ID（同时绑定 model / modes.act / modes.plan）
env_context_limit = 312000                   # 匹配 Node03 Qwen4 max_model_len（0 表示省略）
notify = false                # 默认不弹桌面系统通知，仅用输入法浮窗显示（true 开启 notify-send）
duplex = true                 # 开启 Ctrl+K 语音全双工（false 退回静默半双工）
aec_mode = "auto"             # auto | pipewire | software | off
barge_in = true               # 播报期间开口自动降音并打断
barge_in_ms = 160             # 确认真打断的持续非回声人声时长 (60..=1000 ms)
barge_in_threshold_boost = 180 # 软件 AEC 播报期阈值倍率百分比 (100..=400)
echo_tail_ms = 250            # 播报结束后的声学混响尾窗 (0..=1500 ms)
speak_progress = false        # 是否简短朗读工具进度行

[ui]
renderer = "cui"              # cui（默认，脱离 classicui/AppKit 自绘）| native（兼容回退）
theme = "auto"                # auto（跟随系统深浅）| dark | light
opacity = 90                  # 液态玻璃卡片不透明度百分比 (50..=100)
siri_orb = true               # 语音与 OpenCoder 态启用类 Siri 流体光球与实时声纹丝带
animation_fps = 60            # 语音动效帧率 (15..=120；静态拼音与隐藏态自动停表 0% CPU)
scale_percent = 100           # 叠加在显示器 HiDPI 之上的缩放百分比 (75..=250)
voice_dock = "bottom_center"  # bottom_center（底部居中 Siri 悬浮条）| caret（跟随光标）
```

## 数据版权注意

详见 `data/README.md`，要点：

- **搜狗细胞词库（`.scel`/`.ssf`）不可分发**，转换数据不得入库；
- 可用来源：rime `luna_pinyin`（开源）、CC-CEDICT（CC-BY-SA 4.0，需署名
  与同协议共享）、维基语料自建（遵循各自许可）；
- 简体转换表来自 OpenCC ver.1.4.2（Apache-2.0），原样置于 `data/opencc/`，
  来源与 sha256 见该目录 `README.md`；
- 入库词库必须在文件头注明来源与许可证；模型文件（`*.onnx`/`*.gguf`）不入库。

## 仓库规范

- 单文件 ≤ 400 行（迭代中文件 ≤ 800 行），超限按职责拆分模块；
- 纯函数式：普通结构体 + 自由函数，禁止 class/OOP、trait 对象与继承；
- 引擎与工具 crate 零第三方依赖、无 `unsafe`；
- 敏感信息（密钥、Token、密码、连接串）不入库；`rustfmt` 风格统一。
