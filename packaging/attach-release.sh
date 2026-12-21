#!/usr/bin/env bash
set -euo pipefail

tag=$1
prefix="$2/sleeveleaf-$tag"
assets=(
    "$prefix-x86_64-unknown-linux-gnu.AppImage"
    "$prefix-x86_64-pc-windows-msvc.zip"
    "$prefix-aarch64-apple-darwin.zip"
    "$prefix-x86_64-apple-darwin.zip"
    "$prefix-android.apk"
)
for asset in "${assets[@]}"; do
    if [[ ! -s "$asset" ]]; then
        echo "Missing or empty release package: $asset" >&2
        exit 1
    fi
done

view_release() {
    gh release view "$tag" --json isDraft,assets
}

if release=$(view_release 2>&1); then
    if jq -e '.isDraft' <<< "$release" > /dev/null; then
        gh release upload "$tag" "${assets[@]}" --clobber
        release=$(view_release)
    fi
elif [[ "$release" == 'release not found' ]]; then
    flags=(--title "$tag" --draft --verify-tag --generate-notes)
    if [[ "$tag" == *-* ]]; then
        flags+=(--prerelease)
    fi
    gh release create "$tag" "${assets[@]}" "${flags[@]}"
    release=$(view_release)
else
    echo "$release" >&2
    exit 1
fi

# A successful upload or a pre-existing release is not proof the assets are there.
for asset in "${assets[@]}"; do
    name=${asset##*/}
    if ! jq -e --arg name "$name" \
        'any(.assets[]; .name == $name and .state == "uploaded" and .size > 0)' \
        <<< "$release" > /dev/null; then
        echo "Release $tag is missing an uploaded $name. Check the release draft before publishing." >&2
        exit 1
    fi
done
