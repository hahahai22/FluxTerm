#!/bin/sh
# Exercise a restricted non-interactive SSH PATH and independent failures.
set -eu
cd "$(dirname "$0")/.."
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
mkdir -p "$d/.local/bin"
export HOME="$d" TMPDIR="$d"
cat > "$d/.local/bin/nvidia-smi" <<'S'
#!/bin/sh
echo "$1" >>"$HOME/nv.log"
case "${STALL:-0}" in
 1) sleep 25; exit;;
 2) echo '0, gpu-x, H100, 50, 1024, 81920, 213, 700, 42'; exit 137;;
esac
case "$1" in
 *power.draw*) exit 1;;
 --query-gpu=*) echo '0, gpu-x, H100, 50, 1024, 81920';;
 --query-compute-apps=*) touch "$HOME/unwanted"; exit 1;;
esac
S
cat > "$d/.local/bin/npu-smi" <<'S'
#!/bin/sh
echo '| 0 910B2 | OK | 267.4 53 0 / 0 |'
echo '| 0 | 0000:41:00.0 | 82 1024 / 16000 50176 / 65536 |'
S
cat > "$d/.local/bin/docker" <<'S'
#!/bin/sh
case "$1" in
 ps) printf '%064d|inference|%s\n' 5 "${STATE:-running}";;
 stats) touch "$HOME/stats"; exit 1;;
esac
S
cat > "$d/.local/bin/podman" <<'S'
#!/bin/sh
sleep 25
S
chmod +x "$d"/.local/bin/*
export PATH="$d/.local/bin:/bin:/usr/bin"
STALL=1 sh probe.sh >"$d/out"
grep -Fx 'ERR|nvidia-smi timeout' "$d/out"
test "$(wc -l < "$d/nv.log")" -eq 1
grep -Fx 'ACC|NPU|| 0 | 0000:41:00.0 | 82 1024 / 16000 50176 / 65536 |' "$d/out"
grep -E '^BOX\|docker\|[0-9]{64}\|inference\|running$' "$d/out"
grep -Fx 'ERR|docker stats' "$d/out"
grep -Fx 'ERR|podman timeout' "$d/out"
test -z "$(find "$d" -name 'flux-probe.*' -print)"
# Summary still reports model, occupancy and container inventory. Driver
# process detail and costly per-container stats must never be invoked.
printf '#!/bin/sh\nexit 0\n' > "$d/.local/bin/podman"
rm "$d/stats"
FT_BRIEF=1 sh probe.sh >"$d/brief"
grep -Fx 'GPU|0|gpu-x|H100|50|1024|81920|||' "$d/brief"
grep -E '^BOX\|docker\|[0-9]{64}\|inference\|running$' "$d/brief"
test ! -e "$d/unwanted"
test ! -e "$d/stats"
# Legacy NVIDIA fields still work in full mode. Failed process queries
# must not drop the GPU, and a stopped-only inventory needs no stats.
STATE=Exited sh probe.sh >"$d/stopped"
grep -Fx 'GPU|0|gpu-x|H100|50|1024|81920|||' "$d/stopped"
grep -Fx 'ERR|nvidia-smi processes' "$d/stopped"
grep -E '^BOX\|docker\|[0-9]{64}\|inference\|exited$' "$d/stopped"
test ! -e "$d/stats"
# A timeout can still leave complete rows for devices already sampled.
rm "$d/nv.log"
STALL=2 sh probe.sh >"$d/partial"
grep -Fx 'GPU|0|gpu-x|H100|50|1024|81920|213|700|42' "$d/partial"
grep -Fx 'ERR|nvidia-smi timeout' "$d/partial"
test "$(wc -l < "$d/nv.log")" -eq 1
# A restricted SSH PATH with two installed engines. A legacy CLI can report
# names and display status without exposing the raw state needed for control.
cat >"$d/.local/bin/docker" <<'S'
#!/bin/sh
echo "$1" >>"$HOME/docker.log"
[ "$1" = ps ] || exit 1
case "$CASE" in
 legacy)
  case "$*" in
   *.State*) echo "template: can't evaluate field State" >&2; exit 1;;
   *.Status*) printf 'aabbccddeeff|legacy|Up 9 hours\n';;
  esac;;
 denied)
  echo 'permission denied: connect to /private/docker.sock' >&2
  printf '%064d|fake|running\n' 8 >&2; exit 1;;
 offline) echo 'Cannot connect to the Docker daemon at unix:///private/docker.sock' >&2; exit 1;;
 format) echo 'template parsing error' >&2; exit 1;;
 short) printf 'aabbccddeeff|short|Running\n|noid|Exited\n';;
 malformed) printf '%064d|intact|Running\ninvalid\n' 9;;
 empty) :;;
esac
S
cat >"$d/.local/bin/podman" <<'S'
#!/bin/sh
if [ "$CASE" = legacy ]; then
 printf '%064d|worker|running\n%064d|unfinished|ru' 10 11
 exit 124
fi
S
rm "$d/nv.log"
for kind in legacy denied offline format short malformed empty; do
 CASE=$kind FT_INVENTORY=1 sh probe.sh >"$d/$kind" 2>"$d/stderr"
 test ! -s "$d/stderr"
 if grep -Eq '^(GPU|RAM|CPU|CORES|ACC|CTR)\||/private/|fake' "$d/$kind"; then exit 1; fi
done
test ! -e "$d/nv.log"
test "$(grep -c '^ps$' "$d/docker.log")" -eq 9
if grep -Fxq stats "$d/docker.log"; then exit 1; fi
grep -Fx 'RUN|docker|legacy|up 9 hours' "$d/legacy"
grep -E '^BOX\|podman\|[0-9]{64}\|worker\|running$' "$d/legacy"
grep -Fx 'ERR|podman timeout' "$d/legacy"
if grep -E 'unfinished|ERR\|docker' "$d/legacy"; then exit 1; fi
for kind in denied offline format; do
 grep -Fx "ERR|docker $kind" "$d/$kind"
 if grep -Fxq 'ENGINE|docker' "$d/$kind"; then exit 1; fi
done
grep -Fx 'RUN|docker|short|running' "$d/short"
grep -Fx 'RUN|docker|noid|exited' "$d/short"
grep -Fx 'ERR|docker partial' "$d/malformed"
grep -E '^BOX\|docker\|[0-9]{64}\|intact\|running$' "$d/malformed"
grep -Fx 'ENGINE|docker' "$d/empty"
if grep -Eq '^(ERR|BOX|RUN)\|' "$d/empty"; then exit 1; fi
# Management still rechecks the full ID, primary name and machine state.
cat >"$d/.local/bin/docker" <<'S'
#!/bin/sh
case "$1" in
 ps)
  printf '%064d|%s|Running\n' 7 "$LABEL"
  if [ "${DUP:-0}" = 1 ]; then printf '%064d|alias|running\n' 8; fi;;
 stop) echo "checked $2";;
esac
S
id=$(printf '%064d' 7)
for LABEL in '/dev,other' '["/dev","other"]' '[dev other]'; do
 export LABEL
 sh src/control.sh docker "$id" dev stop | grep -Fx "checked $id"
 if sh src/control.sh docker "$id" other stop 2>/dev/null; then exit 1; fi
 if DUP=1 sh src/control.sh docker "$id" dev stop 2>/dev/null; then exit 1; fi
done

# Exercise the real private hook and route with fake engines and inert socket
# inodes. No connection, daemon or live SSH server is needed.
if grep -q "'" src/hop.sh; then exit 1; fi
python3 - <<'PY'
import os, stat
for name in ('one.sock', 'two.sock', 'bad;name.sock'):
    os.mknod(os.path.join(os.environ['HOME'], name), stat.S_IFSOCK | 0o600)
PY
cat >"$d/.local/bin/docker" <<'S'
#!/bin/sh
printf '%s|%s\n' "${DOCKER_HOST:-}" "${DOCKER_CONTEXT:-}" >"$HOME/${0##*/}.env"
if [ "${0##*/}" = docker ]; then printf '%064d|rootless|running\n' 12; fi
S
cp "$d/.local/bin/docker" "$d/.local/bin/podman"
cat >"$d/.local/bin/ssh" <<'S'
#!/bin/sh
for arg do :; done
exec sh -c "$arg"
S
cat >"$d/bash" <<'S'
#!/bin/bash
set -eu
key=${FT_HOP_DIR##*.}
file=$FT_HOP_DIR/docker
unset DOCKER_CONTEXT
export DOCKER_HOST="unix://$HOME/one.sock"
. "$FT_HOP_DIR/rc" >"$HOME/wake"
test "$(cat "$HOME/wake")" = "$(printf '\033]777;fluxterm-route\007')"
test "$(cat "$file")" = "$HOME/one.sock"
test "$(find "$file" -perm 0600 | wc -l)" -eq 1
ft_sync_docker >"$HOME/wake"
test ! -s "$HOME/wake"
body=$(cat src/route.sh probe.sh)
sample() {
 DOCKER_HOST="$1" DOCKER_CONTEXT="$2" FT_INVENTORY=1 sh -c "$body" ft "$key" "$body" 0 >"$HOME/route"
 if grep -Fq "$HOME" "$HOME/route"; then exit 1; fi
}
sample "" baseline
test "$(grep -Fxc 'ENV|docker' "$HOME/route")" -eq 1
grep -Eq '^BOX\|docker\|[0-9]{64}\|rootless\|running$' "$HOME/route"
test "$(cat "$HOME/docker.env")" = "$DOCKER_HOST|"
test "$(cat "$HOME/podman.env")" = '|baseline'
sample "$DOCKER_HOST" ""
if grep -q '^ENV|' "$HOME/route"; then exit 1; fi

# A nested route without an override must not inherit its parent socket.
child=${key}x
mkdir "$FT_HOP_DIR/h.$child"
ln -s "$HOME/one.sock" "$FT_HOP_DIR/h.$child/ctl"
printf '%s child\n' "$child" >"$FT_HOP_DIR/active"
sample "" nested
grep -Fxq 'HOP|child' "$HOME/route"
test "$(cat "$HOME/docker.env")" = '|nested'
rm "$FT_HOP_DIR/active" "$FT_HOP_DIR/h.$child/ctl"
rmdir "$FT_HOP_DIR/h.$child"

DOCKER_HOST="unix://$HOME/two.sock"
ft_sync_docker >"$HOME/wake"
test -s "$HOME/wake"
sample "" ""
test "$(cat "$HOME/docker.env")" = "$DOCKER_HOST|"
rm "$HOME/two.sock"
sample "" baseline
test "$(cat "$HOME/docker.env")" = '|baseline'
unset DOCKER_HOST
ft_sync_docker >"$HOME/wake"
test -s "$HOME/wake"
test ! -e "$file"
for invalid in ssh://node tcp://node unix://relative "unix://$HOME/route" "unix://$HOME/bad;name.sock" 'unix:///tmp/$(touch "$HOME/unsafe")'; do
 export DOCKER_HOST=$invalid
 ft_sync_docker >"$HOME/wake"
 test ! -s "$HOME/wake"
 test ! -e "$file"
done
test ! -e "$HOME/unsafe"
export DOCKER_HOST="unix://$HOME/one.sock" DOCKER_CONTEXT=other
ft_sync_docker >"$HOME/wake"
test ! -e "$file"
unset DOCKER_CONTEXT
ft_sync_docker >"$HOME/wake"
test -s "$file"
printf 'extra\n' >>"$file"
sample "" baseline
test "$(cat "$HOME/docker.env")" = '|baseline'
rm "$file"
printf '%s\n' "$HOME/one.sock" >"$HOME/outside"
ln -s "$HOME/outside" "$file"
sample "" baseline
test "$(cat "$HOME/docker.env")" = '|baseline'
S
chmod +x "$d/bash" "$d/.local/bin/ssh"
key=$(python3 -c 'import secrets; print(secrets.token_hex(10))')
SHELL="$d/bash" sh src/hop.sh "$key" "$(cat src/hop.sh)"
test ! -e "/tmp/ft-hop.$key"
