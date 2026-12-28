# Kubbur bash integration, used at the far end of ssh. Started as an rcfile, so
# first do what a login shell would have done.
[[ -n "$KUBBUR_TEMP" ]] && command rm -rf -- "$KUBBUR_TEMP"
__kubbur_name="${KUBBUR_NAME-}"
unset KUBBUR_TEMP KUBBUR_NAME
[[ -r /etc/profile ]] && . /etc/profile
for __kubbur_file in ~/.bash_profile ~/.bash_login ~/.profile; do
  if [[ -r "$__kubbur_file" ]]; then
    . "$__kubbur_file"
    break
  fi
done
unset __kubbur_file
# From here on the profile's "set -u" and "set -e" apply to our functions too.
logout() { exit "$@"; }

# First in PROMPT_COMMAND, to see the real exit status.
__kubbur_status() {
  local code=$?
  printf '\e]133;D;%s\a' "$code"
  return "$code"
}

# Last in PROMPT_COMMAND, after anything that sets PS1.
__kubbur_prompt() {
  local code=$?
  __kubbur_seen=$(HISTTIMEFORMAT='' builtin history 1)
  [[ "${PS1-}" == *'133;B'* ]] || PS1="${PS1-}"'\[\e]133;B\a\]'
  printf '\e]133;A;kubbur=%s\a' "$__kubbur_name"
  return "$code"
}

__kubbur_run() {
  local entry args=''
  entry=$(HISTTIMEFORMAT='' builtin history 1)
  # No new history entry means a repeat, or a command deliberately kept out of
  # history. Kubbur then reads the command off the screen instead.
  if [[ "$entry" != "${__kubbur_seen-}" && "$entry" =~ ^\ *[0-9]+[*\ ]\ (.*)$ ]]; then
    args="${BASH_REMATCH[1]:0:8000}"
    args="${args//'%'/%25}"
    args="${args//$'\n'/%0a}"
    args="${args//$'\r'/%0d}"
    args="${args//$'\e'/%1b}"
    args="${args//$'\a'/%07}"
    args=";cmdline_url=$args"
  fi
  printf '\e]133;C%s\a' "$args"
}

# PS0, which runs just before a command does, needs bash 4.4.
if (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 )); then
  PS0='$(__kubbur_run >/dev/tty)'"${PS0-}"
  if (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501 )); then
    PROMPT_COMMAND=(__kubbur_status ${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"} __kubbur_prompt)
  else
    PROMPT_COMMAND=$'__kubbur_status\n'"${PROMPT_COMMAND-}"$'\n__kubbur_prompt'
  fi
fi
