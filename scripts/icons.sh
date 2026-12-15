#!/usr/bin/env bash
# Regenerate icon assets from the SVG sources in apps/bar/assets.
# Needs rsvg-convert (brew install librsvg), python3 with Pillow, and iconutil (macOS).
set -euo pipefail
cd "$(dirname "$0")/../apps/bar/assets"
tmp=$(mktemp -d)
rsvg-convert -w 36 -h 36 tower-glyph.svg -o "$tmp/tray.png"
python3 - "$tmp/tray.png" tray-36.rgba <<'PY'
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGBA")
out = Image.new("RGBA", im.size, (0, 0, 0, 0))
out.putalpha(im.getchannel("A"))
open(sys.argv[2], "wb").write(out.tobytes())
PY
mkdir -p "$tmp/AppIcon.iconset"
for sz in 16 32 128 256 512; do
  rsvg-convert -w $sz -h $sz AppIcon.svg -o "$tmp/AppIcon.iconset/icon_${sz}x${sz}.png"
  rsvg-convert -w $((sz * 2)) -h $((sz * 2)) AppIcon.svg -o "$tmp/AppIcon.iconset/icon_${sz}x${sz}@2x.png"
done
iconutil -c icns "$tmp/AppIcon.iconset" -o AppIcon.icns
rm -rf "$tmp"
echo "wrote tray-36.rgba and AppIcon.icns"
