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
