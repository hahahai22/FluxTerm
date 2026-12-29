#!/bin/sh
# Exercise a restricted non-interactive SSH PATH and two independent failures.
set -eu
cd "$(dirname "$0")/.."
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
mkdir -p "$d/.local/bin"
export HOME="$d" TMPDIR="$d"
cat > "$d/.local/bin/nvidia-smi" <<'S'
#!/bin/sh
case "$1" in
 *power.draw*) exit 1;;
 --query-gpu=*) echo '0, gpu-x, H100, 50, 1024, 81920';;
esac
S
cat > "$d/.local/bin/docker" <<'S'
#!/bin/sh
case "$1" in
 ps) printf '%064d|inference|running\n' 5;;
 stats) exit 1;;
esac
S
cat > "$d/.local/bin/podman" <<'S'
#!/bin/sh
sleep 25
S
chmod +x "$d"/.local/bin/*
PATH="$d/.local/bin:/bin:/usr/bin" sh probe.sh >"$d/out"
grep -Fx 'GPU|0|gpu-x|H100|50|1024|81920|||' "$d/out"
grep -E '^BOX\|docker\|[0-9]{64}\|inference\|running$' "$d/out"
grep -Fx 'ERR|docker stats' "$d/out"
grep -Fx 'ERR|podman timeout' "$d/out"
test -z "$(find "$d" -name 'flux-probe.*' -print)"
# Summary still reports model, occupancy and container inventory. Driver
# process detail and costly per-container stats must never be invoked.
printf '#!/bin/sh\nexit 0\n' > "$d/.local/bin/podman"
sed -i '/case "\$1" in/a\ --query-compute-apps=*) touch "$HOME/unwanted";;' "$d/.local/bin/nvidia-smi"
sed -i 's/stats) exit/stats) touch "$HOME\/unwanted"; exit/' "$d/.local/bin/docker"
PATH="$d/.local/bin:/bin:/usr/bin" FT_BRIEF=1 sh probe.sh >"$d/brief"
grep -Fx 'GPU|0|gpu-x|H100|50|1024|81920|||' "$d/brief"
grep -E '^BOX\|docker\|[0-9]{64}\|inference\|running$' "$d/brief"
test ! -e "$d/unwanted"
