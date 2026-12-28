#!/bin/bash
# Install the newest Kubbur from GitHub, or update to it:
#   curl -fsSL https://raw.githubusercontent.com/bjornelvar/kubbur/main/scripts/install.sh | bash
set -euo pipefail
fail() { echo "Kubbur: $*" >&2; exit 1; }

# In a function, so that half a download of this script does nothing.
main() {
  [[ $(uname) == Darwin ]] || fail "this is a Mac app."
  [[ $(sw_vers -productVersion | cut -d. -f1) -ge 12 ]] || fail "this needs macOS 12 or later."
  # Without admin rights there is still your own Applications folder.
  local to=/Applications
  [[ -w $to ]] || to=$HOME/Applications
  mkdir -p "$to"
  # Unpacked next to the old one first, so a failed download does not leave you with none.
  new=$(mktemp -d "$to/.Kubbur.XXXXXX")
  trap 'rm -rf "$new"' EXIT
  echo "Downloading Kubbur..."
  curl -fsSL https://github.com/bjornelvar/kubbur/releases/latest/download/Kubbur.tar.gz | tar -xz -C "$new" ||
    fail "the download failed. Nothing was changed."
  codesign --verify --strict "$new/Kubbur.app" || fail "the download is damaged. Nothing was changed."
  rm -rf "$to/Kubbur.app"
  mv "$new/Kubbur.app" "$to/Kubbur.app"
  echo "Installed $to/Kubbur.app. If Kubbur is open, quit it to get the new one."
}
main
