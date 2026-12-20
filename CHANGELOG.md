# Changelog

本项目所有显著变更记录于此，已发布版本归档在 `docs/changelog/`（当前 [`0.1.0-m0`](docs/changelog/0.1.0-m0.md)）。格式参考 Keep a Changelog，版本遵循 SemVer。

## [Unreleased]

### feat(dict-tools,dicts)：新一轮现代简体主词库大扩容（163.8 万词条 / 100% 抽检命中）与 `tencent` 无注音词表自动编码（2026-12-20）

- **`dict-tools bundle` 支持无注音 Rime 词表自动注音**：扩展 `preset::encode_phrase_weights` 与 `bundle.rs`，按 Rime 5% 单字读音权重阈值自动编码 `text<TAB>weight` 词表（如 `tencent.dict.yaml`），自动过滤 `〇` 等数字噪声且保持显式词条优先。
- **主词库与语言模型大扩容**：升级至最新 `iDvel/rime-ice`（`@a324536f15d6`，2026-12-14），纳入 `8105` + `41448`（4.6 万生僻字）+ `base`（含此前被 `min-freq=100` 丢弃的 18 万词）+ `ext` + `others` + `tencent`（3–4 字现代短语与成语），并将扩充后的 3 份 MIT 领域词表（`domain-it-ai` 481 条、`domain-office` 293 条、新增 `domain-daily` 313 条，共 1,087 条）直接合入 `data/dicts/core.ior`：`core.ior` 增至 **1,638,462 词条 / 1,468,944 keys**（43.98 MiB，较旧版 68.9 万词条扩容 2.38×、较实机旧版 42.7 万词条扩容 3.83×），210 词现代抽检集命中率提升至 **210/210 (100.0%)**、首候选 **198/210 (94.3%)**；同步扩充 `modern-corpus.txt` 至 105 句并重训 `data/dicts/core.gram`（6.61 MiB，37,491 / 309,749 / 338,518 n-gram）。
- **整句与多字短语解码评分修复（`engine-core` `dict`/`beam`/`beam_search`）**：新增 `Dictionary::total_freq()` 并将 lattice 词频项改为归一化对数词概率 `ln(freq / total_freq)`（全负值），彻底消除 `8105` 单字百万级词频压制多字词（`erweima -> 而为吗`、`weifuwu -> 位服务`、`shengyenatie -> 生也拿铁`）及多余切分获正分奖励（`duanshipin -> 度按时品`、`xinnengyuan -> 新能与按`、`pengyouquan -> 朋友去暗`、`shuangshiyi -> 数昂是一`）的系统偏差；现代长句准确率由 12/16 (75.0%) 提升至 **13/16 (81.2%)**（字准确率 98.5%），210 词全引擎连续拼音实测 **top-1 195/210 (92.9%)、top-5 210/210 (100.0%)**。
- **CI 跨平台与历史元数据修复**：修复 macOS Clippy 告警（`voice/pipewire_aec.rs`、`ior-ffi/opencoder/{notify,oc_env}.rs`），规范化 `fcitx5-addon/cpp/CMakeLists.txt` 路径与头文件包含；全仓库提交作者/提交者/标签元数据统一为仓库 Owner `MoSunDay`。

### feat(ior-linux-daemon)：新增纯 Rust 独立 Linux 输入法守护进程 `ior-daemon`，彻底脱离 `fcitx5` / `ibus-daemon`（与 `macos-imk` 架构对称）（2026-12-20）

- **纯 Rust 零外部 crate 独立守护进程（`crates/ior-linux-daemon`，单文件 Release 3.8 MB，`ldd` 断言零 `libFcitx5*`/`libibus*` 依赖）**：
  - **共享控制器与原生 Linux 事件循环**：`controller*.rs` 直接嵌入 `ior_engine::IorEngine`（零 FFI 边界），`sys_loop.rs` 基于原生 `epoll` + `timerfd` + `signalfd` + 唤醒管道，`instance_lock.rs` 提供 `flock` 单实例锁与 `--replace` 平滑接管。
  - **纯 Rust Wayland IM v1 / v2 全栈后端**：手写最小 Wayland 协议表（`wl_proto.rs` / `wl_im_proto.rs`）、动态 `dlopen("libxkbcommon.so.0")` 按键解码（`xkb.rs`）、长按重复防粘连（`repeat_guard.rs`）、`zwp_input_method_v1`（`wl_im_v1*.rs`）、`zwp_input_method_manager_v2` + `zwp_virtual_keyboard_v1` 孤儿 release 过滤与非阻塞 `wl_display_sync` 序列号防竞态提交（`wl_vkey.rs` / `wl_im_v2*.rs`）及异步无 `roundtrip` 协商路由（`wl_session*.rs`）。
  - **纯 Rust 原生 CUI 渲染呈现层**：零额外像素拷贝直连 `ior_ffi::cui_bridge`，统一驱动 Wayland `wl_shm` 双缓冲（`popup_v2` / `panel_v1` / `zwlr_layer_shell_v1`）与 X11/XWayland 32-bit ARGB32（`dlopen("libxcb.so.1")` + `Xft.dpi` 1.5x/2x HiDPI 缩放），支持 60fps 类 Siri 光球一发式动画定时器、指针悬停/点击反馈与零子进程系统深色主题检测。
  - **三大应用兼容前端**：共享单连接 `dlopen("libdbus-1.so.3")` 异步 epoll 总线（`dbus_ffi.rs` / `dbus_msg.rs`），同进程原生提供 Fcitx Portal（`org.freedesktop.portal.Fcitx` + `org.fcitx.Fcitx5`，覆盖 WeChat / Qt / Electron）、IBus Portal（`org.freedesktop.portal.IBus`，完整 `IBusText` variant 编码）以及 X11/XWayland XIM 服务（`dlopen("libxcb-imdkit.so.1")` + `@im=fcitx` 零重登兼容）。
  - **SNI 系统托盘、Unix Control IPC 与无缝切换/回滚链**：实现 `org.kde.StatusNotifierItem`（24×24 大端 ARGB32 `中`/`En` 徽章）+ `com.canonical.dbusmenu` 8 项中文菜单；提供 `$XDG_RUNTIME_DIR/ior-daemon.sock`（`0600`）控制 IPC（`--status`/`--reload`/`--toggle`/`--doctor`）并升级 `ior-settings`/`ior-lex` 热重载优先走 `ior-daemon.sock`；新增 `scripts/ior-daemon-launch`、`scripts/ior-daemon.service`、`scripts/switch-to-ior-daemon.sh`（支持 `--install-only`/`--no-build`/`--rollback`）及 `.github/workflows/ci.yml` 独立 `linux-daemon` 零 `fcitx5`/`ibus` CI 任务。
- **本机 `m0-wayfire` 实机切换与 6 项全维度 E2E 验收通过**：已正式停用并禁用 `fcitx5.service`，启用独立 `ior-daemon.service`（`NRestarts=0`、`MemoryCurrent=76.6 MB`、`pgrep fcitx5|ibus-daemon` 为 0 进程）；真实会话总线 Fcitx Portal（`CommitString='你好'`）与 IBus Portal（`CommitText='你好'`）闭环、Wayland IM v1 + CUI、XIM `@im=fcitx`、`m0-panel` SNI 托盘、CLI IPC 与设置工具热重载、零崩溃日志全部 100% 通过。

### feat(ior-cui,voice,ior-ffi,fcitx5,macos)：跨平台 CUI 零系统组件自绘引擎、液态玻璃样式重塑与类 Siri 流体录音动效（2026-12-20）

- **纯 Rust 零外部依赖 CUI 渲染底座与液态玻璃光学材质（`crates/ior-cui`）**：
  - 统一预乘 `BGRA8888/ARGB8888`（`0xAARRGGBB`）软件帧缓冲，零转码同时兼容 Linux Wayland `WL_SHM_FORMAT_ARGB8888`、Cairo `ARGB32`、X11 32-bit TrueColor 与 macOS `CGBitmapInfo(byteOrder32Little | premultipliedFirst)`。
  - 实现纯 Rust SDF 抗锯齿圆角、双层柔和阴影、双层折光玻璃边缘（外层 1px 渐变棱 + 内侧顶部焦散高光弧 + 底部环境回光）、确定性微磨砂颗粒纹理（Micro-Frost Grain）、悬浮微投影主选中胶囊、独立玻璃悬停态、模式联动渐隐拼音光条、像素精确防溢出截断与微立体按键帽（Keycap）提示芯片。
  - 实现双端薄字体光栅化层：Linux 经 `dlopen` 动态调用 `libpangocairo-1.0` 原地渲染抗锯齿中英混排（零 GTK、零额外构建链接标志，复用 thread-local 测量上下文），macOS 直接链接系统 `CoreGraphics`/`CoreText` 原地渲染 PingFang SC / Menlo，并内置零依赖兜底字体。
- **实时四频段音频能量遥测与旗舰类 Siri 流体动效（`voice::level` + `ior-cui::{glass, siri_orb, siri_wave, anim, render_cache}`）**：
  - 新增 4 路 2 阶 Cytomic TPT SVF 带通滤波器（180/650/1850/4600 Hz）+ 对数感知压缩与单 `AtomicU64` 零锁跨线程遥测，同时接入 `voice` 录音与 `opencoder` 采集/TTS 播报链路。
  - 实现类 Apple Siri 3D 晶体流体光球（5 条三维球面漩涡折射极光丝带 + 内部焦散环 + 左上月牙/星点双晶体高光 + 外扩声纹脉冲涟漪环 + 浅色模式宝石外晕）、4 层全息丝带声波（Dark 流光 / Light 宝石水彩双模适配）与 60fps 卡片顶缘极光扫光，支持 280 ms 相位平滑变色与真整帧淡入；配合静态底图缓存，60fps 语音帧耗时仅 `1.31 ms`（1x）/ `3.88 ms`（2x HiDPI），静态拼音与空闲态自动停表（0% CPU）。
- **Linux / macOS 双端裸透明窗口呈现与 `[ui]` 配置（`ior-config` + `ior-ffi` + `fcitx5-addon` + `macos-imk`）**：
  - 新增 `[ui]` 配置节（`renderer` / `theme` / `opacity` / `siri_orb` / `animation_fps` / `scale_percent` / `voice_dock`）与 15 个纯增补 C ABI v3 `ior_cui_*` 符号；严格分离 `scale_percent` 逻辑尺寸与整数 `backing_scale` 物理像素，支持热重载立即生效。
  - Linux 新增原生 Wayland（`wl_shm` + 内置 `zwlr_layer_shell_v1` 协议，OVERLAY 层零抢焦点，`wl_region` 精确输入区与语音浮层点击穿透，断线保护）与 X11/XCB ARGB32（`dlopen`，支持指针缩放与 `Expose` 重绘恢复）双透明覆盖后端，默认抑制 `fcitx5 classicui` 弹窗，并保留 `ui.renderer = "native"` 热切换回退。
  - macOS 新增纯函数式 `CuiSurfaceRenderer.swift`（0 `class`），将 `CandidatePanel.swift` 精简为裸透明 `NSPanel` + `CALayer.contents = CGImage` 呈现壳（彻底移除 AppKit `NSBezierPath`/`NSAttributedString` 与 `VoicePanelBuilder.swift`，支持语音点击穿透、目标屏 Retina 缩放比检测与 60fps 锚点缓存去 XPC 抖动）。

### fix(opencoder)：默认关闭 `Ctrl+K` OpenCoder 桌面系统通知（`opencoder.notify = false`）（2026-12-17）

- 将 `[opencoder].notify` 默认值由 `true` 调整为 `false`，`Ctrl+K` 激活/运行/退出仅通过输入法浮窗展示状态，不再默认弹出 `notify-send` 系统消息；需要时仍可在 `config.toml` 中显式设置 `notify = true` 开启。

### feat(opencoder,ior-config,ior-desktop)：专属 UI OpenCoder Env（`ior-desktop-ui`）隔离配置 Node03 千问4（`Qwen4-35B-A3B-FP8`）模型（2026-12-17）

- **用足 OpenCoder Env 隔离能力（`config.json` + `cli.json` + `skills.json`）**：
  - `ior-config` 在 `[opencoder]` 新增 `env`（默认 `"ior-desktop-ui"`）、`env_provider`（默认 `"node03-qwen4"`）、`env_base_url`（默认 `"http://node03:9001/v1"`）、`env_model`（默认 `"Qwen4-35B-A3B-FP8"`）、`env_api_key`（Debug 脱敏）、`env_api_key_env` 与 `env_context_limit`（默认 `312000`）。
  - `ior-ffi::opencoder::oc_env` 自动按 `0600` 原子同步 `~/.opencoder/envs/<env>/config.json`，完整注册 `node03-qwen4` provider（`http://node03:9001/v1`、`chat_completions`）并同时锁定顶层 `model` 与 `modes.act.model` / `modes.plan.model`，防止全局 `~/.opencoder/config.json` 中的 `modes` 配置穿透覆盖；`cli.json`（`ior-desktop`）与 `skills.json`（禁用 `chrome-headless`）继续仅作用于专属 UI 工作区，全局与其他仓库完全不受影响。清空 `env_base_url`/`env_model` 可退回手工维护模式。
  - `runner::spawn_opencoder` 为专属 Env 下的内网模型主机（如 `node03` / 私网 IP）自动补齐 `NO_PROXY`/`no_proxy`，避免系统 SOCKS5/HTTP 代理截断内网请求。
  - `ior-desktop doctor` 增补专属 Env 的 `config_present`/`skills_present`/`model`/`base_url` 状态诊断。

### feat(voice,opencoder,fcitx5,macos)：`Ctrl+K` OpenCoder 语音全双工实现（流式 TTS / 双层 AEC / 毫秒级 Barge-in 打断 / 双端对齐）（2026-12-17）

- **二进制安全 HTTP 与全双工配置底座（`net::http_raw` + `ior-config`）**：
  - 新增 `crates/net/src/http_raw.rs`：零第三方依赖、零 `unsafe` 二进制安全 `RawResponse` 与 ≤200 ms 可取消 `post_raw_until`（`http://` 原生 `TcpStream` + `https://` `curl` 原始字节流）。
  - `ior-config` 新增顶层 `[tts]`（16 键、`TtsEngineMode` 7 档策略、`TtsAudioFormat` `wav|pcm`、`api_key` Debug 脱敏）与 `[opencoder]` 全双工参数（`duplex`, `aec_mode`, `barge_in`, `barge_in_ms`, `barge_in_threshold_boost`, `echo_tail_ms`, `speak_progress`），100% 向后兼容既有 `ior.toml`。
- **流式分句、多引擎 TTS 降级链与可打断播放器（`voice::{sentence_split, tts_remote, tts_local, tts_engine, echo_ref, playback}`）**：
  - 新增增量 Markdown 清洗分句器 `sentence_split`（跳代码块、剥标记/链接 URL、32 字逗号软切降首句延迟）；OpenAI 兼容 `/v1/audio/speech` 客户端 `tts_remote`（支持扩展 WAV/立体声混单/流式占位长度）与本地多后端降级链（`sherpa-onnx-offline-tts` / `piper` / `espeak-ng` 中文 `cmn` / macOS `say` / 自定义命令）。
  - 新增 `playback::play_pcm_chunked` 与共享 `EchoRefBuffer`：20 ms 节拍分帧推入 `pw-play --media-role=Communication --latency=20ms [--target <sink>] -`（兜底 `paplay`/`aplay`），实时软件降音（-13 dB Ducking）并在打断时即时 `SIGKILL` 播放进程组。
- **双层回声消除与双讲检测（`voice::{aec, pipewire_aec}`）**：
  - 实现纯 Rust 零依赖自适应延迟估计（0–160 ms）+ 试探性 48-tap NLMS 回声消除 + 双讲检测（DTD：单讲收敛 ERLE ≥ 12 dB 且 0 冷启动误触发，双讲冻结权重并保真近端人声）。
  - Linux 宿主机自动托管 PipeWire WebRTC `module-echo-cancel` 隔离虚拟源/汇（`Drop` 强制 `pactl unload-module` 零泄漏），不可用或非 Linux 无缝降级 `software-nlms`。
- **四阶段全双工并发管线、C ABI v3 纯增补与双端对齐（`ior-ffi::opencoder` + `fcitx5-addon` + `macos-imk`）**：
  - `ior-oc-capture`、`ior-oc-asr`（含 `echo_guard` 文本自回声二次防线与 25 个打断短词豁免）、`ior-oc-exec` 流式喂句与 `ior-oc-tts` 四线程协同：首句在 `opencoder run` 仍运行时即开播；播报中真双讲 40 ms 软降音、满 `barge_in_ms` 毫秒级硬打断并保留开句 pre-roll，无缝续接同 `session_id` 新轮或 `steer` 强制转向；`Esc` 静音/中断当前轮不退会话，`Ctrl+K` < 2 s 完整回收。
  - C ABI v3 纯增补 `IOR_OPENCODER_STATE_SPEAKING = 5` 与 5 个只读符号；Linux fcitx5（`voice_panel.{h,cpp}` / `ioraddon.cpp`）与 macOS IMK（`VoicePanelBuilder.swift`）100% 同步渲染全双工播报与打断听写状态；`scripts/voice-doctor.sh` 增补 5b 层全双工就绪体检。

### fix(fcitx5)：修复 X11/Wayland 跨窗口切换后 OpenCoder「执行中…」浮窗残留无法关闭的问题（2026-12-17）

- **根因**：`fcitx5 classicui` 对 X11/XWayland（如微信）与 Wayland（如 `terminator-rust`）分别维护独立浮窗。此前 `IorEngine::reset()` 在 OpenCoder 活跃期间仍对失焦的旧 IC 重绘面板，且未跟踪单面板属主 IC 或清理其他 IC，导致焦点从 X11 窗口切回 Wayland 并退出 `Ctrl+K` 后，X11 侧 `"Fcitx5 Input Window"` 仍滞留 `IsViewable` 无法关闭。
- **修复（`crates/fcitx5-addon/cpp/ioraddon.{h,cpp}`）**：
  - 引入单面板属主跟踪 `panelOwnerIc_` 与 `clearPanelOn()` / `clearAllOwnedPanels()`；跨 IC 切换时先清理旧属主面板，面板隐藏时遍历清理全部由 `ior` 持有的非空面板。
  - 覆写 `deactivate()` 并在 `reset()` 中对 OpenCoder 活跃态的失焦 IC 立即清窗（不再向失焦 IC 回绘）；注册 `InputContextFocusOut` / `InputContextFocusIn` 监听以在 X11↔Wayland 焦点切换瞬间隐旧绘新；`pollVoice()` 仅向当前真实获焦 IC 刷新。
- **真机实测通过**：`xwininfo` 实测 `Wayland (terminator-rust) → X11 (微信) → Wayland → Ctrl+K 退出` 全链路，X11 `"Fcitx5 Input Window"` 在进入微信时 `IsViewable`，切回 Wayland 瞬间即变为 `IsUnMapped`，退出后无任何残留。

### fix(ior-desktop,opencoder)：新增原生 Rust DBus `StatusNotifierItem` 系统托盘唤醒，`launch`/`focus`/`state`/`tray` 毫秒级激活微信等托盘常驻应用（2026-12-17）

- **根因**：微信（`/usr/bin/wechat`）等 Linux 托盘常驻应用关闭主窗后会从 Wayland `zwlr_foreign_toplevel_manager_v1` 消失并退至系统托盘（`org.kde.StatusNotifierItem`）；重复执行 `wechat` 单实例进程无法唤醒托盘窗口，导致 `ior-desktop launch wechat` / `focus wechat` 无法前置主窗。
- **原生 Rust DBus 托盘模块（`tray_dbus.rs` + `tray.rs`）**：经 `dlopen("libgio-2.0.so.0")` 零子进程查询 `org.kde.StatusNotifierWatcher` 并调用 `StatusNotifierItem.Activate(0, 0)`（匹配 `Id`/`Title`/`ToolTip` 如 `wechat` / `微信`），新增 `ior-desktop tray [list|activate <query>] [--json]` 与 `call list_tray|activate_tray`（工具目录增至 35 项）。
- **全链路联动**：`ior-desktop state --json` 同步返回 `"tray"` 列表；`ior-desktop focus <q>` 在无可见窗口时自动回退唤醒匹配托盘应用；`ior-desktop launch <app>`（无文件/URL 参数）优先前置已开窗口或直接唤醒托盘常驻实例（不再傻等 7 秒）；同步更新 `oc_env.rs` 注册文档。
- **真机实测通过**：`ior-desktop launch wechat` 唤醒托盘微信耗时 **274 ms**（窗口已开时前置仅 **15 ms** 且不误触隐藏），`ior-desktop focus 微信` 耗时 **273 ms**；OpenCoder 在专属 `ior-desktop-ui` Env 中实测 `打开微信。` 一次即识别托盘驻留并激活微信主窗至前台（`active: true`）。

### refactor(ior-desktop)：纯 Rust 原生重写 Cua 对齐 Computer Use CLI（`crates/ior-desktop`），零第三方依赖、零 Python、原生 AT-SPI2 C-ABI（2026-12-17）

- **新增独立工作区 crate `crates/ior-desktop`**（27 个纯函数式 Rust 模块、0 `class`、0 外部 crate、单文件均 `<= 381` 行），完整替代原 27 个 C++/C/Python CLI 源码与测试文件：
  - **纯 Rust 原生 Wayland 客户端与输入**（`wl_ffi.rs` / `wl_display.rs` / `wl_windows.rs` / `wl_screen.rs` / `wl_pointer*.rs` / `wl_xkb.rs` / `wl_keyboard*.rs`）：直连 `libwayland-client` 与 `libxkbcommon`，完整实现 `zwlr_foreign_toplevel_manager_v1`、`zxdg_output_manager_v1`、`zwlr_virtual_pointer_manager_v1`、`zwp_virtual_keyboard_manager_v1`，支持 IME 安全的剪贴板粘贴（`wl-copy` `Stdio::null()` 防管道阻塞）与单会话持久化 `batch`。
  - **纯 Rust 原生 Linux AT-SPI2（零 Python 依赖）**（`a11y_ffi.rs` / `a11y_cache.rs` / `a11y.rs` / `a11y_cli.rs`）：经 `dlopen("libatspi.so.0")` 直接调用 AT-SPI2 C-ABI 与 `0600` 原子 JSON 引用缓存，查询耗时由原 Python `gi` 的 ~150 ms 降至 **13.1 ms**（>10× 提速），不再安装 `/usr/share/ior/ior_desktop_a11y*.py`。
  - **新增 Cua 风格 JSON 工具调用入口 `ior-desktop call <tool> '<json>'`**（`cua_call_map.rs` / `cua_call.rs`），支持将 `left_click`、`right_click`、`drag_path`、`scroll`（含 `delta_x`/`delta_y`）、`hotkey`、`type_text`、`get_screen_size`、`get_desktop_state`、`get_accessibility_tree`、`act`、`batch` 等 Cua JSON 调用直接映射到本地原语（工具目录增至 34 项，`doctor --json` 新增 `"runtime": "rust-native"` 与 `"atspi_native": true`）。
  - **Cairo 网格 / SoM 与多模态看屏**（`cairo_ffi.rs` / `cairo_grid.rs` / `vision.rs`）与 **构建迁移**：`crates/fcitx5-addon/cpp/CMakeLists.txt` 改为直接编装 `cargo build --release -p ior-desktop`（964 KB 二进制）；更新 `.github/workflows/ci.yml` 与 `oc_env.rs`（同步更新 `~/.opencoder/envs/ior-desktop-ui/cli.json`）。
  - **全量门禁与真机验收通过**：`cargo fmt` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` / `check_line_limits.sh` / 3 个 C++ 测试 / `test_macos_cabi_parity.py` 全绿；真机实测 `doctor --json`、`call get_screen_size`、`state --json --a11y`、GTK3 原生 Rust AT-SPI2（13.1 ms、`act` + `click --ref` + `call act` 3/3 + `set-text`）、单会话 11 步 `batch`（734 ms、`你好 Rust Cua 2026` + 精确 200×150 折线拖拽 + 3 步滚轮）及 `see --json` 全部通过。

### feat(opencoder,fcitx5)：参考 Cua (`cua-driver`) 演进 `ior-desktop` Computer Use CLI（`doctor`/`state`/`a11y`/`act`/`--som`/`batch`）并注册到专属 Env `ior-desktop-ui`（2026-12-17）

- **Cua 风格自检、桌面状态快照与工具自省（`ior_desktop_json.h` + `ior_desktop_meta.{h,cpp}`）**：
  - `doctor [--json]`：实测探测 Wayland 显示及 4 协议版本（`zwlr_foreign_toplevel_manager_v1`、`zwlr_virtual_pointer_manager_v1`、`zwp_virtual_keyboard_manager_v1`、`zxdg_output_manager_v1`）、`grim`/`wl-copy`/`wl-paste`/`opencoder`、AT-SPI2 总线及 `ior-desktop-ui` Env CLI 注册状态。
  - `state [--json] [--screenshot] [--grid] [--som] [--a11y]`：一次返回逻辑屏幕尺寸、当前前台窗口、窗口列表、可选截图与 AT-SPI 交互元素摘要；`list-tools [--json]` 与 `describe <tool> [--json]` 提供 33 项工具自省；`screen`/`windows`/`screenshot`/`see` 全面支持 `--json`（保留原 TSV 默认兼容）；`launch`/`open-url` 启动 GUI 应用时自动透传 `ACCESSIBILITY_ENABLED=1` / `GNOME_ACCESSIBILITY=1` / `GTK_A11Y=atspi`。
- **细粒度 Cua 输入原语与单会话持久化批量动作 `batch`（`ior_desktop_batch.{h,cpp}` + `ior_desktop_batch_parse.cpp` + `ior_desktop_pointer.cpp` + `ior_desktop_xkb.cpp` + `ior_desktop_keyboard.cpp`）**：
  - 补齐 `middle-click`、`triple-click`、`hotkey`、`drag-path x1,y1 x2,y2 ...` 与 `--json`；在零后台守护进程下，通过单次持久化 Wayland 虚拟指针+虚拟键盘会话实现 `batch --json <json-array|@file|->`，原生支持跨步按住 `mouse_down`/`mouse_up`/`key_down`/`key_up` 及多路径点折线 `drag_path`（兼容 `combo`/`key` 与 `points`/`path` 字段别名），会话退出或异常时强制释放所有已按住键防卡键。
  - 修复 `wl-copy` 子进程继承 `stdout`/`stderr` 管道 FD 导致调用方（如 OpenCoder bash 工具 `capture_output`）阻塞的问题，12 步含粘贴批量操作耗时由 15 s 超时降至 744 ms。
- **Linux AT-SPI2 无障碍树、后台语义直达与 Set-of-Marks 标号（`scripts/ior_desktop_a11y{_core,}.py` + `ior_desktop_a11y.{h,cpp}` + `ior_desktop_grid.cpp` + `ior_desktop_vision.cpp`）**：
  - 纯函数式（0 `class`）AT-SPI2 辅助模块安装至 `/usr/share/ior/`，提供 `a11y tree|find|act|set-text` 与 `act <ref>`：BFS 枚举交互控件并分配 `e1..eN`、精准区分 `screen` vs `window-relative` 坐标空间、以 `0600` 原子缓存 `/tmp/ior-desktop-refs-<uid>.json`，支持经 `Atspi.Action.do_action` / `EditableText` 后台直达操作（不移动鼠标指针、不抢焦点）。
  - Cairo `drawSomBoxesOnPng` 为可信 `screen` 坐标元素叠加洋红 Set-of-Marks 边框与 `[eN]` 角标，`screenshot --som`、`see --som` 与 `click --ref eN`（`window-relative` 自动路由后台 `act`）全线贯通。
- **OpenCoder 专属 Env 注册升级与真机全链路闭环验收**：
  - `oc_env.rs` / `desktop_ctx.rs` 将完整 Cua 对齐 `ior-desktop` CLI 规范同步注册至 `~/.opencoder/envs/ior-desktop-ui/cli.json`（`enabled: true`、`inject_to: ["all"]`，3344 字符），并在专属工作区同步 `AGENTS.md`（全局与其他代码仓库保持 `effective Env: none`）。
  - 新增 `scripts/tests/test_ior_desktop_a11y.py` 并扩展 `ior_desktop_test.cpp` 与 `opencoder/tests.rs`；全量 Rust / C++ / Python / 行数 / C ABI 门禁全绿；真机实测 `doctor --json`、AT-SPI2 后台 `act`/`set-text`/`click --ref`、单会话 12 步 `batch`（744 ms，精确 200×150 折线拖拽 + `key_down ctrl` 全选）及无 `--prompt-file` 下 OpenCoder 在 `ior-desktop-ui` Env 中准确规划 3 类 Cua 场景命令全部通过。

### feat(opencoder)：新增场景专属 OpenCoder Env（`ior-desktop-ui`）并原生注册 `ior-desktop` CLI（2026-12-16）

- **场景专属 Env 隔离（不影响全局与其他代码仓库）**：新增 [oc_env.rs](crates/ior-ffi/src/opencoder/oc_env.rs)，默认空 `opencoder.workdir` 指向专属语音 UI 工作区（Linux `~/.local/share/fcitx5/ior/opencoder-ui`，macOS `~/Library/Application Support/ior/opencoder-ui`），通过 `.opencoder/config.json` 的 `project.env = "ior-desktop-ui"` 仅在本场景激活专属 Env（全局 `active_env` 与其他仓库保持 `none`）。
- **原生 CLI 注册与无头技能关闭**：`Ctrl+K` 启动时幂等创建/同步 `~/.opencoder/envs/ior-desktop-ui/`：
  - `cli.json`：原生注册 `ior-desktop`（`enabled: true`、`inject_to: ["all"]`），向主代理及所有子代理直接注入完整截屏看图（`see`/`screenshot`/`screen`）、获取点击坐标、鼠标点击/拖拽滑动/滚轮、快捷键/文本输入与前台窗口控制手册。
  - `skills.json`：仅在此专属 Env 内关闭 `chrome-headless`（`enabled: false`），杜绝无头浏览器替代前台可见 UI；`config.json` 保留空对象以无缝继承全局模型与 Provider 配置，且重复运行保留用户对 `config.json`/`skills.json` 的手工定制。
  - 专属工作区同时写入 `AGENTS.md`，强化「`windows`/`focus` → `see` 定位坐标 → `click`/`type`/`scroll`/`drag` → `see` 核验」Computer Use 闭环。
- **真机实测通过**：经已安装 `libior_engine.so` 实测自动生成全部 Env 与工作区文件；`opencoder config env` 验证专属工作区为 `effective Env: ior-desktop-ui` 而 `/home/m/ior` 仍为 `none`；`opencoder config show` 验证 `cli.ior-desktop.enabled = true`、`inject_to = ["parent","explore","build"]`、`skills.chrome-headless.enabled = false`；不传 `--prompt-file` 直接运行 `opencoder run --workdir ~/.local/share/fcitx5/ior/opencoder-ui` 即准确掌握 `ior-desktop see` 截屏定位坐标与 `click`/`scroll`/`wait` 全流程。

### feat(opencoder,fcitx5)：补齐 `ior-desktop` Wayland 原生 Computer Use CLI（点击/拖拽滑动/滚轮/快捷键/输入）与多模态视觉看屏定位 `see`（2026-12-16）

- **Wayland 原生虚拟输入与逻辑坐标体系**（纯 C/C++ 无守护进程、无需 root/uinput，`wlr_virtual_input_v1.{h,c}` + `ior_desktop_screen.cpp` + `ior_desktop_pointer.cpp` + `ior_desktop_xkb.cpp` + `ior_desktop_keyboard.cpp`）：
  - `screen`：经 `zxdg_output_manager_v1`（及 `wl_output` 兜底）探测逻辑桌面坐标系（例如 1.5× 缩放下 `2880x1920 → 1920x1280`），确保截屏像素坐标与指针绝对坐标 1:1 对齐。
  - `move` / `click` / `right-click` / `double-click` / `drag`（别名 `swipe`）/ `scroll`：基于 `zwlr_virtual_pointer_manager_v1` 实现逻辑绝对移动、左/中/右键单击与多击、平滑插值拖拽/滑动以及四方向滚轮滚动（支持 `--at x y` 定位后再滚）。
  - `key` / `type` / `clipboard` / `wait`：基于 `zwp_virtual_keyboard_manager_v1` + `xkbcommon` 实现组合快捷键（如 `ctrl+l`、`ctrl+shift+t`、`alt+Left`、`Return`、`Page_Down`）；`type` 默认走 `wl-copy` + 终端自适应 `ctrl+shift+v` / GUI `ctrl+v` 粘贴，彻底避开中文输入法拼音预编辑拦截且同时支持中英文/URL（密码框等场景可 `--keys` 强制逐键输入），支持 `--enter` 自动回车提交。
- **1:1 逻辑截屏网格叠加与多模态看屏理解（`ior_desktop_grid.cpp` + `ior_desktop_vision.cpp`）**：
  - `screenshot [--grid] [--region x,y,w,h] [--out path]`：通过 `grim -s 1` 截取 1:1 逻辑分辨率 PNG，`--grid` 使用 Cairo 绘制 100px/200px 逻辑坐标标尺与 400px 内部交叉锚点。
  - `see [--no-grid] [--region x,y,w,h] [--image path] [--model m] [--keep-image] [question]`：默认截取带坐标网格的实时桌面图并附带逻辑屏幕尺寸与活动窗口列表，调用已配置的多模态模型（经 `opencoder run --image`，可用 `IOR_VISION_MODEL` 或 `--model` 覆盖）输出当前 UI 状态及可直接用于 `ior-desktop click <x> <y>` 的精确中心坐标，并在完成后自动清理临时图片与临时会话。
- **OpenCoder 启动提示与双端测试**：`desktop_ctx.rs` 启动时自动探测并注入逻辑屏幕坐标系与完整「`see` 观察 → `click`/`type`/`scroll`/`drag`/`key` 操作 → `see` 核验」Computer Use CLI 指引；新增 `ior_desktop_test.cpp` 与 Rust 启动提示单测。
- **真机闭环实测通过**：在 Wayfire 0.11（`1920x1280`，`scale=1.50`）原生 Wayland GTK3 验证窗中，由 `ior-desktop see` 一次性精确定位 4 个控件坐标并自动执行 `click`（1 次命中）、`type 'hello-wl '` + `type --enter '中文测试'`（中文输入法活跃下完整输入并触发回车）、`key ctrl+a`、`scroll down/up`（`vadj 0→323.5→202.2`）与 `drag`（精确 `200px` 平滑 9 步拖拽），全部真机断言 100% 通过。

### fix(opencoder,fcitx5)：新增 `ior-desktop` 前台窗口桥接并在启动时向 OpenCoder 注入实时图形桌面 UI 环境（2026-12-16）

- **根因**：`opencoder` 的 bash 工具子进程监管会在命令/会话退出时回收所有后代进程（即使带 `setsid`），导致直接运行 `setsid firefox ... &` 启动的 Firefox 窗口在退出后立即被杀；Wayland（Wayfire）下 `xdotool`/`wmctrl` 无法枚举或激活原生 Wayland 窗口（或还原最小化窗口）；且此前仅在首轮用户消息中附带静态提示、未在启动时通过 `--prompt-file` 系统提示明确告知 OpenCoder 当前处于实时图形桌面 UI 环境。
- **新增 `/usr/bin/ior-desktop`**（零第三方依赖纯 C/C++，`wlr_foreign_toplevel_v1.{h,c}` + `ior_desktop_wl.{h,cpp}` + `ior_desktop.cpp`，由 `CMakeLists.txt` 随 `libior.so` 一并构建安装）：
  - `launch` / `open-url`：通过 `systemd-run --user --no-block --collect` 将 GUI 应用交由 `systemd --user` 独立托管，彻底脱离 `opencoder` 进程监管，并自动轮询等待窗口映射后经 `zwlr_foreign_toplevel_manager_v1` 解除最小化并 `activate(wl_seat)` 置顶到当前前台 UI。
  - `windows` / `focus` / `minimize` / `maximize` / `unmaximize` / `fullscreen` / `close`：统一枚举与控制 Wayland 原生及 XWayland 窗口。
- **启动即注入实时图形桌面 UI 系统提示（`desktop_ctx.rs` + `exec_loop.rs` + `runner.rs`）**：
  - `Ctrl+K` 启动会话时即刻探测当前图形会话（OS、`XDG_SESSION_TYPE`、`XDG_CURRENT_DESKTOP`、`WAYLAND_DISPLAY`、`DISPLAY`）、可用 UI 工具（`ior-desktop` / `wl-copy` / `grim` / `xdotool` / `m0-*-launch` 等）及实时窗口快照（`ior-desktop windows`，300 ms 超时保护），写入 `0600` 临时 `--prompt-file` 透传给该会话的每一轮 `opencoder run`（若用户配置了 `opencoder.system_prompt` 则追加于后，永不丢失 UI 环境声明；临时文件随退出自动清理）。
  - 明确告知 OpenCoder 当前正运行在用户实时图形桌面 UI 环境（非无头终端），严禁以 `chrome-headless`/`--headless` 或裸 `setsid`/`nohup` 替代可见桌面操作，并由 `desktop_ctx::ensure_desktop_env` 自动补齐缺失的 `XDG_RUNTIME_DIR` / `DBUS_SESSION_BUS_ADDRESS` / `WAYLAND_DISPLAY` / `MOZ_ENABLE_WAYLAND` / `XDG_SESSION_TYPE`。
- **实测验收**：真机通过 `opencoder run --prompt-file` 连续两轮实测「打开火狐浏览器，进入GitHub页面」与环境自述：首轮直接执行 `ior-desktop open-url --browser firefox https://github.com` 并以 `ior-desktop windows` 确认 `firefox_firefox` 前台 `active,maximized`，退出 3 秒后仍归属 `systemd --user`（`PPID=2125`）存活并显示 `GitHub — Mozilla Firefox`；次轮续接同一 `-s <session>` 准确确认处于 Linux Wayland（`m0-wayfire`）实时图形桌面 UI 环境；最小化后 `ior-desktop focus firefox` 立即还原并置顶前台。

### feat(opencoder,voice,fcitx5)：新增 `Ctrl+K` 持续语音控制 OpenCoder CLI（VAD 断句 + 会话上下文保活 + `steer` 强制补充）（2026-12-16）

- **`[opencoder]` 配置与零依赖能量 VAD 断句**：
  - `ior-config` 新增顶层 `[opencoder]` 配置节（默认 `enabled = true`、`hotkey = "ctrl+k"`、`command = "opencoder"`、`workdir = ""`→`$HOME`、`silence_ms = 1500`、`vad_threshold = 450`、`min_speech_ms = 300`、`max_utterance_ms = 30000`、`timeout_ms = 180000`、`notify = true`，及可选 `model`/`agent`/`system_prompt`）。
  - `voice::vad` 新增纯函数式 20 ms 帧 RMS + 自适应噪声底 + 300 ms pre-roll 语音端点检测器，支持静默自动断句、`Enter` 提前刷新与 `Esc` 丢弃当前话语。
- **持续 OpenCoder 会话上下文管理与运行中 `steer` 强制提交**：
  - `ior-ffi::opencoder` 实现三阶段并发管线（`ior-oc-capture` 持续采集+可选 live 预览 / `ior-oc-asr` 并发最终转写+个人词库纠偏 / `ior-oc-exec` 执行器）：首轮注入 Linux 桌面语音控制与 GUI 应用 `setsid` 脱离指引并提取 `[session <ID>]`，后续各轮通过 `-s <session_id>` 复用同一上下文。
  - 执行中识别到真实补充指令时，立即向在途 `opencoder run` 发送优雅 `SIGINT` 落盘当前轮并回收 `session_id`，随即携带 `[补充指令 / Steer]` 前缀强制提交转向；空白噪声不会打断正在执行的任务；runner 带管道排空宽限避免被打开的 GUI 子进程继承 FD 阻塞。
  - `host_panel::reset` 失焦保活（打开 App 切窗口不中断 `Ctrl+K` 会话）；`Esc` 仅中断当前话语/任务并保留上下文；再次按 `Ctrl+K` 立即停录、终止进程组、清空上下文回到空态。
- **双端浮窗、桌面通知兜底与 C ABI v3 纯增补**：
  - `ior_engine.h` / `ffi_opencoder.rs` 增补 18 个 `ior_engine_opencoder_*` C ABI 符号；Linux fcitx5（`voice_panel.cpp` / `ioraddon.cpp`）与 macOS IMK（`VoicePanelBuilder.swift` / `IorEngineHost.swift`）同步渲染 OpenCoder 监听/说话/识别/执行/出错浮窗，Linux 侧另配 `notify-send` 原地覆写通知兜底失焦场景。

### feat(lexicon,voice,ui)：统一个人词库、现代词库扩容、多渠道录词与语音 ASR/LLM 语义理解全链路交付（2026-12-12）

- **统一个人词库底座（可查看 / 可原地修改含改名 / 双端实时生效）**：
  - 新增 `engine-core::{lexicon, lexicon_store, annotator, lexicon_import}`：结构化免衰减个人词条（词形、自动多音字注音、语音误听别名、标签、词义说明、优先级/置顶/常驻润色、拼音/ASR/LLM 作用域），确定性 `# ior lexicon v1` TSV 持久化（按 `term` 升序、字段内排序去重，适合 Git/Syncthing/iCloud 同步）。
  - 接入 `engine-core` 拼音全拼/双拼/简拼/模糊音/中英混排候选与整句 Beam Search（突破 6 音节专名截断）；`ior-ffi` 实现 `0600` 原子落盘 + D-Bus 显式重载与 250 ms `mtime`/size 自动热同步，零重启即刻生效。
- **现代公共词库扩容、可插拔领域词包与导入转换器**：
  - 接入 `[dict]` 配置节与运行时多层 `.ior` 叠加（`Dictionary::from_ior_layers`）；基于合规开源 `rime-ice` 重构 `data/dicts/core.ior`（608,480 keys / 689,480 词条，57 ms 冷加载，208/210 现代词探针命中）；新增 MIT 合规领域词包 `domain-it-ai.ior` / `domain-office.ior` 并重训 `core.gram`（6.43 MiB，现代整句字准确率 98.0%）；支持 TSV / Rime `.dict.yaml` / 纯文本词单自动注音导入与 dry-run 预览。
- **多渠道快捷录词、M3 整句造词收口与本地语料掘词**：
  - 新增 `dict-tools lex`（`scripts/ior-lex`）全套终端录词与 D-Bus 热重载触发；新增快捷录词热键（`[dict].quick_add_hotkey = "ctrl+alt+w"`）、候选窗一键固定转正（`pin_mode`）与 `ior-settings --quick-add` 弹窗。
  - 收口 M3 整句自动造词过滤（2–8 字纯中文、抑制回退噪声、跳过静态首候选）与 `user_dict::recommend_promotions` 高频未登录词推荐；新增离线隐私优先个人语料掘词工具 `scripts/ior-mine`（自动剔除密钥/Token/凭证行，可选内网 LLM 补全释义）。
- **语音 ASR 引擎感知热词 + 纯 Rust 确定性同音/模糊音/别名纠偏**：
  - `[asr].hotwords_mode`（默认 `auto`）对 Fun-ASR 透传 `hotwords` 且实测严禁向 Qwen3-ASR `prompt` 塞词防回显（结论入档 `docs/ASR-MODEL-EVAL.md`）；本地 `sherpa-onnx` 对 Transducer 导出 `0600` 热词文件、对 SenseVoice CTC 优雅降级。
  - 新增 `engine-core::voice_correct`（L1 显式别名最长匹配 + L2 8 规则模糊音滑窗 + 静态词边界防误伤门禁），单句 `< 1 ms`，经不可变 `Arc<VoiceLexiconSnapshot>` 无锁热更新同时覆盖 live 预览与 final 最终转写。
- **语音 LLM 润色 Lexicon-RAG 语义理解与隐私优先纠错反哺**：
  - 新增 `engine-core::lexicon_rag`（三路倒排 Top-K 召回，1000 词 `< 2 ms`）与 `llm::prompt::build_system_prompt_with_lexicon`（防幻觉指令 + `{{LEXICON}}` 占位符 + live `PromptCache` 提升 KV-cache 命中）；`node04`（`Qwen3.8-27B`）实测专词召回 **38/38 (100.0%)**、语义消歧 **10/10**、负样本幻觉 **0/10 (0%)**、Δp95 **+115.6 ms**（归档 `docs/LEXICON-RAG-EVAL.md`）。
  - 新增 `lexicon::register_misheard`、`dict-tools lex alias`、`ior-settings --fix-voice` 与 RAM-only `last_committed`（失焦即清、零音频/历史落盘），验通「登记误听 → 零重启热生效 → 下轮语音即刻纠偏与润色理解」闭环。
- **Linux / macOS 双端 UI 100% 对齐与跨设备三向安全合并/无凭证备份**：
  - Linux `ior-settings` 新增「个人词库与词包」侧边栏管理页（纯函数拆分 `ior_lexicon_page.py` / `ior_lexicon_dialogs.py` / `ior_lexicon_io_dialogs.py`）；macOS `PreferencesWindow.swift` 升级为 `NSTabView` 双标签设置窗（纯函数拆分 `LexiconBridge.swift` / `LexiconSheets.swift` / `LexiconPreferencesView.swift`），新增 `scripts/tests/test_macos_cabi_parity.py` 校验 65 个 C ABI 符号 100% 匹配。
  - 新增 `engine-core::lexicon::merge_three_way` 与 `dict-tools lex merge / backup / restore`（`# ior-backup v1` `0600` 归档，强制剥离所有 `api_key`/Token/URL 凭证）。
- **全链路门禁与实测验收（2026-12-12）**：`cargo fmt` / `clippy -D warnings` / `cargo test --workspace`（638 passed）/ `check_line_limits.sh` / `ior-bench --release`（100k 编译 95.1 ms、查询 P99 0.425 µs）/ CMake `libior.so` 构建 / 全部 Python 单测与 macOS C ABI 校验 / `voice-doctor.sh --full`（42/42 PASS 含个人词库拼音+语音确定性纠偏+node04 真实 LLM 润色+负样本零误改，0 failing）全绿。

### fix(voice)：语音交互深度审查收口（去 ASR 自回喂重复环、自动停录/取消/流式收口、C++ 面板修复、默认对齐 node02 ASR + node04 Qwen3.8-27B）与全量真机 E2E 通过

- **现网 Qwen3-ASR 重复幻觉根治**：在现网 `node02`（vLLM 0.31 + `Qwen/Qwen3-ASR-1.7B`）
  实测发现，live 2 s 切片切在词中时把自身部分转写回喂为 `prompt` 会触发 Qwen3-ASR
  回声循环（18 s→22 s→26 s 字数膨胀 2×–3×），且 ≤30 s 最终轮复用该 live `transcript`
  会直接污染上屏文本。现 `live.rs` 的 live 轮与最终全量轮一律不回喂自身部分转写；
  `voice.context_chars` schema 保留兼容（`0..=2000`），默认改为 `0`。
- **并发与状态机收口（含评审遗留 5 项）**：
  - `max_duration_ms` 自动停录 / 录音器 EOF 后 worker 立即置 `stop_recording()` 并发
    `VoiceEvent::Finalizing` → `poll()` 将相位从 1 迁到 2（UI 切「整理中…」、屏蔽迟到
    live `Answer` 与 `ctrl+1`）；`final_answer_stream` 同时监听 `!signals.polish()`，
    竞态解除润色时立即中止流并上屏原文。
  - `net::http` 新增 `post_until`（≤200 ms 轮询取消）并统一错误前缀为 `http ...`；
    `voice::asr::transcribe_with_prompt_and_cancel` 接入 live/最终 ASR；finish / cancel /
    解除润色立即中断在途 live ASR 与 LLM 流且不记噪声日志；`LiveThreads::push` 随手回收已退出句柄。
  - `llm::client::complete_stream` 收到 `data: [DONE]` 立即停读，不再空等连接关闭或超时。
- **C++ 薄壳修复**（`ioraddon.cpp` / `voice_keys.cpp`）：`pollVoice()` 先调 `ior_engine_voice_poll`
  再采样文本消除 50 ms 渲染滞后并在提交时清空缓存；语音态清候选列表与空 aux 避免残留；
  `showHint()` 定时器不擦除语音 aux；含 Shift 的语音热键标记 `shiftUsed_` 防误切中英；
  `hotkey press` 日志先于 `pollVoice()` 保持因果序。
- **配置默认对齐现网 node02 + node04**：`Asr::default().timeout_ms` 改为 `15000`，
  `schema/llm.rs` 允许 `asr.language = ""`（与文档一致）；`Llm::default()` 改为
  `http://node04:8081/v1/chat/completions` / `Qwen3.8-27B` / `timeout_ms = 30000` /
  `disable_thinking = true`（实测 node04 2080 Ti IQ4_XS 关思考 0.36–1.11 s，开思考 5.86 s）。
- **验证（2026-12-09）**：`cargo fmt` / `clippy -D warnings` / `check_line_limits.sh` /
  `cargo test --workspace`（525 passed）；CMake 构建并安装、重启 `fcitx5` 后
  `voice-doctor.sh --full` 0 failing（修复直连内网绕过环境代理）；宿主直驱
  `voice_cabi_driver.py`（新增整理态流式预览 `final_polish_streaming_preview`）：4 句语料
  39 PASS（关键词 6/6）+ 43 s 长录音 34 PASS；真机 GUI E2E（C01–C20 + D01/D02 +
  terminator-rust XIM T0–T2，修 `C20` 空输入框、`C03` 3.1 s、`T0–T2` Immediate 呈现模式）
  **27 PASS / 0 failed**，配置已恢复（详情见 `docs/VOICE-E2E-V3.md`）。

### feat(node04)：ior-asr-ctl 增 ensure + cron 看门狗；部署脚本 --min-free-mib / --ctl-only

- **一句话**：node04 没有 systemd，vLLM 崩溃后没人拉起（排障记录：收到无法
  解码的音频会 `EngineDeadError` 退出）。`ior-asr-ctl` 新增 `ensure`，由
  `/etc/cron.d/ior-asr-watchdog` 每分钟以 root 调用：**在运行 → 不动；有维护
  标记（上次是 `stop`）→ 不拉起；距上次 `start` < 300 s → 退避；GPU 0 空闲
  显存 < `MIN_FREE_MIB`（默认 12000）→ 不拉起；否则 `start`**（时间戳先写再
  发射，启动失败也退避；`nvidia-smi` 取不到显存视为未知不拦）。`stop` 置维护
  标记，`start` / `restart` 清除。
- **部署脚本**：`--min-free-mib N` 写入 env；`restart` 前显存预检（只告警）；
  新增 `--ctl-only`——只更新 env / ctl / cron，不重启不冒烟（GPU 被占时先把
  看门狗装上）；cron 未运行时 WARN；ctl 重入改用安装路径（cron 全路径 / sudo
  裸名 / 符号调用一致）；TIP 的 `[llm.asr]` 改为 `[asr]`。
- **验证**：新增 `scripts/tests/deploy_asr_node04_test.sh`——从部署脚本原样抽出
  heredoc（远程脚本 `bash -n`、ctl `sh -n`、cron 字段 / 无 `%`），用假
  start-stop-daemon / nvidia-smi 跑 ensure 五分支、维护标记、退避、
  `MIN_FREE_MIB` 透传、经 PATH 裸名重入，用假 ssh 跑本地段 `--ctl-only`
  隐含项与 `--min-free-mib` 校验；dash / bash / sh 各 43 项全过。node04 真机
  dry-run（零写入）：`ensure` → `skip (gpu free 6781 MiB < min 12000 MiB)`，
  旧 env 无 `MIN_FREE_MIB` 走默认值。
- **现网状态（2026-12-08）**：ASR 在 node02（`ior-asr.service`，vLLM 0.31），
  node04 跑 llama.cpp 润色（15.2 GB 占卡，空闲 6.8 GB < 12000）；node04 上仍是
  旧 ctl（无 ensure）、未装 cron——看门狗**已就绪、未部署**，且 node04 兼作
  LLM 主机期间不建议装 cron（llama-server 重启窗口会被 ensure 抢显存，见
  docs/NODE04-DEPLOY.md「运维」）。低显存组合（`GPU_UTIL=0.5` +
  `--max-model-len 8192`，11.0 GB）已在 node04 env、实测见 ASR 选型评估。
- **文档**：docs/NODE04-DEPLOY.md 运维（看门狗五分支、`--ctl-only`、共享 GPU
  注意、桩测试）与排障（看门狗没拉起按 skip 原因排查）；选项表补
  `--min-free-mib` / `--ctl-only` 与 `--gpu-util` 覆写 env 的提醒。

### feat(voice)!：语音热键改为开关式 + ctrl+1 润色开关；ASR 升为顶层 [asr]、api_key 直写鉴权

- **交互重构**：语音热键从「按住说话」改为**开关式（toggle）**——状态机仍是
  0 idle / 1 recording / 2 finalizing / 3 error，只有触发方式变化：
  `ctrl+grave`（可配）在 0/3 态按下开始录音（3 态同时清错），1 态再按一次
  **结束**并跑最终轮（全量最终 ASR → 已开启润色则一轮润色 → 上屏），2 态
  按下取消；**松开不再结束录音**，50ms release 宽限只剩一个用途：吞掉 X11
  自动重复的 release+press 对，到期只清「热键物理按下」标志。录音中
  `ctrl+1`（`voice.polish_hotkey`，`"none"` 关闭）开关润色：开启后每个 live
  轮在实时转写之外**额外发一次**润色请求（一条 system prompt + 当前转写，
  无历史、无上下文），再按一次关闭并清润色预览；润色是持续模式，直到再按
  一次或会话结束。**不按 ctrl+1 就绝不调用 LLM**，原文直接上屏；`ctrl+1`
  在 1 态之外原样透传给应用（不抢应用快捷键）；`llm.enabled = false` 时
  ctrl+1 无效、面板无润色提示。Esc / 失焦取消不上屏；`max_duration_ms` 到点
  仍自动结束并上屏（安全阀）。最终轮对**完整**录音重转写（live 只看尾部
  30s，长录音不丢开头），2 态面板显示「整理中…」。`voice.live = false` 时
  无预览，ctrl+1 只为最终轮预置润色。journal 锚点（stderr，前缀
  `ior: voice: `）：`hotkey press (state 0 -> 1)` / `(1 -> 2)` / `(2 -> 0)` /
  `(3 -> 1)`、`polish (state 1 -> armed=1|0)`、`poll (state 2 -> 0)` /
  `(1 -> 0)`；旧锚点 `hotkey release (state 1 -> 2)` 不再存在。
- **破坏性配置迁移**：
  - `[llm.asr]` **弃用** → 顶层 `[asr]`（`protocol` / `endpoint` / `model` /
    `api_key` / `api_key_env` / `language` / `timeout_ms`）。旧表仍解析并
    合并进 `[asr]`，告警 `llm.asr is deprecated; use [asr] (top-level [asr]
    wins)`，顶层键优先；旧表值非法会丢弃整个 `[llm]`（按节恢复以首段路径
    为键），顶层 `[asr]` 坏了只丢 `[asr]`。
  - `llm.live`、`llm.surrounding_chars` **移除**（残留只告警）：自动 live
    润色由 ctrl+1 取代；光标上下文**完全不再进 prompt**（`voice_start`
    ABI 仍收 surrounding/cursor 但忽略，C++ 壳传 nullptr/0）。
  - `voice.context_chars` 只喂 ASR decoder prompt，不再给 LLM。
  - `[asr]` / `[llm]` 新增 `protocol`（目前仅 `openai`，非法值报
    `expected one of "openai"`）与 `api_key`（去空白后非空即用，优先于
    `api_key_env`；只放用户本地 config.toml，建议 chmod 600，不入库、不
    回显——Debug 输出脱敏，`voice-doctor.sh` 只报已设/未设）。鉴权优先级
    `api_key` > `api_key_env` > 无 Authorization 头。端点仅 `http://`
    （无 TLS，`net` 零依赖），直连 `https://api.openai.com` 本批不支持。
    配置在引擎创建时冻结，改完需重启 fcitx5。
  - `[voice]` 新增 `polish_hotkey`（默认 `"ctrl+1"`）；`[llm]` 的 endpoint /
    model / `timeout_ms`（15000）/ `max_tokens`（1024）默认值不变；
    `system_prompt` 留空用内置**润色**提示词（去口语词/重复、理顺标点、
    不作答、不臆造、只输出文本）。
- **C ABI v3（纯追加，符号 34 → 39，语音族 12 → 17）**：
  `ior_engine_voice_polish_hotkey_keysym` / `_mods` / `_name`（润色不可用时
  keysym/mods 返回 0：llm 关、voice 关或 `polish_hotkey = "none"`）、
  `ior_engine_voice_polish(engine)`（切换，返回新的 armed 标志 0/1；1 态之外
  为空操作、返回当前标志）、`ior_engine_voice_polish_armed(engine)`。
  `ior_engine_voice_start(engine, surrounding, cursor)` 签名不变但忽略后两个
  参数。
- **C++ 薄壳**：语音按键处理拆到新源文件 `voice_keys.cpp`（`handleVoiceHotkey`
  / `handleVoicePolishKey` / release 宽限到期），`ioraddon.cpp` 保留 poll/UI/
  定时器，`CMakeLists.txt` 列入新文件；`voiceHotkeyDown_` 跨 `reset()` 保留
  （吞掉被中止按住的自动重复）；`voicePolishKeyDown_` + release 后 50ms 窗口
  吞掉 ctrl+1 自动重复（按住不会切两次）。面板：录音态 preedit = 润色结果
  （已开启且有）否则原文转写，aux =「再按 `` ctrl+` `` 上屏 · ctrl+1 润色 ·
  Esc 取消」（润色可用时）/「再按 `` ctrl+` `` 上屏 · ctrl+1 取消润色 ·
  Esc 取消」（已开启）/「再按 `` ctrl+` `` 上屏 · Esc 取消」（无润色热键）；
  整理态 preedit/aux「整理中…」（流式润色到达后替换 preedit）；润色失败则
  清空预览、上屏原文转写。
- **健壮性（2026-12-08 评审修正 + 复评）**：`net::http` 每个请求有整体
  deadline（连接 + 头 + 响应体一起计 `timeout_ms`，读等待 ≤200 ms 以便
  `should_stop` 取消），响应体截断（chunked / Content-Length 不完整、坏
  chunk）一律报错而非当作完整；`llm` 流缺 `[DONE]` 报「`llm stream ended
  before [DONE]`」，半截润色绝不上屏。live 线程全部入册、worker 返回前
  join（库卸载时无遗留线程），worker 意外退出 → 错误态「voice worker
  exited unexpectedly」；live 轮 ASR 失败不触发润色（不润色旧转写）；live
  `Answer` 只在录音态采纳，最终轮改发 `FinalAnswer`、整理态流式润色照常
  替换「整理中…」预览；`take_text` 严格一次性（未就绪也返回引擎持有的空
  串缓冲，指针生命周期与真实结果一致）；`ior_engine_voice_polish` 1 态
  之外为空操作并返回当前 armed 值；`[asr] language` 为空或 `auto` 时不带
  该字段（vLLM 对 `auto` 回 400），`{` 开头的非 JSON 文本当纯文本；HTTP
  200 却带 `error` 信封（OpenAI `{"error":…}` / vLLM
  `{"object":"error"}`）按失败处理并报 `asr http 200 error envelope: …`，
  不会被当成转写上屏（启发式取舍：口述内容本身是错误对象时也按失败处理，
  代码注释已写明）；`ior-config` 的 `Asr`/`Llm` 手写 Debug 只打印
  `<set>`/`<unset>`（密钥不进 journal），`net::http::Post` 手写 Debug 只
  打印头名与 body 长度（`Authorization` 值不进输出），`engine.full_width`
  随 `to_table` 往返。README / `docs/NODE04-DEPLOY.md` /
  `docs/VOICE-E2E-V3.md` / `voice_cabi_driver.py` / `voice-doctor.sh` 的
  默认端点改为现网（ASR node02:8000、LLM node04 llama.cpp:8081）；README /
  `docs/NODE04-DEPLOY.md` / E2E 文档删去无仓内依据的
  「llama-server 忽略模型 id」表述。
- 测试：`ior-config`（ApiProtocol 往返、api_key 空/优先级、protocol 非法、
  顶层 `[asr]`、`[llm.asr]` 弃用告警、移除键告警、to_table 键数 voice 10 /
  asr 7 / llm 10、known-sections 串、Debug 脱敏、full_width 往返）、`net`
  bearer 优先级 + 截断 / deadline / `should_stop` + Post Debug 脱敏、`llm`
  prompt + 缺 `[DONE]`、
  `voice` `language=auto` 省略，addon settings/session/worker/live/
  `ffi_voice_polish` + take_text 一次性 / polish 返回 armed / poll 忽略 live
  Answer / ASR 失败不润色；验证记录（fmt/clippy/
  test、行数门禁、cmake 构建、voice-doctor、真机 E2E）见批次记录
  `features/changelog/2026-12-07/voice-toggle-polish-openai-config.md`，
  **真机 E2E 待跑**。

### docs(voice)：ASR 选型评估——保留 Qwen3-ASR-1.7B，Fun-ASR-Nano 备选；新增 CER 基准脚本

- `docs/ASR-MODEL-EVAL.md`：node04（RTX 2080 Ti，vLLM 0.24.0+cu129）上用
  AISHELL-1 test 200 条对比 Qwen3-ASR-1.7B / Fun-ASR-Nano-2512 /
  GLM-ASR-Nano-2512：CER 1.29% / 2.75%（去数字 1.16% / 1.42%）/ 5.67%，
  avg 延迟 0.117 / 0.315 / 0.223 s；Qwen 以 `GPU_UTIL=0.5` +
  `--max-model-len 8192` 可从 18.8 GB 降到 11.0 GB 且转写逐条相同。Fun-ASR
  只认 `hotwords`（Turing 必须 fp32，fp16 请求不终止），GLM 两者皆忽略。
- `scripts/asr_cer_bench.py`：对 OpenAI 兼容转写端点跑 manifest 并输出
  raw / 去数字 CER（仅标准库，zhconv 可选）。
- 客户端已知问题（未改）：Qwen3-ASR 的 `prompt` 是「已解码文本」语义——
  prompt 多出的文本会被原样输出；按住 >30 s 时最终 prompt 只是尾部 30 s
  假设，最终转写退化（67 s 拼接 CER 2.38% → 8.33%）。
- 现网配置未改动。

### feat(voice)!: 按住热键 = 一个 LLM 会话；C ABI v2→v3；新增 net crate

- **交互重构**：语音输入只保留「按住说话」——按住 `ctrl+grave`（可配）即一个
  LLM 会话：按下开始采集，录音期间实时预览**累计转写 + 当前最佳回答**
  （live 轮：trailing 30s 远端重转写 → 累计转写 → 一轮 chat-completions，
  同一时刻最多一个 live 请求，超时 `min(timeout_ms, max(live_interval_ms*3,
  2000))`，失败只记 journal 并保留上一条回答）；松开跑最终 ASR + 最终 LLM
  轮并把最佳文本一次性上屏（最终 LLM 失败降级为原文转写）；Esc、失焦、
  `reset()` 或 finalizing 期间再按热键都取消整个会话。**零持久化**：无转写
  历史、不写用户词典、不落文件（`context::remember` 与跨会话历史一并删除）。
- **C ABI v3（破坏性，仅语音族）**：新增 `ior_engine_voice_start(engine,
  surrounding, cursor)`、`ior_engine_voice_finish`、
  `ior_engine_voice_transcript_text`；删除 `voice_toggle` / `voice_stop` /
  `voice_hotkey_mode`；`ior_engine_abi_version()` → 3（符号总数仍 34）。
  `partial_text` 改为当前最佳回答（面板 preedit），`transcript_text` 为原始
  转写（面板 aux），均仅显示、不上屏。状态码 0 idle / 1 recording /
  2 finalizing / 3 error。
- **配置**：`[voice]` 删除 `hotkey_mode` / `release_action`（残留改为
  unknown-key 告警），`context_chars` 默认 200（会话内累计转写尾部作远端
  ASR prompt）；`[llm]` 默认开启并新增 `timeout_ms`（100..=600000）、
  `max_tokens`（16..=8192）、`live`、`surrounding_chars`（0..=2000）、
  `system_prompt`、`disable_thinking`（思考模型：请求体加
  `chat_template_kwargs.enable_thinking=false`）；密钥只经 `api_key_env`
  指向的环境变量，不写配置文件。
- **C++ 薄壳**：按下（精确修饰位）→ `voice_start`（带 `surroundingText()`
  与字符光标进 system prompt），热键键物理按下期间的所有 press 在修饰位
  匹配之前吞掉（X11 自动重复只送 press；Ctrl 先松开后重复变成裸 "`"）、
  release 经 50ms 宽限确认后 `voice_finish`，`reset()` 取消会话但保留
  「热键仍按着」标志（否则新焦点窗口里的自动重复会开新会话误上屏）；面板 recording 时 preedit=回答（无则转写）、
  aux=转写 +「松开上屏 · Esc 取消」，finalizing 显示「生成回答中…」，error
  显示原因（8s 自消）。
- **新增 `net` crate**：零依赖 http/multipart/json（自 `voice` 迁出）+
  `auth::bearer_headers`；`voice` 与新的 `llm` 共用，workspace 成员 9 个。
- **`llm` 重写**：`ChatMessage`/`ChatSession`（`[system, user(完整转写)]`
  单轮）、内置输入助手 system prompt + 光标上下文窗口（`split_surrounding`）、
  chat-completions 请求/响应解析与 `ChatClient`（超时/max_tokens/live 预算）。
- **工具与文档**：`voice_cabi_driver.py` 改驱 v3 符号（start/finish/poll/
  take_text/transcript，新增取消与一次性 take 检查；`--wav` 目录 = 语料
  模式 + `.keywords` 命中率）+ `voice_cabi_stubs.py`（线程 HTTP 桩）+
  `voice_cabi_media.py`（夹具 / 重采样 / 直连 ASR）；新增
  真机按键 E2E `voice_gui_driver.py` / `voice_gui_checks.py` /
  `voice_gui_client.py`（xdotool + zenity + journal 锚点，C01–C18 +
  D01/D02；`--with-terminator` 另起私有 terminator-rust 实例走 XIM 验
  T0–T2，`voice_gui_term.py`），清单见 `docs/VOICE-E2E-V3.md`；`voice-doctor.sh`
  校验 ABI v3 符号（`voice_start`）、`[llm]` 端点/密钥环境变量、旧键残留
  告警；README、`cpp/README.md`、`docs/NODE04-DEPLOY.md`、`repo-memory.md`
  同步；批次记录见 `features/changelog/2026-12-06/voice-llm-session-refactor.md`。
- **兼容性**：v2 壳与 v3 引擎不兼容，需同批升级；`voice.live = false` 退化
  为纯录音 + 最终轮；`llm.enabled = false` 时上屏原文转写。上屏仍绕过拼音
  会话（ASR/LLM 文本是最终文本，不学习）。
- 测试：会话级状态行走、一次性 `take_text`、live busy 门与「回答先于最终」、
  最终 LLM 失败回退、取消跳过上传、12 个 voice 符号 null 安全、配置新键
  范围与旧键告警；workspace fmt/clippy/test、行数门禁、cmake 壳构建全绿；
  E2E（node04 ASR + node02 Ollama 真机）：宿主直驱 30 项、桌面按键 20 项
  全部通过，node04 ASR 停启实测错误态不上屏、恢复后正常，`voice-doctor.sh
  --full` 0 failing（E2E 暴露并修复上述两条热键 bug）。


### feat(voice)：ctrl+grave 改为按住说话；release_action / context_chars；node04 + 1.7B 部署

- `voice.hotkey_mode = "hold"` 成为推荐交互：按住 `ctrl+grave` 录音，松开
  停止并转写；新增 `voice.release_action = "transcribe" | "cancel"`（默认
  transcribe），hold 松手可改为一律丢弃本次录音。toggle 语义不变，且
  release_action 在 toggle 下被忽略。C++ 热键处理改为 release 路径优先匹配，
  松开以单独 keysym 命中（NumLock 等无关位不干扰），避免 hold 松手被 modifier
  掩码吞掉；X11 自动重复的 release+press 对用 50ms 确认窗口吞掉，长按不会
  反复开始/取消；`pollVoice` 的 sd-event 周期定时器在每次回调后显式
  `setEnabled(true)` 重新武装（此前只触发一次，Final 事件可能滞留
  transcribing）；`ior_engine_voice_stop` 现按 release_action 选择 stop/cancel。
- 新增 `voice.context_chars`（0..=2000，默认 0；推荐 200）：把最近已上屏
  转写文本的尾部（Unicode 字符计数，不切字节）放进远端
  `/v1/audio/transcriptions` 的 `prompt` 表单字段；空 prompt 不上线。
  `voice::context::{tail_chars,remember}` 为纯函数并覆盖多字节边界。
  **vLLM 0.24 起**才消费该字段；本地 SenseVoice 忽略 prompt。
- **型号更正**：`Qwen/Qwen3-ASR-4B` 不存在，实际发布为
  `Qwen/Qwen3-ASR-0.6B` / `1.7B`；代码默认 fallback 与部署脚本统一改为
  `Qwen/Qwen3-ASR-1.7B`。历史 changelog 与旧验证文档保留原文并标注
  2026-11-18 更正。
- `scripts/deploy-asr-node02.sh` 升级到 `vllm[audio]>=0.24` 与 1.7B 默认；
  新增 `scripts/deploy-asr-node04.sh`：node04 无 systemd，用 venv +
  `start-stop-daemon` 安装 `vllm[audio]==0.24.0+cu129`（PyPI 的 0.24.0 是
  cu13 构建，565 驱动不可用）+ torch 2.11.0 cu129，
  从 hf-mirror 预下载 1.7B，监听 18000，带 `ior-asr-ctl start|stop|restart|status|logs`。
  `docs/NODE04-DEPLOY.md` 记录 hold/release/context 配置和冒烟命令。
- `voice-doctor.sh` 检查 hold/release_action/context_chars，并在
  context_chars > 0 时用 `/version` 提示服务端是否 ≥0.24；
  `voice_cabi_driver.py` 的临时配置树补齐新键。
- 测试：`voice_state` 覆盖 hold 松开转写并更新 context、cancel 松手丢弃；
  `voice_worker`/`voice_live` 全链路传递 prompt；`engine` 测试断言 prompt
  字段真正进入 multipart；workspace fmt/clippy/test 全绿。

### fix(voice)：失败不再静默——错误态 3 + last_error、model auto 探测、配置按节恢复

- 症状：`ctrl+grave` 语音输入长期不可用且完全无提示——worker 错误不进面板/
  FFI；配置一节损坏即整文件回退默认，默认 model 与 node02 实际模型不一致；
  live 预览对故障端点反复整段重试。
- 错误通道：`voice_state` 新增 `STATE_ERROR=3` 与 `last_error_buf`，worker
  失败（取消除外）进入 STATE_ERROR；C ABI 新增第 12 个 voice 符号
  `ior_engine_voice_last_error`（借用串，下次 `ior_*` 前有效）。C++ 面板
  渲染 `[voice] <error>`，8 秒自消，任意状态变化重绘；error 态按热键解除
  并重新开始录音。
- model auto：`voice::http::get` + `voice::json::extract_string_fields` +
  `voice::asr::{resolve_auto_model,pick_audio_model}` 在启动时探测
  `/v1/models`，按 whisper/asr/sensevoice/paraformer 关键词选音频模型，
  超时/非 200/无匹配回退 `Qwen/Qwen3-ASR-1.7B` 并 journal；
  `llm.asr.model` 默认改为 `auto`（探针可注入测试）。
- 配置恢复：启动解析拆入 `src/startup.rs`，损坏只丢弃具名顶层节，语法错误
  才整文件回退；C ABI 与合法配置语义不变。
- live 降级：连续 2 次 partial 失败后停止预览、只提示一次，录音主流程不受
  影响。
- 工具：新增 `scripts/voice-doctor.sh`（6 层只读体检）与
  `scripts/voice_cabi_driver.py`（ctypes 直驱 12 个 voice 符号）。
- 测试：`cargo test --workspace` 全绿（含 auto 探测超时、错误态解除重启、
  live 降级、按节配置恢复）；fmt/clippy/行数门禁与 addon cmake 构建通过。

### fix(addon)：m0_demo 与文档默认值对齐——chinese_punct 默认半角，示例改为经 config 打开全角标点

- 症状：`cargo run -p fcitx5-ior --example m0_demo` 在标点断言处 panic
  （`',' should commit '，'`，实际 forward）。
- 根因：M2b（245a501）起 `engine.chinese_punct` 默认 `false`（README 明示
  "默认 false = 半角符号"），示例仍按 M0 时代全角默认断言；CI 只编译不运行
  example，故长期未被发现。
- 修复：默认路径断言改为半角逗号 forward（status 0）；随后以临时
  `XDG_CONFIG_HOME` + `[engine] chinese_punct = true` 重建引擎，演示
  空 preedit 逗号直上屏 `，`（status 2），与 fcitx5 壳创建路径一致。
- 验证：m0_demo 全绿；`cargo test --workspace` 全过；fmt/clippy/行数检查通过。


### feat(voice)：实时预览默认开启——ctrl+grave 一按即实时转写，再按关闭上屏

- `voice.live` 默认 `false` → `true`：按 `ctrl+grave` 开始录音后面板实时
  显示 provisional 转写（每 `live_interval_ms` 用链上第一个远端引擎
  trailing-window 重转写，最近 30 s 窗口），再按一次停止并对完整录音走
  引擎链一次性上屏，转写中再按取消——即"实时获取语音输入、再按关闭"。
- 链上无远端引擎（纯本地 SenseVoice）时回退为纯 listening 提示（journal
  一行说明），远端不可达时 partial 静默丢弃、不刷 journal；关预览配
  `voice.live = false`。README / VOICE-VERIFY 同步。
- 测试：`cargo test --workspace` 423 passed（voice_settings 断言默认开；
  runtime 测试首个 partial 间隔前结束，现走 live 路径）。

### fix(voice)：ctrl+grave 提示不再长期滞留——卡死录音器可解救，失败/空转写即时清面板

- 症状：按 `ctrl+grave` 后面板出现 `[voice] listening/transcribing...` 提示，
  可能长期不消失，且录音/转写阶段候选区被刻意隐藏，中文模式看不到候选词。
- 根因一（状态卡死）：一个从不写出字节的录音器（音频服务卡死、设备被占、
  自定义命令阻塞）会让 worker 永久阻塞在 `read()`——没有字节就没有字节上限，
  而停止检查只在两次读之间运行；二按停止、三按取消都无法解除，runtime 永远
  停在 Recording/Transcribing。现在 `capture::start_guarded` 为录音进程挂上
  kill 看门狗：到 `max_duration_ms`（+5 s 宽限）或收到 stop/cancel 信号即杀掉
  子进程（EOF 解除阻塞的读），看门狗随 `Recorder` 析构自动解除武装。
- 根因二（面板不刷新）：`pollVoice` 只在 live partial 变化或非空转写上屏时
  重绘；worker 出错/取消折叠回 idle、或转写结果为空时面板保留旧的
  `[voice] ...` 状态行（它画在 preedit 上），直到下一次无关按键。现在
  状态离开语音相位（非 0 → 0）或空转写结束时立即重绘。
- 测试：`capture` 覆盖静默录音器的 deadline 与 kill 信号两条解救路径；
  `voice_state::stop_unblocks_a_recorder_that_never_writes` 断言二按停止后
  runtime 回到 idle（修复前该用例死锁）。C ABI 零变化。

### fix(voice)：toggle 二按停止并转写，转写中再按取消

- 默认 `hotkey_mode = "toggle"` 下，`ctrl+grave` 按一次开始录音，再按一次
  停止采集并转写；转写完成后自动上屏，转写中再按一次取消并丢弃迟到结果。
  `max_duration_ms` 到点仍会自动停并转写。
- `hold` 模式保持按住说话、松开停止并转写；hold 转写中按热键同样取消。
  面板提示按模式区分：toggle 录音中 `again to stop and transcribe`，hold
  录音中 `release to stop and transcribe`，转写中
  `transcribing... press … to cancel`。
- 测试：`voice_state` 覆盖二按停止并转写、转写中取消、hold 录音中 toggle
  no-op；`toggle_second_press_stops_capture_and_transcribes` 改用慢速采集桩，
  断言第二按前 ASR 尚未启动、第二按后进入 transcribing 并上屏（不再依赖
  `/dev/zero` 撞 40 KB 上限）；`toggle_while_transcribing_cancels_without_late_text`
  断言取消后迟到文本不上屏。README / 部署 / 本地引擎 / 验证文档与 C ABI
  注释同步。

### fix(engine)：空格上屏当前页首选——翻页后不再选回第一页的词

- 空格（及 `enter_action = candidate` 的回车）上屏的"首选"从扁平列表
  第 0 个改为**当前显示页的第 1 个候选**，与数字选字 / 鼠标点选的
  页内寻址一致（`session::handle_commit_or_passthrough` 此前忽略
  `s.page`）。页 0 行为不变；详见
  `features/changelog/2026-11-06/space-commits-current-page-top.md`。

### feat(voice)：本地 SenseVoice-Small 接入 + ASR 多引擎（auto 本地优先、远端兜底）

- **本地引擎**：新增 `voice::sensevoice`，通过 shell out
  `sherpa-onnx-offline` 子进程跑 CPU int8 SenseVoice-Small——与
  `capture_command` 同款外部进程模式，**零第三方 crate**，不把
  onnxruntime 链入 fcitx5。模型目录探测 `$IOR_MODELS_DIR` →
  `$XDG_DATA_HOME/ior/models/sensevoice-small` →
  `$HOME/.local/share/...`，命令 `"auto"` 探测 PATH、
  显式值按空格切 argv；临时 WAV 用 `create_new` + Unix `0600`
  （拒绝复用已有文件/符号链接），`try_wait` 轮询超时 + kill，
  stdout/stderr 由线程排空避免大 token 列表卡死。
- **多引擎入口**：新增 `voice::engine` 纯数据枚举 `EnginePolicy` /
  `EngineConfig` 与 `resolve_chain`：`auto` 探测到本地模型/二进制即
  `sensevoice -> remote`，探测不到仍是 `remote`（现有用户零行为变化）；
  `fallback=false` 可关闭降级。`transcribe_best` 逐引擎执行，失败打印
  一行 `asr engine sensevoice: ...; fallback -> remote` journal，全部失败
  汇总为 `all ASR engines failed: ...`；新增取消感知的
  `transcribe_best_with_cancel`，在每个引擎前后与润色前检查取消，取消后
  不降级、不发起润色。`detect_gpu()` 预留链首 GPU 槽位
  （当前仅 journal 提示）。
- **配置**：`[voice.asr]` 新增 `engine`（`auto|sensevoice|remote`）、
  `fallback`、`sensevoice_command`、`sensevoice_model_dir`、
  `sensevoice_threads`、`timeout_ms`；`[llm.asr]` 原样保留为远端设置，
  向后兼容。schema 校验路径/范围，未知键走既有 warning 通道。
- **addon**：`VoiceSettings.asr` 冻结为 `Vec<EngineConfig>`，启动时一次性
  探测并打印 `asr engines: ...`；worker 改走
  `transcribe_best_with_cancel` 并逐条输出降级 journal。FFI/C++ 零 ABI
  变化。
- **脚本/文档**：`scripts/download_models.sh --sensevoice` 真下载
  SenseVoice tar.bz2（GitHub/ModelScope 双源，支持 `IOR_SENSEVOICE_URL`）；
  新增 `docs/SENSEVOICE-LOCAL.md`（版本钉死、配置矩阵、桩/真机/降级/GPU
  验证清单）；README 增 `[voice.asr]` 样例与路线图。
- **不变量影响**：voice crate 仍零依赖；workspace 仍 8 成员；远端路径、
  t2s 简体化与润色逻辑不变。默认未装模型时 `auto` 打印引擎链一行，再补
  一行本地不可用提示（至多两行 journal）。
- **验证**：`cargo fmt` / `cargo build --workspace` / `cargo clippy
  --workspace --all-targets -- -D warnings` / `cargo test --workspace` /
  行数门禁全绿；单测覆盖 argv byte-exact、JSON/`Text:` 解析、超时 kill、
  链解析、首引擎失败次引擎成功、取消传播（不降级、不润色）、https
  endpoint 拒绝与 worker 桩采集+桩引擎。真实 sherpa-onnx + 模型语音验证
  按 `docs/SENSEVOICE-LOCAL.md` 清单待人工执行。

### fix(voice)：语音"关不掉"两根因——toggle 热键自动重复抖动 + 非法热键静默回退默认

- **根因一（主症状：取消后又在录音）**：toggle 模式下热键无自动重复
  防护——X11 按住 `ctrl+grave` 会连发 press（其间无 release），每次
  press 都执行 toggle（录音→取消→录音→…），松手时相位取决于重复
  次数奇偶：想取消反而大概率停在录音中。hold 模式本有 `state==0`
  守卫，toggle 没有。修复：薄壳 `handleVoiceHotkey` 增加按下/释放
  配对（`voiceHotkeyDown_`，与 Shift 切换同法）——配对中的 press 视
  为重复键吞掉；该键位的任何 release（含修饰键已不匹配的，如先松
  Ctrl）都复位配对标志，`reset()`（焦点切换）兜底防漏 release 卡死。
- **根因二（配置关不掉）**：`voice.hotkey` 解析失败时静默回退
  `ctrl+grave`（旧行为"宁可回默认不可静默关"），写 `"none"`/`"off"`
  等值的用户永远关不掉热键。修复：`hotkey = "none"`（大小写/空白
  不敏感）显式关闭热键；解析失败也关闭热键并打 journal 诊断
  （提示正确写法）。`voice_state::hotkey()` 以 `keysym != 0` 为门，
  keysym 0 永不匹配真实按键。`voice.enabled = false` 整体关闭语义
  不变（已有回归覆盖）。
- **部署**：lib 已重装并 `fcitx5 --replace`，运行进程经 /proc maps
  确认映射新库，journal 无 ior 告警。按键序列（按住热键松手只切
  一次、再按即取消、Ctrl 先松后下一按仍生效、`hotkey="none"` 后
  ctrl+grave 透传）**待人工验证**——headless 无法合成 X11 重复键流
  与修饰键释放次序（评审跟进：初稿曾声明已验证，降级为事实）。
- **评审跟进**：二轮评审发现 (1) 修饰键先松的 release 在 mod 检查
  早退、执行不到标志复位，同焦点内热键会被永久吞掉——已改为该键
  位任何 release 先复位；(2) 真机行为声明失实——已降级。
- 测试：voice_settings 新增 3 例（`none` 三态、非法 spec 不再复活
  默认热键、正常 spec 仍解析）；voice_state 补 `hotkey()` 死键分支
  单测；384 tests / clippy / fmt / 行数门禁全绿。

### Added
- 语音转写简体化：新增零依赖 `t2s` crate（OpenCC t2s 表自 `dict-tools`
  提炼共享），`voice_worker` 在转写后统一转简体再上屏/润色——修复
  whisper-small `language=zh` 输出繁体问题。dict-tools 改薄 re-export，
  `compile --simplify` 行为不变。

### Fixed
- `deploy-asr-node02.sh` 改装 `vllm[audio]>=0.11`：此前缺 audio extra
  （soundfile ImportError）导致 node02 转写空响应且单序列阻塞。

### feat(engine)：组句暂存——span 选字不再逐字上屏，选完整段才整词输出并学习（造词闭环）

- **行为变化**：翻页选中只覆盖部分拼音的候选（如 `panjie` 选「盼」），
  汉字进入暂存缓冲而非立即上屏（preedit 显示 `盼jie`）；剩余段选完
  （选「姐」）后一次性输出整词「盼姐」。中文/英文标点、Enter 原码、
  Shift 切换的带出行为同步适配（标点带出暂存前缀、Enter 输出
  `盼jie`、Clear 全部丢弃）。
- **造词闭环**：整段选完时按**组合键**学习（暂存 `pan` + 末段 `jie`
  → `pan'jie → 盼姐`），单字仍按各自段键学习（`pan→盼`、`jie→姐`
  保持单字频次排序）。下次输入 `panjie`，「盼姐」直达候选首两页；
  `candidate_delete` 删词键与之严格镜像（整词删 `pan'jie`、
  span 删 span 键）。
- **退格**：剩余拼音删空后，下一次退格撤销最近的暂存选字（段键回到
  raw 缓冲可重选；双拼模式下回退为全拼字母）。
- **ABI 不变**：`ior_engine_select` 对暂存中的 span 点击返回 `""`
  （宿主空串守卫已有）；`process_key` span 数字键返回 1（编辑中）。
- 测试：新增 `sentence_staging.rs` 6 例（组合提交/组合学习、退格撤销、
  Enter/Shift/标点适配、删词镜像）；既有 span 测试改写为暂存语义。
  377 tests / clippy / fmt 全绿。
### fix(engine)：Shift+`shift_action="temp"` 不再静默丢弃暂存选字（复核发现）

- 组句暂存改动引入的回归：切英文时若剩余输入的首候选是 span，旧逻辑
  只暂存不提交，模式切换尾部的清空把暂存汉字与剩余拼音一并丢弃——
  整段输入无声消失。现该分支携带已暂存汉字上屏（span 键学习保留）。
- 测试：`sentence_staging` 新增 CommitBest+span 回归用例；378 tests /
  clippy / fmt 全绿。



### fix(engine)：Shift 切中英不再误上屏——默认丢弃未上屏拼音 + 点选残留 commit 不再被下一次切换带出

- **症状**：中文模式下打了半截拼音（如 `chinses`），按 Shift 切换
  输入方式时，半截拼音被原样上屏"带出来"；点选候选词后按 Shift 还会
  把刚才点选的词再上屏一次。
- **默认行为修正**：`engine.shift_action` 默认 `commit`（原样上屏）→
  `none`（丢弃）。单独按 Shift 只切模式、绝不上屏半截拼音；要原码
  上屏仍可用 Enter（`enter_action = "raw"`）或显式配置
  `shift_action = "commit" | "temp"`。engine-core `ShiftAction` 默认
  同步 `CommitRaw` → `Clear`（ior-config 与 engine-core 两处镜像默认）。
- **FFI 残留 commit 修复**：`ior_engine_select`（候选窗点击）原来把
  commit 写入一次性邮箱却由宿主经返回值上屏、从未 `take_commit`，
  下一次 Shift 切换的 `take_commit` 会把旧词再上屏一遍。现 select
  返回前即消费邮箱，返回值是该 commit 的唯一句柄（ABI 不变）。
- **候选窗"Chinese/English"提示残留修复（真机二次复现根因）**：
  薄壳 `showHint`（中英切换的 "Chinese"/"English" 面板提示）写入的
  aux 行在开始打字后不被清除——`updateUI` 组态分支从不清理 aux、
  1 秒定时器在组态中又跳过重置，导致整个输入过程候选窗顶部挂着
  "Chinese" 字样，看起来像输入内容被加了前缀。现 `updateUI` 每次刷新
  先清 aux（删除自造词模式除外），定时器到期也仅撤提示行、保留组态
  内容；提示保留"下一键或 1 秒先到者"即消失的经典行为。真机验证：
  切换后 0.1s 截图提示在，1s 内打字后截图仅剩 preedit+候选、无提示。
- 测试：默认丢弃断言（engine_state/ffi/paging_punct/model 四层）、
  点选后切换无残留上屏回归用例；`commit`/`temp` 行为保留原覆盖。

### feat(userdb)：候选窗删除自造词（悬停高亮 + 🗑 进入删除模式 + 点击删除）；选词持久化四路复核

- **选词持久化（既有能力，本轮复核为四路闭环）**：数字/空格/Enter/
  标点等键盘提交、候选窗鼠标点选、Shift 切换附带提交与析构兜底——每次
  提交即学习并立即快照落盘（`$XDG_DATA_HOME/fcitx5/ior/userdb.tsv`，
  保存即压实），启动加载 + mtime 差 30 天半衰衰减，跨重启生效。
- **engine-core**：`user_dict::forget`（删单条学习记录：键归一化、
  空键回收、保序）；`session::delete_flat` + `DeleteOutcome`——删除键
  与 `commit_candidate` 的学习键严格镜像（前缀 span 候选删 span 键、
  整句/全输入候选删 normalized decode 键），组合原样保留，删后候选即时
  失去自学习加权；词库原词保留，非自造词返回 `NotUserWord`。
- **ABI v2 纯增补**：`ior_engine_candidate_delete(engine,
  page_local_index)`（ffi_userdict.rs，第 32 个 `ior_` 符号；0 已删 /
  1 非自造词 / 2 越界 / -1 null，容忍 null engine）。
- **C++ 薄壳**：状态区新增 `ior-delword` 动作（fcitx5 托盘图标菜单
  Del word；classicui 的状态区动作渲染在托盘而非候选窗）。点击进入一次性删除模式：候选窗 aux 行提示，
  鼠标悬停高亮为 classicui 原生；点击要删的候选即删并立即
  `userdb_save` 落盘，Esc（仅退出模式、组合不丢）/ 任意按键 / 再点
  动作退出。
- **平台约束记录**（fcitx5 5.1.7 classicui 源码复核）：候选 hover 无
  IME 回调、仅左键点击转发为 `CandidateWord::select`，故「悬停删除」
  以「悬停高亮 + 角标进入删除模式 + 点词删除」实现，全部走 stock
  fcitx5 API。
- 顺带修复在途全角代码的 clippy/fmt 违规（width.rs 文档续行缩进、
  ffi_width.rs 冗余指针转换）。

### chore(data)：移除 rime 原始件，只保留 ior 格式

- 删除上游双拼 schema 原文 `data/double-pinyin/rime/` 与转换脚本
  `scripts/convert-rime-double-pinyin.py`：ior 键位表 `*.tsv` 已入库，
  上游出处/许可保留在表头与 `data/README.md`。
- 删除 `docs/ROADMAP-RIME-PARITY.md` 及 README/代码注释中的引用；
  README 里程碑表的 (=P0)–(=P6) 对照同步移除。
- 词库源 `data/dicts/luna_pinyin.dict.yaml` 与 `essay.txt` 同步删除：预编译
  产物 `core.ior`（9.0 MB）/ `core.gram`（5.9 MB）改为入库（`.gitignore` 加
  `!data/dicts/*` 例外），上游出处与许可（LGPL-3.0 衍生数据）保留在
  `data/README.md` 来源表。
- `scripts/install-core-dict.sh` 改为纯安装（复制入库产物，不再现场
  compile/train）；重建词库需自行获取上游 rime 词库后用 dict-tools 编译。

### fix(fcitx5)：Shift 中英切换最终修复——AltTrigger 先于引擎派发（实证）

- 日志实证（引擎入口打点 + journal）：清空前 Shift_L **从未到达**
  引擎 `keyEvent`（普通键全部到达）——fcitx5 的全局
  `Hotkey/AltTriggerKeys`（默认 `Shift_L`）在**引擎派发之前**消费
  Shift，此前"薄壳 filterAndAccept 抢先"的修复从未生效过。
- 最终修复：清空 `~/.config/fcitx5/config` 的 `[Hotkey/AltTriggerKeys]`
  （原文件备份为 `config.bak-ior`）。清空后 Shift 到达引擎，薄壳的
  释放切换 + 修饰检测逻辑即正常工作（journal 见
  `TOGGLE 0->1/1->0`；英文模式字母 Forward，修饰用法不误切）。
- 引擎内保留 Shift 按下/释放消费逻辑（其他宿主/无 AltTrigger 环境
  仍有效），`ioraddon.cpp` 注释更新为实证结论。
- 注意：AltTriggerKeys 是**全局**配置，影响所有输入法的 Shift
  切换；改用 Ctrl+Space 等主触发键或托盘切换输入法。

### fix(engine)：默认半角符号 + 全角开关与标点解耦

- 用户反馈：托盘切到半角后 `，。` 仍是全角——中文标点映射默认
  `chinese_punct = true` 抢了标点。现默认 **false（半角符号）**，
  engine-core 与 ior-config 两处默认同步；要中文标点显式配置
  `[engine] chinese_punct = true`。
- 全角开关不再碰标点（对齐搜狗：半/全角与中/英标点是两个独立开关）：
  `width::intercept` 只认字母/数字/空格，标点一律走 `chinese_punct`
  （默认半角透传）；C++ idle gate 的全角放行同步去掉标点项。
- 引擎侧已有行为不变：显式 `chinese_punct = true` 时标点映射与
  引号交替、候选优先上屏等语义保持（测试改为显式 opt-in）。

### feat(engine)：全角/半角可配 + 状态区（右上角）切换，默认半角

- 配置：`[engine] full_width`（bool，默认 `false` 半角），engine-core
  `EngineConfig`/`Session` 与 ior-config schema 同步；运行期经
  `ior_engine_full_width` / `ior_engine_set_full_width`（ABI v2 增补）
  即时切换，不动未上屏编码。
- 语义（对齐搜狗/rime 的宽度开关）：全角时空闲 ASCII 键上屏全角形——
  中文模式数字、空格（`１２３`、全角空格 `U+3000`）与大写字母，
  拼音组码与中文标点映射不受影响；英文模式全部可打印 ASCII
  （`ａｂｃ１２３！`）＋全角空格。组合中的数字选词、空格上屏优先级
  不变；半角为纯透传（零行为差异）。
- C++ 薄壳：注册状态区动作 `ior-fullwidth`（**托盘图标右键菜单 +
  托盘图标菜单**，fcitx5 `SimpleAction` 勾选式），`activate()` 时重挂
  状态区；idle gate 放行全角模式下的数字/空格/标点到引擎；切换后
  面板短暂显示 Full-width / Half-width（复用 1s 一次性清除 timer，
  提示函数泛化为 `showHint(ic, text)`）。
- 引擎侧新增 `engine-core/src/width.rs`（纯函数映射 + 接管判定 +
  5 组单测：半角透传、英文全角、中文数字/空格、组合中语义保持、
  往返设置）；ior-config 增补类型校验用例。

### fix(fcitx5)：Shift 中英切换被 AltTrigger 抢键 + 模式提示

- 症状：ior 模式下按 Shift 不切中英文，而是整个输入法被切走。
  根因：C++ 薄壳只记录 Shift 按下而不消费，fcitx5 全局默认
  `Hotkey/AltTriggerKeys=Shift_L` 抢走该按下事件直接切换输入法，
  引擎的「释放时切换」永远等不到 release。
- 修复：薄壳对 Shift_L/Shift_R **按下 filterAndAccept、释放 filter**
  完全接管；释放时（且未被用作修饰键）经 `ior_engine_set_ascii_mode`
  切换中/英，与 rime 同键位行为一致（仍不透传给 `process_key`，
  两种机制择一）。
- 切换成功后面板短暂显示 `English` / `Chinese` 提示（1s 一次性定时
  清除；经 `ic->watch()` 防悬垂，组合中不覆盖候选窗）。
- `IorEngine` 保存 `eventLoop_` 指针用于该一次性定时器。

### 候选对齐 rime：前缀跨度瀑布 + 部分上屏 + 候选窗口扩容

- 逻辑对齐 rime `script_translator`：整词候选之后，按最优切分的**前缀
  跨度**递减（`k = len-1 .. 1`，长词优先）追加词条候选——`nihao` 在
  `你好` 等整词之后继续给出 `ni` 的同音字 你/拟/尼/泥/呢…，列表不再
  只有整词+1 条拼字结果；跨度组内用户词优先（与整词组同一规则）。
- **部分上屏**：选中只覆盖前缀的候选（含 beam 部分解）只上屏该词，
  未覆盖字母留在编辑区继续输入（选 你 后 preedit 剩 `hao`）；学习按
  跨度 key（`ni`）记录。覆盖前缀由候选 `pinyin` 字面匹配推导，
  简拼/前缀兜底等非字面 key 仍整体上屏，行为不变。
- 候选窗口：`FLAT_CANDIDATE_LIMIT` 10 → 50，`max_candidates` 默认
  10 → 50（engine-core 与 ior-config 两处默认同步，README 示例更新），
  page_size 5 下可翻 10 页，对齐 rime 菜单多页候选的观感。
- 新增 `crates/engine-core/tests/candidate_spans.rs`（跨度瀑布顺序、
  多音节跨度、部分上屏、边界分隔符吞并、跨度用户词优先、50 条窗口）。
### 翻页键可配：对齐 rime key_binder（FFI v2 增补，19/29 符号）

- 配置：`[engine] prev_page_keys`/`next_page_keys`（键名数组，默认
  `["Page_Up", "minus"]` / `["Page_Down", "equal"]`，即 rime luna_pinyin
  默认绑定；空数组可禁用该方向，未知键名忽略并告警）。
- 仅候选窗激活时生效（对齐 rime `when: paging`/`has_menu`）：空闲时
  -/= 等仍走中文标点或透传给应用，PageUp/Down 归属原键义。
- addon 新增 `keysym.rs`（键名 → X keysym 小表 + 解析/去重/方向判定，
  未知键名 stderr 告警忽略）。
- FFI 新增 `ior_engine_page_key_direction`（纯查询：-1 上一页 / 1 下一页
  / 0 非翻页键，null-safe，不改状态）。
- C++ 薄壳改用该符号路由翻页键（原硬编码 Page_Up/Page_Down），翻页
  保持 core 循环分页语义。

### 语音输入 V1：ctrl+grave 按键说话 + node02 远端 Qwen ASR（+可选润色）

规划与验证记录见 `docs/NODE02-DEPLOY.md`、`docs/VOICE-VERIFY.md`。

#### 语音输入（voice crate，零第三方依赖）
- 热键解析：`voice::hotkey` 把 `"ctrl+grave"`（别名 `"ctrl+backquote"`）等规格
  解析为 keysym + 与 fcitx5 `KeyStates::toInteger` 位对齐的修饰键掩码
  （Shift 1<<0 / Ctrl 1<<2 / Alt 1<<3 / Super 1<<6）。
- 采集：`capture_command = "auto"` 依次探测 pw-record → parec → arecord，
  输出 16 kHz s16le mono；亦可为任意 argv（测试用 `cat` 桩）。WAV 头按需
  写入/嗅探剥离（pw-record 自带头）。
- 网络：手写 http:// 客户端（分块重组、超时、Bearer 可选）、multipart 拼装、
  JSON 字符串转义/抽取（含 UTF-16 代理对），全程 `std` only。
- ASR：OpenAI 兼容 `POST /v1/audio/transcriptions`（`response_format=text`），
  默认 `http://node02:8000` + `Qwen/Qwen3-ASR-4B`；可选润色走
  `/v1/chat/completions` 抽 `content` 字段。
  2026-11-18 更正：4B 型号不存在，当时未部署；实际型号为 0.6B/1.7B。
- 密钥只经环境变量（`IOR_ASR_API_KEY` / `IOR_LLM_API_KEY`），配置文件仅存
  变量名；endpoint 强制 `http://` 前缀（内网明文模型，见安全模型文档）。

#### fcitx5 addon 桥接（FFI v2 增补，18→28 符号，additive-only）
- 新增 `ior_engine_voice_{hotkey_keysym,hotkey_mods,hotkey_mode,hotkey_name,
  state,toggle,stop,cancel,poll,take_text}`（`ffi_voice.rs`，null-safe）。
- `voice_state.rs`（325 行）状态机 idle/1=recording/2=transcribing；
  `voice_settings.rs`（115 行，自 voice_state 拆出以满足新文件 ≤400 行）
  承载 `[voice]`/`[llm.asr]`/`[llm]` 快照；`voice_worker.rs` 后台线程
  采集→WAV→ASR→润色，经 channel 汇报，主线程 `poll` 排水。
- 双信号设计：`stop`（停录仍转写，hold 松手用）≠ `cancelled`（丢弃，
  toggle 二按用），修复了单标志版"松手即丢稿"的缺陷。
- C++ 薄壳（`ioraddon.cpp` 385 行）：`handleVoiceHotkey` 掩码比较（忽略
  NumLock 等无关位）、50 ms `EventLoop::addTimeEvent` 周期轮询
  （`setNextInterval` 续订）、`pollVoice` 完成文本直接 `commitString`
  （不经候选、不进用户词典）、录音/转写中面板显示状态提示并隐藏候选。

#### 配置（ior-config）
- 新 section：`[voice]`（enabled/hotkey/hotkey_mode/capture_command/
  sample_rate/max_duration_ms）与 `[llm.asr]`/`[llm]`（endpoint/model/
  api_key_env/language/timeout_ms），schema 全量校验 + 默认值。

#### 部署与文档
- `scripts/deploy-asr-node02.sh`：ssh 一键部署 vLLM ≥0.11（ModelScope 下载
  权重）+ systemd `ior-asr.service`（8000）/`ior-llm.service`（8001，
  `--with-llm`），无任何密钥写入。
- `docs/NODE02-DEPLOY.md`（端口/hosts/冒烟/安全模型/排障）、
  `docs/VOICE-VERIFY.md`（headless 记录 + 真机 xdotool 十项清单）、
  README 架构图/crates 表/配置示例/里程碑同步。

#### 回归
- `cargo test --workspace` 343/343（ior-config 38+1、voice 27、
  fcitx5-ior 43 等）；clippy `-D warnings`、fmt、行数门禁全绿；
  C++ 侧 cmake+ninja 构建通过，`libior.so` 导出 10 个 voice 符号。

#### 实测修正（2026-11-01，node02 真实部署）
- **vLLM JSON 信封兼容**：vLLM 0.11+ 对 `response_format=text` 实际
  返回 `{"text":...,"usage":...}`，`voice::asr::transcribe` 增加回退：
  响应以 `{` 开头时按 JSON 抽 `text` 字段；新增回归测试
  `transcribe_extracts_text_from_a_json_envelope`（voice crate 27→29）。
- `voice_state::take_text` 文档注释修正：缓冲区保留（返回借用切片），
  one-shot 交付由 `poll` 的 `has_text` 门控，非 take 清空语义。
- 部署脚本加固（`scripts/deploy-asr-node02.sh`）：pip 必须以 `vllm`
  用户安装（root 的 `~/.local` 对降权后不可见）；sudo `env_reset` 会
  剥掉环境变量 → wrapper 显式白名单转发 `VLLM_USE_MODELSCOPE`/
  `VLLM_API_KEY`；vLLM 启动时的 HF 在线存在性检查绕过
  `VLLM_USE_MODELSCOPE` → 预先 `modelscope snapshot_download` 到
  `/home/vllm/models/<name>` 并 serve 本地目录 + `--served-model-name`；
  新增 `--gpu-util`/`--asr-args`/`--pip-index` 旗标（whisper 需
  `max_num_batched_tokens ≥ 1500`）。
- **node02 实况**：8GB 4060 Ti 被 llama-server 常驻 ~6GB，默认
  Qwen3-ASR-4B 放不下 → 以 `openai-mirror/whisper-small`（0.17 gpu-util
  + eager + 448 ctx + 1 seq + 1600 batched tokens）落地，服务 active、
  4.2 s 中文音频端到端 ~2 s；润色可复用节点上 8081 口 llama-server
  （零新增显存）。whisper-small 对 espeak 机器音有幻觉（识别成字幕署名），
  管线正确、音源受限；完整记录见 `docs/NODE02-DEPLOY.md`（新增 8GB
  共享卡配方节）、`docs/VOICE-VERIFY.md`（新增实测结果节）。
  2026-11-18 更正：上句 4B 型号不存在；按实际 1.7B/0.6B 理解，历史原文保留。
- 宿主直驱 C ABI 验证：ctypes 按 thin-shell 相同调用序驱动
  `libior_engine.so`（null-safety×11、热键元数据、toggle→stop→poll→
  take_text、cancel 路径）全过，含真实 node02 端点的端到端转写。


### 前批：Rime 对标第一批（P0–P4 + preset vocabulary + LM）

规划全貌见 `docs/ROADMAP-RIME-PARITY.md`；本批覆盖 P0 / P5-lite / P3 / P1 / P2 / P4，并补齐 Rime preset vocabulary 的部署语义。

#### Enter 上屏原始拼音（2026-11-01）
- 新默认语义：预编辑激活时 Enter 把已输入的拼音原码原样上屏（含已敲入的
  `'` 分隔符），不进用户词典学习，可在中文模式下直接落拉丁字母；空格仍
  上屏首选汉字；预编辑为空时 Enter 透传给应用（换行不受影响）。
- 配置链路：`engine.enter_action = "raw" | "candidate"`（默认 `raw`；
  `candidate` 恢复旧行为=与空格一致上屏首选），贯穿 engine-core
  `EnterAction`（`session::handle_enter`）、ior-config model/schema
  （默认表新增该键）、fcitx5-addon `to_engine_config` 映射。
- 文档与路线图同步：README 配置示例、`docs/ROADMAP-RIME-PARITY.md`
  （「Enter 行为可配 / Enter 上屏原码」标记 ✅）、
  `docs/M0-FRONTEND-TEST.md`、`crates/fcitx5-addon/cpp/README.md`。
- 回归单测：`session_flow.rs` 新增 Enter 原码上屏 + 空预编辑透传、`'`
  分隔符原样保留、`candidate` 模式同空格三例；ior-config schema 增
  `enter_action` 非法值用例；`cargo test --workspace` 299/299 通过。
- 重装 `libior.so`（md5 `e7cdf52ab3cc9d2f5fbd353e423a70f6`）后 fcitx5
  真机复核：GTK3（zenity）`nihao`+Enter→`nihao`、`nihao`+空格→`你好`、
  `ni'hao`+Enter→`ni'hao`、`vk`+Enter→`vk`；XIM（xterm）单行组合
  `nihao`+Enter、`nihao`+空格 → `nihao你好`（行尾 Enter 透传结束行）；
  `engine.enter_action = "candidate"` 写入 config.toml 重启后
  `nihao`+Enter→`你好`，删配置重启还原默认。
- 复核方法备忘：`fcitx5-remote -s ior` 仅作用于当前聚焦 IC，自动化脚本
  必须在目标窗口聚焦注册 IC 之后再切换、并断言 `fcitx5-remote -n`＝`ior`
  （本机新窗口默认 IC 是 rime，其 Enter 同样上屏原码，不断言极易误判）。

#### 音节表补全与 houxuanci 回归（2026-11-01）
- `engine-core` 的 `SYLLABLES` 由 403 补到 425：依据 bundled luna_pinyin
  增补 22 个读音（`xuan`、`zen`、`kui`、`dei`、`nang`、`eng`、`lve`、`nun`、
  `nia`、`pia`、`zhei`、`sei`、`tei`、`biang`、`cei`、`din`、`fiao`、`fong`、
  `wong`、`yai`、`eh`、`lvan`），不发明数据。安装词库的 423 个去重 key
  token 已全部可切分；`houxuanci` 不再只能切成 `hou|xu|an|ci`。
- 回归单测：`segmentations("houxuanci")` 首选 `hou|xuan|ci` 且保留
  `hou|xu|an|ci`；`candidates_with` 即使面对更高频的 4 音节 `后续按次`，
  仍让 3 音节的 `候选词`（`hou'xuan'ci`）居首，并保证 `后续按次` 可达。
- 双拼表重新生成并保持幂等：小鶴的 `lvan`、微軟的 `eh` 无法用两键表达，
  转换脚本记录缺口到表头并继续；解码优先 `lve`/`nve` 规范拼写而非
  `lue`/`nue` 别名，`lvan`/`luan` 仍按字典序取常用 `luan`。回环单测显式
  登记 `lue`/`lve`、`luo`/`lo` 及自然碼/微軟 `lvan`/`luan` 碰撞；
  `cargo test --workspace` 296/296 通过。
- 重装 `libior.so`（md5 `1f78e8062e0dc22ecc4d553b3cea251f`）后 fcitx5
  真机复核：全拼 `houxuanci` 候选窗可见 `hou'xuan'ci` 与第 4 条「候选词」，
  `xuanze` + 空格落盘「选择」。

#### 候选窗 preedit 不再内联回显（2026-11-01）
- addon `updateUI` 由 `panel.setClientPreedit(...)` 改为 `panel.setPreedit(...)`：
  拼音原码只显示在候选窗顶部（候选上方），不再写入客户端文本域；空 preedit
  仍走 `panel.reset()`。
- GTK `zenity --entry` 真机 + OCR 复核：输入 `nihao` 时输入框保持占位符
  `type here`，`ni'hao` 与「你好 / 逆号 / 拟好」全部出现在候选窗内。
- 安装的 `/usr/lib/x86_64-linux-gnu/fcitx5/libior.so`
  md5 `8939ce133b11aae1476348c193444ce9`。

#### 默认简体与不完整输入前缀回退（2026-11-01）
- `dict-tools compile` 新增 `--simplify`：构建期用 vendored OpenCC ver.1.4.2
  t2s 表（`data/opencc/TSPhrases.txt` 最长短语优先 → `TSCharacters.txt`
  单字回退）转换候选汉字，再按简化后的 `(key, hanzi)` 重新归一化去重。
  引擎与运行时零 OpenCC 依赖；表为 Apache-2.0，来源与哈希见
  `data/opencc/README.md`。
- `scripts/install-core-dict.sh` 默认 `compile --simplify`。本轮改写 268,003
  词条，简化后同音同形合并使词条数 429,870 → 427,661（293,168 keys 不变），
  `.ior` 9,424,662 字节；`core.gram` 重新训练为 38,176 / 276,582 / 297,084
  unigram / bigram / trigram。真机 `tianqi/jintian/nihao/zhongguo` →
  天气 / 今天 / 你好 / 中国，`jintiantianqibucuo` → 今天天气不错。
- `engine-core` 新增按「去 `'` 平铺拼写」排序的前缀索引；当完整拼式、
  用户词、简拼等常规步骤均无候选时，`decoder` 用去分隔符的原始输入做前缀
  回退，每 key 取最高频词条。完整输入候选顺序不变；`n` → 你、`nih` →
  你会 / 你好、`nihao` 仍首选 你好。
- 验证：`cargo test --workspace` 292/292（新增简化、前缀与端到端用例），
  clippy / fmt / 行数门禁全绿；`engine-core/examples/probe` 加入
  `n/ni/nih/niha/nihao` 回归样例。

#### 品牌与第二轮复审（2026-11-01）
- 新增自有图标 `assets/ior.svg`（含 48×48 PNG 变体）；`inputmethod/ior.conf` 的占位
  `Icon=fcitx-pinyin` 改为 `Icon=ior`，CMake 安装到
  `share/icons/hicolor/scalable/apps/`（fcitx5 主题图标约定）。
- 复审 `docs/ROADMAP-RIME-PARITY.md`：刷新现状、13 项差距表、P0–P5 状态与
  下一批优先级（P2 质量收尾 / per-IC 隔离 / 配置闭环）；README 的 crates 表、
  里程碑与配置说明同步。

#### LM 接入与全量词库训练（2026-11-01）
- `Session` 新增 `lm: Option<GramModel>` 与 `set_lm`；`session::candidates` 在装有
  模型时走 `decoder::candidates_with_lm`，无模型保持原三步路径。
- addon 启动时按 `$XDG_DATA_HOME/fcitx5/ior/core.gram` → `/usr/share/fcitx5/ior/core.gram`
  加载模型（缺失静默跳过、损坏打印后回退），`new_engine_with_lm` 可供测试注入。
- 修复全量词库训练 `.gram` 的 `u32` 头溢出：raw 总权重超限时，writer 对所有计数
  统一除以同一除数（非零值保底 1），保证头与值区严格自洽；reader 的等值校验不变。
  luna+essay 计 38,979 unigram / 279,175 bigram / 297,665 trigram，raw 权重
  74,911,345,415 → 序列化头 4,161,752,858，文件 6,270,034 字节。
- `scripts/install-core-dict.sh` 从**已编译**的 `core.ior` 导出临时 TSV 后训练
  `core.gram` 并随词典安装，preset 短语一并进入模型；`.gram` 构建产物不入库。
- 真机整句：`jintiantianqibucuo␣` → 今天天氣不錯，`woxiangqubeijing␣` →
  我想去北京（`docs/M2-VERIFY.md`）。

#### P0 = M1：词库二进制与加载
- `.ior` 格式升级 **v2**：13 字节头 + key 索引区（varint 长度前缀、key 升序去重）+ 值区
  （freq 降序），freq 采用 LEB128 varint；读取端 v1/v2 双兼容，损坏输入报偏移与条目上下文。
- `engine-core`：`Dictionary::from_ior_bytes` / `from_ior_layers`（base→领域→用户多词典叠加，
  freq 求和）；core 自带最小 reader，仍零依赖、无 unsafe；`builtin` TSV 保留为回退。
- `dict-tools`：新增 `compile`（ior TSV / rime dict.yaml 表自动识别 → .ior v2）与
  `validate`（结构校验，`--dump-syllables` 导出音节清单）；新增 `source.rs` / `varint.rs` 模块。
- 新增 `ior-bench` crate（自研 Instant 计时，不引 criterion）：10 万词编译 **125 ms**
  （目标 <1s）、加载中位 26.7 ms、lookup **P99 0.39 µs**（目标 <10 µs）。
- `data/README.md`：v2 字节布局规范与 rime 词库导入示例。

#### P5-lite = M4 先行项：分页 / Shift 中英 / 中文标点
- `engine-core`：`Session` 增加分页状态（`page_count/current_page/next_page/prev_page/
  select_flat`，`page_size` 真正生效，数字键按当前页偏移选词，改码页归零）；
  `process_shift` 中英切换（`ShiftAction::{CommitRaw,CommitBest,Clear}` 三态可配）；
  新增 `punct.rs` 数据驱动中文标点（含 “” ‘’ 配对交替、全角映射，`chinese_punct` 开关）。
- FFI 升级 **ABI v2**（9→18 符号）：翻页 `page_next/prev/page_info`、候选点击改
  `ior_engine_select`（页内索引直提，修复翻页错位）、`ascii_mode/set_ascii_mode`、
  Shift/PageUp/PageDown keysym、userdb 三符号（见 P3）。
- C++ 薄壳：候选点击不再合成数字键；Page_Up/Down 翻页；Shift 释放且未作修饰时切换中英；
  候选列表页大小统一为引擎当前页（消除 5 vs 10 不一致）。

#### P3 = M3：用户词典持久化
- `engine-core`（无 I/O，只收/回 bytes）：`user_dict_store.rs` —— 快照
  `to_snapshot/from_snapshot`（`# ior userdb v1` TSV）、append-only 日志
  `log_line/replay`、压实 `compact`（幂等）、时间衰减 `decay`（整数次减半、零频清除）、
  云备份 `export_tsv/import_tsv`、合并 `absorb`。
- addon 层：`ior_engine_userdb_save/load/decay`；C++ 侧 userdb 路径
  `$XDG_DATA_HOME/fcitx5/ior/userdb.tsv`，启动按 mtime 差做 30 天半衰期衰减；
  全部四条学习路径（键盘提交/候选点选/Shift 切换附带提交/析构兜底）均落盘快照
  （快照即压实，失败静默不阻断输入）。

#### P1 = M2a：拼式管线数据化（模糊音查询化 + 简拼 + 双拼框架）
- 模糊音从「构建期烘焙进词典 key」改为**查询侧等价类展开**（`spelling.rs`：
  `syllable_variants`/`key_variants`，声母×韵母独立组合、跨变体取最高频不叠加）；
  词典 key 保持全拼规范形，`from_tsv`/`from_ior_bytes` 系列去模糊参数。
- 简拼：`Dictionary` 新增声母首字母 BTreeMap 索引 + `lookup_initials` 前缀查询，
  简拼候选排全拼之后、每 key 一条（`jt`→今天/`jin'tian`）。
- 双拼：`DoublePinyin{Off,Natural,Xiaohe,Mspy,Custom}`；`double_pinyin::builtin`
  用 `include_str!` 内置自然碼/小鶴/微軟三张真实表，`session::new_session_with`
  构造时自动装表；`Custom` 仍可加载宿主表，失败回退全拼。
- 配置：`ior-config` 同步五值枚举并接受 rime 别名 `flypy`（= 小鹤）。
- addon `candidates` 薄封装保持原签名，宿主零改动。

#### 数据导入（P0 收尾，网络恢复后落地）
- 词库：导入 rime **luna_pinyin**（LGPL-3.0，出处与许可保留在文件头），
  `compile` 产出 **70,055 词条 / 19,920 键**，`data/dicts/core.ior`（P0 时约 730 KB，
  接入 essay 后约 9.4 MB；按仓库策略不入库，`scripts/install-core-dict.sh` 一键编译安装）。
- `dict-tools` 权重解析增强：rime 词库的百分比权重（如 `99.93%`）按万分比
  整数化；零权重（`0`/`0%`）按 rime 语义视为**剔除条目**而非权重 1。
- 双拼真实键位表：新增 `scripts/convert-rime-double-pinyin.py`，对上游
  rime-double-pinyin schema 的 `algebra` 规则逐音节**求值**，转出自然碼/
  小鶴/微軟三张键位表（`data/double-pinyin/*.tsv`，GPL-3.0 出处注明），零冲突。
- `engine-core` 双拼框架扩展：支持多字母声母行（`zh/ch/sh<TAB>key`）、
  同键多零声母音节（自然碼 `e/ei/en/eng/er` 共享 e 键）、`;` 键
  （微軟 `ing=;`）；三张真实表对 404 音节逐码回环单测（仅 `lo`/`luo`
  方案固有碰撞，显式登记）。

#### P0 数据完整性：preset vocabulary（essay）部署语义
- 背景：`luna_pinyin.dict.yaml` 只提供字词与生僻词，常用短语（天氣/今天/你好/中國）
  在 Rime 部署期由 `essay.txt`（preset vocabulary）按字音编码，不写入 dict.yaml。
  旧 `tianqi→蚕戚` 并非 `.ior` 读取 bug：`parse_ior`/`dump_ior` 与 dict-tools
  `export` 逐字节一致；根因是缺少多字短语，旧候选由真实字频与缺词造成。
- `dict-tools/src/preset.rs`：解析 `phrase<TAB>weight`；按 Rime 语义只保留单字
  读音占比 ≥5% 的音，最长匹配 DFS、每短语最多 32 码组合、短语最长 32 字；
  显式词库短语优先，零/低于 `min_phrase_weight` 的短语丢弃；权重以
  `WEIGHT_SCALE=100` 定点化。
- `source.rs`：解析 `use_preset_vocabulary` / `vocabulary` / `max_phrase_length` /
  `min_phrase_weight`；启用 preset 时，缺失权重取 essay 权重，百分比按
  `essay_weight * pct / 100`（定点后等价于 `essay_weight * pct`）。
- CLI：`compile <in> <out.ior> [--vocabulary <path>]`；未显式指定时从输入同级
  目录读取 `essay.txt`，与源词条合并后统一排序去重。
- 数据：`data/dicts/essay.txt`（rime-essay，LGPL-3.0，442,685 短语），重编
  `core.ior` 为 293,168 keys / 429,870 词条 / 9,444,158 字节，compile 约 3.5 s；
  引擎确认 `tian'qi`→天氣、`jin'tian`→今天、`ni'hao`→你好、`zhong'guo`→中國。

#### P2 = M2b：整句解码（`.gram` n-gram 语言模型 + beam search）
- `.gram` v1 二进制语言模型格式（规范以 `engine-core/src/lm.rs` 模块文档为权威）：
  24 字节头（magic `IOGRAM` + version + order + 4×u32 LE 计数）+ unigram/bigram/trigram
  三段（索引区 `varint(len)+utf8 key` 严格升序、值区 varint 计数，varint 与 `.ior` v2
  同为严格 LEB128）。engine-core 零 I/O 读取（`lm::from_gram_bytes(&[u8])`，损坏输入
  报 offset/key 序号）；引擎内部 packed key（unigram u32、bigram/trigram 3×21 bit u64），
  打分零字符串分配。
- dict-tools 新增 `train <in> <out.gram>`（ior TSV / rime dict.yaml 自动识别 → 词表内
  **字符级** n-gram，按词频加权、窗口不跨词边界——离线仅有词表可作语料，语料级模型待
  真实数据）与 `lminspect`（计数/总权重/top key 校验读取）；`gram.rs` 双端 golden bytes
  互锁（47 字节样本）。
- 整句 beam search（`engine-core/beam.rs` + `beam_search.rs`，纯函数、每轮新 Vec）：
  词 lattice（每起点×词长探测拼写变体，含 `(0,n)` 全句 key 覆盖用户整句学习）+
  bucket-per-position 搜索（按位置分桶、sort+dedup+truncate 修剪）；打分 = Stupid
  Backoff 三元回退（惩罚 0.4/级，OOV 伪计数 0.5 杜绝 -inf）+ `freq_weight·ln(dict_freq)`
  + `user_weight·ln(USER_BOOST+user_freq)` + 整句完成加成；`BeamParams` 全量可调
  （默认 beam_width 8），不新增 EngineConfig 字段。
- 接线：`decoder::candidates_with_lm(dict,user,Option<&GramModel>,fuzzy,raw,limit)`——
  无模型/简拼/不可切分/音节数 < `MIN_BEAM_SYLLABLES`(3)/beam_width=0 一律回退旧三步
  拼装；beam 结果尾部合并旧路径候选（去重、按 limit 截断），任何输入不劣于 M0。
  `session.rs` 增加可选 LM 字段与 `set_lm`，addon 启动加载 `core.gram` 并接入；
  模型缺失/损坏时自动回退旧路径。
- bench：新增场景 [4] 整句解码（dict-tools 训练 → engine-core beam 计时，兼作跨 crate
  格式互锁）与 `--help`；fixture 8 音节整句 P50 约 107 µs，top1 = 今天天气不错很好
  （LM 链式打分胜过 金田…）。`crates/bench/tests/gram_interlock.rs`：常量对齐、
  字节互认、整句端到端、坏模型拒收。

#### CI 与工程
- `.github/workflows/ci.yml`：fmt/clippy/test + 行数红线（400/800 规范脚本
  `scripts/check_line_limits.sh`）+ bench 参考性回归（P0 基线门禁不阻断）。

#### P4 = M3.5：配置体系第一步（新 crate `ior-config`）
- **TOML 子集解析器**（零第三方依赖、无 unsafe、纯函数）：`[section]`/`[a.b]`
  表头、`key = value`（含点分键）、基本字符串（`\" \\ \n \t \u{XXXX}`）、
  十进制整数、布尔、单行数组（嵌套一层）、`#` 注释；解析失败一律返回带
  1-based 行/列的 `ParseError`（`line N, column M: ...`），绝不 panic。
  多行字符串/浮点/日期/内联表/`[[数组表]]`/重复表头/数字键等越界语法给出
  明确报错。
- **配置 schema**（`model.rs`/`schema.rs`）：键名与默认值 1:1 对齐
  `engine-core/config.rs`（`engine.shift_action`=`commit|temp|none`、
  `engine.double_pinyin`=`off|natural|xiaohe|mspy|custom`（`flypy` 为小鹤别名）、
  `chinese_punct`/`user_learning`/`page_size`/`max_candidates`、
  `[engine.fuzzy]` 8 开关、`switches.<name>` 动态布尔表、`punct.<name>`
  字符映射占位）；错误带点分路径（如 `engine.shift_action: expected one
  of ...`），未知键收集为 warnings 不阻断加载。
- **用户 patch 叠加**（`patch.rs`）：`apply(default, user) -> Result<Config,
  String>` 深合并（表内按键合并、数组整体替换、类型不匹配报带路径错误）；
  `serialize_config/serialize_table` 输出确定性格式（标量在前、表头在后、
  2 空格缩进、插入序键序），parse→serialize→parse 语义等价。
- 已接线 addon：`new_engine` 读取 `$XDG_CONFIG_HOME/fcitx5/ior/config.toml`
  （缺失/无效回落默认），并按用户数据目录 → 系统目录 → builtin 顺序加载
  `core.ior`；`new_engine_with` 保留测试注入 Config+Dictionary。

#### 验证
- `cargo test --workspace`：**292/292** 通过；`clippy -D warnings`、
  `cargo fmt --check`、行数门禁全绿；fcitx5 C++ cmake 构建通过，`nm -D` 18 符号。
- **真机回归**（Ubuntu noble/X11/fcitx5 5.1.7/GTK，xdotool 合成键序）：
  全拼 `tianqi/jintian/nihao/zhongguo` 首选 天气/今天/你好/中国；自然码
  `jntm/vsgo/nihk` 首选 今天/中国/你好；不完整 `nih` → 你会、`n` → 你；
  整句 `jintiantianqibucuo` → 今天天气不错。记录见 `docs/M2-VERIFY.md`。
  M1 批次的翻页/标点/Shift/userdb 四路落盘见 `docs/M1-VERIFY.md`。

### change(engine)：中英切换等同回车——带出未上屏内容，`shift_action` 配置退役

- **行为变化（用户决策）**：中文模式输入半截拼音（含暂存选字）后切到
  英文（Shift / 托盘 / FFI `set_ascii_mode` 任一路径），不再按
  `shift_action` 处理，而是**完全等同回车**：走 `enter_action` 同一
  逻辑——默认 `raw` 原样上屏（如 `ni'hao` → 上屏 `ni'hao`），
  `enter_action = "candidate"` 时上屏首选候选（学习照常、span 暂存
  汉字携带上屏）。切回中文或无待上屏内容时行为不变（仅切模式）。
- **配置移除**：`engine.shift_action`（`commit|temp|none`）随之退役——
  三态被 `enter_action` 单轴取代，engine-core `ShiftAction`、
  ior-config model/schema/patch 镜像删除。旧配置文件中的
  `shift_action` 键降级为 unknown-key 警告（原为加载警告通道），
  不再报错、不影响加载。
- **历史**：b6b407d 曾把默认从 `commit` 改 `none`（防误上屏）；本次
  反转为"切换即回车"，与主流输入法（搜狗等）切英文带出原码一致。
- **ABI 不变**：`ior_engine_set_ascii_mode` / Shift keysym 语义仅
  commit 内容变化，符号集与签名不动。
- 测试：`process_shift` 四层断言改写（engine-core 默认原码上屏、
  candidate 路径学习、空缓冲静默、span 暂存带出），ffi/engine_state
  的"丢弃"断言改为"上屏"断言；378 tests / clippy / fmt / 行数门禁全绿。
