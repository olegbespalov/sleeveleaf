#!/usr/bin/env bash
set -euo pipefail

version=$1
archive=$2
unpacked=$(mktemp -d)
trap 'rm -rf -- "$unpacked"' EXIT

ditto -x -k "$archive" "$unpacked"
app="$unpacked/Sleeveleaf.app/Contents"
plutil -lint "$app/Info.plist"
test -s "$app/Resources/AppIcon.icns"
test -s "$app/Resources/LICENSE"
test -s "$app/Resources/Alegreya-OFL.txt"
binary="$app/MacOS/sleeveleaf"
lipo "$binary" -verify_arch "$(uname -m)"
python3 "$(dirname -- "$0")/smoke.py" "$version" "$binary"
