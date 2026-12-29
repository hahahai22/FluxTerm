# Exercise shell-typed SSH in a local terminal. The disposable SSH config
# lives on PATH only inside the isolated test fixture.
type_line() {
  xdotool type --delay 14 "$1"
  xdotool key Return
}
check_title() {
  local title
  title=$(xdotool getwindowname "$win")
  echo "SSH desktop title $title"
  [[ "$title" == "$1 "*FluxTerm ]]
}
for node in lab compute; do
  type_line "export PATH=\"\$FT_CONFIG_HOME:\$PATH\"; ssh $node"
  sleep 6
  type_line 'clear; docker top fluxterm-demo -eo pid,comm'
  sleep 1
  if [ "$node" = lab ]; then
    import -window root /tmp/Lab.png
    check_title "$node"
  else
    xdotool mousemove --window "$win" 940 244 click 1
    xdotool mousemove 25 25
    sleep .6
    import -window root /tmp/Compute.png
    check_title "$node"
    xdotool mousemove --window "$win" 1135 72 click 1
    xdotool mousemove 25 25
    sleep 4
    import -window root /tmp/Compact.png
    xdotool mousemove --window "$win" 33 762 click 1
    xdotool mousemove 25 25
    sleep 4
    check_title compute
  fi
done
for name in Returned Local; do
  type_line exit
  sleep 6
  import -window root "/tmp/$name.png"
  if [ "$name" = Returned ]; then check_title lab; else check_title local; fi
done
