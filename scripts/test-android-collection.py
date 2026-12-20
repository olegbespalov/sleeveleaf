"""Run the optional two-way LAN test on AgentPhone using disposable data."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
TEST = "io.sleeveleaf.collection.CollectionLanDeviceTest"


def prepare(directory):
    """Keep Gradle's test install and uninstall away from the real scanner."""
    android = directory / "android"
    shutil.copytree(
        ROOT / "android", android,
        ignore=shutil.ignore_patterns("build", ".gradle", ".kotlin", "local.properties"),
    )
    shutil.copytree(ROOT / "fixtures", directory / "fixtures")
    shutil.copyfile(ROOT / "LICENSE", directory / "LICENSE")
    config = android / "app/build.gradle.kts"
    source = config.read_text()
    original = 'applicationId = "io.sleeveleaf.scanner"'
    if source.count(original) != 1:
        raise RuntimeError("Could not isolate the test application ID")
    # Only the disposable project reads the short-lived codes. Do not pass
    # credentials on the command line or add them to the application assets.
    injected = '''applicationId = "io.sleeveleaf.collectiontest"
        val fixture = rootProject.file("../config.json")
        if (fixture.isFile) {
            testInstrumentationRunnerArguments["collectionFixture"] =
                Base64.getUrlEncoder().encodeToString(fixture.readBytes())
        }'''
    config.write_text("import java.util.Base64\n\n" + source.replace(original, injected))
    subprocess.run(["./gradlew", "assembleDebug", "assembleDebugAndroidTest"], cwd=android, check=True)
    return android


def run_test(android, directory):
    subprocess.run(["cargo", "test", "--locked", "--lib", "--no-run"], cwd=ROOT, check=True)
    server = subprocess.Popen(
        ["cargo", "test", "--locked", "--lib", "agentphone_collection_fixture", "--", "--ignored"],
        cwd=ROOT,
        env={**os.environ, "SLEEVELEAF_PAIR_TEST_DIR": str(directory)},
    )
    try:
        config = directory / "config.json"
        deadline = time.monotonic() + 60
        while not config.exists():
            if server.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError("Desktop fixture did not start")
            time.sleep(0.1)
        subprocess.run(
            ["./gradlew", "connectedDebugAndroidTest",
             f"-Pandroid.testInstrumentationRunnerArguments.class={TEST}"],
            cwd=android,
            check=True,
        )
        results = android / "app/build/outputs/androidTest-results/connected/debug"
        cases = [case for report in results.glob("TEST-*.xml")
                 for case in ET.parse(report).iter("testcase") if case.get("classname") == TEST]
        if len(cases) != 1 or cases[0].find("skipped") is not None:
            raise RuntimeError("AgentPhone did not run the LAN test")
        (directory / "test-complete").touch()
        if server.wait(timeout=15):
            raise RuntimeError("Desktop inventory or Activity verification failed")
        for log in results.glob("*/logcat-*CollectionLan*"):
            for line in log.read_text(errors="replace").splitlines():
                if "SleeveleafTest:" in line:
                    print(line.split("SleeveleafTest:")[-1].strip())
    finally:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=10)


if __name__ == "__main__":
    if not os.environ.get("ANDROID_SERIAL", "").startswith("emulator-"):
        raise SystemExit("Set ANDROID_SERIAL to the running AgentPhone emulator")
    with tempfile.TemporaryDirectory(prefix="sleeveleaf-test-") as temp:
        path = Path(temp)
        run_test(prepare(path), path)
