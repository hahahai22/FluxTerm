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
  if [ "$count" -gt 64 ];then
    cp /tmp/view.png /tmp/Terminal.png
    xdotool key ctrl+shift+t
    sleep 2
    import -window root /tmp/Hosts.png
    exit 0
  fi
done
exit 1
