# ior fcitx5 addon（C++ 薄壳 + 构建安装）

薄壳只做胶水：把 fcitx5 5.1.x 的按键/焦点事件经共享 C ABI 转给 Rust
统一宿主控制器，再把面板与上屏文本刷回 fcitx5。全部输入法与宿主交互逻辑
（Shift 中英切换、语音/润色热键与防重复、删除自造词、30 天用户词典衰减、
模型配置 `0600` 持久化与热重载）均沉淀在共享 crate `crates/ior-ffi`
（`ior_engine`，与 macOS `crates/macos-imk` 复用同一份实现）。

源文件（`CMakeLists.txt` 的 `add_library(ior MODULE ...)`）：
`ioraddon.h`（引入共享头文件 `crates/ior-ffi/include/ior_engine.h` + 引擎类）、
`ioraddon.cpp`（薄胶水：按键转发到 `ior_host_key_event`、执行 `IOR_HOST_ACT_*`、
fcitx5 定时器与面板绘制）、`voice_panel.{h,cpp}`（语音面板顶部状态/快捷键栏与
实时转写/润色多行换行布局，单测 `voice_panel_test.cpp`）、`config_ui.{h,cpp}`
（fcitx5 配置界面：语音识别与润色模型 URL / 模型名称 / 验证密钥 / 预填内置且
可编辑的润色提示词，同步持久化到用户家目录下的 `config.toml` 并热生效）。

已在 fcitx5 **5.1.7**（Ubuntu noble）编译并三前端实测通过；语音热键的真机
回归见 `docs/VOICE-E2E-V3.md`（开关式 + ctrl+1 润色全量 27 项 GUI E2E 已于 2026-12-09 通过）。

## 前置依赖

```sh
sudo apt-get install -y --no-install-recommends \
  libfcitx5core-dev libfcitx5utils-dev libfcitx5config-dev \
  libwayland-dev cmake ninja-build pkg-config
```

## 构建与安装（系统级，实测路径）

```sh
cd crates/fcitx5-addon/cpp
cmake -S . -B build -G Ninja -DCMAKE_INSTALL_PREFIX=/usr
cmake --build build            # 自动先 cargo build --release -p ior-ffi
sudo cmake --install build
sudo gtk-update-icon-cache -f /usr/share/icons/hicolor  # 刷新主题图标缓存
```

注意：图标改动（或从旧路径清除）后必须刷新 hicolor 缓存并重启 fcitx5，
否则托盘 logo 可能解析到已删除的路径而消失。

安装布局（fcitx5 约定）：

| 文件 | 目标 | 说明 |
|------|------|------|
| `libior.so` | `/usr/lib/<arch>/fcitx5/` | 模块名必须带 `lib` 前缀（`Library=libior`） |
| `ior.conf` | `/usr/share/fcitx5/addon/` | addon 元数据 |
| `inputmethod/ior.conf` | `/usr/share/fcitx5/inputmethod/` | 输入法注册 |
| `assets/ior.svg` / `ior-48.png` | `/usr/share/icons/hicolor/{scalable,48x48}/apps/` | `Icon=ior` 的主题图标 |

注意：`cmake --install --prefix` 改不动 configure 期固化的安装目录，
请务必在 configure 时传 `-DCMAKE_INSTALL_PREFIX`。用户级
（`~/.local`）安装不可用：`~/.local/lib/fcitx5` 不在 fcitx5 5.1.7 的
addon 库搜索路径中。

## 启用与快速验证

```sh
fcitx5 --replace &             # 重载 addon（或注销重登）
fcitx5-remote -s ior           # 切到 ior（也可用 fcitx5-configtool）
# GTK3 / Qt5 / XIM 三前端任意应用中输入：
#   nihao + Space → 你好    xian + 2 → 选次候选    vk + Space → 原样透传
#   Shift 单击（无修饰组合）→ 中/英切换    , → ，（中文标点）
#   Page_Down / Page_Up 或 - / = → 候选翻页（编码激活时；键可配）
```

## C ABI（v3）

`ior_engine_abi_version()` 返回 **3**；共 **72 个** `ior_` 符号
（19 个核心/查询、17 个 voice 增补、10 个模型/提示词配置 UI 与热重载
`config_*` / `set_model_config` / `reload_config`、2 个全角
`full_width`/`set_full_width`、1 个删除自造词 `candidate_delete`，以及
23 个跨平台统一宿主控制器与原生 PCM 采集增补 `ior_engine_new_with_dirs` /
`ior_host_*`）（唯一头文件 `crates/ior-ffi/include/ior_engine.h`，Rust 侧源
`crates/ior-ffi/src/ffi*.rs`）。
v3 相对 v2 的变化（破坏性，仅语音族）：

- **开关式语音输入**：`ior_engine_voice_start(engine, surrounding, cursor)`
  （热键在 idle / error 态按下）开始采集；签名保留 surrounding / cursor
  但**忽略**（薄壳传 nullptr / 0），光标上下文不进任何 prompt。录音期间
  `partial_text` 返回面板 preedit 文本（润色开启且有结果 = 润色结果，否则
  原始转写）、`transcript_text` 返回原始转写，均仅用于显示；热键再按一次
  → `ior_engine_voice_finish` 进入 finalizing 并跑最终轮（全量 ASR →
  已开启润色则一轮 LLM → 上屏），`poll` 返回 1 后 `take_text` 取文本上屏；
  `cancel`（Esc / 失焦 / finalizing 期间再按）整体丢弃。**零持久化**：
  无转写历史、不写词典、不落文件。
- **润色开关（纯追加，ABI 仍为 3）**：
  `ior_engine_voice_polish_hotkey_keysym` /
  `ior_engine_voice_polish_hotkey_mods` /
  `ior_engine_voice_polish_hotkey_name`（均 `const IorEngineC*`；润色不可用
  时 keysym / mods 返回 0：llm 关、voice 关、`polish_hotkey = "none"` 或与
  `voice.hotkey` 同键）；
  `ior_engine_voice_polish(IorEngineC*)` 在 recording 态切换润色开关并返回
  新标志 0/1（其他状态空操作、返回当前标志）；
  `ior_engine_voice_polish_armed(const IorEngineC*)` 读当前标志 0/1。
  不按润色键绝不调用 LLM，原文直接上屏。
- **删除符号**：`ior_engine_voice_toggle`、`ior_engine_voice_stop`、
  `ior_engine_voice_hotkey_mode`（连同 `[voice] hotkey_mode /
  release_action` 语义一并移除；配置里残留只告警）。状态码：
  0 idle / 1 recording / 2 finalizing / 3 error。

v2 相对 v1 的变化：

- **候选只暴露当前页**：`ior_engine_candidate_count` / `candidate`
  上限从平铺 10 改为 `page_size`（默认 5）内的当前页；翻页由
  `ior_engine_page_next` / `page_prev`（循环，返回 1=页变化、0=无
  操作）驱动，`ior_engine_page_info` 返回 `(当前页+1)<<16 | 总页数`
  （无候选=0）。
- **候选点击按页内索引提交**：`ior_engine_select(engine,
  page_local_index)` 直接提交当前页第 N 个候选（返回提交文本，无效
  索引返回 `""`），学习/清码与数字选词一致。替代 v1 的「合成数字
  键」方案，修复翻页后点击错选。
- **候选窗删除自造词**：`ior_engine_candidate_delete(engine,
  page_local_index)`（纯追加，ABI 仍为 2）是 select 的删除对应物——
  按同一页内索引删掉候选背后的**自学习记录**（0 已删 / 1 非自造词、
  词库原词只读 / 2 越界 / -1 null），组合不丢，删除键与学习键严格
  镜像（span 候选删 span 键、整句候选删 normalized 键）。薄壳在
  托盘图标菜单注册状态区动作 `ior-delword`（Del word；classicui 的
  状态区动作渲染在托盘，不在候选窗上）：点击进入
  一次性删除模式（aux 行提示），悬停高亮为 classicui 原生，再点击
  要删的候选即删并立即 `userdb_save` 落盘；Esc / 任意键 / 再点动作
  退出。classicui 5.1.7 只把候选左键点击转发给引擎（hover 无 IME
  回调），故「悬停删除」以悬停高亮 + 角标进入删除模式实现。
- **中英切换**：`ior_engine_ascii_mode`（0 中文 / 1 英文）与
  `ior_engine_set_ascii_mode`（变化时走 core Shift 语义处理未上屏
  编码：CommitRaw/CommitBest/Clear 可配；返回新状态）。
  `ior_engine_process_key` 的 `Shift_L`/`Shift_R` keysym 也会切换
  （**按下即触发**）；本薄壳走「释放时切换 + 修饰检测」路径，不把
  Shift 透传给 `process_key` —— 两种机制**择一使用**，同时启用会
  切换两次。薄壳对 Shift **按下与释放都消费**（filterAndAccept）。
- **AltTrigger 前置（实证要点）**：fcitx5 全局默认
  `Hotkey/AltTriggerKeys=Shift_L` 在**引擎派发之前**消费 Shift——
  journal 打点证明引擎从未收到 Shift（普通键均到达），薄壳的
  filterAndAccept 赢不了这个时序。因此用户须清空
  `~/.config/fcitx5/config` 的 `[Hotkey/AltTriggerKeys]`（备份
  `config.bak-ior`），Shift 才会进入 ior 完成中英切换。切换成功后
  面板短暂显示 English / Chinese 提示（1s 后自动清除，组合中不清）。
- **全角/半角**：`ior_engine_full_width`（0 半角，默认 / 1 全角）与
  `ior_engine_set_full_width`（设新值返回新状态；不动未上屏编码）。
  全角时空闲键上屏全角形：中文模式数字/空格/大写字母（`１２３`、
  `U+3000`、`Ａ`，拼音组码不变），英文模式字母/数字/空格
  （`ａｂｃ１２３`）。**标点不归此开关管**，只跟 `chinese_punct` 走
  （默认 false 半角符号，与 半/全角 相互独立，对齐搜狗双开关）。C++ 薄壳注册状态区动作
  `ior-fullwidth`（fcitx5 托盘图标右键菜单 + 候选窗右侧，勾选式），
  每次激活重新挂到输入上下文状态区；切换后面板短暂显示
  Full-width / Half-width 提示。默认半角，`[engine] full_width = true`
  可改启动默认。
- **中文标点**：中文模式下可打印 ASCII 标点经引擎映射后上屏
  （`，。；：？！（）【】《》……——` 等，引号 `"`/`'` 交替开闭）；
  编码未上屏时先提交首选候选再接标点；`chinese_punct` 关闭或会话
  `ascii_punct` 打开则原样透传。
- **用户词典持久化**（v2 内纯追加，ABI 仍为 2）：
  `ior_engine_userdb_save / load / decay` 三符号。薄壳把学习词典存到
  `$XDG_DATA_HOME/fcitx5/ior/userdb.tsv`（未设 `XDG_DATA_HOME` 则
  `$HOME/.local/share/fcitx5/ior/userdb.tsv`，目录首次访问即建）；
  引擎初始化时 `load`（返回 1=文件不存在，是正常冷启动，非错误；
  引擎自动识别快照/append-only log 格式并**叠加**进当前词典），成功后
  按文件 mtime 与当前时间差调 `decay(delta, 30 天秒数)` 做时间衰减
  （半衰期 **30 天**、整次减半，mtime 不可得则跳过）；每次上屏
  （空格/数字提交、候选点选、Shift 切换附带提交）后即 `save`——保存
  就是写快照（= 压实），失败静默，持久化绝不阻断输入。save=0/2(IO)/
  -1(null)；load=0/1(不存在)/2(IO)/3(格式)/-1；decay=0/-1
  （`half_life=0` 合法=不变）。

无头/无 X 环境用示例自测引擎链路：
`cargo run -p fcitx5-ior --example m0_demo`。

## 验证清单（按前端逐个测）

| 前端 | 验证方法 | 期望 |
|------|----------|------|
| GTK3 | `zenity --entry`（`GTK_IM_MODULE=fcitx`） | `nihao` preedit `ni'hao`，候选含「你好」，空格上屏 |
| Qt5 | `kdialog --inputbox t`（`QT_IM_MODULE=fcitx`） | 同上；数字 1-9/0 选词；候选可鼠标点选提交 |
| XIM | `xterm`（`XMODIFIERS=@im=fcitx`） | 同上；退格缩短 preedit，Esc 清空 |

补充：`xian` 应出「现 / 先 / 西安」（音节歧义）；预编辑激活时 Enter
被消费用于上屏拼音原码（默认 `engine.enter_action = "raw"`，预期行为）。

## 薄壳实现要点（防止回归）

- 语音热键是**开关式**（`voice_keys.cpp` 的 `handleVoiceHotkey`）：press 在
  idle / error 态开始录音（error 态顺带清错），recording 态结束并进最终轮，
  finalizing 态取消；**release 不再结束录音**。X11 自动重复只把 press 交给
  引擎，且 Ctrl 先松开后重复会变成不带修饰位的裸 `` "`" ``——热键键物理按下期间
  的所有 press 必须在修饰位匹配**之前**吞掉；release 只记一个 50ms 的
  自动重复窗口（按键各一个，`voiceHotkeyReleasedAtUsec_` /
  `voicePolishReleasedAtUsec_`，无定时器），**只用于吞掉同键自动重复的
  release+press 对**（窗口内的 press 不触发任何状态迁移，到期静默失效；
  ctrl+1 的 release 不会吞 ctrl+` 的 press）。`reset()`（失焦）
  取消会话但**保留** `voiceHotkeyDown_`，否则新焦点窗口里被中止按住的
  自动重复会开一个新会话并误上屏（E2E 实测 bug）。
- 润色键（`voice_keys.cpp` 的 `handleVoicePolishKey`）：只在 recording 态
  消费 `ctrl+1`（`voice.polish_hotkey`）并调 `ior_engine_voice_polish`，
  其他状态原样透传、绝不抢应用快捷键；`voicePolishKeyDown_` + release 后
  50ms 窗口一起吞掉 ctrl+1 的自动重复，按住它不会切换两次。与
  `voice.hotkey` 同键的配置在 settings 阶段按 `none` 处理（journal 一行
  提示），面板不会显示一个按不出来的润色提示。
- sym 为 0 的按键事件（xkb 未映射键的 NoSymbol）在两个处理器开头直接放行：
  0 同时是 voice 关 / llm 关时引擎报告的 keysym，不能只靠 `sym != keysym`
  兜底（否则录音态按一个无映射键：LLM 开 + `polish_hotkey = "none"` 时会
  翻转润色；voice 关时会触发一次失败的开始）。
- 消费按键必须 `keyEvent.filterAndAccept()`：仅 `filter()` 会让原文
  回传应用，造成「原文+上屏」双重投递（实测踩过）。
- preedit 必须用 `panel.setPreedit(...)`，不要用 `setClientPreedit(...)`：
  后者把拼音内联进客户端文本域，输入时应用输入框会回显拼音（实测 bug）；
  改后拼音只在候选窗顶部显示，候选「你好 / 逆号 / 拟好」位于其下。
- 语音面板把顶部状态与热键提示放在 `auxUp`（`preedit`/`auxDown` 置空），
  实时转写/润色内容经 `voice_panel.cpp` 按列宽折行后放进纵向只读候选列表
  （`DisplayOnlyCandidateList` + `Vertical` + `cursorIndex=-1`）：classicui
  把 `auxUp` 与 `preedit` 拼在同一行（`single_paragraph_mode=true`），拆到纵向
  内容区既避免实时文本和「Esc 取消」碰在一起，也让长句与润色/原文分块折行显示。
- 5.1.x API：`reset(entry, InputContextEvent&)`、
  `create(AddonManager*)`、`FCITX_ADDON_FACTORY(单参)`、
  `CandidateWord` 抽象类需子类实现 `select`。
- FFI 返回指针仅在下一 `ior_*` 调用前有效：先拷入 `std::string`
  再构造 `fcitx::Text` / 候选列表。
- M0 已知简化：全部输入上下文共享一个引擎实例（M1 改 per-IC 状态）。

## 故障排查

- **`Group Item ior ... is not valid. Removed`**：`inputmethod/ior.conf`
  未装到位，或 addon 元数据（`/usr/share/fcitx5/addon/ior.conf`）缺失，
  或 `Library=` 与 .so 文名不符（应为 `libior` / `libior.so`）。
- **`Could not locate library libior.so`**：模块未装入 fcitx5 扫描的
  lib 目录（Debian 系为 `/usr/lib/<arch>/fcitx5`）。
- **`FCITX_ADDON_DIRS` 陷阱**：它是覆盖而非追加系统扫描路径，
  指向单目录会导致系统 addon 全部失载，排查时慎用。
- **切换到 ior 无反应**：`fcitx5-remote -n` 确认当前 IM；日志
  `fcitx5 --replace` 前台跑看 stderr。
- **符号缺失**：`nm -D /usr/lib/<arch>/fcitx5/libior.so | grep ior_engine_`；
  引擎静态链入，正常应只有 `fcitx_addon_factory_instance` 等导出。
