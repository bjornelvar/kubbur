#!/bin/bash
# Runs the Linux build in a virtual display so it can be driven and photographed.
# Usage (inside the dev container): scripts/shot.sh SCENARIO_FILE
# The scenario is a bash script with these helpers available.
trap "kill \$(jobs -p) 2>/dev/null" EXIT
export DISPLAY=:99 LIBGL_ALWAYS_SOFTWARE=1 KUBBUR=${KUBBUR:-/target/debug/kubbur}
Xvfb :99 -screen 0 1400x900x24 >/dev/null 2>&1 &
sleep 1; openbox >/dev/null 2>&1 & sleep 0.5
start() { "$KUBBUR" "$@" & APP=$!; sleep "${WAIT:-3}"; }
type_() { xdotool type --delay 15 -- "$1"; }
key() { xdotool key --delay 40 "$@"; sleep 0.3; }
run() { type_ "$1"; key Return; sleep "${2:-0.6}"; }
shot() { sleep 0.4; import -window root "/app/dist/$1.png"; }
mkdir -p /app/dist
source "$1"
