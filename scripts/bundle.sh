#!/bin/bash
# Build Kubbur.app and, with --install, copy it to /Applications. Run on the Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The build number counts commits, so every commit is a new build. A + after the commit means
# there were changes on top that are not committed.
build=$(git rev-list --count HEAD)
commit=$(git describe --always --exclude '*' --dirty=+)
export KUBBUR_VERSION="$version build $build ($(git rev-parse --abbrev-ref HEAD) $commit)"
cargo build --release
app=dist/Kubbur.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "${CARGO_TARGET_DIR:-target}/release/kubbur" "$app/Contents/MacOS/"
cp -R assets/fonts "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Kubbur</string>
  <key>CFBundleIdentifier</key><string>dev.bjossi.kubbur</string>
  <key>CFBundleExecutable</key><string>kubbur</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build</string>
  <key>ATSApplicationFontsPath</key><string>fonts</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PLIST
# The hardened runtime keeps other programs from loading their code into the app (DYLD_INSERT_LIBRARIES)
# and so using what macOS lets it do.
codesign --force --options runtime --sign - "$app"
echo "Built $app, $KUBBUR_VERSION"
if [[ "${1:-}" == --install ]]; then
  rm -rf /Applications/Kubbur.app
  cp -R "$app" /Applications/
  echo "Installed /Applications/Kubbur.app"
fi
