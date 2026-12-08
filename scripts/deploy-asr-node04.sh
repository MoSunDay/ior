#!/usr/bin/env bash
# node04 语音服务部署（vLLM 0.24 + Qwen3-ASR-1.7B，端口 18000）。
#
# node04 没有 systemd，本脚本用 venv + start-stop-daemon 在后台运行 vLLM：
#   /home/vllm/ior-asr-ctl start|stop|restart|status|logs|ensure
#   /home/vllm/ior-asr.log
#   /etc/cron.d/ior-asr-watchdog   每分钟 ensure：不在运行、无维护标记、过了退避且
#                        GPU 空闲 >= MIN_FREE_MIB 时才拉起（stop 置维护标记 = 有意停机）
#   node04 是共享 GPU：若本机同时跑 llama-server（润色服务）等常驻进程，它重启的窗口里 ensure
#   可能抢到空闲显存把 vLLM 拉起；该期间请保持 stop（维护标记）或不装 cron。
#
# 默认组合已按 node04 实测环境选择：Ubuntu 22.04 / Python 3.10 /
# RTX 2080 Ti / 驱动 565.77 / CUDA 12.9 wheels。vLLM 0.24 起
# /v1/audio/transcriptions 才消费 prompt 字段（ior 的上下文功能依赖它），
# 因此这里固定 vllm==0.24.0+cu129，而不是 node02 的 >=0.11。
# 注意：PyPI 的 vllm==0.24.0 是 cu13 构建，需要 580+ 驱动；node04 的
# 565.77 只能用官方 cu129 wheel（wheels.vllm.ai/0.24.0/cu129/）。
#
# 用法：
#   scripts/deploy-asr-node04.sh [user@]node04 [选项]
# 选项：
#   --asr-port N         ASR 端口（默认 18000；node04:8000 被 docker 占用）
#   --asr-model ID|PATH  ASR 模型（默认 Qwen/Qwen3-ASR-1.7B）
#   --vllm-version V     vLLM 版本（默认 0.24.0+cu129）
#   --vllm-index URL     vLLM cu129 轮子索引
#   --torch-version V    torch/torchaudio 版本（默认 2.11.0）
#   --gpu-util F         gpu-memory-utilization（默认 0.85）。不传也会把现网 ior-asr.env
#                        覆写回 0.85：低显存组合每次部署都要显式传 --gpu-util 0.5
#                        --asr-args '--max-model-len 8192'
#   --asr-args STR       追加给 vllm serve 的参数（引号包裹；同样无条件覆写 env）
#   --model-source S     auto|modelscope|hf（默认 auto）
#   --hf-endpoint URL    HF 模型下载镜像（默认 https://hf-mirror.com）
#   --pip-index URL      PyPI 镜像（默认官方 PyPI）
#   --torch-index URL    PyTorch 轮子索引（默认 cu129）
#   --python PATH        用于创建 venv 的 Python（默认 python3.10）
#   --min-free-mib N     看门狗 ensure 拉起前要求的 GPU 空闲显存（MiB，默认 12000）
#   --ctl-only           只更新 env/ctl 与 cron 看门狗，不重启、不冒烟（隐含
#                        --skip-install --skip-model --no-smoke；GPU 被占时先上看门狗）
#   --skip-install       跳过 venv/pip（只更新 env/ctl、装 cron 看门狗并重启）
#   --skip-model         跳过模型下载（模型目录已就绪时）
#   --no-smoke           启动后不等待 /v1/models
# 示例：
#   scripts/deploy-asr-node04.sh root@node04
#   scripts/deploy-asr-node04.sh node04 --pip-index https://pypi.tuna.tsinghua.edu.cn/simple
#
# 注意：需要 ssh 免密（或交互输入 sudo 密码）；不写入任何密钥。
set -euo pipefail

REMOTE="" ASR_PORT=18000 ASR_MODEL="Qwen/Qwen3-ASR-1.7B"
VLLM_VERSION="0.24.0+cu129" TORCH_VERSION="2.11.0" TORCHVISION_VERSION="0.26.0"
VLLM_INDEX="https://wheels.vllm.ai/0.24.0/cu129/"
GPU_UTIL="0.85" ASR_ARGS="" MODEL_SOURCE="auto" HF_ENDPOINT="https://hf-mirror.com"
PIP_INDEX="" TORCH_INDEX="https://download.pytorch.org/whl/cu129" MIN_FREE_MIB=12000
PYTHON_BIN="python3.10" SKIP_INSTALL=0 SKIP_MODEL=0 SMOKE=1 CTL_ONLY=0

while [ $# -gt 0 ]; do
  case "$1" in
    --asr-port)       ASR_PORT="$2"; shift 2 ;;
    --asr-model)      ASR_MODEL="$2"; shift 2 ;;
    --vllm-version)   VLLM_VERSION="$2"; shift 2 ;;
    --vllm-index)     VLLM_INDEX="$2"; shift 2 ;;
    --torch-version)  TORCH_VERSION="$2"; shift 2 ;;
    --gpu-util)       GPU_UTIL="$2"; shift 2 ;;
    --asr-args)       ASR_ARGS="$2"; shift 2 ;;
    --model-source)   MODEL_SOURCE="$2"; shift 2 ;;
    --hf-endpoint)    HF_ENDPOINT="$2"; shift 2 ;;
    --pip-index)      PIP_INDEX="$2"; shift 2 ;;
    --torch-index)    TORCH_INDEX="$2"; shift 2 ;;
    --python)         PYTHON_BIN="$2"; shift 2 ;;
    --min-free-mib)   MIN_FREE_MIB="$2"; shift 2 ;;
    --ctl-only)       CTL_ONLY=1; shift ;;
    --skip-install)   SKIP_INSTALL=1; shift ;;
    --skip-model)     SKIP_MODEL=1; shift ;;
    --no-smoke)       SMOKE=0; shift ;;
    -h|--help)        sed -n '2,41p' "$0"; exit 0 ;;
    *) if [ -z "$REMOTE" ]; then REMOTE="$1"; shift
       else echo "unknown arg: $1" >&2; exit 1; fi ;;
  esac
done
if [ "$CTL_ONLY" = 1 ]; then SKIP_INSTALL=1 SKIP_MODEL=1 SMOKE=0; fi
[ -n "$REMOTE" ] || { sed -n '2,44p' "$0" >&2; exit 1; }
case "$MODEL_SOURCE" in auto|modelscope|hf) ;; *)
  echo "invalid --model-source: $MODEL_SOURCE (auto|modelscope|hf)" >&2; exit 1 ;; esac
case "$MIN_FREE_MIB" in ''|*[!0-9]*) echo "invalid --min-free-mib: $MIN_FREE_MIB" >&2; exit 1 ;; esac

case "$ASR_MODEL" in
  /*) MODEL_DIR="$ASR_MODEL"; SERVED_NAME="${ASR_MODEL##*/}" ;;
  *)  MODEL_DIR="/home/vllm/models/${ASR_MODEL##*/}"; SERVED_NAME="$ASR_MODEL" ;;
esac

echo "deploy target: $REMOTE  ($ASR_MODEL -> $MODEL_DIR, port $ASR_PORT)"

# ssh 会丢弃空参数（ASR_ARGS 常为空），因此用 %q 生成远程 shell 的
# 环境变量前缀，空串也能以 '' 形式保留。
REMOTE_FMT='ASR_PORT=%q ASR_MODEL=%q MODEL_DIR=%q SERVED_NAME=%q VLLM_VERSION=%q VLLM_INDEX=%q TORCH_VERSION=%q TORCHVISION_VERSION=%q GPU_UTIL=%q ASR_ARGS=%q MODEL_SOURCE=%q HF_ENDPOINT=%q PIP_INDEX=%q TORCH_INDEX=%q PYTHON_BIN=%q MIN_FREE_MIB=%q SKIP_INSTALL=%q SKIP_MODEL=%q SMOKE=%q CTL_ONLY=%q bash -s'
REMOTE_CMD=$(printf "$REMOTE_FMT" \
  "$ASR_PORT" "$ASR_MODEL" "$MODEL_DIR" "$SERVED_NAME" \
  "$VLLM_VERSION" "$VLLM_INDEX" "$TORCH_VERSION" "$TORCHVISION_VERSION" "$GPU_UTIL" \
  "$ASR_ARGS" "$MODEL_SOURCE" "$HF_ENDPOINT" "$PIP_INDEX" "$TORCH_INDEX" \
  "$PYTHON_BIN" "$MIN_FREE_MIB" "$SKIP_INSTALL" "$SKIP_MODEL" "$SMOKE" "$CTL_ONLY")
ssh "$REMOTE" "$REMOTE_CMD" <<'REMOTE_SCRIPT'
set -euo pipefail

SVC_USER=vllm
SVC_HOME=/home/vllm
VENV=$SVC_HOME/venv
MODEL_ROOT=$SVC_HOME/models
CTL=$SVC_HOME/ior-asr-ctl
ENV_FILE=$SVC_HOME/ior-asr.env
LOG=$SVC_HOME/ior-asr.log
PIDFILE=$SVC_HOME/ior-asr.pid

as_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi; }
as_service() {
  if [ "$(id -u)" -eq 0 ]; then
    runuser -u "$SVC_USER" -- env HOME="$SVC_HOME" USER="$SVC_USER" "$@"
  else
    sudo -H -u "$SVC_USER" "$@"
  fi
}

# 1) 服务账号与目录（node04 无 systemd，仍用独立账号降低权限）。
if ! id -u "$SVC_USER" >/dev/null 2>&1; then
  echo "==> create service user $SVC_USER"
  as_root useradd -r -m -d "$SVC_HOME" -s /usr/sbin/nologin "$SVC_USER"
fi
as_root install -d -m 755 "$SVC_HOME" "$MODEL_ROOT"
as_root chown "$SVC_USER:$SVC_USER" "$SVC_HOME" "$MODEL_ROOT"

# 2) venv + CUDA 12.9 的 torch 三件套 + vLLM 0.24（含 audio 路由）。
if [ "$SKIP_INSTALL" = 0 ]; then
  command -v "$PYTHON_BIN" >/dev/null || {
    echo "missing $PYTHON_BIN; install python3.10-venv or pass --python" >&2; exit 1; }
  "$PYTHON_BIN" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)' || {
    echo "$PYTHON_BIN must be >= 3.10 (vLLM 0.24 requirement)" >&2; exit 1; }

  if [ ! -x "$VENV/bin/python" ]; then
    echo "==> create venv $VENV"
    as_service "$PYTHON_BIN" -m venv "$VENV"
  fi
  PIP_ARGS=()
  if [ -n "$PIP_INDEX" ]; then PIP_ARGS=(--index-url "$PIP_INDEX"); fi
  echo "==> install torch $TORCH_VERSION (CUDA 12.9 wheels)"
  as_service env PIP_DISABLE_PIP_VERSION_CHECK=1 "$VENV/bin/python" -m pip install \
    "${PIP_ARGS[@]}" --upgrade pip setuptools wheel
  as_service env PIP_DISABLE_PIP_VERSION_CHECK=1 "$VENV/bin/python" -m pip install \
    --index-url "$TORCH_INDEX" \
    "torch==$TORCH_VERSION" "torchaudio==$TORCH_VERSION" "torchvision==$TORCHVISION_VERSION"

  echo "==> check torch CUDA"
  as_service "$VENV/bin/python" - <<'PY'
import torch
print(f"torch {torch.__version__} cuda {torch.version.cuda} available {torch.cuda.is_available()}")
if not torch.cuda.is_available():
    raise SystemExit("torch cannot see the GPU; check driver / CUDA wheel selection")
PY

  echo "==> install vllm[audio]==$VLLM_VERSION (CUDA 12.9 wheel)"
  as_service env PIP_DISABLE_PIP_VERSION_CHECK=1 "$VENV/bin/python" -m pip install \
    "${PIP_ARGS[@]}" --extra-index-url "$VLLM_INDEX" "vllm[audio]==$VLLM_VERSION" huggingface_hub
  as_service "$VENV/bin/vllm" --version
fi

# 3) 预下载模型。本地目录 + HF_HUB_OFFLINE=1，避免启动时访问 huggingface.co。
need_model=0
if [ ! -f "$MODEL_DIR/config.json" ] || ! find "$MODEL_DIR" -maxdepth 1 -name '*.safetensors' -print -quit | grep -q .; then
  need_model=1
fi
if [ "$SKIP_MODEL" = 0 ] && [ "$need_model" = 1 ] && [[ "$ASR_MODEL" != /* ]]; then
  echo "==> download $ASR_MODEL to $MODEL_DIR (source=$MODEL_SOURCE)"
  as_root install -d -o "$SVC_USER" -g "$SVC_USER" "$MODEL_DIR"
  if [ "$MODEL_SOURCE" = modelscope ] && ! command -v aria2c >/dev/null 2>&1; then
    echo "modelscope source requires aria2c" >&2; exit 1
  fi

  ms_done=0
  if [ "$MODEL_SOURCE" != hf ] && command -v aria2c >/dev/null 2>&1; then
    LIST=$(as_service mktemp "$SVC_HOME/ms-files.XXXXXX")
    if as_service env MODEL_ID="$ASR_MODEL" python3 - "$LIST" <<'PY'
import json, os, sys, urllib.request
model = os.environ["MODEL_ID"]
url = f"https://modelscope.cn/api/v1/models/{model}/repo/files?Revision=master&Recursive=true"
try:
    with urllib.request.urlopen(url, timeout=60) as r:
        data = json.load(r)
except Exception as exc:
    print(f"ModelScope API: {exc}", file=sys.stderr)
    raise SystemExit(2)
if not data.get("Success"):
    print(f"ModelScope API: {data.get('Message', 'failed')}", file=sys.stderr)
    raise SystemExit(2)
files = [f for f in data.get("Data", {}).get("Files", []) if f.get("Type") == "blob"]
if not files:
    print("ModelScope API: no files", file=sys.stderr)
    raise SystemExit(2)
with open(sys.argv[1], "w", encoding="utf-8") as out:
    for f in files:
        print(f["Path"], int(f["Size"]), f.get("Sha256") or "-", sep="\t", file=out)
PY
    then
      echo "==> model source: ModelScope (aria2c -x8)"
      while IFS=$'\t' read -r path size sha; do
        [ -n "${path:-}" ] || continue
        dst="$MODEL_DIR/$path"
        if [ -f "$dst" ] && [ "$sha" != "-" ] &&
           [ "$(sha256sum "$dst" | awk '{print $1}')" = "$sha" ]; then
          echo "  ok $path"
          continue
        fi
        [ -f "$dst.aria2" ] || as_root rm -f "$dst"
        as_root install -d -o "$SVC_USER" -g "$SVC_USER" "$MODEL_DIR/$(dirname "$path")"
        enc=$(python3 -c 'import sys,urllib.parse; print(urllib.parse.quote(sys.argv[1], safe=""))' "$path")
        echo "  get $path ($size bytes)"
        as_service aria2c -q --continue=true --allow-overwrite=true --auto-file-renaming=false \
          --file-allocation=none -x 8 -s 8 -k 1M -j 1 \
          -d "$MODEL_DIR/$(dirname "$path")" -o "$(basename "$path")" \
          "https://modelscope.cn/api/v1/models/${ASR_MODEL}/repo?Revision=master&FilePath=${enc}"
        if [ "$sha" != "-" ] &&
           [ "$(sha256sum "$dst" | awk '{print $1}')" != "$sha" ]; then
          echo "checksum mismatch: $path" >&2; exit 1
        fi
      done < "$LIST"
      ms_done=1
    else
      echo "ModelScope metadata unavailable; falling back to HF" >&2
    fi
    as_root rm -f "$LIST"
  fi
  if [ "$ms_done" = 0 ]; then
    if [ "$MODEL_SOURCE" = modelscope ]; then
      echo "ModelScope download unavailable" >&2; exit 1
    fi
    echo "==> model source: HF ($HF_ENDPOINT)"
    as_service env HF_ENDPOINT="$HF_ENDPOINT" HF_HUB_ENABLE_HF_TRANSFER=0 \
      "$VENV/bin/python" -c \
      'import sys; from huggingface_hub import snapshot_download; snapshot_download(repo_id=sys.argv[1], local_dir=sys.argv[2])' \
      "$ASR_MODEL" "$MODEL_DIR"
  fi
fi
if [ "$CTL_ONLY" = 0 ]; then
  [ -f "$MODEL_DIR/config.json" ] || { echo "model dir incomplete: $MODEL_DIR" >&2; exit 1; }
fi

# 4) 运行参数与 start-stop-daemon 控制脚本（无 systemd 的替代）。
{
  printf 'export VENV=%q\n' "$VENV"
  printf 'export MODEL_DIR=%q\n' "$MODEL_DIR"
  printf 'export SERVED_NAME=%q\n' "$SERVED_NAME"
  printf 'export ASR_PORT=%q\n' "$ASR_PORT"
  printf 'export GPU_UTIL=%q\n' "$GPU_UTIL"
  printf 'export ASR_ARGS=%q\n' "$ASR_ARGS"
  printf 'export MIN_FREE_MIB=%q\n' "$MIN_FREE_MIB"
  printf 'export SERVICE_HOME=%q\n' "$SVC_HOME"
} | as_root tee "$ENV_FILE" >/dev/null

as_root tee "$CTL" >/dev/null <<'CTL_SCRIPT'
#!/bin/sh
set -eu
. /home/vllm/ior-asr.env
PIDFILE=$SERVICE_HOME/ior-asr.pid
LOG=$SERVICE_HOME/ior-asr.log
# re-entry（restart/ensure → start）用安装路径而不是 $0：cron 全路径、sudo 裸名、
# 符号链接调用都能回到同一份脚本。
CTL=$SERVICE_HOME/ior-asr-ctl
# stop 时置位、start/restart 清除；存在期间 ensure 不拉起（有意停机）。
MAINT=$SERVICE_HOME/ior-asr.maintenance
# 最近一次 start 的时间戳（epoch）：ensure 据此退避，避免崩溃循环。
LAST_START=$SERVICE_HOME/ior-asr.ensure.last
ENSURE_BACKOFF_S=300
MIN_FREE_MIB=${MIN_FREE_MIB:-12000}
START_STOP_DAEMON=/usr/sbin/start-stop-daemon
[ -x "$START_STOP_DAEMON" ] || START_STOP_DAEMON=$(command -v start-stop-daemon)
NVIDIA_SMI=/usr/bin/nvidia-smi
[ -x "$NVIDIA_SMI" ] || NVIDIA_SMI=$(command -v nvidia-smi 2>/dev/null || true)

is_running() { "$START_STOP_DAEMON" --status --pidfile "$PIDFILE" --user vllm >/dev/null 2>&1; }
# GPU 0 空闲显存（MiB）；取不到则输出空串（ensure 视为未知，不拦）。
gpu_free_mib() {
  "$NVIDIA_SMI" --query-gpu=memory.free --format=csv,noheader,nounits 2>/dev/null |
    head -n 1 | tr -d ' ' || true
}

case "${1:-start}" in
  start)
    rm -f "$MAINT"
    if is_running; then
      echo "already running (pid $(cat "$PIDFILE"))"
      exit 0
    fi
    date +%s > "$LAST_START"
    HF_HUB_OFFLINE=1 VLLM_NO_USAGE_STATS=1 "$START_STOP_DAEMON" --start \
      --background --make-pidfile --pidfile "$PIDFILE" --chuid vllm \
      --chdir "$SERVICE_HOME" --output "$LOG" \
      --startas /usr/bin/env -- HOME="$SERVICE_HOME" USER=vllm \
      LOGNAME=vllm "$VENV/bin/vllm" serve "$MODEL_DIR" \
      --served-model-name "$SERVED_NAME" --host 0.0.0.0 --port "$ASR_PORT" \
      --gpu-memory-utilization "$GPU_UTIL" $ASR_ARGS
    echo "started pid $(cat "$PIDFILE"), log $LOG"
    ;;
  stop)
    touch "$MAINT"
    "$START_STOP_DAEMON" --stop --retry TERM/30/KILL/5 \
      --pidfile "$PIDFILE" --user vllm --remove-pidfile --oknodo
    ;;
  restart)
    rm -f "$MAINT"
    "$START_STOP_DAEMON" --stop --retry TERM/30/KILL/5 \
      --pidfile "$PIDFILE" --user vllm --remove-pidfile --oknodo
    "$CTL" start
    ;;
  ensure)
    # cron 看门狗入口：只在「不在运行、无维护标记、已过退避、显存够」时拉起。
    if is_running; then
      echo "ensure: running (pid $(cat "$PIDFILE" 2>/dev/null || echo '?'))"; exit 0
    fi
    if [ -e "$MAINT" ]; then
      echo "ensure: skip (maintenance; '$0 start' resumes)"; exit 0
    fi
    now=$(date +%s); last=$(cat "$LAST_START" 2>/dev/null || echo 0)
    case "$last" in ''|*[!0-9]*) last=0 ;; esac
    since=$((now - last))
    if [ "$since" -lt "$ENSURE_BACKOFF_S" ]; then
      echo "ensure: skip (backoff: last start ${since}s ago < ${ENSURE_BACKOFF_S}s)"; exit 0
    fi
    free=$(gpu_free_mib)
    case "$free" in ''|*[!0-9]*) free="" ;; esac
    if [ -n "$free" ] && [ "$free" -lt "$MIN_FREE_MIB" ]; then
      echo "ensure: skip (gpu free ${free} MiB < min ${MIN_FREE_MIB} MiB)"; exit 0
    fi
    echo "ensure: start (free=${free:-?} MiB, min=${MIN_FREE_MIB} MiB)" | tee -a "$LOG"
    "$CTL" start >> "$LOG" 2>&1
    ;;
  status)
    "$START_STOP_DAEMON" --status --pidfile "$PIDFILE" --user vllm
    ;;
  logs)
    exec tail -n 100 -f "$LOG"
    ;;
  *)
    echo "usage: $0 start|stop|restart|status|logs|ensure" >&2
    exit 2
    ;;
esac
CTL_SCRIPT
as_root chmod 755 "$CTL"

# cron 看门狗（node04 无 systemd）：每分钟 ensure；stop 置维护标记后不再拉起。
as_root tee /etc/cron.d/ior-asr-watchdog >/dev/null <<'CRON'
# ior ASR watchdog: recover vLLM after a crash (no systemd on this host).
# Planned downtime: "ior-asr-ctl stop" sets ior-asr.maintenance; ensure stays idle.
* * * * * root /home/vllm/ior-asr-ctl ensure >/dev/null 2>&1
CRON
as_root chmod 644 /etc/cron.d/ior-asr-watchdog
if ! pgrep -x cron >/dev/null 2>&1 && ! pgrep -x crond >/dev/null 2>&1; then
  echo "WARN: cron is not running; /etc/cron.d/ior-asr-watchdog will not fire" >&2
fi

free_mib=$(nvidia-smi --query-gpu=memory.free --format=csv,noheader,nounits 2>/dev/null |
  head -n 1 | tr -d ' ' || true)
case "$free_mib" in ''|*[!0-9]*) free_mib="" ;; esac
if [ "$CTL_ONLY" = 1 ]; then
  echo "==> ctl-only: env/ctl/cron updated; service not restarted"
  if [ -n "$free_mib" ]; then
    echo "    GPU 0 free ${free_mib} MiB (ensure needs >= ${MIN_FREE_MIB} MiB to start)"
  fi
  cat <<TIP

node04 ctl/cron 已更新（--ctl-only：未重启服务）。运维命令：
  ssh $SVC_USER@host 不可用（nologin），请在 node04 上执行：
    sudo $CTL start|stop|restart|status|logs|ensure
  看门狗 /etc/cron.d/ior-asr-watchdog 每分钟 ensure：不在运行、无维护标记、
    距上次 start >= 300 s 且 GPU 空闲 >= ${MIN_FREE_MIB} MiB 才拉起；
    有意停机用 stop（置维护标记），start/restart 解除。
  让新 env 生效：sudo $CTL restart。若 GPU 正被其它进程占用（如 llama-server），
    不想让它一空闲就被拉起就先 stop；同卡常驻 llama-server 时建议不装 cron。
TIP
  exit 0
fi
if [ -n "$free_mib" ] && [ "$free_mib" -lt "$MIN_FREE_MIB" ]; then
  echo "WARN: GPU 0 free ${free_mib} MiB < MIN_FREE_MIB=$MIN_FREE_MIB; vLLM (GPU_UTIL=$GPU_UTIL) may fail to start" >&2
fi

echo "==> start vLLM"
as_root "$CTL" restart

# 5) 等待 /v1/models；失败时直接打印日志尾部（--ctl-only 已在上一步退出）。
if [ "$SMOKE" = 1 ]; then
  echo "==> waiting for 127.0.0.1:$ASR_PORT/v1/models with $SERVED_NAME (up to 15 min)"
  ready=0
  for _ in $(seq 1 90); do
    if curl -fsS -m 5 "http://127.0.0.1:$ASR_PORT/v1/models" |
       SERVED_NAME="$SERVED_NAME" python3 -c '
import json, os, sys
data = json.load(sys.stdin)
ids = [m.get("id") for m in data.get("data", [])]
print("served models:", ids)
raise SystemExit(0 if os.environ["SERVED_NAME"] in ids else 1)
'; then
      ready=1; break
    fi
    sleep 10
  done
  if [ "$ready" != 1 ]; then
    echo "ERROR: service not ready or served model mismatch; last log lines:" >&2
    tail -n 80 "$LOG" >&2 || true
    exit 1
  fi
  echo "==> ready: http://127.0.0.1:$ASR_PORT/v1/audio/transcriptions ($SERVED_NAME)"
fi

cat <<TIP

node04 部署完成。运维命令：
  ssh $SVC_USER@host 不可用（nologin），请在 node04 上执行：
    sudo $CTL start|stop|restart|status|logs|ensure
  看门狗 /etc/cron.d/ior-asr-watchdog 每分钟 ensure：不在运行、无维护标记、
    距上次 start >= 300 s 且 GPU 空闲 >= ${MIN_FREE_MIB} MiB 才拉起；
    有意停机用 stop（置维护标记），start/restart 解除。
  ior 配置（[asr]）：
    endpoint = "http://node04:$ASR_PORT/v1/audio/transcriptions"
    model    = "$SERVED_NAME"
TIP
REMOTE_SCRIPT
