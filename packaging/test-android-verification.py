"""Resolve the build classpath from scratch, then reject a bad plugin checksum."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET


android = Path(__file__).resolve().parents[1] / "android"
with tempfile.TemporaryDirectory() as directory:
    project = Path(directory)
    shutil.copytree(android / "gradle", project / "gradle")
    for filename in ("gradlew", "settings.gradle.kts", "build.gradle.kts", "gradle.properties"):
        shutil.copy2(android / filename, project)
    (project / "app").mkdir()
    shutil.copy2(android / "app/build.gradle.kts", project / "app")

    # A warm cache can skip parent POMs and imported BOMs needed by a new runner.
    env = dict(os.environ, GRADLE_USER_HOME=str(project / "gradle-home"))
    subprocess.run(
        ["./gradlew", "--no-daemon", ":app:verifyDeviceTestDependencies"],
        cwd=project, env=env, check=True,
    )

    path = project / "gradle/verification-metadata.xml"
    tree = ET.parse(path)
    ns = "https://schema.gradle.org/dependency-verification"
    ET.register_namespace("", ns)
    plugin = tree.find(".//{*}component[@group='com.android.tools.build'][@name='gradle']")
    jar = f"gradle-{plugin.attrib['version']}.jar"
    checksum = plugin.find(f"{{*}}artifact[@name='{jar}']/{{*}}sha256")
    checksum.set("value", "0" * 64)
    tree.write(path, encoding="utf-8", xml_declaration=True)

    result = subprocess.run(
        ["./gradlew", "--offline", "--no-daemon", "help"],
        cwd=project, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    if result.returncode == 0 or "Dependency verification failed" not in result.stdout or jar not in result.stdout:
        raise SystemExit(f"Expected a checksum rejection for {jar}\n{result.stdout}")
    print(f"Gradle rejected the incorrect checksum for {jar}")
