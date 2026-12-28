# Runs on the other end of ssh, in whatever sh it has. Unpacks the integration
# into a private temporary folder that the shell deletes as soon as it has read
# it, then starts the login shell. If anything is missing, it is a plain login.
#
# Lines are joined with spaces, so each must end in ; or a keyword.
# No single quotes.
S="${SHELL:-/bin/sh}";
[ -e "$HOME/.hushlogin" ] || cat /run/motd.dynamic /etc/motd 2>/dev/null;
d=;
base64 -d </dev/null >/dev/null 2>&1 && f=-d || f=-D;
case "$S" in
*/bash | */zsh)
d=$(mktemp -d "${TMPDIR:-/tmp}/kubbur.XXXXXX" 2>/dev/null) &&
printf %s "$1" | base64 $f >"$d/.zshenv" 2>/dev/null &&
printf %s "$2" | base64 $f >"$d/kubbur.zsh" 2>/dev/null &&
printf %s "$3" | base64 $f >"$d/kubbur.bash" 2>/dev/null &&
[ -s "$d/kubbur.bash" ] && {
export KUBBUR_TEMP="$d" KUBBUR_NAME="$(uname -s)/${S##*/}";
case "$S" in
*/bash) exec "$S" --rcfile "$d/kubbur.bash" -i;;
*/zsh)
[ -z "${ZDOTDIR+x}" ] || export KUBBUR_ZDOTDIR="$ZDOTDIR";
export ZDOTDIR="$d";
exec "$S" -l;;
esac;
};;
esac;
[ -z "$d" ] || rm -rf "$d";
exec "$S" -l
