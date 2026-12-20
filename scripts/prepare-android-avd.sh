#!/usr/bin/env bash
# Use a disposable AVD directory shared by avdmanager and the emulator.
set -euo pipefail

mkdir -p "${ANDROID_AVD_HOME:?Set ANDROID_AVD_HOME to an empty directory}"
echo no | "$1" create avd --name sleeveleaf-ci --package "$2" --device pixel_2
if ! "$ANDROID_HOME/emulator/emulator" -list-avds | grep -Fx sleeveleaf-ci; then
    echo "The emulator cannot find sleeveleaf-ci in $ANDROID_AVD_HOME" >&2
    exit 1
fi
