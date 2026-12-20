#!/usr/bin/env bash
# Exercise the CI exit policy without depending on live vulnerability reports.
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/scanner" <<'SCANNER'
#!/usr/bin/env bash
case "$*" in
    "scan source --lockfile=android/app/gradle.lockfile") exit "$APK" ;;
    "scan source --lockfile=android/gradle/verification-metadata.xml") exit "$TOOLS" ;;
    *) exit 99 ;;
esac
SCANNER
chmod +x "$work/scanner"

check_audit() {
    local status=0
    APK=$1 TOOLS=$2 bash scripts/audit-android.sh "$work/scanner" > "$work/report" || status=$?
    [[ $status == "$3" ]]
}
check_audit 0 0 0
[[ ! -s "$work/report" ]]
check_audit 0 1 0
grep -q '^::warning::' "$work/report"
check_audit 1 0 1
check_audit 127 0 127
check_audit 0 127 127
