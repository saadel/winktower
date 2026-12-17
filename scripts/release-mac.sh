#!/usr/bin/env bash
# Sign, notarize and staple the app that scripts/bundle-mac.sh built. Builds nothing, so CI can
# keep the certificate away from build code. Needs a "Developer ID Application" certificate in
# SIGN_AS and an App Store Connect API key: NOTARY_KEY (.p8 path), NOTARY_KEY_ID, NOTARY_ISSUER.
set -euo pipefail
: "${SIGN_AS:?}" "${NOTARY_KEY:?}" "${NOTARY_KEY_ID:?}" "${NOTARY_ISSUER:?}"
cd "$(dirname "$0")/../apps/bar/target/release"
codesign --force --options runtime --timestamp --sign "$SIGN_AS" Winktower.app
ditto -c -k --keepParent Winktower.app notarize.zip
xcrun notarytool submit notarize.zip --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" --wait
rm notarize.zip
xcrun stapler staple Winktower.app
spctl --assess --type execute --verbose Winktower.app
