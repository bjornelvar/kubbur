#!/bin/bash
# Drives the app on a Mac: types, opens tabs, quits, and says what came of it. For GitHub's Macs: it
# uses the keyboard, the mouse and the clipboard of whoever is logged in. Pictures go to dist/try.
#   scripts/try.sh [APP]     of a debug build otherwise
set -uo pipefail
[[ -n ${CI:-} ]] || { echo "try.sh: it takes over the keyboard and mouse. If you want that: CI=1 scripts/try.sh" >&2; exit 1; }
cd "$(dirname "$0")/.."
work=$(mktemp -d) out=$PWD/dist/try
mkdir -p "$out"
app=${1:-target/debug/kubbur}
swiftc -o "$work/try" scripts/try.swift || exit 1
try() { "$work/try" "$@"; }
printf "PS1='%%1~ %%# '\n" > "$work/.zshrc"
mkdir -p "$work/.config/kubbur"
cat > "$work/.config/kubbur/config.toml" <<TOML
[shell]
program = "/bin/zsh"
args = ["-i"]
TOML
fail=0
# WHAT EXPECTED GOT
is() { if [[ "$2" == "$3" ]]; then echo "ok    $1"; else echo "FAIL  $1: expected '$2', got '$3'"; fail=1; fi; }
# FILE EXPECTED: what a command typed into the shell wrote
wrote() { is "$1" "$2" "$(cat "$work/$1" 2>/dev/null)"; }
start() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME -u ZDOTDIR HOME="$work" W="$work" "$app" >>"$work/log" 2>&1 & pid=$!; sleep "${1:-5}"; }
running() { kill -0 $pid 2>/dev/null && echo yes || echo no; }
run() { try type "$1"; try key 36; sleep "${2:-0.7}"; }
# Windows of AppKit's own have no name. The newest of ours is in front.
ours() { try windows $pid | awk '$7 != ""' | sort -n; }
bounds() { ours | awk '$2 == 1 { print $3, $4, $5, $6 }' | tail -1; }
count() { ours | wc -l | tr -d ' '; }
shot() { # NAME [all]
  local id; id=$(ours | awk '$2 == 1 { print $1 }' | tail -1)
  if [[ ${2:-} == all || -z $id ]]; then screencapture -x "$out/$1.png"; else screencapture -x -o -l "$id" "$out/$1.png"; fi
  sips -Z 900 -s format jpeg -s formatOptions 35 "$out/$1.png" --out "$out/$1.jpg" >/dev/null; rm -f "$out/$1.png"
}
osa() { osascript -e "tell application \"System Events\" to tell (first process whose unix id is $pid) to $1" 2>&1; }
start
run 'echo typed > $W/typed'; wrote typed typed
# Option+e and then e, Option+u, and Option+e twice; Option+8 writes something of its own.
try type 'echo '; try key 14 alt; try key 14; try key 32 alt; try key 32; try key 28 alt; run ' > $W/dead'; wrote dead 'éü•'
try type 'echo > $W/arrows ab'; try key 123; try type X; try key 51; try type Y; try key 36; sleep 0.5; wrote arrows aYb
try type 'cat > $W/ctrl'; try key 36; sleep 0.3; try type x; try key 36; try key 2 ctrl; sleep 0.5; wrote ctrl x
run 'sleep 50' 0.5; try key 8 ctrl; sleep 0.4; run 'echo $? > $W/interrupted'; wrote interrupted 130
run 'ls -la /; echo þæð 日本 🦀; printf "\e[1mbold\e[0m \e[3mitalic\e[0m \e[41mred\e[0m\n"'
shot one
# The clipboard: the last command with its output, then a paste.
try key 126 cmd; try key 8 cmd; sleep 0.3; is copy 'bold italic red' "$(pbpaste | tail -1)"
try key 53
printf 'echo "pasted é 🦀" > $W/pasted' | pbcopy; sleep 0.6; try key 9 cmd; sleep 0.3; try key 36; sleep 0.5; wrote pasted "pasted é 🦀"
run 'for i in {1..200}; do echo line $i word$i; done'
read -r x y w h <<<"$(bounds)"; echo "window: $x $y $w $h"
try scroll 5 4; sleep 0.3
try drag $((x + 12)) $((y + 200)) $((x + 100)) $((y + 235)); sleep 0.2; try key 8 cmd; sleep 0.3; echo "dragged:"; pbpaste; echo
shot scrolled
# Bigger and smaller.
run 'stty size > $W/before'
osa "set size of window 1 to {500, 400}"; sleep 1
run 'stty size > $W/after'; echo "size: $(cat "$work/before") -> $(cat "$work/after")"; is "a smaller grid" yes "$([[ $(cat "$work/before") != $(cat "$work/after") ]] && echo yes)"
shot small
# Tabs and windows.
try key 17 cmd; sleep 2; run 'echo second > $W/tab'; wrote tab second
try key 18 cmd; sleep 1; run 'echo ${TTY} > $W/tty1'
try key 48 ctrl; sleep 1; run 'echo ${TTY} > $W/tty2'
is "two tabs" yes "$([[ -s $work/tty1 && $(cat "$work/tty1") != $(cat "$work/tty2") ]] && echo yes)"
shot tabs
try key 45 cmd; sleep 2; run 'echo window > $W/window'; wrote window window
echo "windows:"; try windows $pid
shot all all
is "three on screen or behind" 3 "$(count)"
echo "menus: $(osa 'get name of every menu item of every menu of every menu bar item of menu bar 1')"
# The red button of the window in front.
read -r x y w h <<<"$(bounds)"; try click $((x + 14)) $((y + 14)); sleep 1; is "two are left" 2 "$(count)"
is "in one window" 1 "$(osa 'count windows')"
# The second tab, pulled down out of its bar and back.
read -r x y w h <<<"$(bounds)"; echo "bar: $x $y $w $h"; try drag $((x + w * 3 / 4)) $((y + 40)) $((x + w * 3 / 4 + 60)) $((y + 330)); sleep 2
is "a tab dragged out" 2 "$(osa 'count windows')"; run 'echo out > $W/out'; wrote out out
shot out all
osa 'click menu item "Merge All Windows" of menu 1 of menu bar item "Window" of menu bar 1' >/dev/null; sleep 1.5; is "merged" 1 "$(osa 'count windows')"
try key 3 cmd ctrl; sleep 4; run 'stty size > $W/full'; shot full all; try key 3 cmd ctrl; sleep 4; run 'stty size > $W/back'
echo "full screen: $(cat "$work/full"), and back: $(cat "$work/back")"; is "full screen is bigger" yes "$([[ $(cut -d' ' -f1 "$work/full") -gt $(cut -d' ' -f1 "$work/back") ]] && echo yes)"
sleep 5; a=$(ps -o time= -p $pid); sleep 5; echo "CPU: $a -> $(ps -o time= -p $pid), memory $(($(ps -o rss= -p $pid) / 1024)) MB"
# Cmd+Q and back.
try key 12 cmd; sleep 2; is "after Cmd+Q" no "$(running)"
find "$work" -name '*.toml' -newer "$work/.zshrc" | while read -r f; do echo "== $f"; cat "$f"; done
is "saved as one window" "1 2" "$(cat "$work/Library/Application Support/kubbur/session.toml" | awk '/^\[\[window\]\]/ { w++ } /tab\]\]/ { t++ } END { print w, t }')"
start; is "tabs come back" 2 "$(count)"; is "in one window again" 1 "$(osa 'count windows')"
shot restored
run 'read -s x' 0.5; try type secret; try key 36; sleep 0.3
try key 12 cmd; sleep 2; is "after Cmd+Q again" no "$(running)"
start; try key 13 cmd; sleep 1; try key 13 cmd; sleep 2; is "after the last tab" no "$(running)"
echo "log:"; cat "$work/log"
ls -la "$out"
exit $fail
