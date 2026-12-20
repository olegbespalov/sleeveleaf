#!/usr/bin/env bash
# Exercise the real signing tools with a disposable key. No GitHub secrets needed.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
apk="$root/android/app/build/outputs/apk/release/app-release-unsigned.apk"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

export ANDROID_KEYSTORE_PASSWORD
ANDROID_KEYSTORE_PASSWORD=$(openssl rand -hex 32)
keytool -genkeypair -keystore test.p12 -storetype PKCS12 -alias sleeveleaf \
    -storepass:env ANDROID_KEYSTORE_PASSWORD -keyalg RSA -validity 1 -dname "CN=Test"
cert=$(keytool -exportcert -keystore test.p12 -alias sleeveleaf \
    -storepass:env ANDROID_KEYSTORE_PASSWORD | sha256sum | cut -d' ' -f1)
export ANDROID_KEYSTORE_BASE64
ANDROID_KEYSTORE_BASE64=$(base64 -w0 test.p12)

reject() {
    if bash "$root/packaging/sign-android.sh" "$apk" "$@" || [[ -d dist ]]; then
        echo "Signing should have rejected $*" >&2
        exit 1
    fi
}
reject 0.4.0 43 "$cert"
reject 0.4.1 42 "$cert"
reject 0.4.0 42 wrong-certificate
bash "$root/packaging/sign-android.sh" "$apk" 0.4.0 42 "$cert"
"$ANDROID_HOME/build-tools/36.0.0/apksigner" verify dist/sleeveleaf-v0.4.0-android.apk
