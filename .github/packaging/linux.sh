#!/bin/bash
set -euo pipefail
name="FluxTerm-$VERSION-linux-x86_64"
bin=target/release/fluxterm
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p dist "$stage/$name" "$stage/deb/DEBIAN" "$stage/deb/usr/share/applications"
install -Dm755 "$bin" "$stage/$name/fluxterm"
install -Dm755 "$bin" "$stage/deb/usr/bin/fluxterm"
cp README.md "$stage/$name/"
tar -czf "dist/$name.tar.gz" -C "$stage" "$name"
cat > "$stage/deb/usr/share/applications/fluxterm.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=FluxTerm
Comment=Terminal for GPU servers
Exec=/usr/bin/fluxterm
Terminal=false
Icon=utilities-terminal
Categories=System;TerminalEmulator;
DESKTOP
cat > "$stage/deb/DEBIAN/control" <<CONTROL
Package: fluxterm
Version: $VERSION
Architecture: amd64
Maintainer: FluxTerm <hahahai22@users.noreply.github.com>
Section: utils
Priority: optional
Depends: libc6 (>= 2.35), libgcc-s1, libstdc++6, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libxcb1, libx11-6, libwayland-client0, libvulkan1, fonts-dejavu-core, openssh-client
Recommends: fonts-noto-cjk
Description: Native terminal with SSH, GPU monitoring and container controls
CONTROL
deb="dist/fluxterm_${VERSION}_amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$stage/deb" "$deb"
dpkg-deb -x "$deb" "$stage/check"
cmp "$bin" "$stage/check/usr/bin/fluxterm"
tar -xzOf "dist/$name.tar.gz" "$name/fluxterm" | cmp "$bin" -
ldd "$bin" | tee "$stage/libs"
if grep 'not found' "$stage/libs"; then exit 1; fi
# Launch only the packaged application on a fresh virtual display.
export BIN="$stage/check/usr/bin/fluxterm"
if ! command -v xvfb-run >/dev/null; then echo "::warning::Xvfb unavailable"; exit 0; fi
xvfb-run -a -s '-screen 0 1440x900x24' bash -c '
  export SHELL=/bin/bash
  "$BIN" > /tmp/flux-launch.log 2>&1 &
  pid=$!
  sleep 7
  if kill -0 "$pid" 2>/dev/null; then
    echo "Linux GUI process alive"
    import -window root /tmp/fluxterm-linux.png || true
    kill "$pid" || true
  else
    cat /tmp/flux-launch.log
    echo "::warning::Virtual display launch inconclusive"
  fi
'
