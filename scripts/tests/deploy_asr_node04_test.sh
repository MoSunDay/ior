#!/bin/sh
# scripts/deploy-asr-node04.sh 的本地桩测试（不连 node04、不需要 root）。
#
# 1. 从部署脚本里原样抽出 heredoc：远程脚本（bash -n）、ior-asr-ctl（sh -n）、
#    cron 文件（字段 / 无 %），保证测的就是部署会写下去的内容。
# 2. 用假的 start-stop-daemon / nvidia-smi 跑 ctl：ensure 五个分支、维护标记、
#    退避、MIN_FREE_MIB 透传、restart/ensure 经安装路径重入（不依赖 $0）。
# 3. 用假的 ssh 跑部署脚本本地段：--ctl-only 隐含项、--min-free-mib 校验与透传、--help。
# 用法：scripts/tests/deploy_asr_node04_test.sh（退出码 0 = 全部通过；SH=dash 可换解释器）
set -u

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DEPLOY=$ROOT/scripts/deploy-asr-node04.sh
SH=${SH:-sh}
T=$(mktemp -d "${TMPDIR:-/tmp}/ior-asr-ctl-test.XXXXXX")
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/home" "$T/bin" "$T/models/Qwen3-ASR-1.7B"
FAILED=0
ok()   { echo "   ok: $1"; }
bad()  { echo "   FAIL: $1"; FAILED=1; }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

# ---------- 1. 抽取 heredoc ----------
sed -n "/<<'REMOTE_SCRIPT'\$/,/^REMOTE_SCRIPT\$/p" "$DEPLOY" | sed '1d;$d' > "$T/remote.sh"
sed -n "/<<'CTL_SCRIPT'\$/,/^CTL_SCRIPT\$/p" "$DEPLOY" | sed '1d;$d' > "$T/raw-ctl"
sed -n "/<<'CRON'\$/,/^CRON\$/p" "$DEPLOY" | sed '1d;$d' > "$T/cron"

echo "== syntax =="
[ -s "$T/remote.sh" ] && grep -q 'CTL_SCRIPT' "$T/remote.sh" || bad "remote heredoc extracted"
bash -n "$T/remote.sh" && ok "remote script: bash -n" || bad "remote script: bash -n"
grep -q '^  ensure)$' "$T/raw-ctl" || bad "ctl heredoc extracted (ensure branch present)"
sed -e "s#^\. /home/vllm/ior-asr.env#. $T/env#" \
    -e "s#^START_STOP_DAEMON=/usr/sbin/start-stop-daemon#START_STOP_DAEMON=$T/bin/start-stop-daemon#" \
    -e "s#^NVIDIA_SMI=/usr/bin/nvidia-smi#NVIDIA_SMI=$T/bin/nvidia-smi#" "$T/raw-ctl" > "$T/home/ior-asr-ctl"
chmod 755 "$T/home/ior-asr-ctl"
"$SH" -n "$T/home/ior-asr-ctl" && ok "ctl: $SH -n ($(wc -l < "$T/home/ior-asr-ctl") lines)" || bad "ctl: $SH -n"
ln -s "$T/home/ior-asr-ctl" "$T/bin/ior-asr-ctl"   # 经 PATH 裸名调用，$0 不是安装路径

# cron：/etc/cron.d 需要 user 字段；% 在 crontab 里是换行，正文不能出现。
echo "-- cron --"; sed 's/^/   | /' "$T/cron"
check "cron: exactly one job line" "[ \$(grep -vc '^#' "$T/cron") = 1 ]"
check "cron: root runs ctl ensure" "grep -q '^\\* \\* \\* \\* \\* root /home/vllm/ior-asr-ctl ensure >/dev/null 2>&1\$' "$T/cron""
check "cron: no % (crontab newline)" "! grep -q '%' "$T/cron""
check "cron: ends with newline" "[ \"\$(tail -c1 "$T/cron" | od -An -c | tr -d ' ')\" = '\\n' ]"

# ---------- 2. ctl 桩 ----------
cat > "$T/env" <<ENV
export VENV=$T/venv
export MODEL_DIR=$T/models/Qwen3-ASR-1.7B
export SERVED_NAME=Qwen/Qwen3-ASR-1.7B
export ASR_PORT=18000
export GPU_UTIL=0.5
export ASR_ARGS='--max-model-len 8192'
export MIN_FREE_MIB=${MIN_FREE_MIB:-12000}
export SERVICE_HOME=$T/home
ENV
cat > "$T/bin/start-stop-daemon" <<'STUB'
#!/bin/sh
echo "ssd $*" >> "$T/calls"
case "$1" in
  --status) [ -e "$T/running" ] || exit "${STUB_STATUS_RC:-1}"; exit 0 ;;
  --start)  [ "${STUB_START_RC:-0}" = 0 ] || { echo "vllm: boom" >> "$T/home/ior-asr.log"; exit "$STUB_START_RC"; }
            touch "$T/running"; echo 4242 > "$T/home/ior-asr.pid" ;;
  --stop)   rm -f "$T/running" "$T/home/ior-asr.pid" ;;
esac
STUB
cat > "$T/bin/nvidia-smi" <<'STUB'
#!/bin/sh
[ -n "${STUB_FREE:-}" ] || exit 1
echo "$STUB_FREE"
STUB
chmod 755 "$T/bin/start-stop-daemon" "$T/bin/nvidia-smi"
export T

reset() { rm -f "$T/running" "$T/home"/ior-asr.*; : > "$T/calls"; }
run() { # run <label> <expected-rc> <cmd...>  —— 打印一行并返回是否匹配
  label=$1 want=$2; shift 2; rc=0
  out=$(env PATH="$T/bin:$PATH" "$T/home/ior-asr-ctl" "$@" 2>&1) || rc=$?
  printf '%-30s rc=%s want=%s %s\n' "$label" "$rc" "$want" "$([ "$rc" = "$want" ] && echo PASS || echo FAIL)"
  [ "$rc" = "$want" ] && return 0; bad "$label: $out"; return 1
}
starts() { grep -c -- '--start' "$T/calls" || true; }

echo; echo "== ensure: five branches (in order) =="
reset; touch "$T/running"; echo 4242 > "$T/home/ior-asr.pid"
run "S1 running" 0 ensure && check "S1 no start" "[ \$(starts) = 0 ]"
reset; touch "$T/home/ior-asr.maintenance"; STUB_FREE=13000 run "S2 maintenance" 0 ensure
check "S2 no start" "[ \$(starts) = 0 ]"
reset; echo $(( $(date +%s) - 100 )) > "$T/home/ior-asr.ensure.last"; STUB_FREE=13000 run "S3 backoff (100 s)" 0 ensure
check "S3 no start" "[ \$(starts) = 0 ]"
reset; STUB_FREE=5000 run "S4 low vram (5000)" 0 ensure; check "S4 no start" "[ \$(starts) = 0 ]"
reset; STUB_FREE=11999 run "S4b just below min (11999)" 0 ensure; check "S4b no start" "[ \$(starts) = 0 ]"
reset; STUB_FREE=12000 run "S4c exactly min (12000)" 0 ensure; check "S4c starts (>= min)" "[ \$(starts) = 1 ]"
reset; STUB_FREE=13000 run "S5 start (13000)" 0 ensure
check "S5 one start call" "[ \$(starts) = 1 ]"
check "S5 log has ensure line" "grep -q 'ensure: start (free=13000 MiB, min=12000 MiB)' $T/home/ior-asr.log"
check "S5 start output -> log" "grep -q 'started pid 4242' $T/home/ior-asr.log"
check "S5 LAST_START ~ now" "awk -v n=\$(date +%s) '{d=n-\$1; exit !(d>=0 && d<=5)}' $T/home/ior-asr.ensure.last"
n=$(starts); run "S5b ensure right after start" 0 ensure; check "S5b backoff, no 2nd start" "[ \$(starts) = $n ]"
reset; STUB_FREE= run "S6 nvidia-smi unavailable" 0 ensure
check "S6 fail-open: start attempted" "[ \$(starts) = 1 ]"; check "S6 log says free=?" "grep -q 'free=? MiB' $T/home/ior-asr.log"
reset; STUB_FREE=13000 STUB_START_RC=1 run "S7 start fails" 1 ensure
check "S7 attempt recorded (backoff)" "[ -f $T/home/ior-asr.ensure.last ]"
n=$(starts); run "S7b retry within backoff" 0 ensure; check "S7b no 2nd start" "[ \$(starts) = $n ]"
reset; echo garbage > "$T/home/ior-asr.ensure.last"; STUB_FREE=13000 run "S9 garbage last-start" 0 ensure
check "S9 starts" "[ \$(starts) = 1 ]"

echo; echo "== MIN_FREE_MIB passthrough (env) =="
sed -i.bak "s/^export MIN_FREE_MIB=.*/export MIN_FREE_MIB=20000/" "$T/env"
reset; STUB_FREE=13000 run "P1 env 20000, free 13000" 0 ensure; check "P1 skip" "[ \$(starts) = 0 ]"
reset; STUB_FREE=21000 run "P2 env 20000, free 21000" 0 ensure; check "P2 start" "[ \$(starts) = 1 ]"
check "P2 log min=20000" "grep -q 'min=20000' $T/home/ior-asr.log"
sed -i.bak "s/^export MIN_FREE_MIB=.*/export MIN_FREE_MIB=12000/" "$T/env"

echo; echo "== maintenance semantics / re-entry via installed path =="
reset; touch "$T/running"; run "stop (running)" 0 stop; check "maintenance set" "[ -e $T/home/ior-asr.maintenance ]"
run "ensure after stop" 0 ensure; check "no start (maintenance)" "[ \$(starts) = 0 ]"
run "start (resumes)" 0 start; check "maintenance cleared" "[ ! -e $T/home/ior-asr.maintenance ]"; check "running" "[ -e $T/running ]"
run "stop (already stopped)" 0 stop; check "maintenance set again" "[ -e $T/home/ior-asr.maintenance ]"
reset; run "restart" 0 restart
check "maintenance cleared" "[ ! -e $T/home/ior-asr.maintenance ]"; check "running" "[ -e $T/running ]"
check "restart = stop then start" "[ \$(grep -c -- '--stop' "$T/calls") = 1 ] && [ \$(starts) = 1 ]"
: > "$T/calls"; run "start (already running)" 0 start; check "no duplicate start" "[ \$(starts) = 0 ]"

echo; echo "== passthrough =="
reset; run "status (down)" 1 status; touch "$T/running"; run "status (up)" 0 status
run "bogus cmd" 2 bogus

# ---------- 3. 部署脚本本地段（假 ssh） ----------
cat > "$T/bin/ssh" <<'STUB'
#!/bin/sh
shift                      # [user@]host
printf '%s\n' "$1" > "$T/remote-cmd"
cat > "$T/remote-stdin"    # heredoc
STUB
chmod 755 "$T/bin/ssh"
local_run() { # local_run <expected-rc> <args...>
  want=$1; shift; rc=0
  out=$(env PATH="$T/bin:$PATH" "$DEPLOY" "$@" 2>&1) || rc=$?
  [ "$rc" = "$want" ] && return 0
  bad "deploy $*: rc=$rc want=$want: $out"; return 1
}

echo; echo "== deploy: local section =="
local_run 0 node04 --ctl-only --min-free-mib 9000
check "ctl-only: CTL_ONLY=1" "grep -q 'CTL_ONLY=1' $T/remote-cmd"
check "ctl-only: implies skip-install/model" "grep -q 'SKIP_INSTALL=1 SKIP_MODEL=1 SMOKE=1*0' $T/remote-cmd"
check "ctl-only: SMOKE=0" "grep -Eq 'SMOKE=0( |$)' $T/remote-cmd"
check "ctl-only: MIN_FREE_MIB passed" "grep -q 'MIN_FREE_MIB=9000' $T/remote-cmd"
check "ctl-only: MIN_FREE_MIB -> env file" "grep -q \"MIN_FREE_MIB=%q\" "$T/remote-stdin""
check "remote stdin == remote heredoc" "cmp -s $T/remote-stdin $T/remote.sh"
local_run 0 node04
check "default: CTL_ONLY=0 SMOKE=1" "grep -q 'SMOKE=1 CTL_ONLY=0' $T/remote-cmd"
check "default: MIN_FREE_MIB=12000" "grep -q 'MIN_FREE_MIB=12000' $T/remote-cmd"
local_run 1 node04 --min-free-mib abc
local_run 0 --help && check "--help lists --ctl-only" "env PATH="$T/bin:$PATH" "$DEPLOY" --help | grep -q -- '--ctl-only'"
local_run 1
local_run 1 node04 --bogus

echo
[ "$FAILED" = 0 ] && echo "ALL CHECKS PASSED" || { echo "SOME CHECKS FAILED"; exit 1; }
