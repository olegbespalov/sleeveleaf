#!/usr/bin/env bash
set -euo pipefail

apk=$1
version=$2
code=$3
expected_cert=$4
tools="$ANDROID_HOME/build-tools/36.0.0"

# Keep credentials out of subprocess environments and command arguments.
keystore=${ANDROID_KEYSTORE_BASE64:?Missing Android keystore}
password=${ANDROID_KEYSTORE_PASSWORD:?Missing Android keystore password}
unset ANDROID_KEYSTORE_BASE64 ANDROID_KEYSTORE_PASSWORD

badging=$("$tools/aapt2" dump badging "$apk")
package="package: name='io.sleeveleaf.scanner' versionCode='$code' versionName='$version'"
if [[ $badging != "$package"* || $badging == *application-debuggable* ]]; then
    echo "Expected a non-debuggable Sleeveleaf APK for $version ($code)." >&2
    exit 1
fi

umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s' "$keystore" | base64 --decode > "$work/release.p12"
printf '%s\n' "$password" | "$tools/apksigner" sign \
    --ks "$work/release.p12" --ks-key-alias sleeveleaf --ks-pass stdin \
    --v4-signing-enabled false --out "$work/signed.apk" "$apk"

verified=$("$tools/apksigner" verify --verbose --print-certs "$work/signed.apk")
cert=$(sed -n 's/^Signer #[0-9]* certificate SHA-256 digest: //p' <<< "$verified")
if [[ -z $cert || $cert != "$expected_cert" ]]; then
    echo "Unexpected Android signing certificate." >&2
    exit 1
fi
mkdir -p dist
mv "$work/signed.apk" "dist/sleeveleaf-v$version-android.apk"
