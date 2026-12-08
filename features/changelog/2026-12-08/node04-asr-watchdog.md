# 2026-12-08 · node04 ior-asr-ctl 增 ensure + cron 看门狗；部署脚本 --min-free-mib / --ctl-only

- **一句话**：node04 没有 systemd，vLLM 崩溃后没人拉起（排障记录：收到无法
  解码的音频会 `ValueError: Invalid or unsupported audio file.` →
  `EngineDeadError` 退出）。`ior-asr-ctl` 新增 `ensure`，由
  `/etc/cron.d/ior-asr-watchdog` 每分钟以 root 调用，五个分支按序判断、命中
  即止：**① 在运行 → 不动；② 有维护标记 `ior-asr.maintenance`（上次是
  `stop`）→ 不拉起；③ 距上次 `start` < 300 s（`ior-asr.ensure.last`）→ 退避；
  ④ GPU 0 空闲显存 < `MIN_FREE_MIB`（默认 12000）→ 不拉起；⑤ 否则
  `start`**。`stop` 置维护标记，`start` / `restart` 清除。
- **决策**：
  - 退避而不是崩溃循环：时间戳在发射前写，启动失败同样进入 300 s 退避。
  - 显存门 fail-open：`nvidia-smi` 取不到数值时视为未知、不拦（没有 GPU 的
    机器不该因为看门狗永远起不来）；取到且低于阈值才拦。
  - `--status` 非 0 即未运行（含 pidfile 残留旧 pid），不另查端口。
  - 有意停机走 `stop`（维护标记），不提供「卸载 cron」路径：cron 条目本身
    无副作用，静默即可。
  - GPU 只读等待、不 kill 占显存的进程（非目标）。
  - ctl 重入（restart / ensure → start）用安装路径 `$SERVICE_HOME/ior-asr-ctl`
    而不是 `$0`：cron 全路径、`sudo ior-asr-ctl` 裸名、符号链接调用都回到同一
    份脚本。
- **变更点**：
  - `scripts/deploy-asr-node04.sh`：ctl 加 `ensure` / 维护标记 / 退避 /
    `MIN_FREE_MIB`；部署写 `/etc/cron.d/ior-asr-watchdog`（root 644、无 `%`），
    cron 未运行时 WARN；`--min-free-mib N`（校验、`%q` 透传、写 env；ctl 端
    `${MIN_FREE_MIB:-12000}` 兼容旧 env）；`restart` 前显存预检（只告警）；
    `--ctl-only`（只更新 env / ctl / cron，不重启不冒烟，隐含 `--skip-install
    --skip-model --no-smoke`，模型目录检查一并跳过）；TIP 的 `[llm.asr]` 改为
    `[asr]`（HEAD 已弃用旧表）；头注释补共享 GPU 注意事项。
  - `scripts/tests/deploy_asr_node04_test.sh`（新增）：从部署脚本原样抽出
    heredoc——远程脚本 `bash -n`、ctl `sh -n`、cron 恰一条任务行 / root 跑
    `ensure` / 无 `%` / 末尾换行；假 `start-stop-daemon` / `nvidia-smi` 跑
    ensure 五分支（含 11999 / 12000 边界、nvidia-smi 不可用 fail-open、start
    失败后退避、last-start 为垃圾值）、维护标记语义、`MIN_FREE_MIB` 透传、
    经 PATH 裸名 + 符号链接重入；假 `ssh` 跑本地段（`--ctl-only` 隐含项与
    透传、`--min-free-mib` 校验、`--help`、缺参 / 未知参数）。
  - 文档：`docs/NODE04-DEPLOY.md` 运维（看门狗五分支、`--ctl-only`、共享 GPU、
    cron 自查、桩测试）与排障（按 `skip (…)` 原因排查）；选项表补
    `--min-free-mib` / `--ctl-only` 与 `--gpu-util` 每次覆写 env 的提醒；
    `repo-memory.md` L41 同步。
- **验证**（2026-12-08）：
  - [x] `scripts/tests/deploy_asr_node04_test.sh`：dash / bash / sh 各 43 项全过
  - [x] `bash -n scripts/deploy-asr-node04.sh`；渲染后的 ctl `sh -n`、远程脚本
        `bash -n`、cron 字段检查（在桩测试内）
  - [x] node04 真机 dry-run（零写入）：渲染后的 ctl 放到 node04 `/tmp` 以 root 跑
        `sh -n` OK；`ensure` → `ensure: skip (gpu free 6781 MiB < min 12000 MiB)`
        （真实 nvidia-smi 输出解析、旧 env 无 `MIN_FREE_MIB` 走默认 12000）；
        `status` rc=1、未知命令 rc=2；`/home/vllm` 下无维护标记 / 时间戳写入。
  - [x] 本机门禁（在途批次工作树）：`cargo fmt --all --check` / `cargo clippy
        --workspace --all-targets` 0 警告 / `cargo test --workspace` 520 项全过
        （含 P0 的 `long_recording_final_request_omits_the_live_prompt` /
        `final_prompt_survives_only_inside_the_live_window`）；`cmake --build build`
        通过，`build/libior.so`（22:25 重链）39 个 `ior_engine_*`。
  - [x] 宿主直驱 C ABI（`voice_cabi_driver.py --engine build/libior.so`，ASR
        node02，43 s 语料 `/tmp/ior-corpus-60s.wav` 实时回放）：33 项全过，含
        `live_partial` / `finish_from_live` / `live_final_full_audio`（最终轮 ==
        全量直转）/ `live_no_degrade`——>30 s 录音走「最终请求不带 prompt」路径
        且最终转写未退化；node02 直转同一语料 7.6 s / 127 字。
  - [x] P0 本机上线（2026-12-08 23:01）：评审修正批次已提交（`123757b`，
        含 P0）→ `sudo cmake --install build`（`libior.so` 2026-12-08 22:44
        构建，39 个 `ior_engine_*`）→ `systemctl --user restart fcitx5`
        （`Loaded addon ior`，`asr model auto -> Qwen/Qwen3-ASR-1.7B`）→
        `scripts/voice-doctor.sh --full` 0 failed（含 `llm_real_round`
        node04:8081、`live_final_full_audio` / `live_no_degrade`、
        `take_text_is_one_shot`、`polish_inert_llm_disabled`）。真机 GUI E2E
        仍未跑（`docs/VOICE-E2E-V3.md`）。
  - [ ] node04 部署新 ctl + cron（`--ctl-only`）——**未做**：现网 node04 跑
        llama-server（15.2 GB，空闲 6781 MiB < 12000），且它是 LLM 主机：cron
        装上后 llama-server 重启窗口会被 ensure 抢显存。决策留待确认
        （不装 / 装但先 stop）。
  - [ ] 看门狗实测（崩溃 → 1 分钟内拉起）：前提失效（node04 上没有 ASR 在跑），
        不做主动触发。
- **现网状态（2026-12-08 只读探测）**：
  - node02 `ior-asr.service` active（2026-12-07 22:05 起），vLLM 0.31.0，
    `Qwen/Qwen3-ASR-1.7B`，`--gpu-memory-utilization 0.90 --max-model-len 8192
    --max-num-seqs 4`，`Restart=on-failure`（systemd 自带拉起，不需要 cron）。
  - node04：GPU 22528 MiB，llama-server（pid 2785192）占 15190 MiB，空闲 6781；
    `llama-server.service` active，`:8081/v1/models` 可达；`/home/vllm/ior-asr-ctl`
    仍是 2026-11-18 旧版（start / stop / status / logs，无 ensure），env 为
    `GPU_UTIL=0.5` + `--max-model-len 8192`、无 `MIN_FREE_MIB`，无 cron 文件，
    cron 在跑。
- **对 P0 / P2 的影响**：P0（>30 s 最终请求不带 prompt）是客户端改动，与
  node04 看门狗无关；已由单测 + 宿主直驱（node02 真 ASR，43 s 语料）验证，
  本机 `libior.so` 已于 2026-12-08 换为含 P0 的构建并复跑 doctor 全绿（见上）。
  P2 低显存组合已实测（11.0 GB，见 ASR 选型评估）且已在 node04 env，但现网
  ASR 不在 node04，服务未运行。

## Related Docs

- [node04 部署](../../../docs/NODE04-DEPLOY.md)
- [ASR 选型评估（含低显存实测）](../2026-12-06/asr-model-eval.md)
