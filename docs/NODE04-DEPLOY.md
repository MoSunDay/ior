# node04 语音服务部署（vLLM 0.24 + Qwen3-ASR-1.7B）

node04 没有 systemd，语音服务用独立账号 + venv + `start-stop-daemon` 常驻，
监听 **18000**（8000 已被 docker 占用）。本文记录 `scripts/deploy-asr-node04.sh`
的默认组合、客户端配置和排障入口；node02 的 systemd 部署见
`docs/NODE02-DEPLOY.md`。

## 为什么固定 cu129 / vLLM 0.24

- **vLLM ≥ 0.24** 才在 `/v1/audio/transcriptions` 消费 `prompt` 字段，
  ior 的 `voice.context_chars` 依赖它做跨句上下文。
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
| `--gpu-util F` | `0.85` | `--gpu-memory-utilization` |
| `--asr-args STR` | 空 | 追加给 `vllm serve` 的参数（引号包裹） |
| `--model-source S` | `auto` | `auto` / `modelscope` / `hf` |
| `--hf-endpoint URL` | `https://hf-mirror.com` | Hugging Face 下载镜像 |
| `--pip-index URL` | 官方 PyPI | pip 镜像 |
| `--python PATH` | `python3.10` | 创建 venv 的解释器（≥ 3.10） |
| `--skip-install` | 关 | 跳过 venv/pip，只更新启动器并重启 |
| `--skip-model` | 关 | 跳过模型下载（目录已就绪） |
| `--no-smoke` | 关 | 启动后不等待 `/v1/models` |

脚本在远端创建：

```
/home/vllm/venv/                     # Python 环境
/home/vllm/models/Qwen3-ASR-1.7B/    # 本地模型（离线加载）
/home/vllm/ior-asr.env               # 端口 / 模型 / GPU 参数
/home/vllm/ior-asr-ctl               # start|stop|restart|status|logs
/home/vllm/ior-asr.log               # vLLM 日志
/home/vllm/ior-asr.pid               # pidfile
```

模型预下载到本地后，启动器设置 `HF_HUB_OFFLINE=1`，运行时不再访问
huggingface.co。`--model-source auto` 优先 ModelScope（有 `aria2c` 时），
否则走 `--hf-endpoint`。

## 客户端（ior）配置

node04 固定走远端引擎，推荐 hold 交互并开启上下文：

```toml
[voice]
enabled = true
hotkey = "ctrl+grave"
hotkey_mode = "hold"            # 按住说话，松开转写
release_action = "transcribe"   # hold 松手：transcribe | cancel
context_chars = 200             # 最近上屏文本尾部作为 ASR prompt（0=关）
live = true

[voice.asr]
engine = "remote"
fallback = true

[llm.asr]
endpoint = "http://node04:18000/v1/audio/transcriptions"
model = "Qwen/Qwen3-ASR-1.7B"    # 也可 "auto" 启动探测 /v1/models
language = "zh"
timeout_ms = 15000
api_key_env = "IOR_ASR_API_KEY"  # 无鉴权内网可留空；密钥只放环境变量
```

`context_chars` 只影响远端请求；本地 SenseVoice 忽略 `prompt`。空 prompt
不会写进 multipart。`release_action = "cancel"` 时松手丢弃本次录音，
不进入转写。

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

六层体检（config / capture / ASR 网络 / 安装 / 运行时 / 宿主直驱）应全绿；
`--full` 会用 `voice_cabi_driver.py` 直驱 C ABI，包含真实端点转写。

## 运维

```sh
sudo /home/vllm/ior-asr-ctl start
sudo /home/vllm/ior-asr-ctl stop
sudo /home/vllm/ior-asr-ctl restart
sudo /home/vllm/ior-asr-ctl status
sudo /home/vllm/ior-asr-ctl logs     # tail -f
```

## 排障

- **torch 看不到 GPU**：确认驱动版本与 wheel 匹配；565 驱动不能用 cu13
  构建，必须保留默认 cu129 索引。
- **端口冲突**：node04 的 8000 被 docker 占用，保持 `--asr-port 18000`，
  或显式换端口并同步客户端 endpoint。
- **模型下载失败**：指定 `--model-source hf` 走 `hf-mirror`，或预先把
  模型目录放到 `/home/vllm/models/` 后用 `--skip-model`。
- **显存不足**：降低 `--gpu-util`，或通过 `--asr-args` 限制模型长度；
  调整后 `ior-asr-ctl restart`。
- **prompt 不生效**：`curl http://node04:18000/version` 确认 vLLM ≥ 0.24；
  旧版会静默忽略该字段。

## 安全边界

- 服务默认无鉴权，只应暴露在可信内网；不要直接映射公网。
- 如必须跨网访问，在反向代理层加鉴权，并让客户端通过
  `IOR_ASR_API_KEY` 环境变量提供密钥；配置文件中只写变量名。
- 服务账号 `vllm` 为 `nologin`，模型与日志均在其 home 下，避免使用 root
  运行推理进程。
