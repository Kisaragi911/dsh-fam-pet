#!/bin/bash
# Usage: bash desktop/macos/measure.sh [seconds] [pet PID]
# The WebKit processes have PPID 1. Only count services of this app.
set -euo pipefail
cd "$(dirname "$0")/.."
duration=${1:-300}
pid=${2:-$(pgrep -x femme-soule || true)}
if ! [[ "$pid" =~ ^[0-9]+$ ]] || [[ "$(ps -p "$pid" -o comm= || true)" != */femme-soule ]]; then
  echo '请先打开一个桌宠，或把桌宠 PID 作为第二个参数。' >&2
  exit 1
fi
mkdir -p target/mac-tools
xcrun clang -std=c11 -Wall -Wextra -O2 -framework CoreGraphics macos/measure.c -o target/mac-tools/measure
pids=("$pid")
while read -r service; do
  pids+=("$service")
done < <(launchctl print "pid/$pid" | awk '$1 ~ /^[1-9][0-9]*$/ && $3 ~ /^com\.apple\.WebKit\.(WebContent|GPU|Networking)\./ {print $1}' | sort -un)
if (( ${#pids[@]} < 3 )); then
  echo '未找到关联的 WebKit 进程。请等桌宠开始播放后再试。' >&2
  exit 1
fi
exec target/mac-tools/measure "$duration" "${pids[@]}"
