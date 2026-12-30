# FluxTerm shell integration. This file is passed literally as a single-quoted
# argument. Keep it free of single quotes. Only the interactive ssh function
# calls the client branch. No prompt matching, rc-file edits or key capture.
signal_change() { printf "\033]777;fluxterm-route\007"; }
if [ "$1" = sync-docker ]; then
 # Run in a separate sh so the interactive shell keeps its environment and umask.
 dir=${0%/*}
 key=${dir#/tmp/ft-hop.}
 case "$key" in ""|*[!a-zA-Z0-9]*) exit 1;; esac
 [ "$dir" = "/tmp/ft-hop.$key" ] && [ -d "$dir" ] && [ ! -L "$dir" ] && [ -O "$dir" ] || exit 1
 file=$dir/docker
 [ ! -L "$file" ] && { [ ! -e "$file" ] || { [ -f "$file" ] && [ -O "$file" ]; }; } || exit 1
 export LC_ALL=C
 value=
 # A named context takes precedence over DOCKER_HOST. Never guess its endpoint.
 case "${DOCKER_HOST:-}" in
  unix:///*)
   socket=${DOCKER_HOST#unix://}
   case "$socket" in
    //*|*/../*|*/./*|*[!a-zA-Z0-9_./+-]*) ;;
    *) if [ -z "${DOCKER_CONTEXT:-}" ] && [ -S "$socket" ]; then value=$socket; fi;;
   esac;;
 esac
 if [ -z "$value" ]; then
  [ -f "$file" ] || exit 0
  rm -f "$file" || exit 1
 else
  if [ -f "$file" ] && IFS= read -r old <"$file" && [ "$old" = "$value" ]; then exit 0; fi
  umask 077
  next=$(mktemp "$dir/docker.XXXXXXXX") || exit 1
  printf "%s\n" "$value" >"$next" && mv -f "$next" "$file" || { rm -f "$next"; exit 1; }
 fi
 signal_change
 exit 0
fi
plain() { exec ssh "$@"; }
destination() {
 while [ "$#" -gt 0 ]; do
  case "$1" in
   -p|-l|-J|-i|-F|-b|-B|-c|-D|-E|-L|-R|-m|-W|-o)
    [ "$#" -ge 2 ] || return 1
    case "$1" in
     -W) return 1;;
     -o) case "$2" in
      [Cc]ontrol*|[Rr]emote[Cc]ommand*|[Ss]ession[Tt]ype*|[Rr]equestTTY*|[Ss]tdin[Nn]ull*) return 1;;
     esac;;
    esac
    shift 2;;
   -[plJiFbBcDELRm]?*|-o?*) shift;;
   --) shift; break;;
   -*) case "${1#-}" in *[!46AaCKkqTtVvXxYy]*|*T*|*V*|"") return 1;; esac; shift;;
   *) break;;
  esac
 done
 [ "$#" = 1 ] || return 1
 case "$1" in ""|-*|*[!a-zA-Z0-9_@.:%+-]*) return 1;; esac
 [ "${#1}" -le 255 ] || return 1
 printf "%s" "$1"
}
if [ "$1" = client ]; then
 shift
 dir=${0%/*}
 [ -t 0 ] && [ -t 1 ] || plain "$@"
 label=$(destination "$@") || plain "$@"
 source_text=$(cat "$dir/hook") || plain "$@"
 slot=$(mktemp -d "$dir/h.XXXXXXXXXXXX") || plain "$@"
 token=${slot##*.}
 cleanup_client() {
  if read -r live other < "$dir/active" && [ "$live" = "$token" ]; then rm -f "$dir/active"; fi
  rm -f "$slot/ctl" "$slot/next"
  rmdir "$slot" 2>/dev/null || :
  signal_change
 }
 trap cleanup_client EXIT
 trap "exit 129" HUP
 trap "exit 143" TERM
 printf "%s %s\n" "$token" "$label" > "$slot/next" && mv "$slot/next" "$dir/active" || exit 1
 q=$(printf "\047")
 # Use the real client on this machine with its normal config, agent and tty.
 # No persistent master: the lifetime of the socket follows this ssh process.
 command ssh -tt -o ControlMaster=yes -o ControlPersist=no -S "$slot/ctl" "$@" "sh -c $q$source_text$q ft $token $q$source_text$q"
 exit $?
fi
dir=/tmp/ft-hop.$1
shell=${SHELL:-/bin/sh}
fallback() { exec "$shell" -l; }
case "$1" in ""|*[!a-zA-Z0-9]*) fallback;; esac
mkdir -m 700 "$dir" || fallback
cleanup_root() {
 rm -f "$dir/docker" "$dir"/docker.????????
 rm -f "$dir/hook" "$dir/bashrc" "$dir/rc" "$dir/.zshenv" "$dir/.zprofile" "$dir/.zshrc" "$dir/.zlogin" "$dir/active"
 rmdir "$dir" 2>/dev/null || :
}
trap cleanup_root EXIT
trap "exit 129" HUP
trap "exit 143" TERM
printf "%s\n" "$2" > "$dir/hook" || { cleanup_root; fallback; }
export FT_HOP_DIR="$dir"
cat > "$dir/rc" <<\RC
if ! alias ssh >/dev/null 2>&1 && ! typeset -f ssh >/dev/null 2>&1; then
 eval "ssh() { command sh \"\$FT_HOP_DIR/hook\" client \"\$@\"; }"
fi
if ! alias ft_sync_docker >/dev/null 2>&1 && ! typeset -f ft_sync_docker >/dev/null 2>&1; then
 function ft_sync_docker { command sh "$FT_HOP_DIR/hook" sync-docker; }
fi
if [ -n "${DOCKER_HOST:-}" ]; then command sh "$FT_HOP_DIR/hook" sync-docker || :; fi
RC
# The root session already starts a feed. Only nested SSH needs a wakeup.
[ "${#1}" -eq 20 ] || signal_change
case "${shell##*/}" in
 bash)
  cat > "$dir/bashrc" <<\RC
if [ -r /etc/profile ]; then . /etc/profile; fi
for ft_profile in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
 if [ -r "$ft_profile" ]; then . "$ft_profile"; break; fi
done
unset ft_profile
. "$FT_HOP_DIR/rc"
RC
  "$shell" --rcfile "$dir/bashrc" -i
  result=$?
  rm -f "$dir/bashrc"
  exit "$result";;
 zsh)
  export FT_ORIGINAL_ZDOTDIR=${ZDOTDIR:-$HOME}
  for file in .zshenv .zprofile .zshrc .zlogin; do
   cat > "$dir/$file" <<\RC
ZDOTDIR=$FT_ORIGINAL_ZDOTDIR
RC
   printf "if [[ -r \"\$ZDOTDIR/%s\" ]]; then source \"\$ZDOTDIR/%s\"; fi\n" "$file" "$file" >> "$dir/$file"
   if [ "$file" = .zlogin ]; then
    echo "source \"\$FT_HOP_DIR/rc\"" >> "$dir/$file"
   else
    echo "FT_ORIGINAL_ZDOTDIR=\$ZDOTDIR; ZDOTDIR=\$FT_HOP_DIR" >> "$dir/$file"
   fi
  done
  ZDOTDIR="$dir" "$shell" -il;;
 *) "$shell" -l;;
esac
