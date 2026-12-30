#!/bin/sh
# Only the disposable Linux CI runner creates resources. No registry downloads.
set -eu
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${FT_RUNNER:-}" = github-hosted ] || exit 1
d=$(mktemp -d)
unset FT_TEST_CONTAINER FT_TEST_REPLACEMENT image
cleanup() {
 if [ -n "${FT_TEST_REPLACEMENT:-}" ]; then docker rm -f "$FT_TEST_REPLACEMENT" >/dev/null || :;fi
 if [ -n "${FT_TEST_CONTAINER:-}" ]; then docker rm -f "$FT_TEST_CONTAINER" >/dev/null || :;fi
 if [ -n "${image:-}" ]; then docker image rm "$image" >/dev/null || :;fi
 rm -rf "$d"
}
trap cleanup EXIT
# Build a minimal filesystem for sleep and an interactive exec shell.
for f in /bin/sleep /bin/dash $({ ldd /bin/sleep; ldd /bin/dash; } | awk '{for(i=1;i<=NF;i++) if($i~/^\//) print $i}'); do
 mkdir -p "$d$(dirname "$f")"
 cp -L "$f" "$d$f"
done
cp "$d/bin/dash" "$d/bin/sh"
image=$(tar -C "$d" -cf - . | docker import --change 'ENV PATH=/bin' -)
FT_TEST_NAME="fluxterm-test-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT"
FT_TEST_CONTAINER=$(docker create --network none --name "$FT_TEST_NAME" --env FT_PIN_SAMPLE=original "$image" /bin/sleep 300)
# Keep both IDs for cleanup even if a test fails halfway through swapping names.
FT_TEST_REPLACEMENT=$(docker create --network none --name "$FT_TEST_NAME-new" --env FT_PIN_SAMPLE=replacement "$image" /bin/sleep 300)
export FT_TEST_NAME FT_TEST_CONTAINER FT_TEST_REPLACEMENT
sh tests/ssh.sh
