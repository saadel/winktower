#!/usr/bin/env bash
# Regenerate apps/mobile/assets from AppIcon.svg and tower-glyph.svg in apps/bar/assets.
# Needs rsvg-convert (brew install librsvg) and python3 with Pillow.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/apps/mobile/assets"
tmp=$(mktemp -d)
python3 - "$root/apps/bar/assets/AppIcon.svg" "$tmp" <<'PY'
import sys
src, tmp = open(sys.argv[1]).read(), sys.argv[2]
tile = 'viewBox="0 0 1024 1024"'
lines = src.splitlines()
# iOS masks the corners itself: full-bleed square, no border.
ios = "\n".join(l for l in lines if 'stroke-opacity="0.08"' not in l)
ios = ios.replace(tile, 'viewBox="100 100 824 824"').replace('rx="185"', 'rx="0"')
# Android/splash: tower only, inside the adaptive icon's 66% safe circle.
tower = "\n".join(l for l in lines if 'fill="url(#bg)"' not in l
                  and 'stroke-opacity="0.08"' not in l)
tower = tower.replace(tile, 'viewBox="-38 -56 1100 1100"')
open(f"{tmp}/icon.svg", "w").write(ios)
open(f"{tmp}/tower.svg", "w").write(tower)
PY
rsvg-convert -w 1024 -h 1024 -b '#0D1124' "$tmp/icon.svg" -o "$out/icon.png"
rsvg-convert -w 1024 -h 1024 "$tmp/tower.svg" -o "$out/android-icon-foreground.png"
cp "$out/android-icon-foreground.png" "$out/splash-icon.png"
# Themed Android icons: the glyph, placed like the tower.
sed 's/viewBox="0 0 16 16"/viewBox="-5.75 -6.1 27.5 27.5"/' "$root/apps/bar/assets/tower-glyph.svg" > "$tmp/mono.svg"
rsvg-convert -w 1024 -h 1024 "$tmp/mono.svg" -o "$tmp/mono.png"
python3 - "$out" "$tmp/mono.png" <<'PY'
import sys
from PIL import Image
d = sys.argv[1]
fg = Image.open(sys.argv[2]).convert("RGBA")
mono = Image.new("RGBA", fg.size, (255, 255, 255, 0))
mono.putalpha(fg.getchannel("A"))
mono.save(f"{d}/android-icon-monochrome.png")
Image.new("RGB", (1024, 1024), (0x0D, 0x11, 0x24)).save(f"{d}/android-icon-background.png")
# App Store rejects icons with an alpha channel.
Image.open(f"{d}/icon.png").convert("RGB").save(f"{d}/icon.png")
PY
rm -rf "$tmp"
echo "wrote $out"
