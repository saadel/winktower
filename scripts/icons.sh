#!/usr/bin/env bash
# Regenerate icon assets from the SVG sources in apps/bar/assets.
# Needs rsvg-convert (brew install librsvg), python3 with Pillow, and iconutil (macOS).
set -euo pipefail
cd "$(dirname "$0")/../apps/bar/assets"
tmp=$(mktemp -d)
# The robot's other faces: the same glyph with different eyes.
python3 - <<'PY'
s = open("tower-glyph.svg").read()
left = "M4.35 6.85a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0Z"
wink = "M8.4 7.35a1.75 1.75 0 0 1 3.5 0a.5 .5 0 0 1 -1 0a.75 .75 0 0 0 -1.5 0a.5 .5 0 0 1 -1 0Z"
assert left in s and wink in s
open("tower-awake.svg", "w").write(s.replace(wink, left.replace("M4.35", "M8.85")))
open("tower-asleep.svg", "w").write(s.replace(left, "M4.4 6.9H7V7.7H4.4Z").replace(wink, "M9 6.9H11.6V7.7H9Z"))
PY
for face in glyph awake; do
rsvg-convert -w 36 -h 36 tower-$face.svg -o "$tmp/tray.png"
python3 - "$tmp/tray.png" tray-$face.rgba <<'PY'
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGBA")
out = Image.new("RGBA", im.size, (0, 0, 0, 0))
out.putalpha(im.getchannel("A"))
open(sys.argv[2], "wb").write(out.tobytes())
PY
done
mkdir -p "$tmp/AppIcon.iconset"
for sz in 16 32 128 256 512; do
  rsvg-convert -w $sz -h $sz AppIcon.svg -o "$tmp/AppIcon.iconset/icon_${sz}x${sz}.png"
  rsvg-convert -w $((sz * 2)) -h $((sz * 2)) AppIcon.svg -o "$tmp/AppIcon.iconset/icon_${sz}x${sz}@2x.png"
done
iconutil -c icns "$tmp/AppIcon.iconset" -o AppIcon.icns
rm -rf "$tmp"
echo "wrote tray-*.rgba, tower-awake.svg, tower-asleep.svg and AppIcon.icns"
