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
case $1 in stats) echo 'sglang|153%|36GiB / 64GiB|56%';; ps) echo "$TEST_ID|sglang|$TEST_STATE";; exec|start|stop|kill|restart) echo "$*";; esac
END
cp "$d/docker" "$d/podman"
export TEST_ID=$(printf '%064d' 7) TEST_STATE=running
chmod +x "$d/"*
export PATH="$d:$PATH"
./flux status >"$d/log"
grep 'GPU|0|gpu-A|NVIDIA H100|92|64000|81920|450|700|61' "$d/log"
grep 'GPU use' "$d/log"
grep 'sglang|running' "$d/log"
grep "CTR|docker|sglang|153%" "$d/log"
./flux enter local sglang | grep 'exec -it sglang sh'
if ./flux enter local 'bad;echo' 2>/dev/null; then exit 1; fi
if ./flux shell '-V' 2>/dev/null; then exit 1; fi
for e in docker podman; do
 for a in stop restart kill; do
  sh src/control.sh "$e" "$TEST_ID" sglang "$a" | grep -Fx "$a $TEST_ID"
 done
 TEST_STATE=exited sh src/control.sh "$e" "$TEST_ID" sglang start | grep -Fx "start $TEST_ID"
 if sh src/control.sh "$e" "$TEST_ID" sglang start; then exit 1; fi
 if sh src/control.sh "$e" "$TEST_ID" replaced kill; then exit 1; fi
 if sh src/control.sh "$e" "$(printf '%064d' 8)" sglang kill; then exit 1; fi
 if sh src/control.sh "$e" "$TEST_ID" sglang rm; then exit 1; fi
done
