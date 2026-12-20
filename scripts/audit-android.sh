#!/usr/bin/env bash
# Run from the repository root with the verified OSV-Scanner executable.
set -euo pipefail

scanner=$1
"$scanner" scan source --lockfile=android/app/gradle.lockfile

# Verification metadata also includes Gradle plugins, tooling and test libraries.
# Report advisories for that wider set separately from the APK's dependency gate.
"$scanner" scan source --lockfile=android/gradle/verification-metadata.xml || {
    status=$?
    if [[ $status != 1 ]]; then
        exit "$status"
    fi
    echo "::warning::OSV found Android build or test dependency advisories. Review the report above."
}
