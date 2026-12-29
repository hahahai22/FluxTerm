# Sourced by the isolated X11 desktop test after the demo is ready.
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
exit 0
