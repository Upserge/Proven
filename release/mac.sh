#!/usr/bin/env bash
# Builds Proven.app and Proven.dmg for this Mac, in target/mac. With `--universal`, for Macs with a
# processor from Apple or from Intel. With `--install`, also puts it in Applications and opens it.
#
# It is signed for the computer that runs it only, not by a known developer. A copy that was built here
# opens at once. One that was downloaded with a browser has to be allowed in System Settings first.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
universal='' install=''
for word in "$@"; do
  case $word in
    --universal) universal=1 ;;
    --install) install=1 ;;
    *) echo "Unknown: $word" >&2; exit 2 ;;
  esac
done
if [ "$universal" ]; then
  targets=(aarch64-apple-darwin x86_64-apple-darwin)
  rustup target add "${targets[@]}"
else
  targets=("$(rustc -vV | sed -n 's/^host: //p')")
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/mac
app=$out/Proven.app/Contents
rm -rf "$out/Proven.app" "$out/Proven.dmg"
mkdir -p "$app/MacOS" "$app/Resources"

for target in "${targets[@]}"; do
  cargo build --locked --release -p proven-window -p proven-engine --bins --target "$target"
done
for program in proven-window proven-engine; do
  built=()
  for target in "${targets[@]}"; do built+=("target/$target/release/$program"); done
  lipo -create -output "$app/MacOS/$program" "${built[@]}"
done

cp crates/window/ui/icon.icns "$app/Resources/icon.icns"
python3 release/licences.py "$app/Resources" mac
cat >"$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Proven</string>
  <key>CFBundleDisplayName</key><string>Proven</string>
  <key>CFBundleIdentifier</key><string>io.github.upserge.proven</string>
  <key>CFBundleExecutable</key><string>proven-window</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$app/Info.plist"
codesign --force --sign - "$app/MacOS/proven-engine"
codesign --force --sign - "$out/Proven.app"
codesign --verify --strict --deep "$out/Proven.app"

disk=$(mktemp -d)
trap 'rm -rf -- "$disk"' EXIT
cp -R "$out/Proven.app" "$disk/"
ln -s /Applications "$disk/Applications"
hdiutil create -quiet -volname Proven -srcfolder "$disk" -format UDZO "$out/Proven.dmg"
echo "Built $out/Proven.app and $out/Proven.dmg"

if [ "$install" ]; then
  to=/Applications/Proven.app
  if pgrep -f "^$to/Contents/MacOS/proven-window" >/dev/null; then
    echo "Proven is open. Quit it, then run this again." >&2
    exit 1
  fi
  # Not copied over the old one: macOS ends a program whose file changes while it runs.
  rm -rf "$to"
  cp -R "$out/Proven.app" "$to"
  # As the Finder does it: `open` would hand on what this script and the terminal were told.
  env -i HOME="$HOME" USER="$USER" PATH=/usr/bin:/bin:/usr/sbin:/sbin open "$to"
fi
