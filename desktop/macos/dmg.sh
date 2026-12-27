#!/bin/bash
# Build and verify a local Apple Silicon disk image, without publishing it.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -sm)" == "Darwin arm64" ]] || { echo "请在 Apple Silicon Mac 的原生终端运行" >&2; exit 1; }
node --test ../tests/version.test.mjs
version=$(node -p "require('./tauri.conf.json').version")
dist="$PWD/../dist"
mkdir -p "$dist"
output="$dist/Femme-Soule-$version-macOS-arm64-local.dmg"
work=$(mktemp -d "$dist/.dmg.XXXXXX")
stage="$work/stage"
volume="$work/mount"
image="$work/local.dmg"
mounted=0
cleanup() {
  if ((mounted)) && ! hdiutil detach -quiet "$volume"; then
    echo "请在访达推出映像。已保留临时目录 $work" >&2
    return 1
  fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

mkdir "$stage" "$volume"
bash macos/build.sh "$stage"
app="$stage/Femme Soule.app"
plist="$app/Contents/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do
  [[ "$(plutil -extract "$key" raw "$plist")" == "$version" ]] || { echo "$key 版本不一致" >&2; exit 1; }
done
lipo -verify_arch arm64 "$app/Contents/MacOS/femme-soule"
cmp ../NOTICE.md "$app/Contents/Resources/NOTICE.md"
cmp ../assets/pet/NOTICE.md "$app/Contents/Resources/PET-NOTICE.md"
cmp ../LICENSE "$app/Contents/Resources/LICENSE"

ln -s /Applications "$stage/Applications"
cat > "$stage/安装说明.txt" <<GUIDE
梵·醺儿  /  Femme Soule
macOS 本地体验版  ·  $version
适用于 Apple Silicon，macOS 13 或更高版本。

安装与使用
1. 如果桌宠正在运行，请从菜单栏头像选择「退出梵·醺儿」。
2. 将 Femme Soule 拖到 Applications（应用程序）文件夹。
3. 推出磁盘映像，从「应用程序」打开 Femme Soule。
4. 双指点按桌宠打开设置。点击菜单栏头像可隐藏、归位或退出。

本地构建使用临时签名，未经 Apple 公证。若 macOS 拦截启动，请停止操作，保留系统安全设置。
本版本仅供本机个人体验，请勿对外分发。

本项目是非官方同人作品。角色及素材权利归 Alliance Arts Inc. / WHO YOU 及原权利人所有。
在访达中对应用选择「显示包内容」，可在 Contents/Resources 中查看 NOTICE.md、PET-NOTICE.md 和 LICENSE。
GUIDE

hdiutil create -quiet -srcfolder "$stage" -fs HFS+ -volname 'Femme Soule' -format UDZO "$image"
hdiutil verify -quiet "$image"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$volume" "$image"
mounted=1
[[ "$(readlink "$volume/Applications")" == /Applications ]]
cmp "$stage/安装说明.txt" "$volume/安装说明.txt"
ditto "$volume/Femme Soule.app" "$work/Femme Soule.app"
hdiutil detach -quiet "$volume"
mounted=0
codesign --verify --strict "$work/Femme Soule.app"
diff -rq "$app" "$work/Femme Soule.app"

# Only replace the previous image after the copy from the mounted disk passed.
mv -f "$image" "$output"
echo "本地体验版 DMG 已通过校验  $output"
