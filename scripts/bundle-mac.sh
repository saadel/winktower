#!/usr/bin/env bash
# Build Agent Tower (Rune menu-bar app) in release mode and wrap it in a .app bundle, which
# macOS needs for notifications. Output: apps/bar/target/release/Agent Tower.app
set -euo pipefail
cd "$(dirname "$0")/../apps/bar"

cargo build --release
APP="target/release/Agent Tower.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/agent-tower-bar "$APP/Contents/MacOS/agent-tower-bar"
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Agent Tower</string>
  <key>CFBundleDisplayName</key><string>Agent Tower</string>
  <key>CFBundleIdentifier</key><string>dev.agenttower.bar</string>
  <key>CFBundleExecutable</key><string>agent-tower-bar</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# Ad-hoc signature so the notification center accepts the bundle.
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "built: $(pwd)/$APP"
