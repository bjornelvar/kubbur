#!/bin/bash
# Build Kubbur.app and, with --install, copy it to /Applications. Run on the Mac.
# With --release: for both kinds of Mac, packed as dist/Kubbur.tar.gz for GitHub.
set -euo pipefail
cd "$(dirname "$0")/.."
fail() { echo "bundle.sh: $*" >&2; exit 1; }
[[ $(uname) == Darwin ]] || fail "this builds the Mac app, so run it on a Mac."
# rustup puts cargo here, but only shells opened after that know.
PATH="$PATH:$HOME/.cargo/bin"
xcode-select -p >/dev/null 2>&1 || fail "the Xcode command line tools are missing. Run: xcode-select --install"
command -v cargo >/dev/null || fail "Rust is missing. Get it from https://rustup.rs and run this again."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The build number counts commits, so every commit is a new build. A + after the commit means
# there were changes on top that are not committed.
if [[ -e .git ]]; then
  build=$(git rev-list --count HEAD)
  commit=$(git describe --always --exclude '*' --dirty=+)
  export KUBBUR_VERSION="$version build $build ($(git rev-parse --abbrev-ref HEAD) $commit)"
else
  # Downloaded as a zip.
  build=0
  export KUBBUR_VERSION="$version"
fi
# --locked: stops if Cargo.lock does not say the same as Cargo.toml.
target=${CARGO_TARGET_DIR:-target}
if [[ "${1:-}" == --release ]]; then
  # Without the paths of the Mac it was built on.
  RUSTFLAGS="--remap-path-prefix=$HOME=~" cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
else
  cargo build --release --locked
fi
app=dist/Kubbur.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if [[ "${1:-}" == --release ]]; then
  lipo -create -output "$app/Contents/MacOS/kubbur" "$target"/{aarch64,x86_64}-apple-darwin/release/kubbur
else
  cp "$target/release/kubbur" "$app/Contents/MacOS/"
fi
cp -R assets/fonts assets/Kubbur.icns LICENSE docs/CREDITS.md docs/LICENSE-APACHE "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Kubbur</string>
  <key>CFBundleIdentifier</key><string>dev.bjossi.kubbur</string>
  <key>CFBundleExecutable</key><string>kubbur</string>
  <key>CFBundleIconFile</key><string>Kubbur</string>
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
if [[ "${1:-}" == --release ]]; then
  COPYFILE_DISABLE=1 tar -czf dist/Kubbur.tar.gz -C dist Kubbur.app
  echo "Packed dist/Kubbur.tar.gz"
elif [[ "${1:-}" == --install ]]; then
  # Without admin rights there is still your own Applications folder.
  to=/Applications
  [[ -w $to ]] || to=$HOME/Applications
  mkdir -p "$to"
  # Copied next to the old one first, so a full disk does not leave you with none.
  rm -rf "$to/.Kubbur.new"
  cp -R "$app" "$to/.Kubbur.new"
  rm -rf "$to/Kubbur.app"
  mv "$to/.Kubbur.new" "$to/Kubbur.app"
  echo "Installed $to/Kubbur.app. If Kubbur is open, quit it to get the new one."
fi
