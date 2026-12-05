#!/bin/sh
# Builds dist/AnalixyCrawler-<version>-macos-universal.dmg.
# SIGN_IDENTITY="Developer ID Application: ..." and NOTARY_PROFILE=<notarytool profile> are optional;
# without them the app is ad-hoc signed and Gatekeeper warns on other Macs.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked --target "$target"
done

STAGE=target/package-macos
APP="$STAGE/Analixy Crawler.app"
rm -rf "$STAGE"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" dist
lipo -create target/aarch64-apple-darwin/release/analixy-crawler target/x86_64-apple-darwin/release/analixy-crawler \
    -output "$APP/Contents/MacOS/analixy-crawler"
python3 packaging/licenses.py
cp packaging/AppIcon.icns LICENSE target/THIRD_PARTY_LICENSES.txt "$APP/Contents/Resources/"
sed "s/@VERSION@/$VERSION/g" packaging/Info.plist > "$APP/Contents/Info.plist"

IDENTITY=${SIGN_IDENTITY:--}
if [ "$IDENTITY" = "-" ]; then
    codesign --force --sign - "$APP"
else
    codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
fi

ln -s /Applications "$STAGE/Applications"
DMG="dist/AnalixyCrawler-$VERSION-macos-universal.dmg"
hdiutil create -volname "Analixy Crawler" -srcfolder "$STAGE" -format UDZO -ov "$DMG"
if [ "$IDENTITY" != "-" ]; then
    codesign --force --timestamp --sign "$IDENTITY" "$DMG"
fi
if [ -n "${NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" \
        ${NOTARY_KEYCHAIN:+--keychain "$NOTARY_KEYCHAIN"} --wait
    xcrun stapler staple "$DMG"
fi
echo "Created $DMG"
