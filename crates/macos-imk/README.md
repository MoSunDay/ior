# ior macOS InputMethodKit 壳（Swift + 共享 Rust `ior-ffi`）

薄壳只做 macOS 平台胶水（`IMKInputController` + 自绘 `NSPanel` + `AVAudioEngine`），
全部拼音解码、双拼/模糊音、整句/暂存、Shift 中英切换、删除自造词、语音开关热键、
`ctrl+1` 润色开关、实时预览、ASR 降级链与 30 天用户词典衰减均由共享的
`crates/ior-ffi`（`libior_engine.a` + `include/ior_engine.h`）统一驱动，与 Linux fcitx5 完全对齐。

## 源文件

| 文件 | 职责 |
|------|------|
| `Sources/BridgingHeader.h` | 引入共享 C ABI 头文件 `crates/ior-ffi/include/ior_engine.h` |
| `Sources/KeyTranslator.swift` | `NSEvent`（`keyDown`/`keyUp`/`flagsChanged`）→ 规范 keysym 与修饰位 |
| `Sources/AudioCapture.swift` | `AVAudioEngine` 原生麦克风采集并重采样为 16 kHz s16le mono PCM，处理 TCC 授权 |
| `Sources/CaretLocator.swift` | 多屏 / 全屏 / Electron / 终端光标坐标计算与防溢出定位 |
| `Sources/CandidatePanel.swift` | 自绘无焦点 `NSPanel`（preedit、aux 双行语音/错误/模式/删词提示、候选与页码、悬停与点击） |
| `Sources/LexiconBridge.swift` | 纯函数/值类型 C ABI 个人词库与词包桥接（`ior_engine_lexicon_*` / `ior_engine_*_dict_*`） |
| `Sources/LexiconSheets.swift` | 纯函数 AppKit 弹窗（增改含改名+自动注音、语音误听快修、批量导入导出、高频自学习推荐） |
| `Sources/LexiconPreferencesView.swift` | 纯函数 AppKit「个人词库与词包」标签页布局、词条行渲染与 `.ior` 词包勾选区 |
| `Sources/PreferencesWindow.swift` | 原生双标签设置窗（「模型与润色」+「个人词库与词包」，保存即刻热生效） |
| `Sources/IorEngineHost.swift` | 进程内共享单实例 `IorEngineC*`、动作位分发（含快录与固定词条）、50 ms 轮询与 1 s / 8 s 定时器 |
| `Sources/IorInputController.swift` | `IMKInputController` 入口与系统输入法菜单（中英/全半角/删词/固定候选/个人词库/设置/重载配置/打开配置目录） |
| `Sources/main.swift` | `NSApplication` + `IMKServer` 启动与退出落盘 |

## 构建与安装

前置：Xcode Command Line Tools（`xcode-select --install`）与 Rust stable。

```sh
# 本机架构构建并安装到 ~/Library/Input Methods/ior.app（免 sudo，内置 core.ior / core.gram）
crates/macos-imk/scripts/build-macos.sh --install

# 构建 Apple Silicon + Intel 通用二进制（需先 rustup target add aarch64-apple-darwin x86_64-apple-darwin）
crates/macos-imk/scripts/build-macos.sh --universal
```

首次安装后注销并重新登录，在 **系统设置 → 键盘 → 输入法 → 编辑 → 中文（简体）** 中添加 **ior 拼音**。

## 配置与数据路径

- 配置文件：`~/Library/Application Support/ior/config.toml`（与 Linux 相同 schema，也兼容读取 `~/.config/ior/config.toml`）
- 个人词库：`~/Library/Application Support/ior/lexicon.tsv`（`0600` 原子写，拼音 + 语音识别/润色共享，零重启热生效）
- 用户自学习词典：`~/Library/Application Support/ior/userdb.tsv`
- 预编译词库 / 领域词包 / 语言模型：已打包进 `ior.app/Contents/Resources/{core.ior,domain-*.ior,core.gram}`；放到 `~/Library/Application Support/ior/` 可覆写，并在「个人词库与词包」标签页勾选即时热重载
- 本地 SenseVoice 模型：`~/Library/Application Support/ior/models/sensevoice-small/`（或 `scripts/download_models.sh --sensevoice`），自动探测 `PATH`、`/opt/homebrew/bin`、`/usr/local/bin` 中的 `sherpa-onnx-offline`

## macOS 权限与快捷键说明

1. **麦克风权限（TCC）**：首次按语音热键（默认 `ctrl+\``）会弹出系统麦克风授权，拒绝时面板会以 `[voice] microphone permission denied...` 明确提示。
2. **本地网络权限（macOS 15+）**：访问局域网 `http://node02:8000` / `http://node04:8081` 时系统会请求本地网络权限（`Info.plist` 已配 `NSLocalNetworkUsageDescription`），需点击允许。
3. **`ctrl+1` 润色热键冲突**：开启多桌面（Spaces）的 Mac 默认把 `Ctrl+1` 绑定给“切换到桌面 1”，会先于输入法被系统截走；可在 **系统设置 → 键盘 → 键盘快捷键 → 调度中心** 关闭该快捷键，或在 `config.toml` 中将 `voice.polish_hotkey` 改为例如 `"option+1"`。
4. **日志排查**：`log stream --predicate 'process == "ior"' --info` 或 `scripts/voice-doctor.sh --full`。
