# Exercise shell-typed SSH in a local terminal. The disposable SSH config
# lives on PATH only inside the isolated test fixture.
type_line() {
  xdotool type --delay 14 "$1"
  xdotool key Return
}
for node in lab compute; do
  type_line "export PATH=\"\$FT_CONFIG_HOME:\$PATH\"; ssh $node"
  sleep 6
  type_line 'clear; docker top fluxterm-demo -eo pid,comm'
  sleep 1
  if [ "$node" = lab ]; then
    import -window root /tmp/Lab.png
  else
    xdotool mousemove --window "$win" 940 244 click 1
    xdotool mousemove 25 25
    sleep .6
    import -window root /tmp/Compute.png
  fi
done
for name in Returned Local; do
  type_line exit
  sleep 6
  import -window root "/tmp/$name.png"
done
