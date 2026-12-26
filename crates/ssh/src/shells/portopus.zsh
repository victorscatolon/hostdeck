# Loaded as .zshenv. Gives ZDOTDIR back at once, so that zsh reads the user's files by itself. Nothing is written to them.
if [[ -n "$PORTOPUS_ZDOTDIR" ]]; then
  export ZDOTDIR=$PORTOPUS_ZDOTDIR
else
  unset ZDOTDIR
fi
unset PORTOPUS_ZDOTDIR
[[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]] && source "${ZDOTDIR:-$HOME}/.zshenv"

if [[ -o interactive && -n "$PORTOPUS_MARK" ]]; then
  typeset -g __hd_mark=$PORTOPUS_MARK __hd_ran= __hd_code=0
  unset PORTOPUS_MARK
  __hd_osc() { builtin printf '\e]633;%s;%s\a' "$__hd_mark" "$1" }
  # The first to see the exit code and the last to touch the prompt, also after a .zshrc that replaces the list.
  __hd_hook() { precmd_functions=(__hd_first ${${precmd_functions:#__hd_first}:#__hd_last} __hd_last) }
  __hd_first() { __hd_code=$? }
  __hd_preexec() {
    __hd_ran=1
    __hd_hook
    local text=${1//\\/\\\\}
    text=${text//$'\n'/\\n}
    __hd_osc "C;${text//[[:cntrl:]]/}"
  }
  __hd_last() {
    [[ -n "$__hd_ran" ]] && __hd_osc "D;$__hd_code"
    __hd_ran=
    __hd_osc "cwd;${PWD//[[:cntrl:]]/}"
    # Whoever draws the prompt may write it again at any time.
    [[ "$PS1" == *"$__hd_mark"* ]] || PS1="$PS1%{"$'\e]633;'"$__hd_mark;B"$'\a'"%}"
    __hd_hook
    __hd_osc A
  }
  __hd_hook
  preexec_functions+=(__hd_preexec)
fi
