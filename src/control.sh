#!/bin/sh
set -eu
export PATH="${PATH:+$PATH:}/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/snap/bin:/Applications/Docker.app/Contents/Resources/bin:/opt/podman/bin"
if [ -n "${HOME:-}" ]; then PATH="$PATH:$HOME/.local/bin:$HOME/bin:$HOME/.docker/bin:$HOME/.rd/bin:$HOME/.orbstack/bin"; fi
engine=$1 id=$2 name=$3 action=$4
case "$engine" in docker|podman) ;; *) exit 2;; esac
case "$id" in *[!0-9a-f]*) exit 2;; esac
[ "${#id}" = 64 ] || exit 2
# A replacement with the same name must never receive this operation.
info=$("$engine" ps -a --no-trunc --filter "id=$id" --format "{{.ID}}|{{.Names}}|{{.State}}")
actual=${info%%|*}
rest=${info#*|}
label=${rest%|*}
state=${rest##*|}
# Match only the primary name recognized by the inventory parser. Reject
# ambiguous multi-row output before discarding any alternate names.
case "$label" in
 *'|'*) echo '容器身份不明确，请刷新' >&2; exit 3;;
 \[*\]) label=${label#\[}; label=${label%\]}; label=${label%%[[:space:],]*};;
 *) label=${label%%,*};;
esac
case "$label" in \"*\") label=${label#\"}; label=${label%\"};; esac
state=$(printf '%s' "$state" | LC_ALL=C tr '[:upper:]' '[:lower:]')
if [ "$actual" != "$id" ] || [ "${label#/}" != "$name" ]; then
 echo '容器身份已变，请刷新' >&2; exit 3
fi
case "$action:$state" in
 start:exited|start:created|start:stopped|start:configured|stop:running|restart:running|kill:running)
  exec "$engine" "$action" "$id";;
 *) echo '容器状态已变，请刷新' >&2; exit 4;;
esac
