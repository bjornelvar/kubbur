#!/bin/bash
# Pictures of the built app on the Mac, one per theme, to look at: dist/look-THEME.png.
# Uses a home folder of its own. The terminal this runs in needs the Screen Recording permission.
# Run scripts/bundle.sh first.
set -euo pipefail
cd "$(dirname "$0")/.."
app=$PWD/dist/Kubbur.app/Contents/MacOS/kubbur

if [[ "${1:-}" == --sample ]]; then
  printf '\e[1mbold\e[0m \e[3mitalic\e[0m \e[1;3mboth\e[0m \e[2mdim\e[0m \e[4munderline\e[0m \e[9mstruck\e[0m \e[7minverse\e[0m\n'
  for base in 30 90; do
    for i in {0..7}; do printf '\e[%dm%-9s' $((base + i)) "$((base + i))"; done
    printf '\e[0m\n'
  done
  printf 'þæðö ÞÆÐÖ áéíóúý  日本  🎉 🐳  ▁▂▃▄▅▆▇█ ░▒▓\n'
  printf '\xee\x97\xbf src  \xf3\xb0\x8a\xa2 .gitignore  \xee\x9a\x8b Cargo.toml  \xee\x82\xa0 main  \xee\x82\xb0\n'
  printf '┌──────┬──────┐\n│ one  │ two  │\n└──────┴──────┘\n'
  exit
fi

[[ -x $app ]] || { echo "look.sh: run scripts/bundle.sh first." >&2; exit 1; }
work=$(mktemp -d)
pids=()
trap 'kill "${pids[@]}" 2>/dev/null; wait "${pids[@]}" 2>/dev/null; rm -rf "$work"' EXIT
cat > "$work/window.swift" <<'SWIFT'
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
for window in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
where window["kCGWindowOwnerPID"] as? Int == pid && window["kCGWindowLayer"] as? Int == 0 {
    print(window["kCGWindowNumber"]!)
    break
}
SWIFT
swiftc -o "$work/window" "$work/window.swift"

picture() {
  local theme=$1 pid=$2 id=""
  for _ in {1..50}; do
    id=$("$work/window" "$pid")
    [[ -n $id ]] && break
    sleep 0.2
  done
  sleep 3
  screencapture -x -o -l "$id" "dist/look-$theme.png" && echo "dist/look-$theme.png"
}

waits=()
for theme in kubbur light tokyo-night gruvbox-dark; do
  home=$work/$theme
  mkdir -p "$home/.config/kubbur/launch"
  printf "PS1='%%F{blue}%%1~%%f %%# '\n" > "$home/.zshrc"
  cat > "$home/.config/kubbur/config.toml" <<TOML
theme = "$theme"
[shell]
program = "/usr/bin/env"
args = ["HOME=$home", "zsh", "-i"]
TOML
  printf '[[window]]\n[[window.tab]]\ndir = "%s"\nrun = ["%s --sample", "false", "sleep 1"]\n' "$home" "$PWD/scripts/look.sh" > "$home/.config/kubbur/launch/look.toml"
  env -u XDG_CONFIG_HOME HOME="$home" "$app" --launch look 2>"$home/log" &
  pids+=($!)
  picture "$theme" $! &
  waits+=($!)
done
wait "${waits[@]}"
