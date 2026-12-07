# 2026-12-06 · 远端 ASR 选型评估：保留 Qwen3-ASR-1.7B，Fun-ASR-Nano 备选

- **一句话**：在 node04（RTX 2080 Ti，vLLM 0.24.0+cu129）上用 AISHELL-1 test
  200 条对比现网 Qwen3-ASR-1.7B 与 Fun-ASR-Nano-2512 / GLM-ASR-Nano-2512，
  结论是**没有全面更优的替代**：Qwen 准确率、延迟最好且可降到 11.0 GB；
  Fun-ASR 只在热词 / 原生简体上有优势；GLM 不推荐。现网 env 已写入低显存
  组合（服务重启后生效）。
- **数据**（200 条 / 2877 字）：CER 1.29% / 2.75% / 5.67%，去数字 1.16% /
  1.42% / 2.92%；avg 延迟 0.117 / 0.315 / 0.223 s；显存 18.8 GB（评估时现网
  util 0.85）或 11.0 GB（util 0.5 + `--max-model-len 8192`，转写逐条相同）/
  9.3 GB（fp32）/ 13.1 GB。40 条子集曾给出相反排序，以 200 条为准。
- **变更点**：新增 `docs/ASR-MODEL-EVAL.md`（方法、数据、选型建议、复现）与
  `scripts/asr_cer_bench.py`（manifest → 逐条 + raw / 去数字 CER，仅标准库）；
  README 文档引用加一句。候选模型留在 node04 `/home/vllm/models/`；200 条
  样本、结果 JSON、探针脚本及其 7 个语料 wav（`corpus/`）与脚本副本备份在
  node04 `/home/vllm/eval/asr-2026-12-06/`（manifest 内 wav 路径已指向该目录）。
- **服务端行为事实**：vLLM 0.24 的 `prompt` 只对 Qwen3-ASR 生效，Fun-ASR
  只认 `hotwords`，GLM 两者皆忽略；Fun-ASR 在 Turing 上 fp16 请求不终止
  （4.5 分钟仅 2 个 POST），必须 fp32，默认 max_model_len 40960 需显式
  降到 8192。
- **客户端已知问题（已修，2026-12-07）**：Qwen3-ASR 把 `prompt` 当「已解码文本」——
  prompt 覆盖音频全文还多出文本时，多出文本被原样输出（加指令无效，
  4/4）；按住 >30 s 时最终请求的 prompt 只是尾部 30 s 假设，最终转写退化
  （67 s 拼接 CER 2.38% → 8.33%，丢句 / 重复 / 复制 live 错字），≤30 s 无害。
  修法（已实现）：录音超过 live 窗口时最终请求不带 prompt——`live.rs` 的
  `final_prompt`；`live_tests.rs` 覆盖单元与 31 s 长音频回归。
- **不变量影响**：`live.rs` 最终 prompt 增加 >30 s 丢弃条件，≤30 s 语义
  不变；`voice.context_chars` 的风险标注同步更新。
- **降显存（2026-12-07）**：node04 `/home/vllm/ior-asr.env` 已写入
  `GPU_UTIL=0.5` + `ASR_ARGS='--max-model-len 8192'`，服务重启后 18.8 →
  11.0 GB、转写不变。

## Related Docs

- [ASR 选型评估](../../../docs/ASR-MODEL-EVAL.md)
- [node04 部署](../../../docs/NODE04-DEPLOY.md)
