#!/usr/bin/env bash
# Exercise Git's pre-push input without downloading dependencies or pushing anything.
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$(dirname "$0")/pre-push" "$work/hook"
cd "$work"
git init -q --template=
git config user.name "Hook Test"
git config user.email "fixture@example.invalid"
git config commit.gpgsign false
mkdir -p packaging scripts android/gradle
touch LICENSE scripts/prepare-android-avd.sh
echo 'raise SystemExit(17)' > packaging/test-android-verification.py
git add .
git commit -qm base
base=$(git rev-parse HEAD)
echo 'doc' > README.md
git add README.md
git commit -qm docs
doc=$(git rev-parse HEAD)
echo test > android/gradle/verification-metadata.xml
git add android/gradle
git commit -qm build
tip=$(git rev-parse HEAD)

# The working tree passes, but the outgoing build commit must still fail.
echo 'raise SystemExit(0)' > packaging/test-android-verification.py
export ANDROID_HOME="$work/none"
echo "refs/heads/main $doc refs/heads/main $base" | bash hook
echo "(delete) ${base//?/0} refs/heads/main $base" | bash hook
status=0
bash hook <<REFS || status=$?
refs/heads/docs $doc refs/heads/docs $base
refs/heads/main $tip refs/heads/main $doc
REFS
test "$status" = 17
