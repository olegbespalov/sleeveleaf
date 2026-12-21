"""Exercise the release gate without contacting or mutating GitHub."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ATTACH = Path(__file__).with_name("attach-release.sh").resolve()
TARGETS = (
    "x86_64-unknown-linux-gnu.AppImage",
    "x86_64-pc-windows-msvc.zip",
    "aarch64-apple-darwin.zip",
    "x86_64-apple-darwin.zip",
    "android.apk",
)
FAKE_GH = """#!/usr/bin/env python3
import json
import os
from pathlib import Path
import sys

command = sys.argv[2]
if command == "view":
    release = Path("release.json")
    if release.exists():
        print(release.read_text())
    else:
        sys.exit(os.environ.get("FAKE_GH_ERROR", "release not found"))
else:
    Path("mutation.json").write_text(json.dumps(sys.argv[2:]))
    files = [Path(arg) for arg in sys.argv[4:] if arg.startswith("dist/")]
    assets = [{"name": file.name, "size": file.stat().st_size, "state": "uploaded"}
              for file in files if file.name != os.environ.get("FAKE_GH_DROP")]
    Path("release.json").write_text(json.dumps({"isDraft": True, "assets": assets}))
"""


class ReleaseGateTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        gh = self.root / "gh"
        gh.write_text(FAKE_GH)
        gh.chmod(0o755)
        (self.root / "dist").mkdir()
        self.mutation = self.root / "mutation.json"
        self.release = self.root / "release.json"

    def packages(self, tag="v0.1.0"):
        files = [self.root / "dist" / f"sleeveleaf-{tag}-{target}" for target in TARGETS]
        for file in files:
            file.write_bytes(b"package")
        return files

    def attach(self, tag="v0.1.0", **env):
        return subprocess.run(
            ["bash", str(ATTACH), tag, "dist"],
            cwd=self.root,
            env={**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}", **env},
            capture_output=True,
            text=True,
            timeout=10,
        )

    def test_creates_prerelease_draft_with_all_packages(self):
        tag = "v0.2.0-beta.1"
        packages = self.packages(tag)
        result = self.attach(tag)
        self.assertEqual(result.returncode, 0, result.stderr)
        command = json.loads(self.mutation.read_text())
        self.assertEqual(command[:2], ["create", tag])
        self.assertIn("--draft", command)
        self.assertIn("--verify-tag", command)
        self.assertIn("--prerelease", command)
        self.assertEqual(
            {arg for arg in command if arg.startswith("dist/")},
            {f"dist/{file.name}" for file in packages},
        )

    def test_incomplete_build_never_changes_release(self):
        missing = self.packages()[0]
        missing.write_bytes(b"")
        result = self.attach()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(missing.name, result.stderr)
        self.assertFalse(self.mutation.exists())

    def test_missing_windows_zip_blocks_draft_creation(self):
        self.packages()
        windows = self.root / "dist/sleeveleaf-v0.1.0-x86_64-pc-windows-msvc.zip"
        windows.unlink()
        result = self.attach()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(windows.name, result.stderr)
        self.assertFalse(self.mutation.exists())

    def test_unsigned_apk_cannot_replace_the_release_apk(self):
        self.packages()
        apk = self.root / "dist/sleeveleaf-v0.1.0-android.apk"
        apk.rename(apk.with_name("app-release-unsigned.apk"))
        result = self.attach()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(apk.name, result.stderr)
        self.assertFalse(self.mutation.exists())

    def test_rerun_updates_draft_and_detects_a_missing_upload(self):
        self.packages()
        missing = "sleeveleaf-v0.1.0-android.apk"
        self.release.write_text(json.dumps({"isDraft": True, "assets": []}))
        result = self.attach(FAKE_GH_DROP=missing)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(missing, result.stderr)
        command = json.loads(self.mutation.read_text())
        self.assertEqual(command[:2], ["upload", "v0.1.0"])
        self.assertIn("--clobber", command)

    def test_published_release_is_checked_but_never_changed(self):
        assets = [
            {"name": file.name, "state": "uploaded", "size": file.stat().st_size}
            for file in self.packages()
        ]
        self.release.write_text(json.dumps({"isDraft": False, "assets": assets}))
        result = self.attach()
        self.assertEqual(result.returncode, 0, result.stderr)

        assets[-1]["state"] = "starter"
        self.release.write_text(json.dumps({"isDraft": False, "assets": assets}))
        result = self.attach()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(assets[-1]["name"], result.stderr)
        self.assertFalse(self.mutation.exists())

    def test_github_errors_are_not_treated_as_missing_releases(self):
        self.packages()
        result = self.attach(FAKE_GH_ERROR="HTTP 403")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTP 403", result.stderr)
        self.assertFalse(self.mutation.exists())


if __name__ == "__main__":
    unittest.main()
