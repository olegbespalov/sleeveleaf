"""Launch the packaged binary from another directory without opening a GUI."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    version, executable = sys.argv[1:]
    initialize = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "package-smoke", "version": "1"},
        },
    }
    with tempfile.TemporaryDirectory() as isolated:
        reply = subprocess.run(
            [str(Path(executable).resolve()), "--mcp"],
            cwd=isolated,
            env={**os.environ, "XDG_DATA_HOME": isolated},
            input=json.dumps(initialize) + "\n",
            stdout=subprocess.PIPE,
            text=True,
            check=True,
            timeout=30,
        ).stdout
    info = json.loads(reply)["result"]["serverInfo"]
    if (info.get("name"), info.get("version")) != ("sleeveleaf", version):
        sys.exit(f"Unexpected package identity: {info!r}")
    print(f"Verified Sleeveleaf {version} starts from the package.")


if __name__ == "__main__":
    main()
