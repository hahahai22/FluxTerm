# Sourced by the isolated X11 desktop test after the demo is ready.
# One multi-card container and a second container sharing NPU 1.
xdotool windowsize "$win" 1240 950
xdotool windowmove "$win" 100 14
sleep 1
import -window root /tmp/AllCards.png
# Inspect all containers, then narrow the list to the second workload.
xdotool mousemove --window "$win" 1133 117 click 1
xdotool mousemove 25 25
sleep .7
import -window root /tmp/Inventory.png
xdotool mousemove --window "$win" 1130 160 click 1
xdotool mousemove 25 25
sleep .3
xdotool type --delay 80 aux
sleep .7
import -window root /tmp/Filtered.png
xdotool key Escape
sleep .3
xdotool mousemove --window "$win" 970 117 click 1
sleep .7
xdotool mousemove --window "$win" 940 371 click 1
xdotool mousemove 25 25
sleep .7
import -window root /tmp/Machine.png
xdotool mousemove --window "$win" 990 600 click 1
xdotool mousemove 25 25
sleep .7
import -window root /tmp/CardScope.png
# Open the second card from the container's per-device usage.
xdotool mousemove --window "$win" 1072 686 click 1
xdotool mousemove 25 25
sleep .8
import -window root /tmp/CardDetail.png
xdotool windowsize "$win" 1240 780
xdotool windowmove "$win" 100 97
sleep 1
# The config lives under a temporary HOME. Select an actual loopback alias.
printf 'Include "%s/config"\n' "$FT_CONFIG_HOME" >> "$HOME/.ssh/config"
xdotool key ctrl+shift+t
sleep 1
xdotool type --delay 80 gpu
xdotool key Down Down
sleep .5
import -window root /tmp/Aliases.png
xdotool key Escape
sleep .3
xdotool key ctrl+shift+t
sleep 1
xdotool type --delay 80 comp
xdotool key Down
sleep .5
xdotool key Tab
sleep .4
import -window root /tmp/Completed.png
xdotool key Return
sleep 5
check_title compute
type_line 'clear; hostname; docker top fluxterm-demo -eo pid,comm'
sleep 2
import -window root /tmp/Direct.png
# Toggle the same inspector over SSH and restore the overview before drilling in.
xdotool key ctrl+shift+g
sleep .7
import -window root /tmp/RemoteBoxes.png
xdotool key ctrl+shift+g
sleep .7
# Enter the multi-card owner from a direct SSH session and inspect its PID 1.
xdotool windowsize "$win" 1240 950
xdotool windowmove "$win" 100 14
sleep 1
xdotool mousemove --window "$win" 990 600 click 1
xdotool mousemove 25 25
sleep .8
xdotool mousemove --window "$win" 1160 637 click 1
xdotool mousemove 25 25
sleep 5
check_title 'compute / fluxterm-demo'
type_line 'read node < /etc/hostname; echo "$node"'
type_line 'read task < /proc/1/comm; echo "PID 1  $task"'
sleep 1
import -window root /tmp/Container.png
xdotool key ctrl+shift+w
sleep 3
check_title compute
xdotool windowmove "$win" 100 97
xdotool windowsize "$win" 615 645
sleep 3
import -window root /tmp/Narrow.png
xdotool key ctrl+shift+b
sleep .6
xdotool key ctrl+shift+b
sleep 3
import -window root /tmp/Restored.png
xdotool windowsize "$win" 1240 780
sleep 3
import -window root /tmp/Wide.png
xdotool key ctrl+shift+w
sleep 3
check_title local
xdotool key ctrl+shift+k
sleep .5
import -window root /tmp/Palette.png
xdotool key Escape
sleep .5
xdotool key ctrl+shift+d
sleep 3
import -window root /tmp/Split.png
xdotool key ctrl+shift+w
sleep 2
for n in 1 2 3 4; do xdotool key ctrl+equal; sleep .2; done
sleep 1
xdotool type --delay 16 'clear; echo "GPU  KERNEL          TIME_US"; echo "0    reduce_sum      12.36"; echo "1    matmul          18.42"'
xdotool key Return
sleep 1
xdotool key ctrl+shift+f
sleep .4
xdotool type --delay 60 reduce_sum
sleep .6
import -window root /tmp/Find.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o > /tmp/match
grep -Fxq reduce_sum /tmp/match
xdotool key Escape
sleep .4
xdotool mousemove --window "$win" 103 105 click --repeat 2 --delay 100 1
sleep .6
import -window root /tmp/Word.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o >/tmp/word
sleep .5
xdotool mousemove --window "$win" 103 130 click --repeat 3 --delay 100 1
sleep .6
import -window root /tmp/Line.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o >/tmp/line
sleep .6
xdotool mousemove --window "$win" 234 105
xdotool keydown Control_L
sleep .2
xdotool mousedown 1
sleep .3
xdotool mousemove --window "$win" 283 130
sleep .3
xdotool mouseup 1 keyup Control_L
sleep .4
import -window root /tmp/Block.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o >/tmp/block
xdotool key ctrl+0
sleep .8
import -window root /tmp/Reset.png
cat /tmp/word /tmp/line /tmp/block
grep -Fxq reduce_sum /tmp/word
grep -Eq '^1 +matmul +18[.]42' /tmp/line
test "$(sed 's/[[:space:]]*$//' /tmp/block)" = "$(printf '12.36\n18.42')"

# Exercise the light "晨雾" palette at the minimum inspector width. Keep this
# last so the changed theme and divider cannot affect the other interactions.
xdotool windowsize "$win" 1240 950
xdotool windowmove "$win" 100 14
sleep 1
type_line 'clear; python3 devices.py'
sleep 1
xdotool key ctrl+shift+y
sleep .6
xdotool key Left
sleep .4
xdotool key Return
sleep .6
grep -Fxq 'v1 5' "$HOME/.fluxterm/theme"
# The divider starts at 1240 - 350. Drag past 1240 - 320 to hit the clamp.
xdotool mousemove --window "$win" 890 420 mousedown 1
sleep .2
for x in 900 910 920 935; do
  xdotool mousemove --window "$win" "$x" 420
  sleep .15
done
xdotool mouseup 1
xdotool mousemove 25 25
sleep 1
import -window "$win" /tmp/MetersLight.png
# The area just left of the new divider must be light terminal background.
convert /tmp/MetersLight.png -format '%[hex:p{915,420}]' info: | grep -i '^F2F6FC'
exit 0
