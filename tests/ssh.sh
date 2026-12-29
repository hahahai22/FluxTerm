#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
d=$(mktemp -d "$HOME/.fluxterm-ssh.XXXXXXXX")
trap 'if [ -n "${pid:-}" ]; then kill "$pid" 2>/dev/null || :; fi; rm -rf "$d"' EXIT
for key in server client; do ssh-keygen -q -t ed25519 -N '' -f "$d/$key"; done
port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
if [ "${FT_SSH_DESKTOP:-}" = 1 ]; then
 cp "$(command -v npu-smi)" "$d/npu-smi"
else
 cat >"$d/nvidia-smi" <<'DRIVER'
#!/bin/sh
case "$1" in --query-gpu=*) echo '0, gpu-ssh, H100, 52, 8192, 81920, 320, 700, 48';; esac
DRIVER
 chmod +x "$d/nvidia-smi"
fi
cat >"$d/server.conf" <<END
ListenAddress 127.0.0.1
Port $port
HostKey $d/server
PidFile $d/pid
AuthorizedKeysFile $d/client.pub
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowUsers $(id -un)
SetEnv PATH=$d:/usr/local/bin:/usr/bin:/bin
END
/usr/sbin/sshd -D -e -f "$d/server.conf" &
pid=$!
sleep 0.4
echo "[127.0.0.1]:$port $(cat "$d/server.pub")" > "$d/known"
mkdir -p "$d/.ssh"
export FT_CONFIG_HOME="$d"
printf "Include ../config\n" > "$d/.ssh/config"
cat > "$d/config" <<END
Host lab
 HostName 127.0.0.1
 Port $port
 IdentityFile $d/client
 IdentitiesOnly yes
 BatchMode yes
 StrictHostKeyChecking yes
 UserKnownHostsFile $d/known
END
printf '#!/bin/sh\nexec /usr/bin/ssh -F "%s/config" "$@"\n' "$d" > "$d/ssh"
chmod +x "$d/ssh"
export PATH="$d:$PATH"
cat > "$d/ssh" <<END
#!/bin/sh
if [ "\$1" = -tt ]; then
 shift
 exec /usr/bin/ssh -F "$d/config" -T "\$@" 'TERM=xterm-256color script -qec sh /dev/null'
fi
exec /usr/bin/ssh -F "$d/config" "\$@"
END
if [ "${FT_SSH_DESKTOP:-}" = 1 ]; then
 xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session bash .github/packaging/window.sh
 exit 0
fi
export FT_TEST_KEY="$d/client" FT_HIDDEN_KEY="$d/moved"
cargo test --locked --no-default-features --test transport -- --ignored --nocapture
