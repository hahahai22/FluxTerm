#!/bin/bash
# A real isolated Docker workload, with a simulated accelerator CLI only for CI.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$FT_RUNNER" == github-hosted ]]
temp=$(mktemp -d)
unset extra_id p3
cleanup(){
  if [[ -n "${extra_id:-}" ]]; then docker rm -f "$extra_id" >/dev/null || true; fi
  if [[ -n "${cid:-}" ]]; then docker rm -f "$cid" >/dev/null || true; fi
  if [[ -n "${image:-}" ]]; then docker image rm "$image" >/dev/null || true; fi
  rm -rf "$temp"
}
trap cleanup EXIT
for f in /bin/dash /bin/sleep $((ldd /bin/sleep; ldd /bin/dash) | awk '{for(i=1;i<=NF;i++) if($i~/^\//) print $i}');do
  mkdir -p "$temp/root$(dirname "$f")"
  cp -L "$f" "$temp/root$f"
done
cp "$temp/root/bin/sleep" "$temp/root/bin/prefill"
cp "$temp/root/bin/sleep" "$temp/root/bin/decode"
cp "$temp/root/bin/dash" "$temp/root/bin/sh"
image=$(tar -C "$temp/root" -cf - . | docker import --change 'ENV PATH=/bin' -)
if [[ "${GITHUB_WORKFLOW:-}" == "Desktop interaction check" ]]; then
  extra_id=$(docker run --network none --name fluxterm-aux -d "$image" /bin/prefill 300)
  p3=$(docker inspect --format '{{.State.Pid}}' "$extra_id")
  [[ "$p3" =~ ^[1-9][0-9]*$ ]]
fi
cid=$(docker run --network none --name fluxterm-demo -d "$image" /bin/prefill 300)
docker exec -d "$cid" /bin/decode 300
sleep 1
p1=$(docker inspect --format '{{.State.Pid}}' "$cid")
p2=$(docker top "$cid" -eo pid,comm | awk '$2=="decode"{print $1;exit}')
[[ "$p1" =~ ^[0-9]+$ && "$p2" =~ ^[0-9]+$ ]]
cat >"$temp/npu-smi" <<CLI
#!/bin/sh
echo '| NPU Name | Health | Power(W) Temp(C) |'
echo '| Chip | Bus-Id | AICore(%) Memory-Usage(MB) HBM-Usage(MB) |'
echo '| 0 910B2 | OK | 267.4 53 0 / 0 |'
echo '| 0 | 0000:41:00.0 | 82 1024 / 16000 50176 / 65536 |'
echo '| 1 910B2 | OK | 238.2 51 0 / 0 |'
echo '| 0 | 0000:42:00.0 | 61 1024 / 16000 20480 / 65536 |'
echo '| NPU Chip | Process id | Process name | Process memory(MB) |'
echo '| 0 0 | $p1 | prefill | 32768 |'
echo '| 0 0 | $p2 | decode | 16384 |'
echo '| 1 0 | $p2 | decode | 19456 |'
CLI
if [[ -n "${p3:-}" ]]; then
  printf "echo '| 1 0 | %s | prefill | 1024 |'\n" "$p3" >>"$temp/npu-smi"
fi
chmod +x "$temp/npu-smi"
export PATH="$temp:$PATH"
export FT_DEMO=1
sh probe.sh | grep -E '^(PROC|BOX|ACC)' | head -30
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session bash .github/packaging/window.sh
