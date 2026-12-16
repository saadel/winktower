#!/usr/bin/env bash
# Signed, notarized download: Winktower-<arch>.zip in apps/bar/target/release.
# Needs a "Developer ID Application" certificate, and once:
#   xcrun notarytool store-credentials winktower
# Then: SIGN_AS="Developer ID Application: <name> (<team>)" scripts/release-mac.sh
set -euo pipefail
: "${SIGN_AS:?set SIGN_AS to your Developer ID Application certificate}"
cd "$(dirname "$0")/.."
scripts/bundle-mac.sh
cd apps/bar/target/release
ZIP="Winktower-$(uname -m).zip"
pack() { rm -f "$ZIP"; ditto -c -k --keepParent Winktower.app "$ZIP"; }
pack
xcrun notarytool submit "$ZIP" --keychain-profile winktower --wait
xcrun stapler staple Winktower.app
pack
spctl --assess --type execute --verbose Winktower.app
shasum -a 256 "$ZIP"
