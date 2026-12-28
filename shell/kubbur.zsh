# Kubbur zsh integration: marks prompts and commands so the terminal can build
# blocks, and shows history suggestions while you type.

typeset -g _kubbur_running=0
typeset -g _kubbur_suggest="${KUBBUR_SUGGESTIONS:-1}"
typeset -g _kubbur_ghost=""
unset KUBBUR_SUGGESTIONS

# Percent-encode only what would break the escape sequence.
_kubbur_encode() {
  emulate -L zsh
  local s="$1"
  s="${s//\%/%25}"
  s="${s//$'\n'/%0a}"
  s="${s//$'\r'/%0d}"
  s="${s//$'\e'/%1b}"
  s="${s//$'\a'/%07}"
  REPLY="$s"
}

_kubbur_precmd() {
  local code=$? REPLY
  emulate -L zsh
  if (( _kubbur_running )); then
    _kubbur_running=0
    print -rn -- $'\e]133;D;'"$code"$'\a'
  fi
  _kubbur_encode "$PWD"
  print -rn -- $'\e]7;file://'"${HOST}${REPLY}"$'\a\e]133;A\a'
}

_kubbur_preexec() {
  emulate -L zsh
  local REPLY
  _kubbur_running=1
  _kubbur_encode "$1"
  print -rn -- $'\e]133;C;'"${REPLY[1,8000]}"$'\a'
}

_kubbur_line_init() { print -rn -- $'\e]133;B\a' }

# --- suggestions -----------------------------------------------------------

_kubbur_clear_ghost() {
  [[ -n "$_kubbur_ghost" ]] || return 0
  _kubbur_ghost=""
  POSTDISPLAY=""
  region_highlight=("${(@)region_highlight:#*memo=kubbur}")
}

_kubbur_redraw() {
  emulate -L zsh
  setopt extended_glob
  _kubbur_clear_ghost
  # Only for a single line being edited at its end; never while text is pending
  # (a paste) and never when another plugin is already using the space.
  (( CURSOR == $#BUFFER && $#BUFFER > 1 && ! PENDING )) || return 0
  [[ "$BUFFER" != *$'\n'* && -z "$POSTDISPLAY" ]] || return 0
  local match="${history[(r)${(b)BUFFER}*]}"
  [[ -n "$match" && "$match" != "$BUFFER" && "$match" != *$'\n'* ]] || return 0
  _kubbur_ghost="${match#"$BUFFER"}"
  POSTDISPLAY="$_kubbur_ghost"
  region_highlight+=("$#BUFFER $(( $#BUFFER + $#POSTDISPLAY )) fg=8 memo=kubbur")
}

_kubbur_accept() {
  if [[ -n "$_kubbur_ghost" ]] && (( CURSOR == $#BUFFER )); then
    local ghost="$_kubbur_ghost"
    _kubbur_clear_ghost
    BUFFER+="$ghost"
    CURSOR=$#BUFFER
  else
    zle ".${WIDGET#_kubbur-}"
  fi
}

# --- setup, run at the first prompt so it comes after your .zshrc ----------

_kubbur_setup() {
  local code=$?
  add-zsh-hook -d precmd _kubbur_setup
  add-zsh-hook precmd _kubbur_precmd
  add-zsh-hook preexec _kubbur_preexec
  autoload -Uz add-zle-hook-widget
  add-zle-hook-widget line-init _kubbur_line_init

  # Stay out of the way if zsh-autosuggestions is already installed.
  if (( _kubbur_suggest && ! $+functions[_zsh_autosuggest_start] )); then
    add-zle-hook-widget line-pre-redraw _kubbur_redraw
    add-zle-hook-widget line-finish _kubbur_clear_ghost
    local widget key
    for widget in forward-char end-of-line; do
      zle -N "_kubbur-$widget" _kubbur_accept
      for key in "${(@f)$(bindkey -M main | command grep -E " (vi-)?$widget\$")}"; do
        [[ "$key" == '"'* ]] && bindkey "${(Q)${key% *}}" "_kubbur-$widget"
      done
    done
  fi
  (exit $code)
  _kubbur_precmd
}

autoload -Uz add-zsh-hook
add-zsh-hook precmd _kubbur_setup
