#!/bin/sh
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/nvidia/bin:/usr/local/cuda/bin:/opt/rocm/bin:/opt/hyhal/bin:/opt/dtk/bin:/usr/local/Ascend/driver/tools:/usr/local/Ascend/driver/tools/npu-smi:/usr/local/neuware/bin:/usr/local/xpu/bin"
if [ -n "${HOME:-}" ]; then PATH="$PATH:$HOME/.local/bin:$HOME/bin:$HOME/.docker/bin"; fi
export LC_ALL=C
limited() {
 # Bound the entire chain even when several vendor CLIs are installed.
 if command -v timeout >/dev/null; then
  left=$((deadline - $(date +%s)))
  if [ "$left" -le 0 ]; then echo "$1: budget exhausted" >&2; return 124; fi
  [ "$left" -le 5 ] || left=5
  timeout -k 1 "$left" "$@" </dev/null
 else "$@" </dev/null; fi
}
deadline=$(( $(date +%s) + 12 ))
echo "NODE|$(hostname 2>/dev/null || uname -n)"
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
# Only inspect PIDs reported by the drivers. Never transmit command lines or
# raw cgroup paths. All PROC records use MiB and a vendor-scoped device key.
devices(){
if command -v nvidia-smi >/dev/null; then
 nv=$(limited nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,power.draw,power.limit,temperature.gpu --format=csv,noheader,nounits)
 if printf '%s\n' "$nv" | awk -F ', *' 'NF==9 && $1~/^[0-9]+$/{ok=1;print "GPU|"$1"|"$2"|"$3"|"$4"|"$5"|"$6"|"$7"|"$8"|"$9} END{exit !ok}'; then :
 else
  # Older drivers can reject the entire query for a single unsupported field.
  limited nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits |
  awk -F ', *' 'NF==6 && $1~/^[0-9]+$/{ok=1;print "GPU|"$1"|"$2"|"$3"|"$4"|"$5"|"$6"|||"} END{if(!ok)print "ERR|nvidia-smi"}'
 fi
 limited nvidia-smi --query-compute-apps=gpu_uuid,pid,used_gpu_memory --format=csv,noheader,nounits 2>/dev/null |
 awk -F ', *' '$2~/^[0-9]+$/ && NF==3{print "APP|"$1"|"$2"|"$3"|0"}'
fi
readnum(){ if [ -r "$1" ];then awk -v n="$2" '{print $1/n}' "$1";fi; }
amd=0
dcu=0
for d in /sys/class/drm/card[0-9]*/device; do
 [ -r "$d/vendor" ] && [ -r "$d/gpu_busy_percent" ] || continue
 idx=${d%/device}; idx=${idx##*card}
 case "$idx" in ''|*[!0-9]*) continue;; esac
 case "$(cat "$d/vendor")" in
  0x1002) amd=1; prefix=AMD; label=AMD;;
  0x1d94) dcu=1; prefix=DCU; label='海光 DCU';;
  *) continue;;
 esac
 model=$(cat "$d/product_name" 2>/dev/null || cat "$d/device")
 set -- "$d"/hwmon/hwmon*; hw=$1
 watt=$(readnum "$hw/power1_average" 1000000)
 [ -n "$watt" ] || watt=$(readnum "$hw/power1_input" 1000000)
 echo "GPU|$idx|$prefix-$idx|$label $model|$(cat "$d/gpu_busy_percent")|$(readnum "$d/mem_info_vram_used" 1048576)|$(readnum "$d/mem_info_vram_total" 1048576)|$watt|$(readnum "$hw/power1_cap" 1000000)|$(readnum "$hw/temp1_input" 1000)"
 for r in "$d"/drm/renderD[0-9]*;do
  [ -e "$r" ] && echo "RENDER|${r##*renderD}|$prefix-$idx"
 done
done
vendor(){
 kind=$1; shift
 command -v "$1" >/dev/null || return 0
 limited "$@" | awk -v k="$kind" '
 function trim(s){sub(/^ +/,"",s);sub(/ +$/,"",s);return s}
 function record(id,p,m,part){
  if(id~/^[0-9]+$/ && p~/^[0-9]+$/)print "APP|"k"-"id"|"p"|"m"|"part
 }
 BEGIN{print "ACC|"k"|"}
 NR>4096{exit}
 {
  low=tolower($0)
  if(k!="AMD" && (low~/process(es| id| name| memory)/ || low~/pid.*(memory|command|usage)/)) proc=1
  if(!proc){print "ACC|"k"|"$0; next}
  if(k=="NPU"){
   split($0,col,/[|]/);split(trim(col[2]),id,/ +/);m=trim(col[5]);sub(/ *M[i]?B$/,"",m)
   if(id[2]~/^[0-9]+$/)record(id[1],trim(col[3]),m,id[2])
   next
  }
  if(low~/pid/){
   gsub(/[|]/," "); for(i=1;i<=NF;i++)if($i=="PID")pos=i
   next
  }
  gsub(/[|]/," ")
  if(!pos || $1!~/^[0-9]+$/ || $pos!~/^[0-9]+$/) next
  m=$NF; if(m=="MiB" || m=="MB")m=$(NF-1); sub(/Mi?B$/,"",m)
  part=0
  if(pos>=3 && $2~/^[0-9]+$/)part=$2
  if(pos>=4 && $3~/^[0-9]+$/)part=part"."$3
  record($1,$pos,m,part)
 }'
}
# The plural GPU(s)/DCU(s) column is a count, never a card ordinal.
smi_details(){
 limited "$2" --showpids details 2>/dev/null | awk -v k="$1" '
 /PID.*VRAM/{ok=($0~/[[:space:]](GPU|DCU)[[:space:]]/); next}
 ok && $1~/^[0-9]+$/ && $3~/^[0-9]+$/ && $4~/^[0-9]+$/ {
   printf "APP|%s-%s|%s|%.6f|0\n",k,$3,$1,$4/1048576
 }'
}
if [ "$amd" = 0 ]; then
 if command -v amd-smi >/dev/null; then
  vendor AMD amd-smi metric
  limited amd-smi process 2>/dev/null | awk '
    $1=="GPU:"{id=$2;p=""}
    $1=="PID:"{p=$2}
    $1=="VRAM_MEM:" && id~/^[0-9]+$/ && p~/^[0-9]+$/ {
     v=$2; u=toupper($3)
     if(u=="GB"||u=="GIB")v*=1024;else if(u=="KB"||u=="KIB")v/=1024;else if(u=="B")v/=1048576;else if(u!="MB"&&u!="MIB")v="-"
     print "APP|AMD-"id"|"p"|"v"|0"
    }'
 elif command -v rocm-smi >/dev/null;then
  vendor AMD rocm-smi --showuse --showmeminfo vram --showtemp --showpower
  smi_details AMD rocm-smi
 fi
fi
if [ "$dcu" = 0 ] && command -v hy-smi >/dev/null;then
 vendor DCU hy-smi
 smi_details DCU hy-smi
fi
# KFD reports per-process, per-GPU bytes. Resolve gpu_id via render minor
# or PCI address; never assume a topology node number is a device ordinal.
if [ -d /sys/class/kfd/kfd/proc ];then
 for spec in "DCU:$dcu:hy-smi" "AMD:$amd:rocm-smi";do
  tool=${spec##*:}
  case "$spec" in *:0:*) command -v "$tool" >/dev/null || continue;; *) continue;; esac
  limited "$tool" --showbus 2>/dev/null | awk -v k="${spec%%:*}" '
   /^(GPU|DCU)\[[0-9]+\]/ && $NF~/^[0-9a-fA-F]+:[0-9a-fA-F]+:[0-9a-fA-F]+\.[0-7]$/{
     gsub(/[^0-9]/,"",$1);print "BUS|"tolower($NF)"|"k"-"$1
   }'
 done
 for n in /sys/class/kfd/kfd/topology/nodes/*;do
  [ -r "$n/gpu_id" ] && [ -r "$n/properties" ] || continue
  read -r gpu <"$n/gpu_id" || continue
  case "$gpu" in ''|0|*[!0-9]*) continue;; esac
  awk -v gpu="$gpu" '
   $1=="drm_render_minor"{r=$2}
   $1=="domain"{domain=$2}
   $1=="location_id"{l=$2}
   END{b="";if(l!="")b=sprintf("%04x:%02x:%02x.%x",domain,int(l/256)%256,int(l/8)%32,l%8)
       print "NODEMAP|"gpu"|"r"|"b}' "$n/properties"
 done
 for f in /sys/class/kfd/kfd/proc/[0-9]*/vram_*;do
  [ -r "$f" ] || continue
  pid=${f%/*};pid=${pid##*/}
  read -r bytes <"$f" || continue
  case "$bytes" in ''|0|*[!0-9]*) continue;; esac
  echo "KFD|${f##*_}|$pid|$bytes|0"
 done
fi
vendor NPU npu-smi info
if command -v xpu_smi >/dev/null; then vendor XPU xpu_smi
else vendor XPU xpu-smi; fi
vendor MLU cnmon
}
cards(){
devices | awk -F "[|]" '
 $1=="BUS"{bus[$2]=$3;next}
 $1=="RENDER"{render[$2]=$3;next}
 $1=="NODEMAP"{dev[$2]=render[$3];if(!dev[$2] && $4!="")dev[$2]=bus[$4];next}
 $1=="APP" || $1=="KFD"{
  p=$3; if(p!~/^[0-9]+$/ || p+0<1 || NF!=5)next
  key=$2;m=$4;part=$5;src="smi"
  if($1=="KFD"){
   key=dev[$2];src="kfd";m=sprintf("%.6f",m/1048576)
   if(key=="")key="KFD-"$2
  }
  if(!(p in owner)){
   owner[p]="?";name[p]="—"
   f="/proc/"p"/comm"
   if((getline line < f)>0){gsub(/[|[:cntrl:]]/," ",line);name[p]=substr(line,1,64)}
   close(f)
   f="/proc/"p"/cgroup"
   while((getline line < f)>0){
    n=split(line,parts,/[^0-9a-f]+/)
    for(j=n;j>=1;j--)if(length(parts[j])==64){owner[p]=parts[j];break}
    if(j>=1)break
    if(line~/::\/(system.slice|user.slice)(\/|$)/ && line!~/(docker|kubepods|libpod|lxc|containerd)/)owner[p]="host"
   }
   close(f)
  }
  if(m!~/^[0-9]+([.][0-9]+)?$/)m="-"
  print "PROC|"key"|"p"|"m"|"owner[p]"|"name[p]"|"part"|"src
  next
 }
 {print}'
}
containers(){
 engine=$1
 command -v "$engine" >/dev/null || return 0
 if list=$(limited "$engine" ps -a --no-trunc --format '{{.ID}}|{{.Names}}|{{.State}}'); then
  echo "ENGINE|$engine"
  [ -n "$list" ] || return 0
  printf '%s\n' "$list" | awk -v e="$engine" -F '|' 'NF==3{print "BOX|"e"|"$1"|"$2"|"tolower($3)}'
  printf '%s\n' "$list" | grep -qi '|running$' || return 0
  if [ "$engine" = docker ];then fmt='{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.MemPerc}}'
  else fmt='{{.Name}}|{{.CPU}}|{{.MemUsage}}|{{.MemPerc}}';fi
  if stats=$(limited "$engine" stats --no-stream --format "$fmt"); then
   printf '%s\n' "$stats" | awk -v e="$engine" 'NF{print "CTR|"e"|"$0}'
  else echo "ERR|$engine stats"; fi
 else
  case $? in
   124|137) echo "ERR|$engine timeout";;
   *) echo "ERR|$engine";;
  esac
 fi
}
# Isolate output streams (including long process tables) before merging.
# Restricted, read-only nodes still work without temporary storage.
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/flux-probe.XXXXXXXX" 2>/dev/null) || work=
if [ -n "$work" ]; then
 trap 'rm -f "$work/docker" "$work/podman"; rmdir "$work"' EXIT
 containers docker >"$work/docker" & docker_job=$!
 containers podman >"$work/podman" & podman_job=$!
 cards
 wait "$docker_job"; wait "$podman_job"
 cat "$work/docker" "$work/podman"
else
 cards
 (containers docker)
 (containers podman)
fi
exit 0
