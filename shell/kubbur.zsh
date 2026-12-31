# Kubbur zsh integration: marks prompts and commands so the terminal can build
# blocks, and shows history suggestions while you type.
#
# Everything here runs among your own options (ksh_arrays, err_exit, xtrace...),
# so each function starts with emulate. Lines between "# [local]" and "# [end]"
# are left out of what is sent over ssh.
#
# No emulate out here: it would change the options of your shell itself.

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
  emulate -L zsh -o no_xtrace
  # See _kubbur_before_exec.
  if (( _kubbur_replaced )); then
    _kubbur_replaced=0
    unset KUBBUR_ZDOTDIR KUBBUR_SUGGESTIONS KUBBUR_SSH KUBBUR_NAME
    if (( $#_kubbur_zdotdir )); then ZDOTDIR="$_kubbur_zdotdir[1]"; else unset ZDOTDIR; fi
  fi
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
  emulate -L zsh -o no_xtrace
  local REPLY
  _kubbur_running=1
  _kubbur_encode "${1[1,8000]}"
  print -rn -- $'\e]133;C;cmdline_url='"$REPLY"$'\a'
  # $3 is the command with aliases expanded.
  [[ $_kubbur_name == local ]] && _kubbur_before_exec "$3"
}

_kubbur_line_init() {
  emulate -L zsh -o no_xtrace
  _kubbur_prev="" _kubbur_hit=""
  print -rn -- $'\e]133;B\a'
}

# [local]
# `exec zsh` starts a shell that never goes through zshenv's ZDOTDIR trick, so
# it would have no integration. Set the environment up again for it; if the
# shell was not replaced after all, the next precmd takes this back. Far away
# over ssh the files are gone, so nothing is done there.
_kubbur_before_exec() {
  local -a w=(${(Q)${(z)1}})
  if [[ "$w[1,2]" != "omz reload" ]]; then
    [[ $w[1] == exec ]] || return 0
    shift w
    while [[ $w[1] == -* ]]; do
      [[ $w[1] == -*a ]] && shift w
      shift w
    done
    [[ $w[1] == \$(SHELL|\{SHELL\}) ]] && w[1]="$SHELL"
    [[ ${w[1]:t} == zsh ]] || return 0
  fi
  _kubbur_replaced=1
  if (( $+ZDOTDIR )); then
    _kubbur_zdotdir=("$ZDOTDIR")
    export KUBBUR_ZDOTDIR="$ZDOTDIR"
  else
    _kubbur_zdotdir=()
  fi
  export ZDOTDIR="$_kubbur_dir" KUBBUR_SUGGESTIONS="$_kubbur_suggest" KUBBUR_SSH="$_kubbur_ssh" KUBBUR_NAME="$_kubbur_name"
}
# [end]

# Kubbur sends ESC [ 7991 ; N ~ after a click in the line: N characters on, or back.
_kubbur_click() {
  emulate -L zsh -o no_xtrace
  local c n=0
  while read -k 1 c && [[ $c == [-0-9] ]]; do n+=$c; done
  (( CURSOR += n ))
}

# --- suggestions -----------------------------------------------------------

_kubbur_clear_ghost() {
  [[ -n "$_kubbur_ghost" ]] || return 0
  emulate -L zsh
  _kubbur_ghost=""
  POSTDISPLAY=""
  region_highlight=("${(@)region_highlight:#*memo=kubbur}")
}

_kubbur_lookup() { REPLY="${history[(r)${(b)BUFFER}*]}" }

_kubbur_redraw() {
  emulate -L zsh -o no_xtrace
  setopt extended_glob
  _kubbur_clear_ghost
  # Only for a single line being edited at its end; never while text is pending
  # (a paste) and never when another plugin is already using the space.
  (( CURSOR == $#BUFFER && $#BUFFER > 1 && ! PENDING )) || return 0
  [[ "$BUFFER" != *$'\n'* && -z "$POSTDISPLAY" ]] || return 0
  # Scanning the history is slow. Text that only grew since the last lookup has
  # no match if that had none, and keeps it while the match still starts with it.
  local REPLY match="$_kubbur_hit"
  if [[ -z "$_kubbur_prev" || "$BUFFER" != "$_kubbur_prev"* ]] || [[ -n "$match" && "$match" != "$BUFFER"* ]]; then
    _kubbur_lookup
    match="$REPLY"
  fi
  _kubbur_prev="$BUFFER" _kubbur_hit="$match"
  [[ -n "$match" && "$match" != "$BUFFER" && "$match" != *$'\n'* ]] || return 0
  _kubbur_ghost="${match#"$BUFFER"}"
  POSTDISPLAY="$_kubbur_ghost"
  region_highlight+=("$#BUFFER $(( $#BUFFER + $#POSTDISPLAY )) fg=8 memo=kubbur")
}

_kubbur_accept() {
  emulate -L zsh -o no_xtrace
  if [[ -n "$_kubbur_ghost" ]] && (( CURSOR == $#BUFFER )); then
    local ghost="$_kubbur_ghost" old=$#BUFFER
    _kubbur_clear_ghost
    BUFFER+="$ghost"
    CURSOR=$old
    # One word: let zsh move over it with your WORDCHARS, then leave the rest as ghost.
    if [[ $WIDGET == *word ]]; then
      zle .forward-word
      BUFFER="$BUFFER[1,CURSOR]"
    fi
    CURSOR=$#BUFFER
  else
    zle ".${WIDGET#_kubbur-}"
  fi
}

# [local]
# --- update ----------------------------------------------------------------

# GitHub sends releases/latest on to the newest one, whose address ends in its version.
/update() {
  emulate -L zsh -o pipe_fail
  autoload -Uz is-at-least
  local have="${TERM_PROGRAM_VERSION%% *}" new
  if ! new="$(command curl -fsSLI -m 20 -o /dev/null -w '%{url_effective}' https://github.com/bjornelvar/kubbur/releases/latest)"; then
    print -u2 "Kubbur: could not reach GitHub. Nothing was changed."
    return 1
  fi
  new="${new##*/v}"
  if is-at-least "$new" "$have"; then
    print -r -- "Kubbur $have is the newest."
    return
  fi
  print -r -- "Kubbur $have → $new"
  command curl -fsSL https://raw.githubusercontent.com/bjornelvar/kubbur/main/scripts/install.sh | command bash || return
  _kubbur_restart
}

# Offers to end the Kubbur this runs in and open it again. It saves its tabs as they change.
_kubbur_restart() {
  emulate -L zsh
  local pid=$$ app
  until app="$(command ps -o comm= -p $pid)"; [[ $app == */Kubbur.app/Contents/MacOS/kubbur ]]; do
    pid="${$(command ps -o ppid= -p $pid)// /}"
    (( pid > 1 )) || return 0
  done
  read -q "?Restart Kubbur now? Tabs come back, what runs in them ends. [y/N]" || { print; return 0; }
  print
  # Outlives this tab.
  {
    trap '' HUP
    while kill -0 $pid; do sleep 0.1; done
    command open "${app%/Contents/*}"
  } </dev/null &>/dev/null &!
  kill $pid
}

# --- eza -------------------------------------------------------------------

# What git ignores is paler when eza lists a folder. It has no such setting, so it gets a theme
# with the names, unless you have one of your own.
_kubbur_eza() {
  emulate -L zsh
  local dir name kind theme config="$_kubbur_dir/eza"
  local -a dirs names own
  for name in "$@"; do [[ "$name" != -* && -d "$name" ]] && dirs+=("$name"); done
  own=({"${XDG_CONFIG_HOME:-$HOME/.config}","$HOME/Library/Application Support"}/eza/theme.y*ml(N))
  if [[ -t 1 && -z "$EZA_CONFIG_DIR" ]] && (( $#dirs < 2 && ! $#own )); then
    dir="${dirs[1]:-.}"
    names=("$dir"/*(DN:t))
    names=("${(@0)$(print -rN -- . "./${(@)^names}" | command git -C "$dir" check-ignore -z --stdin 2>/dev/null)}")
    # In an ignored folder everything is, and nothing would stand out.
    [[ "$names[1]" == . ]] && names=()
    for name in "${(@)names#./}"; do
      [[ -n "$name" && "$name" != *[[:cntrl:]]* ]] || continue
      # The colours eza has for these.
      if [[ -h "$dir/$name" ]]; then kind="foreground: Cyan, "
      elif [[ -d "$dir/$name" ]]; then kind="foreground: Blue, is_bold: true, "
      elif [[ -x "$dir/$name" ]]; then kind="foreground: Green, is_bold: true, "
      else kind=""
      fi
      kind="{${kind}is_dimmed: true}"
      theme+="  '${name//\'/''}': {filename: $kind, icon: {style: $kind}}"$'\n'
    done
  fi
  if [[ -n "$theme" ]] && { [[ -d "$config" ]] || command mkdir -p "$config" } && print -rn -- $'filenames:\n'"$theme" >| "$config/theme.yml"; then
    EZA_CONFIG_DIR="$config" command eza "$@"
  else
    command eza "$@"
  fi
}

# --- cat -------------------------------------------------------------------

# Line numbers, and colours if bat is installed, for files you cat onto the screen. With an option, in
# a pipe or in a function of yours it is the plain cat. So it is for what is binary or over 1 MB.
# Kubbur puts the numbers in, between two marks of which the first says how many lines there are.
_kubbur_cat() {
  emulate -L zsh
  if [[ ! -t 1 || $# == 0 || -n "${(M)@:#-*}" ]] || (( $#funcstack > 2 )); then
    command cat "$@"
    return
  fi
  local file code=0
  for file in "$@"; do
    if ! _kubbur_is_text "$file"; then
      command cat "$file" || code=$?
      continue
    fi
    print -rn -- $'\e]133;N;'"$(LC_ALL=C command awk 'END { print NR }' <"$file")"$'\a'
    if (( $+commands[bat] )); then
      BAT_THEME="${BAT_THEME:-ansi}" command bat $_kubbur_bat -- "$file"
    else
      command cat "$file"
    fi || code=$?
    print -rn -- $'\e]133;N\a'
  done
  return code
}
typeset -ga _kubbur_bat=(--color=always --style=plain --paging=never --wrap=never --tabs=0)

_kubbur_is_text() {
  emulate -L zsh -o extended_glob
  zmodload zsh/system
  local start
  [[ -f "$1" && -r "$1" && -n "$1"(#qNLm-2) ]] || return 1
  sysread start <"$1"
  [[ "$start" != *$'\0'* ]]
}

# --- colours ---------------------------------------------------------------

# The diff of older Macs cannot colour.
_kubbur_diff() {
  emulate -L zsh
  if [[ -t 1 ]] && command diff --color=always /dev/null /dev/null &>/dev/null; then
    command diff --color=always "$@"
  else
    command diff "$@"
  fi
}

# What less makes of bold (headings, options) and underlined text (arguments).
_kubbur_man() {
  emulate -L zsh
  if [[ -z "$LESS_TERMCAP_md$LESS_TERMCAP_us" ]]; then
    local -x LESS_TERMCAP_md=$'\e[1;34m' LESS_TERMCAP_me=$'\e[0m' LESS_TERMCAP_us=$'\e[4;36m' LESS_TERMCAP_ue=$'\e[0m'
    # groff has bold and underlined text of its own, that less would not know.
    local -x GROFF_NO_SGR=1
  fi
  command man "$@"
}

# Shows colours, ends by itself if all fits on the screen, and colours text files if bat is installed.
# Not logs, nor with +F: less cannot wait for more of what comes through bat.
_kubbur_less() {
  emulate -L zsh
  local word text=0
  local -x LESS="${LESS--FR}"
  if [[ -t 1 && -z "$LESSOPEN" ]] && (( $+commands[bat] )); then
    for word in "$@"; do
      [[ "$word" == [-+]* && "$word" != +F* ]] && continue
      [[ "$word" != *.log ]] && _kubbur_is_text "$word" && text=1 && continue
      text=0
      break
    done
  fi
  if (( text )); then
    local -x BAT_THEME="${BAT_THEME:-ansi}" LESSOPEN="|bat $_kubbur_bat -- %s"
    command less -R "$@"
  else
    command less "$@"
  fi
}

# --- ssh -------------------------------------------------------------------

# Interactive logins get this same integration on the other end. Anything else
# (a remote command, a tunnel, piped input) goes to ssh untouched. To bypass it
# once: command ssh HOST
_kubbur_ssh() {
  emulate -L zsh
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

# [end]

# --- setup, run at the first prompt so it comes after your .zshrc ----------

_kubbur_setup() {
  local code=$?
  emulate -L zsh -o no_xtrace
  add-zsh-hook -d precmd _kubbur_setup
  add-zsh-hook precmd _kubbur_precmd
  add-zsh-hook preexec _kubbur_preexec
  autoload -Uz add-zle-hook-widget
  add-zle-hook-widget line-init _kubbur_line_init
  zle -N _kubbur_click
  local map
  for map in emacs viins vicmd; do bindkey -M $map '\e[7991;' _kubbur_click; done

  # Stay out of the way if zsh-autosuggestions is already installed.
  if (( _kubbur_suggest && ! $+functions[_zsh_autosuggest_start] )); then
    add-zle-hook-widget line-pre-redraw _kubbur_redraw
    add-zle-hook-widget line-finish _kubbur_clear_ghost
    local widget line
    local -a lines
    # One bindkey call, matched by zsh itself: no process per widget.
    lines=("${(@f)$(bindkey -M main)}")
    for widget in forward-char end-of-line forward-word; do
      zle -N "_kubbur-$widget" _kubbur_accept
      for line in "${(@M)lines:#*' '(vi-|)$widget}"; do
        [[ "$line" == '"'* ]] && bindkey "${(Q)${line% *}}" "_kubbur-$widget"
      done
    done
  fi
  if (( _kubbur_ssh && ! $+functions[ssh] )); then
    functions[ssh]='_kubbur_ssh "$@"'
  fi
  # [local]
  (( $+commands[eza] && ! $+functions[eza] )) && functions[eza]='_kubbur_eza "$@"'
  local name
  for name in cat diff man less; do
    (( $+functions[$name] )) || functions[$name]="_kubbur_$name \"\$@\""
  done
  (( $+functions[grep] )) || functions[grep]='command grep --color=auto "$@"'
  # [end]
  (exit $code)
  _kubbur_precmd
}

autoload -Uz add-zsh-hook
add-zsh-hook precmd _kubbur_setup
