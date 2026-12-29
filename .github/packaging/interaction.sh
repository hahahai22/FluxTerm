# Sourced by the isolated X11 desktop test after the demo is ready.
xdotool key --repeat 4 --delay 180 ctrl+shift+equal
sleep 1
xdotool type --delay 16 'clear; echo "GPU  KERNEL          TIME_US"; echo "0    reduce_sum      12.36"; echo "1    matmul          18.42"'
xdotool key Return
sleep 1
xdotool mousemove --window "$win" 95 95 click --repeat 2 --delay 100 1
sleep .6
import -window root /tmp/Word.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o >/tmp/word
sleep .5
xdotool mousemove --window "$win" 95 120 click --repeat 3 --delay 100 1
sleep .6
import -window root /tmp/Line.png
xdotool key ctrl+shift+c
sleep .4
xclip -selection clipboard -o >/tmp/line
xdotool key ctrl+shift+0
sleep .8
import -window root /tmp/Reset.png
cat /tmp/word /tmp/line
grep -Fxq reduce_sum /tmp/word
grep -Eq '^1 +matmul +18[.]42' /tmp/line
exit 0
