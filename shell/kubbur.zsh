# Kubbur zsh integration: marks prompts and commands so the terminal can build
# blocks, and shows history suggestions while you type.

typeset -g _kubbur_running=0
typeset -g _kubbur_suggest="${KUBBUR_SUGGESTIONS:-1}"
typeset -g _kubbur_ghost=""
typeset -g _kubbur_ssh="${KUBBUR_SSH:-0}"
# "local", or a description like "Linux/zsh" at the far end of ssh.
typeset -g _kubbur_name="${KUBBUR_NAME:-local}"
unset KUBBUR_SUGGESTIONS KUBBUR_SSH KUBBUR_NAME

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
    print -rn -- $'\e]133;D;'"$code;kubbur=$_kubbur_name"$'\a'
  fi
  if [[ "$_kubbur_name" == local ]]; then
    _kubbur_encode "$PWD"
    print -rn -- $'\e]7;file://'"$REPLY"$'\a'
  fi
  print -rn -- $'\e]133;A;kubbur='"$_kubbur_name"$'\a'
}

_kubbur_preexec() {
  emulate -L zsh
  local REPLY
  _kubbur_running=1
  _kubbur_encode "$1"
  print -rn -- $'\e]133;C;cmdline_url='"${REPLY[1,8000]}"$'\a'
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

# --- ssh -------------------------------------------------------------------

# Interactive logins get this same integration on the other end. Anything else
# (a remote command, a tunnel, piped input) goes to ssh untouched. To bypass it
# once: command ssh HOST
_kubbur_ssh() {
  if _kubbur_ssh_is_login "$@"; then
    command ssh -t "$@" "$(<"$_kubbur_dir/ssh-command")"
  else
    command ssh "$@"
  fi
}

_kubbur_ssh_is_login() {
  emulate -L zsh
  setopt extended_glob
  [[ -t 0 && -t 1 && -r "$_kubbur_dir/ssh-command" ]] || return 1
  local -a rest=("$@")
  local word host=""
  while (( $#rest )); do
    word="$rest[1]"
    shift rest
    case "$word" in
      # Flags, the last of which takes a value: attached to it, or the next word.
      -[46AaCgKkMqtvXxYy]#[BbcDEeFIiJLlmoPpRSw]) (( $#rest )) || return 1; shift rest ;;
      -[46AaCgKkMqtvXxYy]#[BbcDEeFIiJLlmoPpRSw]*) ;;
      -[46AaCgKkMqtvXxYy]##) ;;
      -*) return 1 ;;
      *) [[ -z "$host" ]] || return 1; host="$word" ;;
    esac
  done
  [[ -n "$host" ]] || return 1
  # ~/.ssh/config can set a command of its own, or say no terminal. Git hosts
  # have no shell to set up.
  local settings
  settings=$'\n'"$(command ssh -G "$@" 2>/dev/null)"$'\n' || return 1
  [[ "$settings" == *$'\n'user\ * ]] || return 1
  settings="${settings//$'\n'remotecommand none/}"
  [[ "$settings" != *$'\n'(remotecommand\ |requesttty\ (no|false)|user\ git|sessiontype\ (none|subsystem))* ]]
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
  if (( _kubbur_ssh && ! $+functions[ssh] )); then
    functions[ssh]='_kubbur_ssh "$@"'
  fi
  (exit $code)
  _kubbur_precmd
}

autoload -Uz add-zsh-hook
add-zsh-hook precmd _kubbur_setup
