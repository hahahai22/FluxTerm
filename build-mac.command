#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
if [[ "$(uname -s)" != Darwin ]]; then echo "原生应用需要在 macOS 上构建"; exit 1; fi
version=$(cat .github/release-version)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
grep -Fxq "version=\"$version\"" Cargo.toml
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="$PWD/target"
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
test -d "$SDKROOT"
for tool in cargo rustup lipo codesign hdiutil; do command -v "$tool" >/dev/null || { echo "未找到 $tool";exit 1; };done
# Intel runners may also have a separate Homebrew rustc. Ensure cargo,
# rustc and both target standard libraries use the same rustup sysroot.
rustup target add aarch64-apple-darwin x86_64-apple-darwin
RUSTC=$(rustup which rustc)
export RUSTC
export PATH="$(dirname "$RUSTC"):$PATH"
"$RUSTC" -Vv
cargo -V
for arch in aarch64 x86_64; do
  libdir=$("$RUSTC" --target "$arch-apple-darwin" --print target-libdir)
  test -d "$libdir"
  ls "$libdir"/libstd-*.rlib >/dev/null
done
cargo test --locked --no-default-features --lib -- --nocapture
for arch in aarch64 x86_64;do
 cargo build --locked --release --target "$arch-apple-darwin" --bin fluxterm
done
cargo test --locked --release --target "$(uname -m | sed s/arm64/aarch64/)-apple-darwin" --bin fluxterm
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/macos.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/FluxTerm.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp macos/Info.plist "$app/Contents/"
cp macos/Terminal.icns "$app/Contents/Resources/"
exe="$app/Contents/MacOS/FluxTerm"
lipo -create target/{aarch64,x86_64}-apple-darwin/release/fluxterm -output "$exe"
chmod 755 "$exe"
lipo "$exe" -verify_arch arm64 x86_64
lipo -info "$exe"
bash macos/check-links.sh "$exe"
plutil -lint "$app/Contents/Info.plist"
test "$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$app/Contents/Info.plist")" = "$version"
codesign --force --sign - "$app"
codesign --verify --strict --verbose "$app"
ln -s /Applications "$stage/Applications"
out="$PWD/dist/FluxTerm-$version.dmg"
# Build in a separate directory. A failed verification must never leave
# a new candidate under the name that release automation will publish.
work=$(mktemp -d "$PWD/dist/verify.XXXXXX")
trap 'rm -rf "$stage" "$work"' EXIT
make_image() {
  local candidate="$work/FluxTerm.dmg" raw="$work/stage.dmg"
  if hdiutil create -ov -volname FluxTerm -srcfolder "$stage" -format UDZO -fs HFS+ "$candidate" &&
    hdiutil verify "$candidate"; then
    mv -f "$candidate" "$out"
    return $?
  fi
  echo "Retrying disk image with an uncompressed APFS stage" >&2
  rm -f "$candidate"
  hdiutil create -ov -volname FluxTerm -srcfolder "$stage" -format UDRW -fs APFS "$raw" &&
    hdiutil convert "$raw" -format UDZO -o "$candidate" &&
    hdiutil verify "$candidate" &&
    mv -f "$candidate" "$out"
}
if ! make_image; then
  # Only a test build may substitute a ZIP. Releases still require a verified DMG.
  [[ "${FT_MAC_PREVIEW:-}" == 1 ]] || exit 1
  echo "::warning::Disk image verification failed. Testing a standalone app archive."
  out="$PWD/dist/FluxTerm-$version.zip"
  ditto -c -k --keepParent --sequesterRsrc "$app" "$work/FluxTerm.zip"
  unzip -tq "$work/FluxTerm.zip"
  ditto -x -k "$work/FluxTerm.zip" "$work/restored"
  app="$work/restored/FluxTerm.app"
  exe="$app/Contents/MacOS/FluxTerm"
  test -x "$exe"
  codesign --verify --strict --verbose "$app"
  lipo "$exe" -verify_arch arm64 x86_64
  mv -f "$work/FluxTerm.zip" "$out"
fi
shasum -a 256 "$out"
echo "$out"
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
  # Launch only the app we just built, with a clean local shell.
  SHELL=/bin/zsh "$exe" >"$CARGO_TARGET_DIR/launch.log" 2>&1 &
  app_pid=$!
  sleep 6
  if kill -0 "$app_pid" 2>/dev/null; then
    echo "Native process running after six seconds"
    kill "$app_pid" || true
    wait "$app_pid" || true
  else
    echo "::warning::Launch check inconclusive. Check GUI session and logs."
    tail -30 "$CARGO_TARGET_DIR/launch.log"
  fi
fi
