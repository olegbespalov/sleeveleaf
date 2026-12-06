#!/usr/bin/env python3
"""Regenerate the desktop PNG and Android vectors from the original artwork."""

from pathlib import Path
import shutil
import subprocess
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
SVG = ROOT / "assets/brand/sleeveleaf.svg"
RES = ROOT / "android/app/src/main/res"
SVG_NS = "{http://www.w3.org/2000/svg}"
ANDROID_NS = "http://schemas.android.com/apk/res/android"
GENERATED = "<!-- Generated from assets/brand/sleeveleaf.svg. -->"


def write_resource(relative_path, body):
    path = RES / relative_path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f'<?xml version="1.0" encoding="utf-8"?>\n{GENERATED}\n{body}\n', encoding="utf-8")


def vector(name, size, paths, *, adaptive=False, monochrome=False):
    lines = [
        f'<vector xmlns:android="{ANDROID_NS}"',
        f'    android:width="{size}dp" android:height="{size}dp"',
        f'    android:viewportWidth="{size}" android:viewportHeight="{size}">',
    ]
    if adaptive:
        # Keep the mark inside the centered 66dp safe circle on the 108dp layer.
        lines.append('    <group android:scaleX="0.73" android:scaleY="0.73"'
                     ' android:translateX="18.96" android:translateY="18.96">')
    indent = "        " if adaptive else "    "
    for path in paths:
        ink = "#FFFFFF" if monochrome else path.attrib["fill"]
        lines.append(f'{indent}<path android:fillColor="{ink}" android:pathData="{path.attrib["d"]}"/>')
    if adaptive:
        lines.append("    </group>")
    lines.append("</vector>")
    write_resource(f"drawable/{name}.xml", "\n".join(lines))


def main():
    source = ET.parse(SVG).getroot()
    groups = {g.attrib["id"]: list(g) for g in source.findall(f"{SVG_NS}g")}
    rasterizer = shutil.which("magick") or shutil.which("convert")
    if not rasterizer:
        raise SystemExit("Install ImageMagick to regenerate the desktop PNG.")
    subprocess.run(
        [rasterizer, "-background", "none", "-density", "384", str(SVG),
         "-resize", "256x256", "-strip", f"PNG32:{SVG.with_suffix('.png')}"],
        check=True,
    )
    vector("sleeveleaf_brand", 96, groups["badge"] + groups["mark"])
    vector("sleeveleaf_foreground", 108, groups["mark"], adaptive=True)
    vector("sleeveleaf_monochrome", 108, groups["mark"], adaptive=True, monochrome=True)

    ink = groups["badge"][-1].attrib["fill"]
    write_resource("values/sleeveleaf_brand.xml",
                   f'<resources>\n    <color name="sleeveleaf_icon_background">{ink}</color>\n</resources>')


if __name__ == "__main__":
    main()
