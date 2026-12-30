#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
d=$(mktemp -d "$HOME/.fluxterm-ssh.XXXXXXXX")
pids=
cleanup() {
 for pid in $pids; do kill "$pid" 2>/dev/null || :; done
 rm -rf "$d"
}
trap cleanup EXIT
for key in server client; do ssh-keygen -q -t ed25519 -N '' -f "$d/$key"; done
if [ "${FT_SSH_DESKTOP:-}" = 1 ]; then
 cp "$(command -v npu-smi)" "$d/npu-smi"
else
 cat >"$d/nvidia-smi" <<'DRIVER'
#!/bin/sh
case "$1" in --query-gpu=*) echo '0, gpu-ssh, H100, 52, 8192, 81920, 320, 700, 48';; esac
DRIVER
 chmod +x "$d/nvidia-smi"
fi
mkdir -p "$d/.ssh"
export FT_CONFIG_HOME="$d" SHELL=/bin/bash HISTFILE=/dev/null
printf "Include ../config\n" > "$d/.ssh/config"
# Tests distinguish the actual SSH endpoint from the alias shown by FluxTerm.
for node in lab compute; do
 port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
 mkdir "$d/$node"
 printf '#!/bin/sh\necho ft-%s\n' "$node" > "$d/$node/hostname"
 chmod +x "$d/$node/hostname"
 cat >"$d/$node/server.conf" <<END
ListenAddress 127.0.0.1
Port $port
HostKey $d/server
PidFile $d/$node/pid
AuthorizedKeysFile $d/client.pub
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowUsers $(id -un)
SetEnv FT_CONFIG_HOME=$d HISTFILE=/dev/null PATH=$d/$node:$d:/usr/local/bin:/usr/bin:/bin
END
 /usr/sbin/sshd -D -e -f "$d/$node/server.conf" &
 pids="$pids $!"
 sleep 0.4
 kill -0 "$!"
 echo "[127.0.0.1]:$port $(cat "$d/server.pub")" >> "$d/known"
 cat >> "$d/config" <<END
Host $node
 Port $port
 IdentityFile $d/client
END
done
cat >> "$d/config" <<END
Host failed
 Port $port
 IdentityFile none
 IdentityAgent none
Host *
 HostName 127.0.0.1
 IdentitiesOnly yes
 BatchMode yes
 StrictHostKeyChecking yes
 UserKnownHostsFile $d/known
END
# Unprivileged sshd can't allocate a PTY on all runners. Preserve the exact
# application bootstrap command and provide its remote PTY via util-linux.
cat > "$d/ssh" <<'WRAPPER'
#!/usr/bin/python3
import os, shlex, sys
args = sys.argv[1:]
if '-F' not in args:
    args[:0] = ['-F', os.path.join(os.environ['FT_CONFIG_HOME'], 'config')]
if '-tt' in args:
    args[args.index('-tt')] = '-T'
    dest = next(i for i, arg in enumerate(args) if arg in ('lab', 'compute', 'failed'))
    command = ' '.join(args[dest + 1:]) or 'sh'
    args[dest + 1:] = ['TERM=xterm-256color script -qec ' + shlex.quote(command) + ' /dev/null']
os.execv('/usr/bin/ssh', ['ssh', *args])
WRAPPER
chmod +x "$d/ssh"
export PATH="$d:$PATH"
if [ "${FT_SSH_DESKTOP:-}" = 1 ]; then
 xvfb-run -a -s '-screen 0 1440x1000x24' dbus-run-session bash .github/packaging/window.sh
 exit 0
fi
export FT_TEST_KEY="$d/client" FT_HIDDEN_KEY="$d/moved"
cargo test --locked --no-default-features --test transport -- --ignored --nocapture
