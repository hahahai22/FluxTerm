#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
cat >"$d/nvidia-smi" <<'END'
#!/bin/sh
echo '0, gpu-A, NVIDIA H100, 92, 64000, 81920, 450, 700, 61'
END
cat >"$d/rocm-smi" <<'END'
#!/bin/sh
echo 'GPU[0] : GPU use (%): 86'
END
cat >"$d/docker" <<'END'
#!/bin/sh
case $1 in stats) echo 'sglang|153%|36GiB / 64GiB|56%';; ps) echo 'sglang|Up 8 hours';; exec) echo "$*";; esac
END
chmod +x "$d/"*
export PATH="$d:$PATH"
./flux status >"$d/log"
grep 'GPU|0|gpu-A|NVIDIA H100|92|64000|81920|450|700|61' "$d/log"
grep 'GPU use' "$d/log"
grep 'sglang|Up' "$d/log"
grep "CTR|docker|sglang|153%" "$d/log"
./flux enter local sglang | grep 'exec -it sglang sh'
if ./flux enter local 'bad;echo' 2>/dev/null; then exit 1; fi
if ./flux shell '-V' 2>/dev/null; then exit 1; fi
