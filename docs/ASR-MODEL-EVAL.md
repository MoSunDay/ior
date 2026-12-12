# ASR 选型评估：Qwen3-ASR-1.7B vs Fun-ASR-Nano vs GLM-ASR-Nano

2026-12-06 在 node04（RTX 2080 Ti 22 GB，vLLM 0.24.0+cu129）上，用 AISHELL-1
test 200 条对比现网 `Qwen/Qwen3-ASR-1.7B` 与两个同量级候选
`Fun-ASR-Nano-2512-vllm`、`GLM-ASR-Nano-2512` 的字错率（CER）、延迟、显存，
以及 `/v1/audio/transcriptions` 上下文字段（`prompt` / `hotwords`）的行为。
评估未改现网：测试时临时停现网腾显存，结束后已恢复（`ior-asr-ctl start`，
`/v1/models` 200，18.8 GB）。

## 结论

- **保留 Qwen3-ASR-1.7B 为主引擎。** 200 条 CER 最低（1.29%），单条延迟最低
  （avg 0.12 s），且显存可从 18.8 GB 降到 11.0 GB（`GPU_UTIL=0.5` +
  `--max-model-len 8192`）而 200 条转写逐条相同。
- **Fun-ASR-Nano 作备选**：去数字 CER 1.42% 接近 Qwen，`hotwords` 有效且无
  echo、原生简体、模型最小（1.9 GB）；但慢约 2.5 倍、Turing 上必须 fp32、
  数字输出为阿拉伯数字，且 ior 现在只发 `prompt`——切它需客户端补发
  `hotwords`。
- **GLM-ASR-Nano 不推荐**：CER 5.67%，`prompt` / `hotwords` 均被忽略。
- **与模型无关的客户端发现**（Qwen 实测）：`prompt` 是「已解码文本」语义——
  prompt 覆盖了音频全部内容还多出文本时，多出的文本会被**原样输出**；按住
  超过 30 s（live 窗口）时，最终请求的 prompt 只是尾部 30 s 的假设，会让最终
  解码变差（见「上下文字段」）。最终请求仅在录音不超过 live 窗口时带
  prompt（2026-12-07 已实现）。

## 评估环境

| 项 | 值 |
|----|----|
| 机器 | node04：RTX 2080 Ti 22 GB（Turing，SM 7.5），驱动 565.77 |
| 推理栈 | vLLM 0.24.0+cu129（`/v1/version` → `0.24.0`）、torch 2.11.0+cu129、transformers 5.20.2；venv `/home/vllm/venv` |
| 基准环境 | `/tmp/bench-venv`：pyarrow 26.0.1（读 arrow 语料）、zhconv 1.4.3（繁→简） |
| 候选模型 | `/home/vllm/models/Qwen3-ASR-1.7B`（4.4 GB，fp16）；`Fun-ASR-Nano-2512-vllm`（1.9 GB，ModelScope `allendou` 镜像，SHA256 与官方一致）；`GLM-ASR-Nano-2512`（4.3 GB，ModelScope `ZhipuAI`） |
| 运行方式 | 候选逐个起在 18001；显存只够一个模型，测前停现网、测后恢复 |

## 语料与指标

- **AISHELL-1 test**（ModelScope `modelscope/speech_asr_aishell1_testsets`，
  zip 2.3 GB；文本 `aishell_transcript_v0.8.text`）：按说话人抽 20 人、每人
  不超过 10 条，共 200 条 / 992.4 s，单条 2.5–9.9 s，wav 16 kHz 单声道 s16；
  归一化后参考 2877 字，其中 77 条含数字。
- **CER**：参考与假设先繁→简（zhconv）、去标点与非字母数字、转小写，再算
  Levenshtein 距离 / 参考字数。**去数字 CER** 另去掉中文与阿拉伯数字：
  Fun-ASR 把「二零一五」写成「2015」，raw CER 会被数字格式抬高。
- **请求**：`POST /v1/audio/transcriptions`，`model` + `language=zh` +
  `response_format=text`，不带 prompt / hotwords，temperature 用服务端默认
  （vLLM 0.24 转写请求默认 0.0，即贪心；实测 Fun-ASR 默认与显式
  `temperature=0`、两次重跑的 40 条转写 40/40 相同，Qwen 两次独立启动 200 条
  200/200 相同）。注意 Fun-ASR 的 `generation_config.json` 写的是
  temperature 0.6 / top_k 20 / top_p 0.95，但请求默认 0.0 覆盖了它——本文测的
  是它的贪心解码。
- **延迟**：串行请求墙钟时间，服务预热后统计；avg 为 200 条均值，p95 取升序
  第 190 个。
- **脚本**：`scripts/asr_cer_bench.py`（仅标准库；装有 zhconv 时自动繁→简，
  `--out` 落逐条 JSON；SUMMARY 同时给出 `cer` 与 `no_numeral_cer`）。
- **样本量**：先前的 40 条子集给出相反排序（Fun-ASR 1.08% vs Qwen 1.97%），
  几十条不足以区分 1% 量级的差异，以 200 条为准。

## 准确率与延迟（AISHELL-1 test，200 条，越小越好）

| 模型 | 启动参数（vLLM 0.24） | 显存 | raw CER | 去数字 CER | avg / p95 延迟 |
|------|----------------------|------|----------|------------|----------------|
| Qwen3-ASR-1.7B（现网） | fp16，util 0.85，max-model-len 65536 | 18.8 GB | **1.29%**（37/2877） | **1.16%**（31/2675） | **0.117 s** / 0.172 s |
| Qwen3-ASR-1.7B（低显存） | fp16，util 0.5，max-model-len 8192 | 11.0 GB | **1.29%**（37/2877） | **1.16%**（31/2675） | 0.126 s / 0.234 s |
| Fun-ASR-Nano-2512 | fp32，util 0.5，max-model-len 8192，`--enforce-eager` | 9.3 GB | 2.75%（79/2877） | 1.42%（38/2675） | 0.315 s / 0.501 s |
| GLM-ASR-Nano-2512 | fp16，util 0.6，`--enforce-eager` | 13.1 GB | 5.67%（163/2877） | 2.92%（78/2675） | 0.223 s / 0.299 s |

- 低显存 Qwen 的 200 条转写与现网配置**逐条相同**；KV cache 5.29 GiB /
  49,520 tokens（每请求 8192 tokens 时并发 6.0×）。Fun-ASR 5.09 GiB /
  23,840 tokens（2.9×），GLM 8.0 GiB / 149,792 tokens。
- 三者原始转写含繁体字的条数均为 0/200；Qwen 在下面 `zh_sample` 上输出繁体
  属个例（ior 端 `t2s` 会转简）。
- Fun-ASR 的 raw 与去数字 CER 差距（2.75% → 1.42%）几乎全部来自数字格式；
  Qwen 差距很小（1.29% → 1.16%）。

## 定性样例（单样本，只看现象）

`zh_sample.wav`（5.6 s，期望「开饭时间早上九点至下午五点。」，食堂场景）：

| 模型 / 参数 | 输出 |
|-------------|------|
| Fun-ASR-Nano | 开饭时间早上九点至下午五点。（与期望一致） |
| Qwen3-ASR，无 prompt | 开放时间：早上九點至下午五點。（「开放」错词，繁体「點」） |
| Qwen3-ASR，`prompt=食堂的开饭时间` | 開飯時間早上九點至下午五點。（词对，繁体） |
| GLM-ASR-Nano | 开放时间：……（「开放」错词） |

espeak 语料 say1–4（`docs/VOICE-E2E-V3.md`「语料」）：Qwen 四句全对（say4
带 / 不带 prompt 都多出一对书名号、仅位置不同；给无关上下文则「盛繁花」错成
「盛繁华」）；Fun-ASR 不带 hotwords 时 say1 / say2 / say4 严重错，带
hotwords（即使传整段转写）后除「的」外全对；GLM say2 / say4 错。

## 上下文字段：`prompt` 与 `hotwords`

| 模型 | `prompt` | `hotwords` |
|------|----------|------------|
| Qwen3-ASR-1.7B | 生效（vLLM ≥ 0.24，但静音/短音频会原样回显词表） | 2026-12-12 实测：HTTP 200 零报错、零 echo，但服务端忽略 |
| Fun-ASR-Nano | 忽略 | 生效，无 echo |
| GLM-ASR-Nano | 忽略 | 忽略 |

**Qwen 的 `prompt` 是「已解码文本」语义**，不是系统指令（temperature 0，
结果可复现）：

| prompt 内容 | 结果 |
|-------------|------|
| 音频内容的前缀或完整假设（含错字、缺句号） | 正常重新解码：17 s 音频注入「花园」错字 → 输出「公园」；「散步把」「首度」均被纠正 |
| 音频完整内容 **+ 多出的文本** | 多出文本被**原样输出**：6 s 音频 +「……散步吧。然后我们就回家了。」→ 输出含「然后我们就回家了。」；4 句 prompt（第 1 句 = 音频全文）→ 输出整段 4 句，加「不要输出」类指令 4/4 无效 |
| 录音 >30 s，prompt = 尾部 30 s 窗口的假设 | 最终解码退化（下表） |

长按住探针（模拟 ior 流程：live 轮转写尾部 30 s，松开后全量音频带 live
转写尾部作 prompt）：

| 音频 | 无 prompt | 带 prompt |
|------|-----------|-----------|
| 同一说话人 10 条拼接 67.4 s（参考 168 字） | CER 2.38%（4/168） | 尾部 30 s 假设 → 8.33%（14/168）：复制假设错字「肘肌」，重复「比一般夫妻更加紧密。」 |
| 同一说话人 3 条拼接 18.9 s（参考 54 字） | CER 1.85%（1/54） | 全文假设 → 1.85%（1/54），仅标点变化 |
| espeak 合成段 43 s | 结构完整 | 尾部 30 s 假设 → 丢约 3 句并重复尾部（2/2 相同）；前 30 s 假设 → 多出一段重复 |

对 ior 的含义（`crates/fcitx5-addon/src/voice/live.rs`：录音不超过 live
窗口时最终请求 prompt = `tail_chars(live 转写, context_chars)`，超过窗口则
不带 prompt；live 转写就是同一录音尾部 30 s 的假设）：

- 按住 ≤30 s：prompt 是整段录音的假设，无害，标点更稳，假设里的错字会被
  纠正；
- 按住 >30 s：prompt 只覆盖尾部，最终转写可能丢句、重复或复制 live 错字。
  已修复（2026-12-07，`live.rs` 的 `final_prompt`）：录音时长超过 live 窗口
  （`MAX_PARTIAL_MS`）时最终请求不带 prompt；≤30 s 行为不变。回归见
  `live_tests.rs` 的 `final_prompt_survives_only_inside_the_live_window` 与
  31 s 长音频 `long_recording_final_request_omits_the_live_prompt`；
- prompt 不要混入当前录音以外的文本（LLM 回答、光标上下文等），否则会被
  当成转写输出。

## Turing（RTX 2080 Ti，SM 7.5）注意事项

- **Fun-ASR-Nano fp16 不可用**：请求不终止——引擎以约 70 tokens/s 持续生成
  4 分钟以上（日志持续 `Running: 1 reqs`），4.5 分钟仅完成 2 个 POST，40 条
  基准 40/40 客户端超时；`--dtype float32` 后正常。
- Fun-ASR-Nano 默认 `max_model_len` 40960 在 util 0.5 下起不来（KV 需
  8.75 GiB > 可用 5.09 GiB），需 `--max-model-len 8192`。
- FlashAttention-2 要求 compute capability ≥ 8，vLLM 自动回退，三者均可
  运行；Qwen / GLM 的 fp16 正常。
- Fun-ASR-Nano 模型卡标注的验证栈是 vLLM 0.27.1；0.24 可用但非官方验证组合。

## 选型建议

1. **主引擎保留 Qwen3-ASR-1.7B**：准确率、延迟、fp16 兼容性都是三者中最好
   的。
2. **可选降显存**（2026-12-07 已写入 node04 `ior-asr.env`，服务重启后生效）：
   `GPU_UTIL=0.5`、`ASR_ARGS='--max-model-len 8192'`，显存 18.8 → 11.0 GB，
   转写不变，avg 延迟 0.117 → 0.126 s；代价是 8192 tokens 上限与 6× 并发
   （对 ior 的短按住足够）。
3. **客户端上下文卫生**（2026-12-07 已实现）：按住 >30 s 的最终请求不发
   prompt；prompt 只来自当前录音的 live 转写。
4. **Fun-ASR-Nano 仅在需要热词定制 / 原生简体时考虑**：需 fp32（9.3 GB）、
   延迟约 2.5×，客户端要同时发 `hotwords` 才有上下文，并注意阿拉伯数字
   输出。
5. **GLM-ASR-Nano 不采用**。

## 复现

node04 上（显存只够一个模型：先 `sudo /home/vllm/ior-asr-ctl stop` 腾出显存，
测完 `start` 恢复现网）：

```sh
V=/home/vllm/venv/bin/vllm
$V serve /home/vllm/models/Qwen3-ASR-1.7B         --served-model-name qwen-test \
    --port 18001 --gpu-memory-utilization 0.5 --max-model-len 8192
$V serve /home/vllm/models/Fun-ASR-Nano-2512-vllm --served-model-name fun-asr-nano \
    --port 18001 --dtype float32 --gpu-memory-utilization 0.5 --max-model-len 8192 --enforce-eager
$V serve /home/vllm/models/GLM-ASR-Nano-2512      --served-model-name glm-asr-nano \
    --port 18001 --dtype float16 --gpu-memory-utilization 0.6 --enforce-eager

B=/home/vllm/eval/asr-2026-12-06
python3 $B/asr_cer_bench.py http://127.0.0.1:18001/v1/audio/transcriptions \
    qwen-test $B/aishell-200/manifest.json --out /tmp/qwen-200.json
```

- node04 上没有 ior 仓库：先把 `scripts/asr_cer_bench.py` 拷到 node04，
  或直接用备份目录里的 `asr_cer_bench.py` 副本（内容相同）。
- manifest 为 `[{utt, wav, text, dur}, ...]`（`wav` 绝对路径）；200 条样本
  wav + manifest、各模型结果 JSON、prompt 探针脚本及其 7 个语料 wav
  （`corpus/`）备份在 node04 `/home/vllm/eval/asr-2026-12-06/`（见其
  `README.md`；原件在 `/tmp`，易失）。跑备份目录的 manifest 即可复现：
  `python3 /home/vllm/eval/asr-2026-12-06/asr_cer_bench.py <endpoint> <model>
  /home/vllm/eval/asr-2026-12-06/aishell-200/manifest.json`。
- 脚本 SUMMARY 同时给出 raw 与去数字 CER；逐条 JSON 用来看错例。

## 未覆盖

- FireRedASR2-AED：不走 vLLM OpenAI 接口（自家 runtime，官方配置 tp=2），
  2080 Ti 上未测。
- 仅普通话朗读（AISHELL）与合成语音；方言、噪声、远场未评估。
- 并发与长期稳定性未压测（ior 同一时刻最多 1 个 live + 1 个最终请求）。
- 200 条仍是小子集：去数字口径 Qwen 与 Fun-ASR 只差 7 个错字（31 vs 38），
  排序方向可信，数值会有波动。

## 个人词库热词协议实测（2026-12-12，`node02:8000` `Qwen/Qwen3-ASR-1.7B`）

在现网 `http://node02:8000/v1/audio/transcriptions` 上通过 `scripts/asr_cer_bench.py --hotwords-mode` 对 `hotwords` 与 `prompt` 注入 10–30 个个人专词做了对照验证（16 kHz 合成中文语音 + 1 s 静音探针）：

| 场景 | baseline | `hotwords` 表单字段 | `prompt` 塞词表 |
|------|----------|---------------------|-----------------|
| 日常句（「今天天气很好，我们一起去公园散步吧。」） | 100% 准确，0 echo | HTTP 200，100% 准确，0 echo（字段被忽略） | HTTP 200，正常 |
| 专词句（「请帮我打开仙盟问道查看今天的任务」） | 误听为「《仙门问道》」 | HTTP 200，仍为「《仙门问道》」（字段被忽略） | 纠正为「仙盟问道」，但耗时增至 ~1.0 s |
| 1 s 静音探针 | 「嗯。」 | HTTP 200，「嗯。」（**0 echo**） | **原样吐出全部 10 个词表**（100% 回显幻觉） |

### 客户端策略结论（已落入 `[asr].hotwords_mode` 与 `crates/voice/src/asr_hotwords.rs`）

1. `[asr].hotwords_mode` 默认 `"auto"`（支持 `"auto"` / `"hotwords"` / `"prompt"` / `"off"`），`[asr].hotwords_max_count` 默认 `50`（上限 `500`）。
2. **`"auto"` 引擎感知路由**：
   - 当模型为 `Fun-ASR` / `Paraformer` 时自动透传 multipart `hotwords` 字段（前文已证实有效且零 echo）；
   - 当模型为 `Qwen3-ASR` / `GLM-ASR` / 未知模型时**绝不往 `prompt` 盲塞词表**，彻底消除静音/短音频回显风险，专词识别由后续确定性拼音纠偏（`voice_corrector`）与 LLM 润色（Lexicon-RAG）兜底；
   - 仅当用户在自建 Whisper 类服务上显式设置 `hotwords_mode = "prompt"` 或 `"hotwords"` 时才强制透传。

### 本地 `sherpa-onnx-offline` 热词支持边界（04-2）

- **Transducer / Zipformer 模型**（目录含 `encoder*.onnx` + `decoder*.onnx` + `joiner*.onnx`）：原生支持 `--decoding-method=modified_beam_search` + `--modeling-unit=cjkchar`（含 `bpe.vocab` 时为 `cjkchar+bpe`）+ `--hotwords-file` + `--hotwords-score`；`crates/voice/src/sherpa_hotwords.rs` 会以 mode `0600` 临时文件导出个人词库并在调用结束后自动清理。
- **SenseVoice-Small**（`--sense-voice-model=model.int8.onnx`）：非自回归 CTC 架构，上游 `sherpa-onnx-offline` 不支持 `--hotwords-file`；`ior` 自动检测模型能力，启动日志记录一条降级提示并优雅跳过热词参数，离线专词识别交由 `voice_corrector`（`04-3`）兜底，不破坏既有 `voice-doctor.sh` 离线链路。
