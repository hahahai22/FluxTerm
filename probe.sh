#!/bin/sh
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/rocm/bin:/opt/hyhal/bin:/opt/dtk/bin:/usr/local/Ascend/driver/tools:/usr/local/Ascend/driver/tools/npu-smi:/usr/local/neuware/bin:/usr/local/xpu/bin"
export LC_ALL=C
limited() {
 if command -v timeout >/dev/null; then timeout 5 "$@"; else "$@"; fi
}
echo "NODE|$(hostname)"
if [ -r /proc/stat ]; then
 sample() { awk '/^cpu / {for(i=2;i<=9;i++)s+=$i;printf "%.0f %.0f",s,$5+$6;exit}' /proc/stat; }
 a=$(sample);sleep 0.4;b=$(sample)
 echo "$a $b" | awk '$3>$1{printf "CPU|%.2f\n",100*(1-($4-$2)/($3-$1))}'
 awk '/^cpu[0-9]/{n++}END{print "CORES|"n}' /proc/stat
 awk '{print "LOAD|"$1" "$2" "$3}' /proc/loadavg
 awk '/^MemTotal:/{t=$2}/^MemAvailable:/&&t{printf "RAM|%.4f|%.4f\n",(t-$2)/1048576,t/1048576}' /proc/meminfo
 grep -E '^(Cpus_allowed_list|Mems_allowed_list):' /proc/self/status
 for f in cpu.max memory.max; do [ ! -r "/sys/fs/cgroup/$f" ] || echo "$f $(cat /sys/fs/cgroup/$f)"; done
elif [ "$(uname)" = Darwin ]; then
 echo "CORES|$(sysctl -n hw.logicalcpu)"
 sysctl -n vm.loadavg | awk '{print "LOAD|"$2" "$3" "$4}'
 top -l 2 -s 1 -n 0 | awk -v total="$(sysctl -n hw.memsize)" '
 /^CPU usage:/{cpu=$3+$5;found=1}
 /^PhysMem:/ {v=$2;g=v+0;if(v~/M/)g/=1024;if(v~/K/)g/=1048576;if(v~/T/)g*=1024}
 END{if(found)print "CPU|"cpu;if(g>0)print "RAM|"g"|"total/1073741824}'
fi
if command -v nvidia-smi >/dev/null; then
 limited nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,power.draw,power.limit,temperature.gpu --format=csv,noheader,nounits | awk -F ', ' 'NF==9{print "GPU|"$1"|"$2"|"$3"|"$4"|"$5"|"$6"|"$7"|"$8"|"$9;next}{print}'
fi
readnum(){ if [ -r "$1" ];then awk -v n="$2" '{print $1/n}' "$1";fi; }
amd=0
for d in /sys/class/drm/card[0-9]*/device; do
 [ -r "$d/vendor" ] && [ "$(cat "$d/vendor")" = 0x1002 ] && [ -r "$d/gpu_busy_percent" ] || continue
 amd=1; idx=${d%/device}; idx=${idx##*card}
 model=$(cat "$d/product_name" 2>/dev/null || cat "$d/device")
 set -- "$d"/hwmon/hwmon*; hw=$1
 watt=$(readnum "$hw/power1_average" 1000000)
 [ -n "$watt" ] || watt=$(readnum "$hw/power1_input" 1000000)
 echo "GPU|$idx|amd-$idx|AMD $model|$(cat "$d/gpu_busy_percent")|$(readnum "$d/mem_info_vram_used" 1048576)|$(readnum "$d/mem_info_vram_total" 1048576)|$watt|$(readnum "$hw/power1_cap" 1000000)|$(readnum "$hw/temp1_input" 1000)"
done
vendor(){
 kind=$1; shift
 command -v "$1" >/dev/null || return 0
 limited "$@" | awk -v k="$kind" 'BEGIN{print "ACC|"k"|"} NR<=2048 {print "ACC|"k"|"$0}'
}
if [ "$amd" = 0 ]; then
 if command -v rocm-smi >/dev/null;then vendor AMD rocm-smi --showuse --showmeminfo vram --showtemp --showpower
 elif command -v amd-smi >/dev/null; then vendor AMD amd-smi metric; fi
fi
vendor DCU hy-smi
vendor NPU npu-smi info
if command -v xpu_smi >/dev/null; then vendor XPU xpu_smi
else vendor XPU xpu-smi; fi
vendor MLU cnmon
# Map NVIDIA compute processes to exact Docker/Podman IDs on the Linux host.
# No process arguments or cgroup paths leave the host.
if [ -r /proc/self/cgroup ] && command -v nvidia-smi >/dev/null; then
 limited nvidia-smi --query-compute-apps=gpu_uuid,pid,used_gpu_memory --format=csv,noheader,nounits 2>/dev/null |
 awk -F ', *' 'NF==3 && $2~/^[0-9]+$/ && $3~/^[0-9]+$/ {
   file="/proc/" $2 "/cgroup"
   while ((getline line < file)>0) {
     n=split(line,parts,/[^0-9a-f]+/)
     for(j=n;j>=1;j--) if(length(parts[j])==64) {
       print "VRAM|"parts[j]"|"$1"|"$3
       break
     }
     if(j>=1) break
   }
   close(file)
 }'
fi
for engine in docker podman; do
 command -v "$engine" >/dev/null || continue
 if list=$(limited "$engine" ps -a --no-trunc --format '{{.ID}}|{{.Names}}|{{.State}}'); then
  echo "ENGINE|$engine"
  [ -n "$list" ] || continue
  printf '%s\n' "$list" | awk -v e="$engine" -F '|' 'NF==3{print "BOX|"e"|"$1"|"$2"|"tolower($3)}'
  printf '%s\n' "$list" | grep -qi '|running$' || continue
  if [ "$engine" = docker ];then fmt='{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.MemPerc}}'
  else fmt='{{.Name}}|{{.CPU}}|{{.MemUsage}}|{{.MemPerc}}';fi
  limited "$engine" stats --no-stream --format "$fmt" | awk -v e="$engine" '{print "CTR|"e"|"$0}'
 else echo "ERR|$engine";fi
done
exit 0
