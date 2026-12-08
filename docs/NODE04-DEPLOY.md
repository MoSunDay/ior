# node04 语音服务部署（vLLM 0.24 + Qwen3-ASR-1.7B）

node04 没有 systemd，语音服务用独立账号 + venv + `start-stop-daemon` 常驻，
监听 **18000**（8000 已被 docker 占用）。本文记录 `scripts/deploy-asr-node04.sh`
的默认组合、客户端配置和排障入口。注意现网（2026-12-08 起）已对调：ASR 跑
在 node02（`scripts/deploy-asr-node02.sh` → `ior-asr.service`，
`http://node02:8000`），node04 跑润色用的 llama.cpp `llama-server`
（`http://node04:8081`，Qwen3.8-27B IQ4_XS）；本文的 node04 ASR 部署是
备选。客户端配置见下；真机回归见 `docs/VOICE-E2E-V3.md`。

## 为什么固定 cu129 / vLLM 0.24

- **vLLM ≥ 0.24** 才在 `/v1/audio/transcriptions` 消费 `prompt` 字段，
  ior 的 `voice.context_chars` 依赖它做 ASR decoder prompt（只进 ASR，不进 LLM）。
- PyPI 的 `vllm==0.24.0` 是 **cu13** 构建，需要 580+ 驱动；node04 为
  565.77，只能用官方 **cu129** wheel（`wheels.vllm.ai/0.24.0/cu129/`）。
- 默认同时安装 CUDA 12.9 的 torch 2.11.0 / torchaudio / torchvision，
  安装脚本会先验证 `torch.cuda.is_available()` 再装 vLLM。

默认环境按 node04 实测组合选择：Ubuntu 22.04 / Python 3.10 /
RTX 2080 Ti / 驱动 565.77 / CUDA 12.9 wheels。

## 一键部署

```sh
scripts/deploy-asr-node04.sh root@node04
# 国内镜像示例
scripts/deploy-asr-node04.sh node04 \
  --pip-index https://pypi.tuna.tsinghua.edu.cn/simple
```

远端需要：SSH（免密或交互 sudo）、`python3.10-venv`、`curl`、
`start-stop-daemon`；`--model-source modelscope` 还需要 `aria2c`。

常用选项：

| 选项 | 默认 | 说明 |
|------|------|------|
| `--asr-port N` | `18000` | ASR 端口（避开 docker 占用的 8000） |
| `--asr-model ID\|PATH` | `Qwen/Qwen3-ASR-1.7B` | Hugging Face/ModelScope id，或本地模型目录 |
| `--vllm-version V` | `0.24.0+cu129` | vLLM wheel 版本 |
| `--vllm-index URL` | `https://wheels.vllm.ai/0.24.0/cu129/` | cu129 wheel 索引 |
| `--torch-version V` | `2.11.0` | torch / torchaudio 版本 |
| `--torch-index URL` | `https://download.pytorch.org/whl/cu129` | PyTorch wheel 索引 |
| `--gpu-util F` | `0.85` | `--gpu-memory-utilization`；**每次部署都覆写 env**，低显存组合要每次显式传 `0.5` + `--asr-args '--max-model-len 8192'` |
| `--asr-args STR` | 空 | 追加给 `vllm serve` 的参数（引号包裹） |
| `--model-source S` | `auto` | `auto` / `modelscope` / `hf` |
| `--hf-endpoint URL` | `https://hf-mirror.com` | Hugging Face 下载镜像 |
| `--pip-index URL` | 官方 PyPI | pip 镜像 |
| `--python PATH` | `python3.10` | 创建 venv 的解释器（≥ 3.10） |
| `--min-free-mib N` | `12000` | 看门狗 `ensure` 拉起前要求的 GPU 0 空闲显存（MiB），写入 env |
| `--ctl-only` | 关 | 只更新 env / ctl / cron 看门狗，不重启、不冒烟（隐含 `--skip-install --skip-model --no-smoke`） |
| `--skip-install` | 关 | 跳过 venv/pip，只更新 env / ctl / cron 并重启 |
| `--skip-model` | 关 | 跳过模型下载（目录已就绪） |
| `--no-smoke` | 关 | 启动后不等待 `/v1/models` |

脚本在远端创建：

```
/home/vllm/venv/                     # Python 环境
/home/vllm/models/Qwen3-ASR-1.7B/    # 本地模型（离线加载）
/home/vllm/ior-asr.env               # 端口 / 模型 / GPU 参数
/home/vllm/ior-asr-ctl               # start|stop|restart|status|logs|ensure
/home/vllm/ior-asr.maintenance        # stop 置位、start/restart 清除；存在期间 ensure 不拉起
/home/vllm/ior-asr.ensure.last        # 最近一次 start 的 epoch；ensure 据此退避 300 s
/etc/cron.d/ior-asr-watchdog          # 每分钟 root 跑 ior-asr-ctl ensure（无 systemd 的替代）
/home/vllm/ior-asr.log               # vLLM 日志
/home/vllm/ior-asr.pid               # pidfile
```

模型预下载到本地后，启动器设置 `HF_HUB_OFFLINE=1`，运行时不再访问
huggingface.co。`--model-source auto` 优先 ModelScope（有 `aria2c` 时），
否则走 `--hf-endpoint`。

## 客户端（ior）配置

node04 固定走远端引擎。语音热键是开关式：第一次按 `ctrl+grave` 开始录音并
实时预览转写，再按一次结束 → 全量最终 ASR →（录音中用 `ctrl+1` 开启润色
时）一轮润色 → 上屏；未开启润色不调用 LLM，原文直接上屏；Esc / 失焦取消，
不上屏、不落盘。

```toml
[voice]
enabled = true
hotkey = "ctrl+grave"     # 第一次按开始，第二次按结束并上屏
polish_hotkey = "ctrl+1"  # 录音中切换润色；"none" 关闭
context_chars = 200       # 仅作 ASR decoder prompt（0=关），不给 LLM
live = true               # 实时预览转写（润色开启时含润色结果）

[voice.asr]
engine = "remote"
fallback = true

[asr]                     # 远端转写（原 [llm.asr] 已弃用，顶层 [asr] 优先）
protocol = "openai"       # 目前仅支持 openai
endpoint = "http://node04:18000/v1/audio/transcriptions"
model = "Qwen/Qwen3-ASR-1.7B"    # 也可 "auto" 启动探测 /v1/models
language = "zh"
timeout_ms = 15000
api_key = ""              # 可直接写密钥（空 = 不用），非空优先于 api_key_env；只放本地文件
api_key_env = "IOR_ASR_API_KEY"  # 或经环境变量；无鉴权内网则不设该变量

[llm]                     # 润色；失败时上屏原文转写
enabled = true
protocol = "openai"       # 目前仅支持 openai
endpoint = "http://node04:8081/v1/chat/completions"   # node04 llama.cpp llama-server（OpenAI 兼容）
model = "Qwen3.8-27B"     # Ollama 则填 gguf 全路径 id
api_key = ""              # 同 [asr]：非空优先于 api_key_env
api_key_env = "IOR_LLM_API_KEY"  # 无鉴权内网则不设该环境变量
timeout_ms = 30000
max_tokens = 512
disable_thinking = true   # 思考模型（Qwen3-8B 等）：请求体加
                          # chat_template_kwargs.enable_thinking=false
system_prompt = ""        # 留空用内置润色提示词（纯润色，不作答）
```

`[voice]` / `[asr]` / `[llm]` 在引擎创建时冻结：改完配置必须
`systemctl --user restart fcitx5`（或重登），没有 reload。`disable_thinking`
（默认 false）只对会输出思维链的模型有意义：不开时润色可能为空或夹带推理
文本；解析只取 `choices[0].message.content`，不读 `reasoning_content`。
`context_chars` 只影响远端 ASR 请求的 `prompt`；本地 SenseVoice 忽略
`prompt`。空 prompt 不会写进 multipart。`[llm] enabled = false` 时跳过润色
轮、`ctrl+1` 无效且面板无润色提示，直接上屏原文转写；润色超时受
`[llm] timeout_ms` 约束，失败只记 journal（live 轮保留上一条预览，最终轮
上屏原文）。

鉴权优先级：`api_key`（去空白后非空）> `api_key_env` 环境变量 > 不带
`Authorization` 头；端点仅支持 `http://`。`api_key` 只写在本地
`~/.config/fcitx5/ior/config.toml`（建议 `chmod 600`，绝不提交，运行时与
`voice-doctor.sh` 都不回显），能用环境变量就优先环境变量。

## 冒烟验证

在 node04 本机：

```sh
sudo /home/vllm/ior-asr-ctl status
curl -fsS http://127.0.0.1:18000/v1/models
```

期望模型列表含 `Qwen/Qwen3-ASR-1.7B`。转写冒烟（任意 16 kHz 单声道 wav）：

```sh
curl -fsS http://127.0.0.1:18000/v1/audio/transcriptions \
  -F model=Qwen/Qwen3-ASR-1.7B \
  -F language=zh \
  -F response_format=text \
  -F file=@sample.wav
```

带上下文时追加 `-F prompt=上一句转写`；vLLM < 0.24 会接受字段但忽略内容。

在客户端：

```sh
scripts/voice-doctor.sh --full
```

六层体检（config / capture / ASR+LLM 网络 / 安装 / 运行时 / 宿主直驱）应
全绿；`--full` 会用 `voice_cabi_driver.py` 直驱 C ABI（v3），包含一次
真实的开始→结束转写往返与错误通道检查。

真机按键回归（面板、上屏、Esc / 失焦取消、自动重复、故障注入）用桌面驱动
`scripts/voice_gui_driver.py`，清单与锚点见 `docs/VOICE-E2E-V3.md`。

## 运维

```sh
sudo /home/vllm/ior-asr-ctl start
sudo /home/vllm/ior-asr-ctl stop        # 置维护标记：看门狗不再拉起（有意停机）
sudo /home/vllm/ior-asr-ctl restart
sudo /home/vllm/ior-asr-ctl status      # 非 0 即未运行（含 pidfile 残留）
sudo /home/vllm/ior-asr-ctl logs        # tail -f
sudo /home/vllm/ior-asr-ctl ensure      # 看门狗入口；手工跑一次可看 skip 原因
```

**看门狗**（node04 无 systemd）：部署脚本写 `/etc/cron.d/ior-asr-watchdog`，
每分钟以 root 跑 `ensure`，按顺序判断，命中即止：

1. 在运行 → 不动；
2. 有 `ior-asr.maintenance`（上一次是 `stop`，有意停机）→ 不拉起，`start` /
   `restart` 解除；
3. 距上次 `start` 不足 300 s（`ior-asr.ensure.last`，启动失败也算）→ 退避，
   避免崩溃循环；
4. GPU 0 空闲显存 < `MIN_FREE_MIB`（env，默认 12000；`--min-free-mib N`
   覆写）→ 不拉起；`nvidia-smi` 取不到显存时视为未知、不拦；
5. 以上都不满足才 `start`（先写时间戳再发射）。

- **只更新 ctl / cron、不动服务**（GPU 被别的进程占着、或服务正在跑）：
  `scripts/deploy-asr-node04.sh node04 --ctl-only`——不重启、不冒烟；服务
  不在运行时看门狗会在显存够了之后自动拉起，不想拉起就先 `stop`。
- **共享 GPU**：node04 同卡还跑着 llama-server（现网润色）。它重启的窗口里
  显存是空的，`ensure` 可能趁机把 vLLM 拉起、把 llama-server 挤到起不来。
  这种时期不要装 cron，或先 `stop` 置维护标记。
- **cron 没在跑**：部署脚本会 `WARN`，`ensure` 永远不会触发；
  `pgrep -x cron || pgrep -x crond` 自查。
- 改过 ctl / cron 内容后跑 `scripts/tests/deploy_asr_node04_test.sh`（本地
  桩，不需要 node04 / root）。

## 排障

- **torch 看不到 GPU**：确认驱动版本与 wheel 匹配；565 驱动不能用 cu13
  构建，必须保留默认 cu129 索引。
- **端口冲突**：node04 的 8000 被 docker 占用，保持 `--asr-port 18000`，
  或显式换端口并同步客户端 endpoint。
- **模型下载失败**：指定 `--model-source hf` 走 `hf-mirror`，或预先把
  模型目录放到 `/home/vllm/models/` 后用 `--skip-model`。
- **显存不足**：降低 `--gpu-util`，或通过 `--asr-args` 限制模型长度；
  调整后 `ior-asr-ctl restart`。实测 `GPU_UTIL=0.5` 且
  `ASR_ARGS='--max-model-len 8192'` 时 18.8 GB → 11 GB、转写不变
  （`docs/ASR-MODEL-EVAL.md`）；2026-12-07 现网 `ior-asr.env` 已写入该
  组合，服务重启后生效。
- **服务自己退出 / `status` 有 pid 但端口不通**：vLLM 0.24 收到无法解码的
  音频会以 `ValueError: Invalid or unsupported audio file.` →
  `EngineDeadError` 退出，pidfile 可能残留旧 pid（`ensure` 只认
  `start-stop-daemon --status`，非 0 即未运行）。装了 cron 看门狗时 1 分钟内
  自动拉起；没拉起就 `sudo ior-asr-ctl ensure` 手工跑一次看原因：
  `skip (maintenance …)` = 之前 `stop` 过；`skip (backoff …)` = 距上次
  start 不到 300 s；`skip (gpu free …)` = 显存被占（见下）。再
  `ior-asr-ctl logs` 看退出原因。
- **显存被占 / `ensure` 一直 `skip (gpu free …)`**：`nvidia-smi` 确认同卡没有
  其它进程占满显存（node04 是共享 GPU；2026-12-07 曾被 `/root/llama.cpp-latest`
  的 llama-server 占 15 GB，此时 `start` 预计因 KV cache 不足起不来）。看门狗
  不会去抢，显存空闲 ≥ `MIN_FREE_MIB` 后下一分钟自动拉起；要立刻起就
  `ior-asr-ctl start`（建议先确认显存）。`grep 'ensure:' /home/vllm/ior-asr.log`
  能看到每次拉起记录。
- **prompt 不生效**：`curl http://node04:18000/version` 确认 vLLM ≥ 0.24；
  旧版会静默忽略该字段。注意 Qwen3-ASR 把 `prompt` 当「已解码文本」：
  prompt 里多出当前音频的文本会被原样输出，长录音的最终转写会因尾部窗口
  假设而退化（`docs/ASR-MODEL-EVAL.md`「上下文字段」）。

## 安全边界

- 服务默认无鉴权，只应暴露在可信内网；不要直接映射公网。
- 如必须跨网访问，在反向代理层加鉴权（ior 客户端只支持 `http://`，TLS
  终止在代理层），客户端密钥优先经 `IOR_ASR_API_KEY` / `IOR_LLM_API_KEY`
  环境变量提供；也可写在本地 `~/.config/fcitx5/ior/config.toml` 的
  `api_key`（优先于环境变量），该文件建议 `chmod 600`、绝不提交，ior 不回显。
- 服务账号 `vllm` 为 `nologin`，模型与日志均在其 home 下，避免使用 root
  运行推理进程。
