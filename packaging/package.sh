#!/usr/bin/env bash
set -euo pipefail

platform=$1
binary=$2
output=$3
version=$4
app_id=io.sleeveleaf.Sleeveleaf
work_dir=$(mktemp -d "${TMPDIR:-/tmp}/sleeveleaf-package.XXXXXX")
trap 'rm -rf -- "$work_dir"' EXIT

install_notices() {
    install -m 644 LICENSE "$1/LICENSE"
    install -m 644 assets/fonts/alegreya/OFL.txt "$1/Alegreya-OFL.txt"
}

case "$platform" in
    Linux)
        app_dir="$work_dir/Sleeveleaf.AppDir"
        notices="$app_dir/usr/share/doc/sleeveleaf"
        mkdir -p "$app_dir/usr/bin" "$notices"
        install -m 755 "$binary" "$app_dir/usr/bin/sleeveleaf"
        install -m 755 packaging/linux/AppRun "$app_dir/AppRun"
        install -m 644 "packaging/linux/$app_id.desktop" "$app_dir/$app_id.desktop"
        install -m 644 assets/brand/sleeveleaf.png "$app_dir/$app_id.png"
        install_notices "$notices"
        desktop-file-validate "$app_dir/$app_id.desktop"
        APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 VERSION="$version" \
            appimagetool --no-appstream --runtime-file "$APPIMAGETOOL_RUNTIME_FILE" "$app_dir" "$output"
        ;;
    macOS)
        app="$work_dir/Sleeveleaf.app"
        contents="$app/Contents"
        resources="$contents/Resources"
        iconset="$work_dir/AppIcon.iconset"
        mkdir -p "$contents/MacOS" "$resources" "$iconset"
        install -m 755 "$binary" "$contents/MacOS/sleeveleaf"
        install_notices "$resources"
        install -m 644 packaging/macos/Info.plist "$contents/Info.plist"
        plutil -insert CFBundleShortVersionString -string "${version%%-*}" "$contents/Info.plist"
        plutil -insert CFBundleVersion -string "${version%%-*}" "$contents/Info.plist"

        for size in 16 32 128 256 512; do
            retina=$((size * 2))
            sips -z "$size" "$size" assets/brand/sleeveleaf.png --out "$iconset/icon_${size}x${size}.png"
            sips -z "$retina" "$retina" assets/brand/sleeveleaf.png --out "$iconset/icon_${size}x${size}@2x.png"
        done
        iconutil -c icns "$iconset" -o "$resources/AppIcon.icns"
        ditto -c -k --keepParent "$app" "$output"
        ;;
    *)
        echo "Unsupported release platform: $platform" >&2
        exit 1
        ;;
esac
