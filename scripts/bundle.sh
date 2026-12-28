#!/bin/bash
# Build Kubbur.app and, with --install, copy it to /Applications. Run on the Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=dist/Kubbur.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "${CARGO_TARGET_DIR:-target}/release/kubbur" "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Kubbur</string>
  <key>CFBundleIdentifier</key><string>dev.bjossi.kubbur</string>
  <key>CFBundleExecutable</key><string>kubbur</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app"
echo "Built $app"
if [[ "${1:-}" == --install ]]; then
  rm -rf /Applications/Kubbur.app
  cp -R "$app" /Applications/
  echo "Installed /Applications/Kubbur.app"
fi
