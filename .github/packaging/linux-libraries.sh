#!/bin/bash
set -euo pipefail
# Bound download time. Do not refresh unrelated third-party repositories on the runner.
. /etc/os-release
printf 'deb https://archive.ubuntu.com/ubuntu %s main universe\ndeb https://archive.ubuntu.com/ubuntu %s-updates main universe\n' "$VERSION_CODENAME" "$VERSION_CODENAME" > /tmp/fluxterm-ubuntu.list
opts=(-o Dir::Etc::sourcelist=/tmp/fluxterm-ubuntu.list -o Dir::Etc::sourceparts=- -o Acquire::Retries=1 -o Acquire::http::Timeout=12 -o Acquire::ForceIPv4=true)
sudo timeout 100 apt-get "${opts[@]}" update || echo "::warning::Using existing library index"
sudo timeout 150 apt-get "${opts[@]}" install --no-install-recommends -y libxkbcommon-x11-dev libfontconfig1-dev libxcb1-dev libwayland-dev libx11-dev libx11-xcb-dev libvulkan-dev mesa-vulkan-drivers xvfb xauth imagemagick fonts-noto-cjk openbox xdotool x11-utils || echo "::warning::Checking existing SDK libraries"
# A hosted desktop runner can have only versioned runtime libraries.
mkdir -p "$RUNNER_TEMP/fluxterm-libs"
for lib in xkbcommon xkbcommon-x11 xcb X11 X11-xcb fontconfig freetype wayland-client vulkan; do
 f=$(find /usr/lib/x86_64-linux-gnu -maxdepth 1 -name "lib$lib.so.[0-9]*" -print -quit)
 if [ -n "$f" ];then ln -sf "$f" "$RUNNER_TEMP/fluxterm-libs/lib$lib.so"; fi
done
echo "LIBRARY_PATH=$RUNNER_TEMP/fluxterm-libs" >> "$GITHUB_ENV"
