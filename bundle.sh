#!/bin/bash
# Builds dist/Backboard.app with the Liquid Glass icon (assets/Backboard.icon).
# PROFILE=debug ./bundle.sh packages the existing debug build (fast); the default is a release build.
set -e
cd "$(dirname "$0")"
PROFILE="${PROFILE:-release}"
if [ "$PROFILE" = release ]; then cargo build --release; else cargo build; fi

APP="dist/Backboard.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/$PROFILE/backboard" "$APP/Contents/MacOS/Backboard"
# actool turns the .icon into Assets.car (light, dark, tinted, clear) plus a legacy Backboard.icns.
xcrun actool --compile "$APP/Contents/Resources" --platform macosx --minimum-deployment-target 13.0 \
  --app-icon Backboard --output-partial-info-plist "target/backboard-icon.plist" assets/Backboard.icon >/dev/null

VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Backboard</string>
  <key>CFBundleIdentifier</key><string>br.com.zesmoi.backboard</string>
  <key>CFBundleName</key><string>Backboard</string>
  <key>CFBundleDisplayName</key><string>Backboard</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleIconFile</key><string>Backboard</string>
  <key>CFBundleIconName</key><string>Backboard</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict></plist>
EOF
codesign --force --sign - --timestamp=none "$APP"
# Make Finder and the Dock pick up the icon of a rebuilt bundle at the same path.
touch "$APP"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true
echo "Built $(pwd)/$APP ($PROFILE)"
