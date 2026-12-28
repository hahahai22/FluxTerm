#!/bin/sh
set -eu
cd "$(dirname "$0")"
mode=${1:-help}
host=${2:-local}
case "$host" in -*|''|*[!a-zA-Z0-9_.@:-]*) echo 'Invalid host' >&2; exit 2;; esac
remote() {
 if [ "$host" = local ]; then sh -c "$1"; else ssh -o ConnectTimeout=8 -o ServerAliveInterval=15 "$host" "$1"; fi
}
interactive() {
 if [ "$host" = local ]; then exec sh -c "$1"; else exec ssh -t -o ServerAliveInterval=15 "$host" "$1"; fi
}
case "$mode" in
 shell) interactive 'exec "${SHELL:-/bin/sh}" -l';;
 resume) interactive 'exec tmux new-session -A -s flux';;
 status) remote 'sh -s' < probe.sh;;
 watch) while :; do printf '\033[2J\033[H'; remote 'sh -s' < probe.sh; sleep 4; done;;
 topo) remote 'lscpu; numactl -H; if command -v nvidia-smi >/dev/null; then nvidia-smi topo -m; nvidia-smi --query-gpu=index,uuid,pci.bus_id --format=csv; nvidia-smi --query-compute-apps=gpu_uuid,pid,process_name,used_memory --format=csv; fi; if command -v rocm-smi >/dev/null; then rocm-smi --showtopo; fi; if command -v ibstat >/dev/null; then ibstat; fi; true';;
 pid)
  case "${3:-}" in ''|*[!0-9]*) exit 2;; esac
  remote "grep -E '^(Name|Threads|VmRSS|Cpus_allowed_list|Mems_allowed_list):' /proc/$3/status && cat /proc/$3/cgroup";;
 inspect|enter)
  case "${3:-}" in ''|-*|*[!a-zA-Z0-9_.-]*) echo 'Invalid container' >&2; exit 2;; esac
  case "${4:-docker}" in docker|podman)
   if [ "$mode" = inspect ]; then
    remote "${4:-docker} inspect --format 'PID={{.State.Pid}} cpuset={{.HostConfig.CpusetCpus}} memory_bytes={{.HostConfig.Memory}} shm_bytes={{.HostConfig.ShmSize}}' $3 && ${4:-docker} stats --no-stream $3"
   else
    interactive "exec ${4:-docker} exec -it $3 sh"
   fi;; *) exit 2;; esac;;
 *) echo 'flux shell|resume|status|watch|topo [HOST]  or  flux pid HOST PID  or  flux inspect|enter HOST NAME [docker|podman]';;
esac
