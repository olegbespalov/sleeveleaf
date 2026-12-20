"""Reject empty instrumentation runs and missing offline test suites."""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path


def check(directory):
    suites = set()
    passed = 0
    for report in directory.glob("TEST-*.xml"):
        for case in ET.parse(report).iter("testcase"):
            if case.find("skipped") is not None:
                continue
            if case.find("error") is not None or case.find("failure") is not None:
                raise SystemExit(f"Device test failed: {case.get('name')}")
            suites.add(case.attrib["classname"].split(".")[-1])
            passed += 1
    required = {"DeviceTest", "CollectionEditorUiTest", "CollectionEditsDeviceTest", "CollectionSnapshotDeviceTest"}
    if missing := required - suites:
        raise SystemExit(f"Missing Android coverage: {sorted(missing)}")
    print(f"{passed} device tests passed across {len(suites)} suites")
    logs = list(directory.glob("*/logcat-*largeOfflineCollections*.txt"))
    logs.extend(directory.glob("*/logcat-*bundledOcrReads*.txt"))
    for log in logs:
        for line in log.read_text(errors="replace").splitlines():
            if "SleeveleafPerf:" in line:
                print(line.split("SleeveleafPerf:", 1)[1].strip())


if __name__ == "__main__":
    check(Path(sys.argv[1]))
