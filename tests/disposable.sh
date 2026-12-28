#!/bin/sh
# Only the disposable Linux CI runner creates resources. No registry downloads.
set -eu
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${FT_RUNNER:-}" = github-hosted ] || exit 1
d=$(mktemp -d)
cleanup() {
 if [ -n "${FT_TEST_CONTAINER:-}" ]; then docker rm -f "$FT_TEST_CONTAINER" >/dev/null || :;fi
 if [ -n "${image:-}" ]; then docker image rm "$image" >/dev/null || :;fi
 rm -rf "$d"
}
trap cleanup EXIT
# Build a minimal filesystem containing sleep and its runtime libraries.
for f in /bin/sleep $(ldd /bin/sleep | awk '{for(i=1;i<=NF;i++) if($i~/^\//) print $i}'); do
 mkdir -p "$d$(dirname "$f")"
 cp -L "$f" "$d$f"
done
image=$(tar -C "$d" -cf - . | docker import -)
FT_TEST_NAME="fluxterm-test-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT"
FT_TEST_CONTAINER=$(docker create --network none --name "$FT_TEST_NAME" "$image" /bin/sleep 300)
export FT_TEST_NAME FT_TEST_CONTAINER
sh tests/ssh.sh
