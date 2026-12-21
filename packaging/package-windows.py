"""Build a standalone Windows ZIP and test the extracted executable."""

from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


def main():
    version, binary, output = sys.argv[1:]
    with ZipFile(output, "w", compression=ZIP_DEFLATED) as archive:
        archive.write(binary, "sleeveleaf.exe")
        archive.write("LICENSE", "LICENSE")
        archive.write("assets/fonts/alegreya/OFL.txt", "Alegreya-OFL.txt")
        archive.write("assets/octicons/LICENSE", "Octicons-LICENSE.txt")

    with tempfile.TemporaryDirectory() as unpacked:
        with ZipFile(output) as archive:
            archive.extractall(unpacked)
        for name in ("LICENSE", "Alegreya-OFL.txt", "Octicons-LICENSE.txt"):
            if not (Path(unpacked) / name).stat().st_size:
                sys.exit(f"Empty license file in Windows ZIP: {name}")
        smoke = Path(__file__).with_name("smoke.py")
        executable = Path(unpacked) / "sleeveleaf.exe"
        subprocess.run([sys.executable, smoke, version, executable], check=True)


if __name__ == "__main__":
    main()
