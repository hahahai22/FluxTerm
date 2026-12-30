# $1 is a private scope, $2 the read-only probe and $3 the current depth.
# Never use a hostname, command or option from terminal output. The only
# possible transport is the master's socket inside the current shell scope.
case "$1" in ""|*[!a-zA-Z0-9]*) exit 72;; esac
scope=/tmp/ft-hop.$1
if [ -d "$scope" ] && [ ! -L "$scope" ] && [ -O "$scope" ] &&
   [ -f "$scope/active" ] && read -r token alias < "$scope/active"; then
 case "$token" in ""|*[!a-zA-Z0-9]*) exit 72;; esac
 case "$alias" in ""|*[!a-zA-Z0-9_@.:%+-]*) exit 72;; esac
 socket=$scope/h.$token/ctl
 if [ -S "$socket" ]; then
  [ "$3" -lt 16 ] || { echo "SSH hop limit (16)" >&2; exit 72; }
  printf 'HOP|%s\n' "$alias"
  next=$(( $3 + 1 ))
  printf '%s\n' "$2" | command ssh -F /dev/null -T -S "$socket" \
   -o BatchMode=yes -o ControlMaster=no -o ProxyCommand=/usr/bin/false \
   -o ClearAllForwardings=yes localhost \
   "sh -c 'body=\$(cat); exec sh -c \"\$body\" ft $token \"\$body\" $next'"
  exit $?
 else
  echo "SSH control socket unavailable; waiting for login or exit" >&2
  exit 72
 fi
fi
# Only the leaf can contribute a socket. Read one data line, never shell code.
# Pass it as a positional parameter, outside the environment of other collectors.
set --
hint=$scope/docker
if [ -d "$scope" ] && [ ! -L "$scope" ] && [ -O "$scope" ] &&
   [ -f "$hint" ] && [ ! -L "$hint" ] && [ -O "$hint" ] &&
   { IFS= read -r path && ! IFS= read -r extra && [ -z "$extra" ]; } <"$hint"; then
 set -- --ft-docker "$path"
fi
