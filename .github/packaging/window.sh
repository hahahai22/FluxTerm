#!/bin/bash
# Exercise the release binary on a clean CI display, never a user's desktop.
set -euo pipefail
export SHELL=/bin/bash
unset WAYLAND_DISPLAY ZED_HEADLESS
openbox >/tmp/wm.log 2>&1 &
sleep 1
export HOME="$RUNNER_TEMP/flux-home"
mkdir -p "$HOME/.ssh"
printf 'Host gpu-01\n  HostName 192.0.2.11\nHost gpu-02\n  HostName 192.0.2.12\n' > "$HOME/.ssh/config"
# Reproducible demo on a disposable Linux runner only. Read the live Docker
# processes and the test NPU driver already set up by demo.sh.
if [[ "${FT_DEMO:-}" == 1 ]]; then
  FT_DEMO_CLI=$(command -v npu-smi)
  export FT_DEMO_CLI
fi
cat >"$HOME/devices.py" <<'PY'
import os, subprocess
from collections import defaultdict

def output(*args):
    return subprocess.check_output(args, text=True).strip()

names = dict(line.split(None,1) for line in output("docker","top","fluxterm-demo","-eo","pid,comm").splitlines()[1:])
print("\033[94mINFO\033[0m   Accelerator process inspection    \033[90m/ demo driver\033[0m")
print("\033[94mINFO\033[0m   docker   \033[92mfluxterm-demo\033[0m\n")
print("\033[90mDEVICE     PID       PROCESS          VRAM\033[0m")
summary=defaultdict(int)
for line in output(os.environ['FT_DEMO_CLI'],'info').splitlines():
    f=[x.strip() for x in line.strip(' |').split('|')]
    if len(f)!=4 or f[1] not in names:continue
    card,pid,_,m=f
    card=card.split()[0]
    size=int(m.split()[0])
    summary[card]+=size
    print(f"\033[94mNPU {card}\033[0m      {pid:<10}{names[pid]:<16}\033[92m{size/1024:5.1f} GiB\033[0m")
if summary:
    print(f"\n\033[92m✓\033[0m  {len(summary)} devices   ·   {len(names)} processes   ·   {sum(summary.values())/1024:.1f} GiB\n")
PY
export PS1='fluxterm $ '
"$BIN" > /tmp/fluxterm.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; tail -30 /tmp/fluxterm.log' EXIT
for i in {1..5}; do
  sleep 4
  kill -0 "$pid"
  xwininfo -root -tree | head -20 || true
  import -window root /tmp/view.png
  count=$(identify -format %k /tmp/view.png)
  echo "Rendered colors: $count"
  if [ "$count" -gt 800 ];then
    cp /tmp/view.png /tmp/Terminal.png
    if [[ "${FT_DEMO:-}" = 1 ]]; then
      sleep 4
      win=$(xdotool getactivewindow)
      xdotool type --delay 7 'cd "$HOME"; clear'
      xdotool key Return
      sleep .4
      xdotool type --delay 8 'python3 devices.py'
      xdotool key Return
      sleep 1
      xdotool type --delay 8 'docker top fluxterm-demo -eo pid,comm'
      xdotool key Return
      sleep 1
      xdotool mousemove 25 25
      sleep 2
      import -window root /tmp/Ownership.png
      xdotool mousemove --window "$win" 940 319 click 1
      xdotool mousemove 25 25
      sleep 2
      import -window root /tmp/TwoCards.png
      xdotool key ctrl+shift+k
      sleep .6
      import -window root /tmp/Quick.png
      xdotool key Escape
      sleep .5
      xdotool key ctrl+shift+y
      xdotool mousemove 25 25
      sleep 1
      import -window root /tmp/Themes.png
      xdotool key Right
      sleep .6
      xdotool key Tab Tab
      xdotool type --delay 90 eda6d9
      sleep .7
      import -window root /tmp/Custom.png
      xdotool key Return
      sleep 1
      import -window root /tmp/Violet.png
      grep -i '^v1 6 191729 E6DEF9 EDA6D9 ' "$HOME/.fluxterm/theme"
      xdotool key ctrl+shift+y
      sleep .6
      xdotool key Left
      sleep .6
      import -window root /tmp/Light.png
      xdotool key Escape
      sleep .6
      import -window root /tmp/Cancel.png
      grep -i '^v1 6 191729 E6DEF9 EDA6D9 ' "$HOME/.fluxterm/theme"
      xdotool mousemove --window "$win" 170 23 click --repeat 2 --delay 105 1
      sleep .6
      xdotool type --delay 55 Inference
      sleep .6
      import -window root /tmp/Rename.png
      xdotool key Return
      sleep .8
      xdotool mousemove --window "$win" 1160 644 click 1
      sleep 2
      xdotool getwindowname "$win"
      xdotool mousemove --window "$win" 316 24 mousedown 1
      for x in 301 271 240 214 181; do
        xdotool mousemove --window "$win" "$x" 24
        sleep .15
      done
      xdotool mouseup 1
      sleep 1
      import -window root /tmp/Sorted.png
      xdotool key ctrl+shift+n
      sleep 1
      xdotool type exit
      xdotool key Return
      sleep 1
      xdotool mousemove --window "$win" 420 23 click 1
      sleep 1
      xdotool mousemove --window "$win" 172 23 click 3
      sleep 1
      import -window root /tmp/Tabs.png
      xdotool key Escape
      sleep .5
    fi
    xdotool key ctrl+shift+t
    sleep 2
    import -window root /tmp/Hosts.png
    if [[ "${FT_DEMO:-}" = 1 ]]; then
      kill "$pid"
      wait "$pid" || true
      "$BIN" >>/tmp/fluxterm.log 2>&1 &
      pid=$!
      sleep 5
      import -window root /tmp/Restart.png
      for name in Restart Cancel Violet; do
        convert "/tmp/$name.png" -format '%[hex:p{250,450}]' info: | grep -i '^191729'
      done
      convert /tmp/Light.png -format '%[hex:p{250,450}]' info: | grep -i '^F2F6FC'
    fi
    exit 0
  fi
done
exit 1
