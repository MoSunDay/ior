# 语音「点按开关 + ctrl+1 润色」E2E 回归（C ABI v3）

真机回归：从宿主直驱 C ABI，到真实桌面上的按键、面板与上屏，再到服务故障
注入。语音热键自 2026-12-07 起是**点按开关**：第一下开始录音，第二下结束
（停采集 → 整段音频最终转写 → 已用 `ctrl+1` 武装则一轮润色 → 上屏），松开
不做任何事；LLM 只在录音中被 `ctrl+1` 打开时才调用，否则上屏原始转写。
本文是回归计划与执行记录：2026-12-06 的记录对应改开关前的「按住说话」脚本
（留作历史），改开关后的全量真机结果（2026-12-09）见文末回归表。驱动全部在 `scripts/`，
只依赖 python3 标准库、xdotool、zenity、fcitx5-remote（C01）、journalctl 与
gdbus（T0 读 fcitx5 DebugInfo）；合成语料另需 espeak；`--with-terminator`
另需已安装的 terminator-rust + terminator-ctl。

## 环境

| 组件 | 实测组合 |
|------|----------|
| 桌面 | Xfce（X11 `:0.0`），fcitx5 5.1.7 以 systemd 用户服务运行（`systemctl --user restart fcitx5`） |
| 文本客户端 | zenity（GTK4，需 fcitx5 GTK4 immodule：`GTK_IM_MODULE=fcitx`）；profile 组内含 `ior`。`--with-terminator` 时另起一个私有 terminator-rust 实例（egui-winit，纯 XIM，`XMODIFIERS=@im=fcitx`） |
| ASR | node02 vLLM `Qwen/Qwen3-ASR-1.7B`，`http://node02:8000/v1/audio/transcriptions`（现网；node04 备选部署见 `docs/NODE04-DEPLOY.md`） |
| LLM | node04 llama.cpp `http://node04:8081/v1/chat/completions`（Qwen3.8-27B IQ4_XS）；备选 node02 Ollama `http://node02:8081`（2026-12-08 探测不可达，仅备查；模型 id 为 gguf 全路径，思考模型 → `[llm] disable_thinking = true`） |

## 分层与驱动

| 层 | 驱动 | 覆盖 |
|----|------|------|
| A 宿主直驱 | `scripts/voice_cabi_driver.py`：ctypes 加载 `target/release/libior_engine.so`，直调 17 个 voice 符号（ABI v3 + 5 个润色热键符号；夹具 / 重采样 / 直连 ASR 在 `voice_cabi_media.py`） | null 安全（17 个符号）、热键元数据、`model=auto` journal、点按开关状态机 0→1→2→0、一次性 `take_text`、取消、错误态 + 再按解除、空录音 / 缺录音器 → state 3 + 错误文本、Authorization 头（api_key / 环境变量 / 无，只报 set/unset）、`ctrl+1` 武装后的一轮润色（原始转写进 prompt、无光标上下文、桩回答上屏）、LLM 失败回退原文、真实 LLM 轮（`--llm-endpoint`）、`polish_hotkey = "none"` / `[llm] enabled = false` 时 `ctrl+1` 无效、live 轮（预览先到、最终轮用完整音频、不降级、武装后回答预览 / 关掉即清 / 不武装不调 chat）、语料转写 |
| B 桩服务 | `scripts/voice_cabi_stubs.py`：线程 HTTP 桩（ASR 可设延迟、LLM 可设状态码） | 超时、HTTP 500、慢速转写；C 层也复用 |
| C 桌面 GUI | `scripts/voice_gui_driver.py` + `voice_gui_checks.py` / `voice_gui_checks_llm.py` + `voice_gui_client.py`：xdotool 发真实 X11 按键、zenity 收上屏、journal 锚点、候选面板是否映射；`voice_gui_term.py`（`--with-terminator`）起私有 terminator-rust 实例走 XIM，`terminator-ctl capture` 读终端缓冲 | C01–C20、T0–T2（下表） |
| D 故障注入 | C 层驱动里的 D01/D02 + ASR 节点真实停启（D03，手工） | ASR 超时 / 不可达、LLM 不可达、空录音、录音器 spawn 失败 |
| E 门禁 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`./scripts/check_line_limits.sh`、`scripts/voice-doctor.sh --full` | 代码质量 + 六层体检（第 6 层即 A 层） |

### 语料

16 kHz / 单声道 / 16 bit PCM WAV，每句 3–6 s，放在 `/tmp/ior-e2e/`（不入库）。
合成方式与驱动默认夹具 `voice_cabi_media.ensure_wav` 相同：espeak（`-v zh`
吃拼音）输出 22050 Hz，再线性重采样到 16 kHz（纯 python `wave`，不需要
sox/ffmpeg）：

22050 Hz 的中间文件必须放在语料目录**之外**：驱动把目录里所有 `.wav` 都当作
语料（`--wav DIR`），混进去会多出一句，且排序后 `say1.22k.wav` 会抢在
`say1.wav` 前面成为其余检查用的夹具 `wavs[0]`。

```sh
mkdir -p /tmp/ior-e2e-raw
espeak -v zh -s 150 -w /tmp/ior-e2e-raw/say1.wav \
  "jin tian tian qi hen hao, wo men yi qi qu gong yuan san bu ba"
python3 -c 'import sys; sys.path.insert(0, "scripts"); from voice_cabi_media import resample_wav; \
  resample_wav("/tmp/ior-e2e-raw/say1.wav", "/tmp/ior-e2e/say1.wav")'
```

四句的拼音与关键词（say2–4 同法合成到 `/tmp/ior-e2e-raw/` 再重采样）：

| 语料 | espeak 拼音 | 文本 | `<stem>.keywords` |
|------|-------------|------|--------------------|
| say1 | `jin tian tian qi hen hao, wo men yi qi qu gong yuan san bu ba` | 今天天气很好，我们一起去公园散步吧。 | 天气、公园 |
| say2 | `zhong guo de shou du shi na li` | 中国的首都是哪里？ | 首都 |
| say3 | `jin tian wan shang chi shen me hao ne` | 今天晚上吃什么好呢？ | 晚上、吃 |
| say4 | `qing3 bang1 wo3 ba3 sheng4 fan2 hua1 run4 se4 de feng1 mian4 yi2 bian4, xie4 xie4` | 请帮我把《盛繁花润色》的封面一遍，谢谢。 | 润色 |

`<stem>.keywords` 旁车文件（每行一个词）驱动 A 层的命中率报告。say4 必须
带声调数字（无声调的 `sheng fan hua` 会被 Qwen3-ASR 听成「深藏花」）；say1–3 的
远端转写与文本逐字一致，say4 的转写是 `请帮我把《盛繁花》润色的封面一遍，
谢谢。`——书名号是 ASR 自己加的，位置与参考文本的 `《盛繁花润色》` 不同，
A 层只按关键词判定（关键词 6/6；say1/say4 合成约 6 s）。

### 运行

A/B 层（约 30–60 s；`--wav` 指向目录即语料模式）：

```sh
python3 scripts/voice_cabi_driver.py --wav /tmp/ior-e2e \
  --llm-endpoint http://node04:8081/v1/chat/completions \
  --llm-model Qwen3.8-27B \
  --llm-disable-thinking
```

C/D 层（约 2–3 min，独占键盘、live 配置与 fcitx5；结束或 SIGTERM 时在
`finally` 里恢复原配置并重启 fcitx5）：

```sh
# 不要放在 agent / 工具调用的子进程树里：宿主会在调用结束时清理后代进程
# （setsid 也挡不住），被 SIGKILL 的运行不会恢复配置。交给用户 systemd：
systemd-run --user --unit=ior-e2e-gui --collect --quiet \
  --working-directory="$PWD" --setenv=DISPLAY=:0.0 \
  --setenv=XAUTHORITY="$HOME/.Xauthority" \
  -p StandardOutput=append:/tmp/gui-e2e.log \
  -p StandardError=append:/tmp/gui-e2e.log \
  python3 -u scripts/voice_gui_driver.py
systemctl --user status ior-e2e-gui; tail /tmp/gui-e2e.log   # 期望 N failed check(s) = 0
```

选项：`--skip-stubs` 只跑真实服务组，`--only-stubs` 只跑桩组，`--wav` /
`--transcript` 指定夹具与其真实转写（D02 的期望）。桩组每个配置变体重启一次
fcitx5（引擎创建时冻结 `[voice]`/`[asr]`/`[llm]`，没有 reload）。

驱动只在**已存在**的节里改写 / 插入键（`[voice]`、`[asr]`、`[llm]`；桩 ASR
写顶层 `[asr]`，不再写 `[llm.asr]`，也不写 `llm.live`），并显式把
`voice.polish_hotkey` 设为 `"ctrl+1"`，不依赖 live 配置里的值。live 配置若还是
旧布局（ASR 在 `[llm.asr]`、没有顶层 `[asr]`），驱动在写任何东西之前就报
`section(s) ['asr'] not found` 退出：先按 README 迁到顶层 `[asr]`，或用
`--config` 指向迁移后的文件。

`--with-terminator`（默认关）在桩组的第一个变体（桩 ASR + LLM + trickle 采集，
即 C03/C12 的配置）里追加 T0–T2，用来证明**新起的** terminator-rust 实例能走
XIM 用 ior 打字（拼音 + 语音：T2 经兼容名 `voice_gui_checks.hold_release`
发一对点按并按 `ctrl+1` 武装润色）。它先起一个私有实例——自己的
`TERMINATOR_SOCK`（`<tmp>/ior-e2e-term/term.sock`）、私有 HOME（`state.json`
与 sessions 注册表不碰 `~/.terminator-rust`）、`SHELL` 指向只会 `cat` 的桩脚本
（上屏的按键不会被任何 shell 执行）——等它的 `frontend:xim` IC 注册，聚焦后
`fcitx5-remote -s ior`，拼音与语音各上屏一次，用 `terminator-ctl capture` 读
终端缓冲断言，最后 SIGTERM 关掉。它复用该变体的 fcitx5：实例在重启**之后**
起、下一次重启**之前**关，所以不多重启，也不会像用户自己的实例那样被打死。
`--skip-stubs --with-terminator` 会提示 T0–T2 被跳过。二进制默认按 PATH →
`~/.local/bin` → `/opt/terminator-rust/current/bin` 查找（systemd 单元的 PATH
里没有 `~/.local/bin`），也可用 `--terminator` / `--terminator-ctl` 指定：

```sh
# 只验 terminator-rust 的 XIM 链（桩组，约 1.5 min；fcitx5 重启 8 次，含收尾那次）
systemd-run --user --unit=ior-e2e-term --collect --quiet \
  --working-directory="$PWD" --setenv=DISPLAY=:0.0 \
  --setenv=XAUTHORITY="$HOME/.Xauthority" \
  -p StandardOutput=append:/tmp/gui-term.log \
  -p StandardError=append:/tmp/gui-term.log \
  python3 -u scripts/voice_gui_driver.py --only-stubs --with-terminator
systemctl --user status ior-e2e-term; tail /tmp/gui-term.log   # 夹具默认 /tmp/ior-e2e/say1.wav，在别处就加 --wav PATH
```

## 判定锚点（journal；除注明外均为 `ior: voice:` 前缀）

| 锚点 | 含义 |
|------|------|
| `hotkey press (state 0 -> 1)` | 点按开始会话（`3 -> 1` = 错误态再按 = 解除并重录） |
| `hotkey press (state 1 -> 2)` | 第二次点按 = 结束：停采集 → 整段音频最终转写 → 已武装则一轮润色 → 上屏 |
| `hotkey press (state 2 -> 0)` | 最终轮期间再按 = 取消 |
| `polish (state 1 -> armed=1)` / `polish (state 1 -> armed=0)` | 录音中按 `ctrl+1`：打开 / 关闭本轮润色（开关；录音外的 `ctrl+1` 原样转给应用，无锚点） |
| （`hotkey release ...` 不再存在） | 松开不做任何事；按住时 X11 自动重复的 release+press 对在 50 ms 宽限内被吞掉，不打锚点 |
| `poll (state 2 -> 0)` | 最终轮完成（上屏或空） |
| `poll (state 1 -> 3)` / `poll (state 2 -> 3)` | 录音中 / 最终轮出错（结束点按之前 / 之后） |
| `voice llm failed (...); committing raw transcript` | 已武装但 LLM 失败，上屏原文转写（例外：完整行为 `ior: voice llm failed ...`） |
| `all ASR engines failed: asr engine remote: ...` | 转写链全失败（超时 `http recv: timed out after <timeout_ms> ms`，拒绝 `os error 111`） |
| `captured no audio (silent recorder?)` / `capture spawn <argv0>: ...` | 采集失败 |
| `asr model auto -> <model>` / `Loaded addon ior` | 干净重启；模型名取自当前 ASR 端点（现网 node02 为 `Qwen/Qwen3-ASR-1.7B`，C17/C18 自带桩为 `stub-asr`）。端点不可达时是 `asr model auto not resolved ...; using Qwen/Qwen3-ASR-1.7B`，C18 不认（例外：前者完整行为 `ior: asr model auto -> ...`，后者是 fcitx5 core 的行） |

hotkey press / release 锚点只由 C++ 壳打印：A 层（宿主直驱）的 journal 里没有
它们，只有引擎自身的 `poll (...)`、`polish (...)`、`asr model auto ->` 等行。

## C 层检查清单

每个检查打开自己的 zenity 输入框，用 xdotool 点按热键 / 按 `ctrl+1` / Esc /
切焦点，同时断言 journal 锚点、面板（窗口名 `Fcitx5 Input Window`）是否映射、
以及客户端**恰好**收到的文本（Return 确认后读 stdout）。「开始 → 录 N 秒 →
结束」是一对点按（`record_and_finish`）；要 LLM 参与的检查在开始后 0.3 s 按
`ctrl+1` 武装润色（`polish=True`），不按就绝不会调 chat、上屏原始转写。

| 编号 | 操作 | 断言 |
|------|------|------|
| C01 focus_im | 打开客户端 | `fcitx5-remote -n` = ior |
| C02 press_start | 点按一下，等 1.5 s | `press (0 -> 1)`；松开不结束（没有 `press (1 -> 2)`），录音期间面板映射、空闲时不映射；收尾的点按只留下结束锚点 |
| C03 live_rounds | 桩：点按 + `ctrl+1`，录 3.1 s | 结束前 ≥2 次 live 转写、≥1 次 live chat；锚点 `polish (state 1 -> armed=1)`；最终轮音频大于任何 live 快照 |
| C04 press_finish | 点按 → `ctrl+1` → 录 2.2 s → 点按 | `press (1 -> 2)` 与 `poll (2 -> 0)` 按序出现，面板消失 |
| C05 single_commit | 同上 | 客户端只收到一段非空文本（无 "`"、无换行；桩组精确等于桩回答，真实组是 ≥6 字的润色句） |
| C06 esc_recording | 录音中 Esc | 不上屏，没有 `press (1 -> 2)`（会话已取消） |
| C07 esc_finalizing | 结束点按后 150 ms Esc | 不上屏，有 `press (1 -> 2)` 无 `poll (2 -> 0)` |
| C08 press_finalizing | 结束点按后 150 ms 再点热键 | 不上屏，journal 有 `hotkey press (state 2 -> 0)` |
| C09 focus_loss | `keydown` 按住热键，切到第二个窗口，再 `keyup` | 两个窗口都不上屏；journal 只有一条 press（自动重复不在新窗口开新会话） |
| C10 autorepeat_swallow | `keydown` 按住 3 s（X 自动重复）再 `keyup` | 按住期间面板仍在、只有一条 press；松开后仍在录音（面板仍映射、无新锚点）；再点按收尾 → 共 2 条 press，文本里没有 "`" |
| C11 quick_tap | 点按一下（release 紧跟 press） | 宽限内的 release 不算结束：面板映射、没有 `press (1 -> 2)`；再点按后 `poll (2 -> 0)`，文本无 "`" |
| C12 no_context_prompt | 先输入「项目 ior」再点按 + `ctrl+1` | 桩收到的 chat 请求：system prompt 没有「项目 ior」/「光标上下文」/「光标前」/「光标后」，user 内容恰为桩转写「你好世界」 |
| C19 polish_toggle | 点按 → `ctrl+1` → 0.5 s → 再 `ctrl+1` → 点按收尾 | 锚点 `polish (state 1 -> armed=1)` 与 `armed=0` 都在，`ctrl+1` 不到客户端；最终轮不润色，上屏 = 原始转写「你好世界」 |
| C20 polish_key_idle | 空闲时在客户端按 `ctrl+1` | 没有任何 voice / polish / poll 锚点，面板不映射；`ctrl+1` 属于应用（zenity `--text` 为标签而非输入框初值，输入框保持 `""` 或 `"1"` 均算过） |
| C13 llm_fallback | 桩 LLM 返回 500（已武装） | 上屏 = 原始转写，journal 有 `voice llm failed` 与 `committing raw transcript` |
| C14 dead_asr | ASR 端口不可达 | 结束点按后进入 state 3（`2 -> 3`），面板可见、不上屏；再点按 `3 -> 1` 解除并重录 |
| C15 empty_capture | `capture_command = "cat /dev/null"` | 录音期间即 state 3（`1 -> 3`）+ `captured no audio`，其余同上 |
| C16 capture_spawn | `capture_command = "/nonexistent/recorder"` | `1 -> 3` + `capture spawn ... (os error 2)`，其余同上 |
| C17 config_by_restart | 改 `[asr]` 端点 + `[llm]` 端点 + 重启 fcitx5 | 新端点生效（上屏新桩的回答「重启后的回答」，`ctrl+1` 已武装） |
| C18 clean_restart | 同上 | journal 有 `Loaded addon ior` 与 `asr model auto ->`，会话可用 |
| T0 term_xim_ic（`--with-terminator`） | 起私有 terminator-rust 实例并聚焦 | fcitx5 DebugInfo 多出一条 `frontend:xim` IC（program 含 terminator）且 `focus:1`；`fcitx5-remote -s ior` 后 `-n` = ior |
| T1 term_pinyin | 同一实例：`xdotool type nihao` + Space | 候选面板映射；`terminator-ctl capture` 的终端缓冲出现 CJK 且没有裸 `nihao`（IC 失联时按键会原样落到终端；不断言具体候选，排序未验证） |
| T2 term_voice | 同一实例：`hold_release(session, 1.5)`（兼容名 = 一对点按 + `ctrl+1`，录 1.5 s） | 缓冲在 T1 文本之后追加桩回答 `你好，世界！`（无 "`"），journal 有 `press (0 -> 1)` / `poll (2 -> 0)`，桩 LLM 收到请求 |

## D 层故障注入

| 编号 | 注入 | 期望 |
|------|------|------|
| D01 asr_timeout（自动） | 桩 ASR 延迟 3 s，`[asr] timeout_ms = 800` | 结束点按后 `all ASR engines failed ... http recv: timed out after 800 ms`，`poll (2 -> 3)`，面板可见、不上屏 |
| D02 llm_dead_raw_transcript（自动） | 真实 ASR + 不可达 chat 端口，`ctrl+1` 武装，录满整段夹具再点按 | 上屏逐字等于真实转写，journal 有 `voice llm failed ... committing raw transcript` |
| D03 asr_stop_start（手工） | ASR 节点停服务（现网 node02 `systemctl stop ior-asr.service`；node04 部署则 `ior-asr-ctl stop`）→ 点按开始 → 说一句 → 点按结束 → 再启动 | 停机时 `all ASR engines failed ... http connect <addr>: ... (os error 111)`（io 错误文案随 locale，只认 `http connect` + `os error 111`），`poll (state 2 -> 3)`，面板映射、不 commit；启动后同句正常上屏 |

D03 步骤：`ssh node02 sudo -n systemctl stop ior-asr.service`（node04 部署则
`ssh node04 sudo -n /home/vllm/ior-asr-ctl stop`），在任意文本框点按
`ctrl+grave` 开始、说一句、再点按一次结束，观察 journal 与面板；`... start`
后重复一次。

## 2026-12-06 执行结果（改开关前的「按住说话」脚本，历史记录）

以下是热键还是「按住说话」、ASR 还在 `[llm.asr]` 时的那一轮；当时的 C04/C11
以 release 为结束事件，与上表现行定义不同，数字仅作基线参考。

- A/B：`voice_cabi_driver.py` 30 PASS / 0 failed，语料四句：say1–3 逐字一致，say4
  仅书名号位置与参考文本不同（见「语料」），关键词 6/6。
- C/D：`voice_gui_driver.py` 22 行 PASS / 0 failed（C01–C18、D01、D02 共 20 个检查；C04/C05
  在真实组与桩组各跑一次；未带 `--with-terminator`），`0 failed check(s)`，配置已恢复。
- T：`--only-stubs --with-terminator --wav /tmp/ior-e2e-r2/say1.wav`（systemd 单元
  `ior-e2e-term`，约 1.5 min）14 PASS / 0 failed：C03–C05、C12–C18、D01 加 T0
  `[program:terminator-rust frontend:xim focus:1 im='ior']`、T1 `[panel=True
  screen='你好']`、T2 `[screen='你好你好，世界！' chats=2]`。跑了两遍（T0 的 IC
  匹配改为按 IC id 后复跑），结果一致；fcitx5 重启 8 次，私有实例已 SIGTERM，
  用户自己的实例未动，配置已恢复。跑这一轮时 node04 ASR 已不可达
  （journal `asr connect 192.168.31.159:18000: ... (os error 111)`），所以没有重跑
  真实组；C17/C18 原先即使 `--only-stubs` 也依赖真实 ASR（重启后 `asr model auto`
  要向它取模型名），现改为自带 ASR + LLM 桩，不再受 node04 状态影响。
- D03：停机→错误态不上屏，启动→上屏「今天天气很好，我们一起去公园散步吧。」。
- E：fmt / clippy `-D warnings` / `cargo test --workspace` / 行数门禁通过；`voice-doctor.sh --full` 0 failing。

### 回归中发现并修复（`crates/fcitx5-addon/cpp/ioraddon.cpp`）

1. **Ctrl 先于 ` 松开时的自动重复泄漏**：X11 自动重复在 Ctrl 滚落之后变成
   不带修饰位的裸 "`" press，旧逻辑先做修饰位匹配、匹配不上就透传，客户端
   多出一个 "`"。现在热键键物理按下期间的所有 press 一律先吞掉（吞重复在
   修饰位检查之前）；当时只有该键的 release 结束按住。改为点按开关后 release
   什么都不做，这条吞重复的路径仍由 C10 覆盖（松开后还在录音，再点按才结束）。
2. **失焦后 X11 重复在新窗口开新会话**：`reset()`（失焦）取消了会话却清掉
   「热键仍按着」标志，仍按住的键在新窗口里继续自动重复 → 新会话、误上屏。
   现在 `reset()` 保留该标志，下一次 release 清掉（C09 覆盖）。

## 改为点按开关后的回归（2026-12-09 实测通过）

全量真机回归已完成（现网 node02 vLLM Qwen3-ASR-1.7B + node04 2080 Ti llama.cpp Qwen3.8-27B IQ4_XS）：

| 层 | 命令 / 期望 | 结果 |
|----|-------------|------|
| A/B | `voice_cabi_driver.py --wav /tmp/ior-e2e-r2 --llm-endpoint http://node04:8081/v1/chat/completions --llm-model Qwen3.8-27B --llm-disable-thinking`（含 `final_polish_streaming_preview` 整理态流式预览、`llm_real_round` 润色不作答、`corpus:say1`–`say4`）+ 43 s 长录音 `/tmp/ior-corpus-60s.wav` | **39 PASS / 0 failed**（关键词 **6/6**）；43 s 长录音 **34 PASS / 0 failed**（`live_final_full_audio` 127 字一致、`live_no_degrade`、无 prompt 回声重复） |
| C/D + T | `systemd-run --user --wait ... python3 -u scripts/voice_gui_driver.py --wav /tmp/ior-e2e-r2/say1.wav --with-terminator`：C01–C20、D01、D02 + T0–T2 | **27 PASS / 0 failed**（C01–C20 + D01/D02 共 24 项 + T0 `[focus:1 im='ior']`、T1 `[panel=True screen='你好']`、T2 `[screen='你好你好，世界！' chats=2]`），`config restored`；私有 terminator-rust 实例注入 `TERMINATOR_PRESENT_MODE=Immediate` 避免无刷新显示下 Vulkan Fifo 卡帧 |
| D03 | 手工停启 ASR 节点服务（见上） | 未主动停现网服务（由 C14 `dead_asr` 自动化覆盖同路径） |
| E | `cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` / `./scripts/check_line_limits.sh` / `scripts/voice-doctor.sh --full` | 全绿：525 Rust 单测 0 failed、clippy/fmt/行数门禁 OK、`libior.so` 39 符号（voice 17 个）、`voice-doctor.sh --full` **0 failing check(s)** |

## 个人词库 + 语音语义理解回归（2026-12-12 实测通过）

在点按开关与 `ctrl+1` 润色基线之上，新增个人词库专词 E2E 检查组（`scripts/voice_cabi_lexicon.py` 集成入 `voice_cabi_driver.py` 与 `voice-doctor.sh --full`）及 `node04` 34 句三档评测（`docs/LEXICON-RAG-EVAL.md`）：

| 层 | 命令 / 检查项 | 结果 |
|----|---------------|------|
| A/B + 个人词库 | `scripts/voice-doctor.sh --full`（驱动 `voice_cabi_driver.py` 42 项，含 `lexicon_before_add_raw_passthrough`、`lexicon_live_upsert_0600`、`lexicon_pinyin_live_top1`、`lexicon_voice_deterministic_correction`、`lexicon_voice_llm_rag_injection`、`lexicon_voice_negative_zero_false_edit`、`lexicon_voice_negative_zero_rag_bloat`、`lexicon_voice_real_llm_understanding`） | **42 PASS / 0 failed**，**0 failing check(s)**；现网 `node02` Qwen3-ASR + `node04` Qwen3.8-27B 实时通过，零历史落盘 |
| 语义润色三档评测 | `scripts/lexicon_rag_eval.py --endpoint http://node04:8081/v1/chat/completions --model Qwen3.8-27B --disable-thinking`（24 正样本 38 专词 + 10 日常负样本） | 专词召回 2.6% → 63.2%（确定性纠偏 43.8 µs）→ **100.0%（38/38，含语义消歧 10/10）**，负样本幻觉 **0/10 (0%)**，Δp95 **+115.6 ms**（≤ 200 ms） |
| E | `cargo fmt` / `clippy -D warnings` / `cargo test --workspace` / `check_line_limits.sh` / `ior-bench --release` / CMake `libior.so` / Python + macOS C ABI 校验 | 全绿：**638 Rust 单测 0 failed**、100k 编译 95.1 ms / 查询 P99 0.425 µs、现代整句字准确率 98.0%、12 个 macOS Swift 文件 65 个 C ABI 符号 100% 校验通过 |

## 注意事项

- **GUI 回归会重启 fcitx5，运行中 XIM 客户端的 IC 随之消失，期间 live 配置指向
  桩**：驱动每换一个配置变体就 `systemctl --user restart fcitx5`（`--only-stubs`
  共 8 次），并把 live 的 `ior/config.toml` 改写到桩端点，`finally` 才恢复——跑的
  过程中用户自己的语音输入 / LLM 不可用，不要在用户正打字时跑。重启前就开着的
  terminator-rust 窗口（egui-winit，纯 XIM）会丢 IC：winit 多数时序下在新 fcitx5
  登记时自己重连，有时卡住不再重连，从此无候选、无预编辑、热键也不响应（其它
  XIM 客户端取决于各自 toolkit，未在本机验证）。判别：DebugInfo 里没有该程序的
  `frontend:xim` 条目（`fcitx5-remote` 报 1 不是故障：profile 组里只有 `ior`
  一个输入法时 fcitx5 永远不「激活」，ior 以组内首项的身份直接处理按键）。
  处置一：重写根窗口属性触发 winit 的重连回调（不重启、不丢 tab），
  `xprop -root -f XIM_SERVERS 32a -set XIM_SERVERS '@server=fcitx'`，
  DebugInfo 里重新出现 `frontend:xim` 即恢复；处置二（老进程经历多次重启后
  xprop 无效时）：`terminator-ctl migrate` 到新实例后退出旧的。所以回归要在
  迁移 / 重启 terminator-rust **之前**跑，或跑完再起新实例。`--with-terminator`
  的私有实例在变体重启之后才起、下一次重启之前关掉，不受影响。
- `--with-terminator` 的私有实例用自己的 `TERMINATOR_SOCK` 与 HOME（每次清空
  重建，`state.json` / sessions 不残留）；驱动的 `sweep` 只 SIGTERM
  `/proc/*/environ` 里带该 socket 的进程，不碰用户自己的实例（两者窗口标题
  都是 `terminator-rust`，不能按窗口名关）。
- T0–T2 证明的是「新起的 terminator-rust 实例 + 本机 fcitx5」这条 XIM 链路可用，
  不是用户自己的配置：私有实例用空 HOME（不读 `~/.terminator-rust`），且驱动
  显式注入 `XMODIFIERS=@im=fcitx`。迁移后的新实例是否走 fcitx5，取决于桌面会话
  环境里有没有这个变量——`terminator-ctl migrate` 之后在新窗口里手动验一次
  （`nihao` + Space 出候选、点按开始 / 点按结束上屏）。
- X server 对按住的键发 release+press 对，fcitx5 只把重复 press 交给引擎；
  `xdotool keyup ctrl+grave` 先松 Ctrl 再松 `，正是上面第 1 条的真实路径。
- 热键键的 release 什么都不做；release 之后 50 ms 宽限内的 press 视为 X11
  自动重复，被吞掉且不打锚点（两次真实点按之间 release → 下一次 press 要
  ≥50 ms，驱动里最小的间隔是 C07/C08 的 150 ms；C10 的按住 3 s 就是这条
  路径）。Esc、
  失焦、`reset()` 与 finalizing 期间再按都取消整个会话；`max_duration_ms`
  到点自动结束并提交（未覆盖，无专门检查）。
- `ctrl+1` = `voice.polish_hotkey`（默认 `ctrl+1`，`"none"` 关闭）：只在录音中
  （state 1）被引擎吃掉并开关本轮润色，其余状态原样转给应用；`[llm]
  enabled = false` 时同样转给应用、无锚点。没按过 `ctrl+1` 的会话绝不调 chat
  端点，上屏原始转写。GUI 驱动显式写 `polish_hotkey = "ctrl+1"`；A 层默认写
  `"none"`，只有润色相关检查才写 `"ctrl+1"`。
- 配置布局：ASR 在顶层 `[asr]`（`[llm.asr]` 仍是可解析的废弃别名，顶层优先，
  两者都在时后者只告警）；`llm.live`、`llm.surrounding_chars`、
  `voice.hotkey_mode`、`voice.release_action` 不再被读取（只告警）。`[llm]`
  关闭时端点仍须是以 `http://` 开头的合法 URL，A 层用占位端点
  `http://127.0.0.1:9/v1/chat/completions`。
- `scripts/voice-doctor.sh`：第 1 层按顶层 `[asr]` 读端点与模型（回落到
  `[llm.asr]` 并告警），api key 只报 `set via api_key` / `set via env $NAME` /
  `not set`，不打印值；第 4 层 `nm` 应数到 17 个 `ior_engine_voice*`，并有
  `ior_engine_voice_polish` / `ior_engine_voice_polish_armed`；第 6 层沿用 A 层
  驱动，只在 chat 端点 `/v1/models` 应答时才传 `--llm-endpoint`。
- 错误态 8 s 自消；期间再按热键 = 解除并重新开始（journal `press (3 -> 1)`）。
- `capture_command` 按空白切分、不经 shell；桩夹具用 python 脚本按 ~100 ms
  块实时推送 WAV（`voice_gui_client.write_trickle`），结束点按后由录音看门狗收尾。
- 驱动启动时若发现 live 配置的 `capture_command` 仍指向上次被杀运行留下的
  `/tmp/ior-voice-gui-*` 桩，会拒绝启动（先把 `capture_command` 改回 `"auto"`）。
- 不要用会匹配自身 shell 的 `pkill -f`；关闭残留窗口用
  `xdotool search --name '^ior-e2e-'` + `windowclose`（驱动的 `sweep`）。
- `scripts/voice-doctor.sh --full` 在故障注入后会报 WARN `recent ASR failures in the
  journal - check layer 3 and timeout_ms`，属预期（看最近 2 h 的 journal）；想清掉就等
  journal 滚出窗口或重启后做一次正常会话。
