# 2026-11-19 · 语音按住说话 + 上下文 prompt + node04 1.7B 部署

- **一句话**：`ctrl+grave` 从 toggle 推荐改为 **hold 按住说话、松开转写**，
  新增 `release_action` 控制松手丢弃；`context_chars` 把最近上屏文本尾部
  送进 vLLM 0.24 的 ASR `prompt`；部署侧新增无 systemd 的 node04 脚本，
  并把不存在的 `Qwen3-ASR-4B` 统一更正为 `Qwen/Qwen3-ASR-1.7B`。
- **变更点**：
  - 交互：`voice.hotkey_mode = "hold"` 成为 README 推荐；新增
    `voice.release_action = "transcribe" | "cancel"`（默认 transcribe），
    hold 松手可丢弃本次录音；toggle 语义不变且忽略该键。`ior_engine_voice_stop`
    改为调用 `voice_state::release`，按 release_action 选择 stop/cancel。
  - C++ 热键：release 路径优先匹配，松开用单独 keysym 命中，避免 hold
    松手被 modifier 掩码吞掉；X11 自动重复的 release+press 对用 50ms
    确认窗口吞掉，长按不会反复开始/取消；`pollVoice` 的 sd-event 周期
    定时器每次回调后显式 `setEnabled(true)` 重新武装，Final 事件不再滞留
    transcribing；录音跨窗口时用 `lastIc_` 空值防护，不再解引用失效 IC。
  - 上下文：新增 `voice.context_chars`（0..=2000，默认 0；典型 200），
    `voice::context::{tail_chars,remember}` 按 Unicode 字符计数截尾，
    空 prompt 不写入 multipart；`voice_worker` / `voice_live` 全链路传递，
    本地 SenseVoice 忽略。
  - 部署：`scripts/deploy-asr-node02.sh` 升到 `vllm[audio]>=0.24` 与 1.7B
    默认；新增 `scripts/deploy-asr-node04.sh`（venv +
    `start-stop-daemon`，`vllm==0.24.0+cu129` + torch 2.11.0 cu129，
    监听 18000，`ior-asr-ctl` 管理），说明见 `docs/NODE04-DEPLOY.md`。
  - 工具：`scripts/voice-doctor.sh` 检查 hold/release_action/context_chars，
    `context_chars > 0` 时用 `/version` 提示服务端是否 ≥ 0.24；
    `voice_cabi_driver.py` 的临时配置树补齐新键。
- **不变量影响**：默认值保持兼容（hold 已是既有可选模式，toggle 行为不变；
  `context_chars = 0` 时请求与旧版完全相同）；C ABI 符号数不变（此处只改
  `stop` 语义，第 12 个 voice 符号来自上一批次）；本地引擎与空 prompt 路径
  零行为变化；`prompt` 只作为 multipart 表单字段，不进入 URL。
- **测试覆盖**：
  - `voice_state`：hold 松开转写并更新 context、cancel 松手丢弃、
    context 为空时不上线。
  - `voice_worker` / `voice_live`：prompt 贯穿 worker 与 live 轮询。
  - `voice::engine`：断言 `prompt` 字段真正进入 multipart。
  - `voice::context`：多字节边界、追加与截尾。
  - `ior-config`：release_action/context_chars 的默认值与范围校验。
- **验证**：`cargo fmt --all --check`、`cargo clippy --workspace
  --all-targets -- -D warnings`、`cargo build --workspace`、
  `cargo test --workspace`（449 passed, 0 failed）、
  `./scripts/check_line_limits.sh`、addon `cmake --build build` 通过。

## Related Docs

- [语音不可用三根因（2026-11-07）](../2026-11-07/voice-unusable-three-root-causes.md)
- [node04 部署](../../../docs/NODE04-DEPLOY.md)
- [node02 部署](../../../docs/NODE02-DEPLOY.md)
