#!/bin/sh
export PATH="${PATH:+$PATH:}/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/snap/bin:/Applications/Docker.app/Contents/Resources/bin:/opt/podman/bin"
if [ -n "${HOME:-}" ]; then PATH="$PATH:$HOME/.local/bin:$HOME/bin:$HOME/.docker/bin:$HOME/.rd/bin:$HOME/.orbstack/bin"; fi
PATH="$PATH:/usr/local/nvidia/bin:/usr/local/cuda/bin:/opt/rocm/bin:/opt/hyhal/bin:/opt/dtk/bin:/usr/local/Ascend/driver/tools:/usr/local/Ascend/driver/tools/npu-smi:/usr/local/neuware/bin:/usr/local/xpu/bin"
export LC_ALL=C
brief=${FT_BRIEF:-0}
inventory=${FT_INVENTORY:-0}
budget=12
if [ "$inventory" = 1 ]; then budget=2; fi
deadline=$(( $(date +%s) + budget ))
limited() {
 # Bound the entire chain even when several vendor CLIs are installed.
 left=$((deadline - $(date +%s)))
 if [ "$left" -le 0 ]; then echo "$1: budget exhausted" >&2; return 124; fi
 [ "$left" -le 5 ] || left=5
 if command -v timeout >/dev/null; then
  if [ "$inventory" = 1 ]; then timeout -s KILL "$left" "$@" </dev/null
  else timeout -k 1 "$left" "$@" </dev/null; fi
 elif [ "$inventory" = 1 ]; then
  # macOS has no stock timeout. Stop only this read-only CLI, so a stalled
  # engine cannot suppress the other engine's results on the first refresh.
  "$@" </dev/null &
  cli=$!
  (
   trap 'kill "$timer" 2>/dev/null; wait "$timer"; exit 0' TERM
   sleep "$left" &
   timer=$!
   wait "$timer"
   kill -KILL "$cli"
  ) </dev/null >/dev/null 2>&1 3>&- 4>&- &
  watcher=$!
  result=0
  wait "$cli" || result=$?
  kill "$watcher" 2>/dev/null || :
  wait "$watcher" 2>/dev/null || :
  return "$result"
 else "$@" </dev/null; fi
}
echo "NODE|$(hostname 2>/dev/null || uname -n)"
host_metrics(){
if [ -r /proc/stat ]; then
 # Read only the aggregate on the first pass. The second pass supplies
 # core count, load and memory in the same awk invocation.
 IFS= read -r first < /proc/stat
 sleep 0.4
 awk -v first="$first" '
 BEGIN{split(first,c); for(i=2;i<=9;i++)old+=c[i];idle=c[5]+c[6]}
 /^cpu /{for(i=2;i<=9;i++)now+=$i; if(now>old)printf "CPU|%.2f\n",100*(1-($5+$6-idle)/(now-old))}
 /^cpu[0-9]/{n++}
 FILENAME=="/proc/loadavg"{print "LOAD|"$1" "$2" "$3}
 /^MemTotal:/{t=$2}
 /^MemAvailable:/&&t{printf "RAM|%.4f|%.4f\n",(t-$2)/1048576,t/1048576}
 END{print "CORES|"n}' /proc/stat /proc/loadavg /proc/meminfo
 if [ "$brief" != 1 ]; then
  grep -E '^(Cpus_allowed_list|Mems_allowed_list):' /proc/self/status
  for f in cpu.max memory.max; do
   if [ -r "/sys/fs/cgroup/$f" ]; then
    IFS= read -r value <"/sys/fs/cgroup/$f" && echo "$f $value"
   fi
  done
 fi
elif [ "$(uname)" = Darwin ]; then
 echo "CORES|$(sysctl -n hw.logicalcpu)"
 sysctl -n vm.loadavg | awk '{print "LOAD|"$2" "$3" "$4}'
 top -l 2 -s 1 -n 0 | awk -v total="$(sysctl -n hw.memsize)" '
 /^CPU usage:/{cpu=$3+$5;found=1}
 /^PhysMem:/ {v=$2;g=v+0;if(v~/M/)g/=1024;if(v~/K/)g/=1048576;if(v~/T/)g*=1024}
 END{if(found)print "CPU|"cpu;if(g>0)print "RAM|"g"|"total/1073741824}'
fi
}
# Only inspect PIDs reported by the drivers. Never transmit command lines or
# raw cgroup paths. All PROC records use MiB and a vendor-scoped device key.
nvidia(){
 fields=index,uuid,name,utilization.gpu,memory.used,memory.total
 for count in 9 6; do
  query=$fields
  [ "$count" = 6 ] || query=$fields,power.draw,power.limit,temperature.gpu
  code=0
  nv=$(limited nvidia-smi --query-gpu="$query" --format=csv,noheader,nounits) || code=$?
  # Keep any complete rows already printed. A stalled driver must not
  # spend the remaining budget on a retry and process enumeration.
  found=1
  printf '%s\n' "$nv" | awk -F ', *' -v count="$count" '
   NF==count && $1~/^[0-9]+$/{ok=1;print "GPU|"$1"|"$2"|"$3"|"$4"|"$5"|"$6"|"$7"|"$8"|"$9}
   END{exit !ok}' || found=0
  case "$code" in 124|137) echo 'ERR|nvidia-smi timeout'; return 0;; esac
  [ "$found" = 0 ] || break
  # Older drivers can reject the entire query for a single unsupported field.
  if [ "$count" = 6 ]; then echo 'ERR|nvidia-smi'; return 0; fi
 done
 if [ "$brief" != 1 ]; then
  { limited nvidia-smi --query-compute-apps=gpu_uuid,pid,used_gpu_memory --format=csv,noheader,nounits 2>/dev/null ||
    printf '\nERR|nvidia-smi processes\n'; } |
  awk -F ', *' '$0=="ERR|nvidia-smi processes"{print;next}
    $2~/^[0-9]+$/ && NF==3{print "APP|"$1"|"$2"|"$3"|0"}'
 fi
}
devices(){
if command -v nvidia-smi >/dev/null; then nvidia; fi
amd=0
dcu=0
for d in /sys/class/drm/card[0-9]*/device; do
 [ -r "$d/vendor" ] && [ -r "$d/gpu_busy_percent" ] || continue
 idx=${d%/device}; idx=${idx##*card}
 case "$idx" in ''|*[!0-9]*) continue;; esac
 vendor_id=; IFS= read -r vendor_id <"$d/vendor" || [ -n "$vendor_id" ] || continue
 case "$vendor_id" in
  0x1002) amd=1; prefix=AMD; label=AMD;;
  0x1d94) dcu=1; prefix=DCU; label='海光 DCU';;
  *) continue;;
 esac
 # Keep the reads in this shell. The downstream awk converts all cards.
 model=; used=; capacity=; watt=; cap=; temp=
 IFS= read -r model 2>/dev/null <"$d/product_name" || [ -n "$model" ] || IFS= read -r model 2>/dev/null <"$d/device" || :
 busy=; IFS= read -r busy <"$d/gpu_busy_percent" || [ -n "$busy" ] || continue
 set -- "$d"/hwmon/hwmon*; hw=$1
 IFS= read -r used 2>/dev/null <"$d/mem_info_vram_used" || :
 IFS= read -r capacity 2>/dev/null <"$d/mem_info_vram_total" || :
 IFS= read -r watt 2>/dev/null <"$hw/power1_average" || [ -n "$watt" ] || IFS= read -r watt 2>/dev/null <"$hw/power1_input" || :
 IFS= read -r cap 2>/dev/null <"$hw/power1_cap" || :
 IFS= read -r temp 2>/dev/null <"$hw/temp1_input" || :
 printf '%s\n' "DRM|$idx|$prefix-$idx|$label $model|$busy|$used|$capacity|$watt|$cap|$temp"
 [ "$brief" != 1 ] || continue
 for r in "$d"/drm/renderD[0-9]*;do
  [ -e "$r" ] && echo "RENDER|${r##*renderD}|$prefix-$idx"
 done
done
vendor(){
 kind=$1; shift
 command -v "$1" >/dev/null || return 0
 limited "$@" | awk -v brief="$brief" -v k="$kind" '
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
  if(brief==1)next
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
 [ "$brief" != 1 ] || return 0
 limited "$2" --showpids details 2>/dev/null | awk -v k="$1" '
 /PID.*VRAM/{ok=($0~/[[:space:]](GPU|DCU)[[:space:]]/); next}
 ok && $1~/^[0-9]+$/ && $3~/^[0-9]+$/ && $4~/^[0-9]+$/ {
   printf "APP|%s-%s|%s|%.6f|0\n",k,$3,$1,$4/1048576
 }'
}
if [ "$amd" = 0 ]; then
 if command -v amd-smi >/dev/null; then
  vendor AMD amd-smi metric
  if [ "$brief" != 1 ]; then
   limited amd-smi process 2>/dev/null | awk '
    $1=="GPU:"{id=$2;p=""}
    $1=="PID:"{p=$2}
    $1=="VRAM_MEM:" && id~/^[0-9]+$/ && p~/^[0-9]+$/ {
     v=$2; u=toupper($3)
     if(u=="GB"||u=="GIB")v*=1024;else if(u=="KB"||u=="KIB")v/=1024;else if(u=="B")v/=1048576;else if(u!="MB"&&u!="MIB")v="-"
     print "APP|AMD-"id"|"p"|"v"|0"
    }'
  fi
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
if [ "$brief" != 1 ] && [ -d /sys/class/kfd/kfd/proc ];then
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
devices | awk -v brief="$brief" -F "[|]" '
 function scaled(v,unit){return v ~ /^-?[0-9]+$/ ? v/unit : ""}
 $1=="DRM"{
  print "GPU|"$2"|"$3"|"$4"|"$5"|"scaled($6,1048576)"|"scaled($7,1048576)"|"scaled($8,1000000)"|"scaled($9,1000000)"|"scaled($10,1000)
  next
 }
 $1=="BUS"{bus[$2]=$3;next}
 $1=="RENDER"{render[$2]=$3;next}
 $1=="NODEMAP"{dev[$2]=render[$3];if(!dev[$2] && $4!="")dev[$2]=bus[$4];next}
 $1=="APP" || $1=="KFD"{
  if(brief==1)next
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
# FD 4 carries only ps rows. Never parse diagnostics as inventory or forward
# raw socket addresses, context paths and connection errors to the terminal.
list_containers(){
 code=0
 message=$(limited "$engine" ps -a "$@" 2>&1 >&4) || code=$?
 case "$code" in
  0) kind=ok;;
  124|137) kind=timeout;;
  *) case "$message" in
   *[Pp]ermission*denied*|*[Aa]ccess*denied*|*[Oo]peration*not*permitted*|*EACCES*) kind=denied;;
   *[Cc]annot*connect*|*[Cc]onnection*refused*|*[Dd]aemon*running*|*connect:*|*dial*unix*|*[Ss]ocket*not*found*) kind=offline;;
   *[Tt]emplate*|*[Ff]ormat*|*[Ff]ield*|*'.State'*|*'--no-trunc'*) kind=format;;
   *) kind=failed;;
  esac;;
 esac
 printf '#%s' "$kind"
}
containers(){
 engine=$1
 readonly_rows=0
 reply=$(list_containers --no-trunc --format '{{.ID}}|{{.Names}}|{{.State}}' 4>&1)
 if [ "$reply" = '#format' ]; then
  # Older releases expose a display status only. Do not enable controls
  # or infer process ownership from a short ID or a display-only state.
  readonly_rows=1
  reply=$(list_containers --format '{{.ID}}|{{.Names}}|{{.Status}}' 4>&1)
 fi
 kind=${reply##*#}
 rows=${reply%#*}
 # A stalled writer may have emitted half a line. Keep completed rows only.
 if [ "$kind" != ok ]; then
  newline='
'
  case "$rows" in *"$newline"*) rows=${rows%"$newline"*};; *) rows=;; esac
 fi
 if [ -z "$rows" ]; then
  case "$kind" in
   ok) echo "ENGINE|$engine";;
   failed) echo "ERR|$engine";;
   *) echo "ERR|$engine $kind";;
  esac
  return 0
 fi
 printf '%s\n' "$rows" | awk -v e="$engine" -v result="$kind" -v legacy="$readonly_rows" -F '[|]' '
  NF==0 {next}
  NF!=3 || $2=="" || $3=="" {bad=1;next}
  {
   state=tolower($3); sub(/\r$/, "", state)
   if(!seen){seen=1;print "ENGINE|"e}
   if(legacy || length($1)!=64 || $1!~/^[0-9a-f]+$/)print "RUN|"e"|"$2"|"state
   else print "BOX|"e"|"$1"|"$2"|"state
   if(state=="running" || state~/^up( |$)/)running=1
  }
  END{
   if(result=="failed")print "ERR|"e" partial"
   else if(result!="ok")print "ERR|"e" "result
   else if(!seen)print "ERR|"e" format"
   else if(bad)print "ERR|"e" partial"
   exit !(result=="ok" && running)
  }' || return 0
 [ "$brief" != 1 ] && [ "$inventory" != 1 ] || return 0
 if [ "$engine" = docker ];then fmt='{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.MemPerc}}'
 else fmt='{{.Name}}|{{.CPU}}|{{.MemUsage}}|{{.MemPerc}}';fi
 if stats=$(limited "$engine" stats --no-stream --format "$fmt" 2>/dev/null); then
  printf '%s\n' "$stats" | awk -v e="$engine" -F '[|]' 'NF==4{print "CTR|"e"|"$0}'
 else echo "ERR|$engine stats"; fi
}
# Each substitution buffers just one small result in its own pipe. The
# remaining collectors stream to fd 3, keeping each table contiguous without
# temporary files. CPU sampling overlaps both engines and the driver queries.
parallel(){
 result=$(
  "$1" &
  shift
  "$@" >&3
  wait
 )
 [ -z "$result" ] || printf '%s\n' "$result"
}
docker_metrics(){
 # Revalidate on every sample: the socket can disappear after shell startup.
 # This collector runs in its own subshell. Keep Podman and drivers unchanged.
 case "$ft_socket" in
  //*|*/../*|*/./*|*[!a-zA-Z0-9_./+-]*) ;;
  /*)
   if [ -S "$ft_socket" ] &&
      { [ "${DOCKER_HOST:-}" != "unix://$ft_socket" ] || [ -n "${DOCKER_CONTEXT:-}" ]; }; then
    export DOCKER_HOST="unix://$ft_socket"
    unset DOCKER_CONTEXT
    echo 'ENV|docker'
   fi;;
 esac
 containers docker
}
podman_metrics(){ containers podman; }
ft_socket=
if [ "${1:-}" = --ft-docker ]; then ft_socket=${2:-}; fi
if [ "$inventory" = 1 ]; then set -- :; else set -- cards; fi
if command -v docker >/dev/null; then set -- parallel docker_metrics "$@"; fi
if command -v podman >/dev/null; then set -- parallel podman_metrics "$@"; fi
if [ "$inventory" = 1 ]; then "$@" 3>&1; else parallel host_metrics "$@" 3>&1; fi
exit 0
