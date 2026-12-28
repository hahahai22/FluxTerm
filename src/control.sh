#!/bin/sh
set -eu
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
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
if [ "$actual" != "$id" ] || [ "${label#/}" != "$name" ]; then
 echo '容器身份已变，请刷新' >&2; exit 3
fi
case "$action:$state" in
 start:exited|start:created|start:stopped|start:configured|stop:running|restart:running|kill:running)
  exec "$engine" "$action" "$id";;
 *) echo '容器状态已变，请刷新' >&2; exit 4;;
esac
