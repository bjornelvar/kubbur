#!/bin/bash
# Go through the words of the day, one key each. Usage: scripts/words.sh [FROM]
# Deleting takes the line out of src/words.txt at once. Notes go to dist/word-notes.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
list=src/words.txt notes=dist/word-notes.txt
at=${1:-1}
mkdir -p dist
while total=$(wc -l < "$list" | tr -d ' '); (( at >= 1 && at <= total )); do
  IFS=$'\t' read -r word say ipa meaning < <(sed -n "${at}p" "$list")
  printf '\e[H\e[2J\e[2m%d of %d\e[0m\n\n\e[1;33m%s\e[0;2m · %s · %s\e[0m\n%s\n\n' "$at" "$total" "$word" "$say" "$ipa" "$meaning"
  printf '\e[2mspace keep   x delete   n note   b back   q quit\e[0m '
  read -rsn1 key || break
  case "$key" in
    x) sed -i '' "${at}d" "$list" ;;
    n) printf '\nWhat is wrong? '; read -r note && printf '%s: %s\n' "$word" "$note" >> "$notes"; at=$((at + 1)) ;;
    b) (( at == 1 )) || at=$((at - 1)) ;;
    q) break ;;
    '' | ' ') at=$((at + 1)) ;;
  esac
done
printf '\n\n%s words left.' "$total"
(( at > total )) && echo " That was all of them." || echo " Go on with: scripts/words.sh $at"
[[ ! -s $notes ]] || echo "Your notes are in $notes."
