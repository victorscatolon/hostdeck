# Loaded by Hostdeck instead of the start-up files, which it then reads itself. Nothing is written to them.
if [ -n "$HOSTDECK_LOGIN" ]; then
  [ -r /etc/profile ] && . /etc/profile
  for __hd_file in ~/.bash_profile ~/.bash_login ~/.profile; do
    [ -r "$__hd_file" ] && { . "$__hd_file"; break; }
  done
else
  [ -r /etc/bash.bashrc ] && . /etc/bash.bashrc
  [ -r ~/.bashrc ] && . ~/.bashrc
fi
__hd_mark=$HOSTDECK_MARK
unset HOSTDECK_LOGIN HOSTDECK_MARK __hd_file

if [ -n "$__hd_mark" ]; then
  __hd_osc() { builtin printf '\e]633;%s;%s\a' "$__hd_mark" "$1"; }
  __hd_cwd() {
    local dir=$PWD
    # Git Bash: the path as the rest of Windows knows it.
    [ -n "$MSYSTEM" ] && dir=$(builtin pwd -W)
    __hd_osc "cwd;${dir//[[:cntrl:]]/}"
  }
  __hd_status() { return "$1"; }
  __hd_prompt() {
    local code=$? command
    [ -n "$__hd_ran" ] && __hd_osc "D;$code"
    __hd_ran=
    for command in "${__hd_commands[@]}"; do
      __hd_status "$code"
      eval "$command"
    done
    __hd_cwd
    # Whoever draws the prompt may write it again at any time.
    case $PS1 in
      *"$__hd_end"*) ;;
      *) PS1="$PS1$__hd_end" ;;
    esac
    __hd_osc A
    __hd_waiting=1
    return "$code"
  }
  __hd_ran= __hd_empty= __hd_waiting=
  __hd_end="\\[\\e]633;$__hd_mark;B\\a\\]"
  __hd_commands=("${PROMPT_COMMAND[@]}")
  unset PROMPT_COMMAND
  PROMPT_COMMAND=__hd_prompt
  if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404)); then
    # Expanded after Enter, before the command runs. The arithmetic only notes that there was one.
    PS0="$PS0\${__hd_empty:\$((__hd_ran=1,0)):0}\\e]633;$__hd_mark;C\\a"
  elif [ -z "$(trap -p DEBUG)" ]; then
    # The bash of macOS has no PS0. This one runs before each simple command, and only the first after the prompt counts.
    __hd_debug() {
      [ -n "$__hd_waiting" ] && [ -z "$COMP_LINE" ] && [ "$BASH_COMMAND" != __hd_prompt ] || return 0
      __hd_waiting= __hd_ran=1
      __hd_osc C
    }
    # The argument keeps `$_` as the user left it.
    trap '__hd_debug "$_"' DEBUG
  fi
fi
