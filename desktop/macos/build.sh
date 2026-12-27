#!/bin/bash
# Run from any directory on an Apple Silicon Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
[[ "$(uname -sm)" == "Darwin arm64" ]] || { echo "请在 Apple Silicon Mac 的原生终端运行" >&2; exit 1; }
if [[ -z "${FFMPEG:-}" ]] && ! command -v ffmpeg >/dev/null; then
  python=python3
  if [[ -x target/mac-tools/bin/python3 ]]; then python=target/mac-tools/bin/python3; fi
  FFMPEG=$("$python" -c 'import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())') || {
    echo "需要带 libvpx-vp9 的 FFmpeg，详见 desktop/README.md" >&2
    exit 1
  }
  export FFMPEG
fi
node build.mjs
cargo build --release --locked --target-dir target
# dmg.sh supplies a fresh, absolute staging directory.
app="${1:-../dist}/Femme Soule.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" icons/FemmeSoule.iconset
for size in 16 32 128 256; do
  sips -z "$size" "$size" ../icon.png --out "icons/FemmeSoule.iconset/icon_${size}x${size}.png" >/dev/null
  if ((size <= 128)); then
    sips -z "$((size*2))" "$((size*2))" ../icon.png --out "icons/FemmeSoule.iconset/icon_${size}x${size}@2x.png" >/dev/null
  fi
done
iconutil -c icns icons/FemmeSoule.iconset -o "$contents/Resources/FemmeSoule.icns"
cp ../NOTICE.md ../LICENSE "$contents/Resources/"
cp ../assets/pet/NOTICE.md "$contents/Resources/PET-NOTICE.md"
install -m 755 target/release/femme-soule "$contents/MacOS/femme-soule"
identifier=$(node -p "require('./tauri.macos.conf.json').identifier")
version=$(node -p "require('./tauri.conf.json').version")
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Femme Soule</string>
  <key>CFBundleDisplayName</key><string>梵·醺儿</string>
  <key>CFBundleExecutable</key><string>femme-soule</string>
  <key>CFBundleIconFile</key><string>FemmeSoule.icns</string>
  <key>CFBundleIdentifier</key><string>$identifier</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "本地体验版  $app"
